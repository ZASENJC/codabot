//! 插件 `media` 服务的 15 个持久化/上游动作实现（`MediaTasks`），与 `/api/ai/media/*`、`/api/ai/music/*` 共用同一引擎。
#![allow(non_snake_case, non_upper_case_globals)]
use super::{
    musicCatalog::validateMusicInputForModel,
    storage::MediaFailure,
    tasks::{MediaTaskEngine, readProjectManifestAllowOffline},
    validation::validateMediaGenerationRequest,
};
use crate::{
    plugins::MediaTasks,
    routes::{
        Fail, SettingsStore,
        music::{
            manifest::{ProjectOrigin, accountFail, readProject},
            upload::{createInDirectory, removeInDirectory, statusInDirectory},
            works,
        },
    },
};
use coda_contracts::{HostFailure, HostId};
use coda_core::{desktopAccount::WorkbenchCloudAction, oidc::Tenant};
use coda_host::{BoxFuture, ServiceContext};
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

pub struct NativeMediaTasks {
    engine: Arc<MediaTaskEngine>,
    /// 数据根与设置存储，用于在音乐来源上传时惰性解析本机 FFmpeg 程序（上传预处理）。
    ffmpeg: Option<(PathBuf, Arc<SettingsStore>)>,
}

static sharedMediaTasks: parking_lot::RwLock<Option<Arc<dyn MediaTasks>>> =
    parking_lot::RwLock::new(None);
static sharedNativeMedia: parking_lot::RwLock<Option<Arc<NativeMediaTasks>>> =
    parking_lot::RwLock::new(None);

/// 注册进程级共享媒体任务服务，供 `plugins/services/media.rs` 的 `Pending` 自动转交 15 个动作。
pub fn installDefaultMediaTasks(tasks: Arc<dyn MediaTasks>) {
    *sharedMediaTasks.write() = Some(tasks);
}

/// N4-E1 开启时同时注册具体的 `NativeMediaTasks`，供原生媒体工具注册表直调而不制造双写者。
pub fn installDefaultNativeMedia(tasks: Arc<NativeMediaTasks>) {
    *sharedNativeMedia.write() = Some(tasks.clone());
    *sharedMediaTasks.write() = Some(tasks);
}

pub(crate) fn defaultMediaTasks() -> Option<Arc<dyn MediaTasks>> {
    sharedMediaTasks.read().clone()
}

pub(crate) fn defaultNativeMedia() -> Option<Arc<NativeMediaTasks>> {
    sharedNativeMedia.read().clone()
}

impl NativeMediaTasks {
    pub fn new(
        engine: Arc<MediaTaskEngine>,
        ffmpeg: Option<(PathBuf, Arc<SettingsStore>)>,
    ) -> Arc<Self> {
        Arc::new(Self { engine, ffmpeg })
    }

    /// 供原生媒体工具（`registry/media.rs`）直调，支持取消信号透传并复用同一 `MediaTaskEngine`。
    pub async fn callNativeTool(
        &self,
        workspace: &Path,
        restricted: bool,
        isOwner: bool,
        action: &str,
        args: Map<String, Value>,
        cancel: &CancellationToken,
    ) -> Result<Value, HostFailure> {
        if cancel.is_cancelled() {
            return Err(hostFail(499, "CANCELLED", "已中断"));
        }
        let dirStr = workspace.to_string_lossy().into_owned();
        let fut = self.callFromBun(&dirStr, restricted, isOwner, action, args);
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(hostFail(499, "CANCELLED", "已中断")),
            res = fut => res,
        }
    }

    /// 供桌面外壳 `/_control/native/media` 私有控制入口调用：桌面端缺省由 Rust 唯一的 `MediaTaskEngine`
    /// 承接全部媒体任务请求，确保 `.coda/tasks.json` 单一写者。
    pub async fn callFromBun(
        &self,
        directory: &str,
        restricted: bool,
        isOwner: bool,
        action: &str,
        args: Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        let workspace = PathBuf::from(directory);
        let allowCustom = !restricted && isOwner;
        match action {
            "listModels" => {
                let dirClone = workspace.clone();
                let project = tokio::task::spawn_blocking(move || {
                    readProjectManifestAllowOffline(&dirClone)
                })
                .await
                .map_err(|_| hostFail(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试"))?
                .map_err(|e| mapMediaError(e, None))?;
                let models = self
                    .engine
                    .listMediaModels(Some(&project), None, allowCustom, false)
                    .await;
                return Ok(Value::Array(models));
            }
            "musicConnectionStatus" => {
                let requested = parseTenantOpt(args.get("siteId").and_then(Value::as_str))?;
                let _ = readProject(&workspace, requested, self.engine.account())
                    .await
                    .map_err(mapRouteFail)?;
                return Ok(json!({ "configured": false, "connected": false }));
            }
            _ => {}
        }
        let context = ServiceContext {
            instanceId: "nativeMedia".into(),
            pluginId: "mediaGeneration".into(),
            callId: uuid::Uuid::new_v4().to_string(),
            workspaceId: Some(directory.to_owned()),
            codaId: None,
            isOwner,
            restricted,
            accountScope: None,
        };
        self.execute(&context, action, args).await
    }
}

fn hostFail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).unwrap_or_else(|_| HostId::try_from("UPSTREAM_ERROR").unwrap()),
        message: message.into(),
    }
}

fn byStatus(status: i64, message: impl Into<String>) -> HostFailure {
    let code = match status {
        400 => "INVALID_INPUT",
        401 => "UNAUTHORIZED",
        402 => "PAYMENT_REQUIRED",
        403 => "FORBIDDEN",
        404 => "NOT_FOUND",
        409 => "CONFLICT",
        429 => "BUSY",
        503 => "SERVICE_UNAVAILABLE",
        504 => "TIMEOUT",
        _ => "UPSTREAM_ERROR",
    };
    hostFail(status, code, message)
}

fn mapMediaError(err: MediaFailure, reqId: Option<&str>) -> HostFailure {
    if let (Some(rid), Some(ev)) = (reqId, err.taskNotCreated.as_deref())
        && rid == ev
    {
        return hostFail(400, "MEDIA_TASK_NOT_CREATED", err.clientMessage());
    }
    byStatus(i64::from(err.status), err.clientMessage())
}

fn mapRouteFail(fail: Fail) -> HostFailure {
    let te = fail.turnError();
    byStatus(i64::from(te.status.as_u16()), te.message.clone())
}

fn parseTenantOpt(raw: Option<&str>) -> Result<Option<Tenant>, HostFailure> {
    match raw {
        None => Ok(None),
        Some("coda") => Ok(Some(Tenant::Coda)),
        Some("siteA") => Ok(Some(Tenant::SiteA)),
        Some("siteB") => Ok(Some(Tenant::SiteB)),
        Some(_) => Err(hostFail(400, "INVALID_INPUT", "服务参数无效：siteId")),
    }
}

impl NativeMediaTasks {
    async fn execute(
        &self,
        context: &ServiceContext,
        action: &str,
        mut args: Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        let Some(workspaceStr) = context.workspaceId.as_deref() else {
            return Err(hostFail(403, "FORBIDDEN", "当前宿主回合未开放媒体服务"));
        };
        let workspace = PathBuf::from(workspaceStr);
        // 受限会话（配对或接力非本机主人）不允许使用离线自定义供应商模型。
        let allowCustom = !context.restricted && context.isOwner;
        // 借助 CancellationToken 桥接异步 future drop 取消：外层超时或撤销 drop future 时自动取消任务。
        let cancel = CancellationToken::new();
        let _dropCancel = cancel.clone().drop_guard();

        match action {
            "getStatus" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                let dirClone = workspace.clone();
                let _ = tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirClone))
                    .await
                    .map_err(|_| hostFail(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试"))?
                    .map_err(|e| mapMediaError(e, None))?;
                let statuses = self
                    .engine
                    .statusMedia(&workspace, std::slice::from_ref(&requestId), allowCustom)
                    .await
                    .map_err(|e| mapMediaError(e, None))?;
                Ok(statuses
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| json!({ "taskId": requestId })))
            }
            "generateImage" | "generateVideo" | "generateAudio" => {
                let mediaType = match action {
                    "generateImage" => "image",
                    "generateVideo" => "video",
                    _ => "audio",
                };
                let requestId = args
                    .remove("requestId")
                    .and_then(|v| v.as_str().map(str::to_owned));
                let validated = validateMediaGenerationRequest(mediaType, &args, false, false)
                    .map_err(|msg| hostFail(400, "INVALID_INPUT", msg))?;
                let reqIdRef = requestId.as_deref().map(str::to_owned);
                self.engine
                    .generateMedia(
                        &workspace,
                        mediaType,
                        validated,
                        requestId,
                        allowCustom,
                        &cancel,
                    )
                    .await
                    .map_err(|e| mapMediaError(e, reqIdRef.as_deref()))
            }
            "generateMusic" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                let inputVal = args
                    .get("input")
                    .cloned()
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少音乐输入参数"))?;
                let dirClone = workspace.clone();
                let project = tokio::task::spawn_blocking(move || {
                    readProjectManifestAllowOffline(&dirClone)
                })
                .await
                .map_err(|_| hostFail(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试"))?
                .map_err(|e| mapMediaError(e, None))?;
                let models = self
                    .engine
                    .listMediaModels(Some(&project), None, allowCustom, false)
                    .await;
                let modelId = inputVal["modelId"].as_str().unwrap_or_default();
                let model = models
                    .iter()
                    .find(|m| m["modelId"].as_str() == Some(modelId) && m["music"].is_object())
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "音乐模型不在当前目录中"))?;
                validateMusicInputForModel(&model["music"], &inputVal)
                    .map_err(|msg| hostFail(400, "INVALID_INPUT", msg))?;
                self.engine
                    .submitMusic(&workspace, &requestId, inputVal, allowCustom, &cancel)
                    .await
                    .map_err(|e| mapMediaError(e, Some(&requestId)))
            }
            "getMusicStatus" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                let statuses = self
                    .engine
                    .statusMusic(&workspace, std::slice::from_ref(&requestId))
                    .await
                    .map_err(|e| mapMediaError(e, None))?;
                Ok(statuses.into_iter().next().unwrap_or_else(|| {
                    json!({ "taskId": requestId, "result": { "code": 404, "data": null, "message": "任务不存在" } })
                }))
            }
            "recoverMusic" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                self.engine
                    .recoverMusic(&workspace, &requestId, allowCustom)
                    .await
                    .map_err(|e| mapMediaError(e, None))
            }
            "stopMusic" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                self.engine
                    .cancelMedia(&workspace, std::slice::from_ref(&requestId))
                    .await
                    .map_err(|e| mapMediaError(e, None))?;
                Ok(json!({ "taskId": requestId }))
            }
            "musicWorks" => {
                let (manifest, effectiveSite) =
                    readProject(&workspace, None, self.engine.account())
                        .await
                        .map_err(mapRouteFail)?;
                if manifest.origin == ProjectOrigin::Cloud && manifest.siteId.is_none() {
                    return Err(hostFail(409, "CONFLICT", "工程尚未绑定，请先联网准备工程"));
                }
                let account = self.engine.account().ok_or_else(|| {
                    hostFail(500, "UPSTREAM_ERROR", "客户端 SSO 服务地址不能为空")
                })?;
                let _ = account.me().await.map_err(|e| mapRouteFail(accountFail(e)))?;
                let projectId = manifest.projectId;
                let dirClone = workspace.clone();
                tokio::task::spawn_blocking(move || {
                    works::list(&dirClone, &projectId, effectiveSite)
                })
                .await
                .map_err(|_| hostFail(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试"))?
                .map_err(mapRouteFail)
            }
            "musicUploadCreate" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                let sourcePath = args
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 path"))?
                    .to_owned();
                let siteId = parseTenantOpt(args.get("siteId").and_then(Value::as_str))?;
                // 可选操作类型，供分轨提取类非二次创作操作豁免上传预处理（对照 HTTP 路由）。
                let op = args
                    .get("op")
                    .and_then(Value::as_str)
                    .filter(|s| s.len() <= 64)
                    .map(str::to_owned);
                createInDirectory(
                    workspace,
                    requestId,
                    sourcePath,
                    siteId,
                    self.engine.account(),
                    self.ffmpeg.clone(),
                    op,
                )
                .await
                .map_err(mapRouteFail)
            }
            "musicUploadContent" | "musicUploadStatus" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                let siteId = parseTenantOpt(args.get("siteId").and_then(Value::as_str))?;
                statusInDirectory(workspace, requestId, siteId, self.engine.account())
                    .await
                    .map_err(mapRouteFail)
            }
            "musicUploadRemove" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                let siteId = parseTenantOpt(args.get("siteId").and_then(Value::as_str))?;
                removeInDirectory(workspace, requestId, siteId, self.engine.account())
                    .await
                    .map_err(mapRouteFail)
            }
            "musicBilibiliResolve" => {
                let link = args
                    .get("input")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 input"))?
                    .to_owned();
                self.musicCloudCall(
                    &workspace,
                    WorkbenchCloudAction::MusicBilibiliResolve,
                    json!({ "input": link }),
                )
                .await
            }
            "musicBilibiliExtract" => {
                let requestId = args
                    .get("requestId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 requestId"))?
                    .to_owned();
                let id = args
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "缺少 id"))?
                    .to_owned();
                let page = args
                    .get("page")
                    .and_then(Value::as_i64)
                    .filter(|&n| n >= 1)
                    .ok_or_else(|| hostFail(400, "INVALID_INPUT", "无效的 page"))?;
                self.musicCloudCall(
                    &workspace,
                    WorkbenchCloudAction::MusicBilibiliExtract,
                    json!({ "requestId": requestId, "id": id, "page": page }),
                )
                .await
            }
            _ => Err(hostFail(403, "FORBIDDEN", "当前宿主回合未开放此媒体动作")),
        }
    }

    async fn musicCloudCall(
        &self,
        workspace: &Path,
        action: WorkbenchCloudAction,
        mut body: Value,
    ) -> Result<Value, HostFailure> {
        let (manifest, effectiveSite) = readProject(workspace, None, self.engine.account())
            .await
            .map_err(mapRouteFail)?;
        if manifest.origin == ProjectOrigin::Cloud && manifest.siteId.is_none() {
            return Err(hostFail(409, "CONFLICT", "工程尚未绑定，请先联网准备工程"));
        }
        let account = self
            .engine
            .account()
            .ok_or_else(|| hostFail(500, "UPSTREAM_ERROR", "客户端 SSO 服务地址不能为空"))?;
        if let Some(obj) = body.as_object_mut() {
            obj.insert("projectId".into(), json!(manifest.projectId));
        }
        account
            .workbenchCloudJson(effectiveSite, action, body)
            .await
            .map_err(|e| mapRouteFail(accountFail(e)))
    }
}

impl MediaTasks for NativeMediaTasks {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        action: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(self.execute(context, action, args))
    }
}

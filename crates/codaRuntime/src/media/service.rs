//! 插件 `media` 服务的 15 个持久化/上游动作实现（`MediaTasks`），与 `/api/ai/media/*`、`/api/ai/music/*` 共用同一引擎。
#![allow(non_snake_case, non_upper_case_globals)]
use super::{
    musicCatalog::validateMusicInputForModel,
    storage::MediaFailure,
    tasks::{MediaTaskEngine, readProjectManifestAllowOffline},
    validation::validateMediaGenerationRequest,
};
use coda_contracts::{HostFailure, HostId};
use coda_core::oidc::Tenant;
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

/// 仅允许已解析的音乐业务操作。调用方不能提交任意云端动作或自行指定工程 ID。
/// 音源归付费账号保管，`modelId` 是要配它使用的音乐模型，据此决定传到哪个账号，不给时用主账号。
pub(crate) enum MusicRequest {
    ConnectionStatus,
    Works,
    UploadCreate {
        requestId: String,
        path: String,
        op: Option<String>,
        modelId: Option<String>,
    },
    UploadStatus(String),
    UploadRemove(String),
    BilibiliResolve {
        input: String,
        modelId: Option<String>,
    },
    BilibiliExtract {
        leaseClient: Option<String>,
        requestId: String,
        id: String,
        page: i64,
        modelId: Option<String>,
    },
}

#[async_trait::async_trait]
pub(crate) trait MusicService: Send + Sync {
    async fn run(
        &self,
        workspace: PathBuf,
        siteId: Option<Tenant>,
        request: MusicRequest,
    ) -> Result<Value, HostFailure>;
}

pub struct NativeMediaTasks {
    engine: Arc<MediaTaskEngine>,
    music: Box<dyn MusicService>,
}

impl NativeMediaTasks {
    pub(crate) fn bind(
        engine: Arc<MediaTaskEngine>,
        music: impl MusicService + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            engine,
            music: Box::new(music),
        })
    }

    /// 供原生媒体工具（`registry/media.rs`）直调，支持取消信号透传并复用同一 `MediaTaskEngine`。
    #[allow(clippy::too_many_arguments)]
    pub async fn callNativeTool(
        &self,
        workspace: &Path,
        leaseClient: Option<&str>,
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
        let fut = self.callAction(&dirStr, leaseClient, restricted, isOwner, action, args);
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(hostFail(499, "CANCELLED", "已中断")),
            res = fut => res,
        }
    }

    /// 桌面端由 Rust 唯一的 `MediaTaskEngine` 承接全部媒体任务请求，确保 `.coda/tasks.json` 单一写者。
    pub async fn callAction(
        &self,
        directory: &str,
        leaseClient: Option<&str>,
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
                let project =
                    tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirClone))
                        .await
                        .map_err(|_| {
                            hostFail(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试")
                        })?
                        .map_err(|e| mapMediaError(e, None))?;
                let models = self
                    .engine
                    .listMediaModels(Some(&project), allowCustom)
                    .await;
                return Ok(Value::Array(models));
            }
            "musicConnectionStatus" => {
                let requested = parseTenantOpt(args.get("siteId").and_then(Value::as_str))?;
                return self
                    .music
                    .run(workspace, requested, MusicRequest::ConnectionStatus)
                    .await;
            }
            _ => {}
        }
        self.execute(workspace, leaseClient, restricted, isOwner, action, args)
            .await
    }
}

fn hostFail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code)
            .unwrap_or_else(|_| HostId::try_from("UPSTREAM_ERROR").unwrap()),
        message: message.into(),
    }
}

pub(crate) fn byStatus(status: i64, message: impl Into<String>) -> HostFailure {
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
    pub(crate) async fn execute(
        &self,
        workspace: PathBuf,
        leaseClient: Option<&str>,
        restricted: bool,
        isOwner: bool,
        action: &str,
        mut args: Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        // 配对或接力非本机主人不允许使用离线自定义供应商模型。
        let allowCustom = !restricted && isOwner;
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
                let _ =
                    tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirClone))
                        .await
                        .map_err(|_| {
                            hostFail(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试")
                        })?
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
                let project =
                    tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirClone))
                        .await
                        .map_err(|_| {
                            hostFail(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试")
                        })?
                        .map_err(|e| mapMediaError(e, None))?;
                let modelId = inputVal["modelId"].as_str().unwrap_or_default();
                let model = self
                    .engine
                    .findMediaModel(Some(&project), None, allowCustom, modelId)
                    .await
                    .filter(|m| m["music"].is_object())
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
            _ => {
                let (site, request) = musicRequest(action, &args, leaseClient)?;
                self.music.run(workspace, site, request).await
            }
        }
    }
}

fn musicRequest(
    action: &str,
    args: &Map<String, Value>,
    leaseClient: Option<&str>,
) -> Result<(Option<Tenant>, MusicRequest), HostFailure> {
    let required = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| hostFail(400, "INVALID_INPUT", format!("缺少 {key}")))
    };
    let site = || parseTenantOpt(args.get("siteId").and_then(Value::as_str));
    let modelId = args.get("modelId").and_then(Value::as_str).map(str::to_owned);
    match action {
        "musicWorks" => Ok((None, MusicRequest::Works)),
        "musicUploadCreate" => {
            let requestId = required("requestId")?;
            let path = required("path")?;
            let op = args
                .get("op")
                .and_then(Value::as_str)
                .filter(|s| s.len() <= 64)
                .map(str::to_owned);
            Ok((
                site()?,
                MusicRequest::UploadCreate {
                    requestId,
                    path,
                    op,
                    modelId,
                },
            ))
        }
        "musicUploadContent" | "musicUploadStatus" => {
            let id = required("requestId")?;
            Ok((site()?, MusicRequest::UploadStatus(id)))
        }
        "musicUploadRemove" => {
            let id = required("requestId")?;
            Ok((site()?, MusicRequest::UploadRemove(id)))
        }
        "musicBilibiliResolve" => {
            let input = required("input")?;
            Ok((site()?, MusicRequest::BilibiliResolve { input, modelId }))
        }
        "musicBilibiliExtract" => {
            let requestId = required("requestId")?;
            let id = required("id")?;
            let page = args
                .get("page")
                .and_then(Value::as_i64)
                .filter(|&n| n >= 1)
                .ok_or_else(|| hostFail(400, "INVALID_INPUT", "无效的 page"))?;
            Ok((
                site()?,
                MusicRequest::BilibiliExtract {
                    leaseClient: leaseClient.map(str::to_owned),
                    requestId,
                    id,
                    page,
                    modelId,
                },
            ))
        }
        _ => Err(hostFail(403, "FORBIDDEN", "当前宿主回合未开放此媒体动作")),
    }
}

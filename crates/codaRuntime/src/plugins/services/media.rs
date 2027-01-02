//! `media` 服务（17 个动作）：
//! - 只读动作（2）：`listModels`、`musicConnectionStatus`；
//! - 持久化/上游任务动作（15）：`getStatus`、`generateImage`、`generateVideo`、`generateAudio`、
//!   `generateMusic`、`getMusicStatus`、`recoverMusic`、`stopMusic`、`musicWorks`、`musicUploadCreate`、
//!   `musicUploadContent`、`musicUploadStatus`、`musicUploadRemove`、`musicBilibiliResolve`、`musicBilibiliExtract`。
//!   当前宿主通过 `NativeServicesConfig` 注入 `crate::media::NativeMediaTasks`，
//!   与 `/api/ai/media/*`、`/api/ai/music/*` 共用同一份媒体任务引擎。
use super::{
    common::{badRequest, byStatus, forbidden},
    schema::{Shape, int, optional, parse, required, text},
};
use crate::media::{
    NativeMediaTasks,
    musicCatalog::validateMusicDraft,
    validation::{buildCustomMediaModelEntry, validateMediaGenerationRequest},
};
use coda_contracts::HostFailure;
use coda_core::{
    desktopAccount::DesktopAccountAuthority,
    offlineProviders::{OfflineModelType, OfflineProviderProtocol, OfflineProviderStore},
    oidc::Tenant,
    storage::ScopedFiles,
};
use coda_host::{BoxFuture, ServiceContext};
use serde_json::{Map, Value, json};
use std::path::Path;
use uuid::Uuid;

pub trait MediaTasks: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        action: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

impl MediaTasks for NativeMediaTasks {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        action: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            // 这两项只能经 TurnService 重新审批，后台或无回合的调用没有工程授权。
            if matches!(action, "musicBilibiliResolve" | "musicBilibiliExtract") {
                return Err(forbidden("请在已启用媒体插件的对话中调用 B 站音源工具"));
            }
            let directory = context.workspaceId.as_deref()
                .ok_or_else(|| forbidden("当前宿主回合未开放媒体服务"))?;
            self.callAction(directory, None, context.restricted, context.isOwner, action, args).await
        })
    }
}

const sites: &[&str] = &["coda", "siteA", "siteB"];

fn requestId() -> Shape {
    text(36, 36)
}

pub(super) fn validate(
    action: &str,
    mut args: Map<String, Value>,
) -> Result<Map<String, Value>, HostFailure> {
    match action {
        "generateImage" | "generateVideo" | "generateAudio" => {
            let reqId = args.remove("requestId");
            if let Some(ref val) = reqId {
                let valid = val
                    .as_str()
                    .is_some_and(|id| Uuid::parse_str(id).is_ok());
                if !valid {
                    return Err(badRequest("服务参数无效：requestId"));
                }
            }
            let mediaType = match action {
                "generateImage" => "image",
                "generateVideo" => "video",
                _ => "audio",
            };
            let mut normalized = validateMediaGenerationRequest(mediaType, &args, false, false)
                .map_err(badRequest)?;
            if let Some(val) = reqId {
                normalized.insert("requestId".into(), val);
            }
            return Ok(normalized);
        }
        "generateMusic" => {
            if args.len() != 2 || !args.contains_key("requestId") || !args.contains_key("input") {
                return Err(badRequest("服务参数无效"));
            }
            let validId = args
                .get("requestId")
                .and_then(Value::as_str)
                .is_some_and(|id| Uuid::parse_str(id).is_ok());
            if !validId {
                return Err(badRequest("服务参数无效：requestId"));
            }
            let inputVal = args.get("input").ok_or_else(|| badRequest("缺少音乐输入参数"))?;
            validateMusicDraft(inputVal).map_err(badRequest)?;
            return Ok(args);
        }
        _ => {}
    }
    let fields = match action {
        "listModels" | "musicWorks" => vec![],
        "getStatus" | "getMusicStatus" | "recoverMusic" | "stopMusic" | "musicUploadContent"
        | "musicUploadStatus" | "musicUploadRemove" => vec![required("requestId", requestId())],
        "musicConnectionStatus" => vec![optional("siteId", Shape::Choice(sites))],
        "musicUploadCreate" => vec![
            required("requestId", requestId()),
            required("path", text(1, 4096)),
            optional("siteId", Shape::Choice(sites)),
            // 可选操作类型，供分轨提取类非二次创作操作豁免上传预处理。
            optional("op", text(1, 64)),
            optional("modelId", text(1, 256)),
        ],
        "musicBilibiliResolve" => vec![
            required("input", text(1, 4096)),
            optional("modelId", text(1, 256)),
        ],
        "musicBilibiliExtract" => vec![
            required("requestId", requestId()),
            required("id", text(1, 256)),
            required("page", int(1, i64::MAX)),
            optional("modelId", text(1, 256)),
        ],
        _ => return checkRequestId(args),
    };
    let parsed = parse(fields, args).map_err(badRequest)?;
    let Value::Object(map) = parsed else {
        return Err(badRequest("服务参数无效"));
    };
    if map
        .get("requestId")
        .and_then(Value::as_str)
        .is_some_and(|id| Uuid::parse_str(id).is_err())
    {
        return Err(badRequest("服务参数无效：requestId"));
    }
    Ok(map)
}

fn checkRequestId(args: Map<String, Value>) -> Result<Map<String, Value>, HostFailure> {
    match args.get("requestId") {
        None => Ok(args),
        Some(Value::String(id)) if Uuid::parse_str(id).is_ok() => Ok(args),
        Some(_) => Err(badRequest("服务参数无效：requestId")),
    }
}

fn parseTenant(raw: &str) -> Option<Tenant> {
    match raw {
        "coda" => Some(Tenant::Coda),
        "siteA" => Some(Tenant::SiteA),
        "siteB" => Some(Tenant::SiteB),
        _ => None,
    }
}

struct ProjectManifest {
    origin: String,
    siteId: Option<Tenant>,
}

fn readProjectManifest(workspace: &Path) -> Result<Option<ProjectManifest>, HostFailure> {
    let files = ScopedFiles::openUnleased(workspace)
        .map_err(|_| forbidden("当前宿主回合未开放媒体服务"))?;
    let bytes = match files.read(".coda.json", 2 * 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(err) if err.code() == "ENOENT" => return Ok(None),
        Err(_) => return Err(byStatus(409, "项目清单缺失或无效")),
    };
    let parsed: Value =
        serde_json::from_slice(&bytes).map_err(|_| byStatus(409, "项目清单缺失或无效"))?;
    let Some(obj) = parsed.as_object() else {
        return Err(byStatus(409, "项目清单缺失或无效"));
    };
    let origin = obj
        .get("origin")
        .and_then(Value::as_str)
        .unwrap_or("local")
        .to_owned();
    let siteId = match obj.get("siteId") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            Some(parseTenant(s).ok_or_else(|| byStatus(409, "项目清单缺失或无效"))?)
        }
        _ => return Err(byStatus(409, "项目清单缺失或无效")),
    };
    Ok(Some(ProjectManifest { origin, siteId }))
}

async fn customMediaModels(store: Option<&OfflineProviderStore>) -> Vec<Value> {
    let Some(store) = store else {
        return Vec::new();
    };
    let Ok(providers) = store.list().await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in providers
        .into_iter()
        .filter(|p| p.enabled && p.protocol != OfflineProviderProtocol::Anthropic)
    {
        for m in p.models {
            let kind = match m.modelType {
                OfflineModelType::Image => "image",
                OfflineModelType::Video => "video",
                OfflineModelType::Audio => "audio",
                OfflineModelType::Text | OfflineModelType::Embedding => continue,
            };
            out.push(buildCustomMediaModelEntry(
                &p.id,
                &p.name,
                &m.id,
                &m.label,
                kind,
                m.videoCapabilities.as_ref(),
            ));
        }
    }
    out
}

/// 供无 `NativeMediaTasks` 引擎时 `media.listModels` 兜底使用。
pub async fn listModels(
    workspace: &Path,
    _account: Option<&DesktopAccountAuthority>,
    providers: Option<&OfflineProviderStore>,
    allowCustom: bool,
) -> Result<Value, HostFailure> {
    let _ = readProjectManifest(workspace)?;
    let custom = if allowCustom {
        customMediaModels(providers).await
    } else {
        Vec::new()
    };
    Ok(Value::Array(custom))
}

/// 供 `media.musicConnectionStatus` 与后续 N4-E 复用：核对项目清单与站点后返回当前直连状态。
pub fn musicConnectionStatus(workspace: &Path, siteId: Option<&str>) -> Result<Value, HostFailure> {
    let manifest =
        readProjectManifest(workspace)?.ok_or_else(|| byStatus(409, "项目清单缺失或无效"))?;
    let requested = siteId
        .map(|s| parseTenant(s).ok_or_else(|| badRequest("无效的 siteId")))
        .transpose()?;
    if manifest.origin == "cloud" {
        if let (Some(bound), Some(req)) = (manifest.siteId, requested)
            && bound != req
        {
            return Err(byStatus(409, "工程已绑定其他站点，请切换到原站点"));
        }
        if manifest.siteId.or(requested).is_none() {
            return Err(byStatus(409, "请指定当前选中站点"));
        }
    }
    Ok(json!({ "configured": false, "connected": false }))
}

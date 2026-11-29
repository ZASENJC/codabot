//! `media` 服务（17 个动作）：
//! - 原生实现（2 个只读且自包含的动作）：
//!   - `listModels`：读工作区 `.coda.json`、查询账号网关 `modelSpec` 并计算 `supportsPrice` 与分类排序，
//!     再加上本机已启用的自定义媒体供应商；音乐模型按直连模式关闭 `sources.upload/work`。
//!   - `musicConnectionStatus`：核对工作区 `.coda.json` 与 `siteId`，返回 `{ configured: false, connected: false }`
//!     （与 `apps/desktop/server/src/utils/desktop/music.ts` 一致）。
//! - 其余 15 个动作依赖持久化媒体任务（`.coda/tasks.json`、`.coda/musicUploads/`）、上游任务轮询或伙伴云接口：
//!   `getStatus`、`generateImage`、`generateVideo`、`generateAudio`、`generateMusic`、`getMusicStatus`、
//!   `recoverMusic`、`stopMusic`、`musicWorks`、`musicUploadCreate`、`musicUploadContent`、
//!   `musicUploadStatus`、`musicUploadRemove`、`musicBilibiliResolve`、`musicBilibiliExtract`。
//!
//! ACT: 其余 15 个动作全部归属 N4-E（媒体任务）。N4-E 实现 `MediaTasks` 后用 `NativeServices::withMedia` 注入，
//! 同一组方法同时供 `/api/ai/media/*` 路由与本服务复用。另外自定义媒体供应商里的视频渠道适配器矩阵与音乐档案
//! （`videoChannelRegistry`、`musicProfiles`）在 N4-E 移植前按通用能力缺省返回。
use super::{
    common::{badRequest, byStatus, forbidden, unavailable},
    schema::{Shape, int, optional, parse, required, text},
};
use coda_contracts::HostFailure;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, GatewayModelsResult},
    offlineProviders::{OfflineModelType, OfflineProviderProtocol, OfflineProviderStore},
    oidc::Tenant,
    storage::ScopedFiles,
};
use coda_host::{BoxFuture, ServiceContext};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use uuid::Uuid;

pub trait MediaTasks: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        action: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

/// 缺省：持久化媒体任务尚未原生接入。
pub(super) struct Pending;

impl MediaTasks for Pending {
    fn call<'a>(
        &'a self,
        _: &'a ServiceContext,
        _: &'a str,
        _: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async { Err(unavailable("媒体任务尚未原生接入（归属 N4-E）")) })
    }
}

const sites: &[&str] = &["coda", "siteA", "siteB"];

fn requestId() -> Shape {
    text(36, 36)
}

pub(super) fn validate(
    action: &str,
    args: Map<String, Value>,
) -> Result<Map<String, Value>, HostFailure> {
    let fields = match action {
        "listModels" | "musicWorks" => vec![],
        "getStatus" | "getMusicStatus" | "recoverMusic" | "stopMusic" | "musicUploadContent"
        | "musicUploadStatus" | "musicUploadRemove" => vec![required("requestId", requestId())],
        "musicConnectionStatus" => vec![optional("siteId", Shape::Choice(sites))],
        "musicUploadCreate" => vec![
            required("requestId", requestId()),
            required("path", text(1, 4096)),
            optional("siteId", Shape::Choice(sites)),
        ],
        "musicBilibiliResolve" => vec![required("input", text(1, 4096))],
        "musicBilibiliExtract" => vec![
            required("requestId", requestId()),
            required("id", text(1, 256)),
            required("page", int(1, i64::MAX)),
        ],
        // 生成类完整参数表随 N4-E 一起移植；这里先核对任务编号形状。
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
    boundSiteId: Option<String>,
    userId: Option<String>,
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
    let boundSiteId = obj
        .get("boundSiteId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let userId = obj.get("userId").and_then(Value::as_str).map(str::to_owned);
    Ok(Some(ProjectManifest {
        origin,
        siteId,
        boundSiteId,
        userId,
    }))
}

fn positiveNumber(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_f64)
        .is_some_and(|n| n.is_finite() && n > 0.0)
}

fn hasMediaModelPrice(pricing: Option<&Value>) -> bool {
    let Some(pricing) = pricing.and_then(Value::as_object) else {
        return false;
    };
    let isPerCall = pricing.get("quotaType").and_then(Value::as_i64) == Some(1);
    if isPerCall && let Some(usage) = pricing.get("usagePrices") {
        let Some(rates) = usage.as_array().filter(|a| !a.is_empty()) else {
            return false;
        };
        return rates.iter().all(|rate| {
            let fields = [
                rate.get("base"),
                rate.get("perSecond"),
                rate.get("perRequest"),
            ];
            fields.iter().any(|v| positiveNumber(*v))
                && fields.iter().all(|v| v.is_none() || positiveNumber(*v))
        });
    }
    if isPerCall {
        return positiveNumber(pricing.get("callPrice"));
    }
    positiveNumber(pricing.get("tokenPrices").and_then(|t| t.get("input")))
}

fn formatProviderLabel(meta: Option<&Value>) -> String {
    ["category", "group", "vendor"]
        .iter()
        .find_map(|key| {
            meta.and_then(|m| m.get(*key))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("站点模型")
        .to_owned()
}

fn projectGatewayMedia(result: GatewayModelsResult) -> Result<Vec<Value>, HostFailure> {
    let mut seen = HashSet::new();
    let mut items: Vec<(String, Value)> = Vec::new();
    for rawId in result.modelIds {
        let id = rawId.trim().to_owned();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let Some(meta) = result.modelMetadata.get(&id) else {
            return Err(byStatus(502, "SSO 模型能力声明无效"));
        };
        let Some(spec) = meta.get("modelSpec").and_then(Value::as_object) else {
            return Err(byStatus(502, "SSO 模型能力声明无效"));
        };
        if spec.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            return Err(byStatus(502, "SSO 模型能力声明无效"));
        }
        let Some(kind) = spec.get("type").and_then(Value::as_str) else {
            return Err(byStatus(502, "SSO 模型能力声明无效"));
        };
        if !matches!(kind, "image" | "video" | "audio") {
            continue;
        }
        let protocol = spec
            .get("protocol")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut entry = Map::new();
        entry.insert(
            "providerLabel".into(),
            json!(formatProviderLabel(Some(meta))),
        );
        entry.insert("modelId".into(), json!(id));
        entry.insert(
            "label".into(),
            json!(spec.get("label").and_then(Value::as_str).unwrap_or(&id)),
        );
        entry.insert("type".into(), json!(kind));
        if !protocol.is_empty() {
            entry.insert("protocol".into(), json!(protocol));
        }
        if hasMediaModelPrice(meta.get("pricing")) {
            entry.insert("supportsPrice".into(), json!(true));
        }
        for key in [
            "category",
            "categoryOrder",
            "group",
            "groups",
            "vendor",
            "pricing",
            "upstreamModelId",
        ] {
            if let Some(val) = meta.get(key)
                && !val.is_null()
                && (key != "groups" || val.as_array().is_some_and(|a| !a.is_empty()))
            {
                entry.insert(key.into(), val.clone());
            }
        }
        for key in ["vendor", "endpointStyle"] {
            if let Some(val) = spec.get(key)
                && !val.is_null()
            {
                entry.insert(key.into(), val.clone());
            }
        }
        match kind {
            "image" => {
                if let Some(modes) = spec.get("modes") {
                    entry.insert("mode".into(), modes.clone());
                }
                for key in [
                    "imageSizes",
                    "imageRatios",
                    "qualities",
                    "outputFormats",
                    "maxReferences",
                    "supportsMask",
                ] {
                    if let Some(val) = spec.get(key) {
                        entry.insert(key.into(), val.clone());
                    }
                }
            }
            "video" => {
                if let Some(modes) = spec.get("modes") {
                    entry.insert("mode".into(), modes.clone());
                }
                for key in ["durationResolutionMap", "audio"] {
                    if let Some(val) = spec.get(key) {
                        entry.insert(key.into(), val.clone());
                    }
                }
            }
            "audio" => {
                for key in ["voices", "formats", "sampleRates", "maxReferences"] {
                    if let Some(val) = spec.get(key) {
                        entry.insert(key.into(), val.clone());
                    }
                }
                if protocol == "newApiMusicAsync" {
                    // 桌面直连模式下无伙伴账户连接：只保留声明了 music 能力的模型，并关闭上传/作品来源。
                    let Some(Value::Object(mut music)) = spec.get("music").cloned() else {
                        continue;
                    };
                    if let Some(Value::Object(sources)) = music.get_mut("sources") {
                        sources.insert("upload".into(), json!(false));
                        sources.insert("work".into(), json!(false));
                    }
                    entry.insert("music".into(), Value::Object(music));
                } else if let Some(music) = spec.get("music") {
                    entry.insert("music".into(), music.clone());
                }
            }
            _ => {}
        }
        items.push((id, Value::Object(entry)));
    }

    // 与 `packages/musicServer/src/modelCatalog.ts` 的 `sortByCategoryOrder` 一致。
    let mut categoryFirst: HashMap<String, usize> = HashMap::new();
    let mut categoryOrder: HashMap<String, f64> = HashMap::new();
    for (index, (id, item)) in items.iter().enumerate() {
        let meta = result.modelMetadata.get(id);
        let label = meta
            .and_then(|m| m.get("category"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                item["providerLabel"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            });
        categoryFirst.entry(label.clone()).or_insert(index);
        let order = meta
            .and_then(|m| m.get("categoryOrder"))
            .and_then(Value::as_f64)
            .unwrap_or(f64::INFINITY);
        categoryOrder
            .entry(label)
            .and_modify(|prev| {
                if order < *prev {
                    *prev = order;
                }
            })
            .or_insert(order);
    }
    let mut indexed: Vec<(f64, usize, usize, Value)> = items
        .into_iter()
        .enumerate()
        .map(|(index, (id, item))| {
            let meta = result.modelMetadata.get(&id);
            let label = meta
                .and_then(|m| m.get("category"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    item["providerLabel"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                });
            let order = categoryOrder.get(&label).copied().unwrap_or(f64::INFINITY);
            let first = categoryFirst.get(&label).copied().unwrap_or(index);
            (order, first, index, item)
        })
        .collect();
    indexed.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    Ok(indexed.into_iter().map(|(_, _, _, item)| item).collect())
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
            let modelId = format!("custom:{}:{}", p.id, m.id);
            let label = if m.label.is_empty() {
                m.id.clone()
            } else {
                m.label.clone()
            };
            match m.modelType {
                OfflineModelType::Image => out.push(json!({
                    "providerLabel": p.name,
                    "customProviderId": p.id,
                    "category": p.name,
                    "modelId": modelId,
                    "label": label,
                    "type": "image",
                    "protocol": "openaiImages",
                    "vendor": "openaiImages",
                    "endpointStyle": "auto",
                    "mode": ["text", "singleImage", "multiReference"],
                    "imageSizes": ["1024x1024", "1536x1024", "1024x1536"],
                    "imageRatios": ["1:1", "3:2", "2:3"],
                })),
                OfflineModelType::Video => out.push(json!({
                    "providerLabel": p.name,
                    "customProviderId": p.id,
                    "category": p.name,
                    "modelId": modelId,
                    "label": label,
                    "type": "video",
                    "protocol": "newApiVideoAsync",
                    "endpointStyle": "auto",
                    "mode": ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"],
                    "durationResolutionMap": [{"duration": [5, 10], "resolution": ["768p", "1080p", "2K"]}],
                })),
                OfflineModelType::Audio => out.push(json!({
                    "providerLabel": p.name,
                    "customProviderId": p.id,
                    "category": p.name,
                    "modelId": modelId,
                    "label": label,
                    "type": "audio",
                    "protocol": "openaiSpeech",
                    "endpointStyle": "auto",
                })),
                OfflineModelType::Text | OfflineModelType::Embedding => {}
            }
        }
    }
    out
}

/// 供 `media.listModels` 与后续 N4-E `/api/ai/media/models` 共用。
pub async fn listModels(
    workspace: &Path,
    account: Option<&DesktopAccountAuthority>,
    providers: Option<&OfflineProviderStore>,
) -> Result<Value, HostFailure> {
    let manifest = readProjectManifest(workspace)?;
    let custom = customMediaModels(providers).await;
    if let Some(project) = &manifest
        && project.origin == "cloud"
        && (project.boundSiteId.is_none() || project.userId.is_none())
    {
        return Ok(Value::Array(custom));
    }
    let site = manifest
        .as_ref()
        .filter(|p| p.origin == "cloud")
        .and_then(|p| p.siteId);
    let mut models = match account {
        Some(authority) => match authority.listGatewayModels(site, false).await {
            Ok(result) => {
                if result.snapshot.issuer != authority.issuer()
                    || result.user.id != result.snapshot.userId
                    || result.user.tenant != result.snapshot.tenant
                {
                    return Err(byStatus(403, "登录身份不匹配"));
                }
                projectGatewayMedia(result)?
            }
            // 未登录或网关暂不可用时仍返回自定义媒体模型，对齐 `desktopMediaCatalog`。
            Err(_) => Vec::new(),
        },
        None => Vec::new(),
    };
    models.extend(custom);
    Ok(Value::Array(models))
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

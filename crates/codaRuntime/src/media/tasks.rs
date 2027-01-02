//! 持久化媒体与音乐任务引擎（`.coda/tasks.json`、`.coda/music/<requestId>.json`），
//! 同时供 `/api/ai/media/*` HTTP 路由与插件 `media` 服务 15 个动作共用。
//!
//! 规则：
//! - 在线调用只经 `DesktopAccountAuthority::gatewayMediaRequest`；
//! - 离线/自定义供应商按显式 `customProviderId` 经 `OfflineProviderStore::mediaRequest` 路由；
//! - 任务恢复严格绑定原 `customProviderId`，在线异常绝不静默切换；
//! - 历史伙伴音乐任务只查不重发；
//! - 接力来源严禁使用离线自定义供应商模型。
#![allow(non_snake_case, non_upper_case_globals)]
mod execution;
use super::{
    compat::{
        CompatBackend, CompatTransport, MusicOutcome, MusicRecoverId, ReportTaskFn,
        accountFailure, assertCompatAudioRequest, assertCompatImageRequest, assertCompatMusicRequest,
        assertCompatVideoRequest, executeCompatAudio, executeCompatImage, executeCompatMusic,
        executeCompatVideo, recoverCompatAudio, recoverCompatMusic, recoverCompatVideo,
    },
    imagePresets::imageOptions,
    musicCatalog::{resolveMusicVariant, validateMusicCapabilities, validateMusicInput},
    storage::{
        AssetFetcher, MediaFailure, RawMediaAsset, WorkspaceOutput, decodeMediaAsset,
        fetchPublicHttpsAsset, maxMediaSize, readWorkspaceReference, resolveSafePath,
        writeAtomicFile,
    },
    validation::{
        buildCustomMediaModelEntry, defaultVideoDurations, defaultVideoModes,
        defaultVideoRatiosForVendor, defaultVideoResolutions, estimateMediaPrice,
        hasMediaModelPrice, isValidUuid, resolveModelVendor,
        videoAudioValue,
    },
    videoChannels::{
        AdapterKind, CompatVideoRequest, VideoInputKind, VideoMediaInput, compatVideoPreset,
        findVideoChannelAdapter, resolveAdapterModelId,
    },
};
use crate::turnError::TurnError;
use coda_core::{
    desktopAccount::{
        AccountModels, DesktopAccountAuthority, DesktopAccountSnapshot, GatewayModelsResult, GatewayPayer,
        LinkedModel, dedupAndSortGatewayModels, gatewayGroupTitle, requestPending,
    },
    offlineProviders::{OfflineModelType, OfflineProviderProtocol, OfflineProviderStore},
    oidc::Tenant,
    storage::{LockKind, PathKey, WriteQueue},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::Ordering,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const autoRecoveryCooldown: Duration = Duration::from_secs(30);
/// 视频提交还没有任务编号时最多等多久。受理期间网关先没有登记，登记后也要等上游答复。
const videoPendingLimit: Duration = Duration::from_secs(60);
/// 网关等站点受理一次提交的时间远短于此。超过还没有任务编号，说明中途断开，不会再有结论。
const siteSubmitLimit: Duration = Duration::from_secs(10 * 60);

/// 怎样取账号的媒体目录。
#[derive(Clone, Copy)]
enum Pick<'a> {
    /// 给人或 Agent 挑选：带上关联账号的，同一分组的 `模型@分组` 副本不再列一遍。
    /// `partial` 表示调用方会稍后再取，不必等没响应的关联站点。
    List { partial: bool },
    /// 按编号取用：关联账号的只查它自己的来源，其余给官方目录的全部条目，旧草稿里存的可能就是副本。
    Model(&'a str),
}

struct AccountMedia {
    models: Vec<Value>,
    snapshot: DesktopAccountSnapshot,
    stale: bool,
    /// 还有关联站点没读到，过一会儿再取就有。
    pending: bool,
}

/// 原生宿主按生命周期控制本机任务准入。桌面沿用自己的停机流程。
pub trait BackgroundActivityHost: Send + Sync {
    fn check(&self) -> Result<(), TurnError>;
}

#[derive(Default)]
pub struct BackgroundActivity {
    host: std::sync::OnceLock<std::sync::Weak<dyn BackgroundActivityHost>>,
}

impl BackgroundActivity {
    pub(crate) fn setHost(&self, host: Arc<dyn BackgroundActivityHost>) {
        let _ = self.host.set(Arc::downgrade(&host));
    }

    pub(crate) fn check(&self) -> Result<(), TurnError> {
        let Some(host) = self.host.get() else {
            return Ok(());
        };
        host.upgrade().ok_or_else(TurnError::stopping)?.check()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalDesktopTask {
    pub id: String,
    pub requestId: String,
    pub projectId: String,
    pub siteId: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub userId: Option<String>,
    pub directory: String,
    pub mediaType: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub modelId: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub customProviderId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstreamTaskId: Option<String>,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    pub createdAt: i64,
    pub updatedAt: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MusicSubmissionRecord {
    version: u8,
    requestId: String,
    state: String,
    input: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    taskNotCreated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failureCode: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failureMessage: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DesktopProjectInfo {
    pub projectId: String,
    pub origin: String,
    pub siteId: Tenant,
    pub boundSiteId: Option<Tenant>,
    pub userId: Option<String>,
}

struct ActiveTask {
    token: CancellationToken,
    id: u64,
}

/// RAII 任务预留守卫：在异步 future 被提前丢弃、提前返回或后台任务异常结束时自动释放 `activeTasks`，防止永久占用。
struct ActiveReservation {
    engine: Arc<MediaTaskEngine>,
    dir: PathBuf,
    requestId: String,
    id: u64,
    token: CancellationToken,
}

impl Drop for ActiveReservation {
    fn drop(&mut self) {
        self.engine.releaseActive(&self.dir, &self.requestId, self.id);
    }
}

/// RAII 音乐提交占位守卫：future 被丢弃或提前返回时自动移除 `pendingMusic`。
struct PendingMusicGuard {
    engine: Arc<MediaTaskEngine>,
    key: (PathBuf, String),
}

impl Drop for PendingMusicGuard {
    fn drop(&mut self) {
        self.engine.pendingMusic.lock().remove(&self.key);
    }
}

struct WorkspaceState {
    tasks: AsyncMutex<HashMap<String, LocalDesktopTask>>,
    /// 同一工作区的落盘严格串行，持锁后再拍当前最新快照，防止并发保存旧快照覆盖新快照。
    saveLock: Arc<AsyncMutex<()>>,
}

type WorkspaceTaskMap = Arc<WorkspaceState>;
type WritePermit = Arc<tokio::sync::OwnedRwLockReadGuard<()>>;

pub struct MediaTaskEngine {
    account: Option<Arc<DesktopAccountAuthority>>,
    providers: Arc<OfflineProviderStore>,
    onlineMusicOnly: bool,
    background: Arc<BackgroundActivity>,
    stopped: CancellationToken,
    writes: Arc<tokio::sync::RwLock<()>>,
    workspaces: AsyncMutex<HashMap<PathBuf, WorkspaceTaskMap>>,
    activeTasks: Mutex<HashMap<(PathBuf, String), ActiveTask>>,
    pendingMusic: Mutex<HashSet<(PathBuf, String)>>,
    autoRecoveryAt: Mutex<HashMap<(PathBuf, String), Instant>>,
    nextTaskSeq: std::sync::atomic::AtomicU64,
}

fn nowMillis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn parseTenantStr(raw: &str) -> Option<Tenant> {
    match raw {
        "coda" => Some(Tenant::Coda),
        "siteA" => Some(Tenant::SiteA),
        "siteB" => Some(Tenant::SiteB),
        _ => None,
    }
}

pub fn parseCustomModelKey(modelId: &str) -> Option<(String, String)> {
    let rest = modelId.strip_prefix("custom:")?;
    let (providerId, upstream) = rest.split_once(':')?;
    if providerId.is_empty()
        || providerId.encode_utf16().count() > 64
        || providerId.chars().any(char::is_whitespace)
        || upstream.is_empty()
    {
        return None;
    }
    Some((providerId.to_owned(), upstream.to_owned()))
}

fn envelopeSuccess(data: Value) -> Value {
    json!({ "code": 200, "data": data, "message": "成功" })
}

fn envelopeError(code: u16, message: &str) -> Value {
    let msg = if code >= 500 && message.is_empty() {
        "服务暂时不可用，请稍后再试"
    } else {
        message
    };
    json!({ "code": code, "data": null, "message": msg })
}

fn canonicalDir(directory: &Path) -> Result<PathBuf, MediaFailure> {
    coda_core::path::canonicalizePath(directory)
        .map_err(|_| MediaFailure::new(404, "工作目录不存在，请重新选择文件夹"))
}

/// 合作站点账号已不能单独登录，绑定到它的旧工程无法再切回原账号。按未绑定处理，跟随当前账号，清单不改写。
pub(crate) fn retiredBinding(site: Option<Tenant>) -> bool {
    site.is_some_and(|tenant| tenant != Tenant::Coda)
}

pub fn readProjectManifestAllowOffline(directory: &Path) -> Result<DesktopProjectInfo, MediaFailure> {
    let target = resolveSafePath(directory, ".coda.json", false)
        .map_err(|_| MediaFailure::conflict("项目清单缺失，不能进行生产"))?;
    let _guard = WriteQueue::global()
        .acquireLocal(
            &[PathKey::resolve(&target).map_err(|_| MediaFailure::unavailable("文件队列不可用"))?],
            LockKind::Read,
            true,
            None,
            None,
        )
        .map_err(|_| MediaFailure::conflict("项目清单正在使用"))?;
    let raw = match fs::read_to_string(&target) {
        Ok(s) => s,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(MediaFailure::conflict("项目清单缺失，不能进行生产"));
        }
        Err(_) => return Err(MediaFailure::conflict("项目清单无效，不能进行生产")),
    };
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|_| MediaFailure::conflict("项目清单无效，不能进行生产"))?;
    let obj = parsed
        .as_object()
        .ok_or_else(|| MediaFailure::conflict("项目清单无效，不能进行生产"))?;
    let projectId = obj
        .get("projectId")
        .and_then(Value::as_str)
        .filter(|s| isValidUuid(s))
        .ok_or_else(|| MediaFailure::conflict("项目清单无效，不能进行生产"))?
        .to_owned();
    let mut origin = match obj.get("origin").and_then(Value::as_str) {
        Some("cloud") => "cloud".to_owned(),
        Some("desktop") => "desktop".to_owned(),
        _ => return Err(MediaFailure::conflict("项目清单无效，不能进行生产")),
    };
    let mut boundSiteId = match obj.get("siteId") {
        Some(Value::Null) => None,
        Some(Value::String(s)) => {
            Some(parseTenantStr(s).ok_or_else(|| MediaFailure::conflict("项目清单无效，不能进行生产"))?)
        }
        _ => return Err(MediaFailure::conflict("项目清单无效，不能进行生产")),
    };
    let mut userId = match obj.get("userId") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if isValidUuid(s) => Some(s.clone()),
        _ => return Err(MediaFailure::conflict("项目清单无效，不能进行生产")),
    };
    if boundSiteId.is_none() != userId.is_none() {
        return Err(MediaFailure::conflict("项目清单无效，不能进行生产"));
    }
    if retiredBinding(boundSiteId) {
        origin = "desktop".to_owned();
        boundSiteId = None;
        userId = None;
    }
    Ok(DesktopProjectInfo {
        projectId,
        origin,
        siteId: boundSiteId.unwrap_or(Tenant::Coda),
        boundSiteId,
        userId,
    })
}

fn videoSizes(value: Option<&Value>) -> Vec<Value> {
    value.and_then(Value::as_array).into_iter().flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|size| !size.is_empty() && !size.eq_ignore_ascii_case("auto"))
        .map(|size| json!(size))
        .collect()
}

pub fn projectGatewayMediaModels(result: GatewayModelsResult) -> Result<Vec<Value>, MediaFailure> {
    let mut seen = HashSet::new();
    let mut items: Vec<(String, Value)> = Vec::new();
    for rawId in result.modelIds {
        let id = rawId.trim().to_owned();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let Some(meta) = result.modelMetadata.get(&id) else {
            return Err(MediaFailure::badGateway("SSO 模型能力声明无效"));
        };
        let Some(spec) = meta.get("modelSpec").and_then(Value::as_object) else {
            return Err(MediaFailure::badGateway("SSO 模型能力声明无效"));
        };
        if spec.get("id").and_then(Value::as_str) != Some(id.as_str()) {
            return Err(MediaFailure::badGateway("SSO 模型能力声明无效"));
        }
        let Some(kind) = spec.get("type").and_then(Value::as_str) else {
            return Err(MediaFailure::badGateway("SSO 模型能力声明无效"));
        };
        if !matches!(kind, "image" | "video" | "audio") {
            continue;
        }
        let protocol = spec
            .get("protocol")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let endpoints = meta.get("supportedEndpoints").and_then(Value::as_array);
        let supports = |name: &str| endpoints.is_some_and(|list| list.iter().any(|v| v == name));
        let constrained = meta.get("endpointConstrained").and_then(Value::as_bool) == Some(true);
        if constrained {
            let allowed = match kind {
                "image" => supports("image-generation") || supports("image-edit"),
                "video" => supports("openai-video") || supports("video-generation"),
                "audio" if protocol == "newApiMusicAsync" => supports("music"),
                "audio" => supports("audio-speech"),
                _ => false,
            };
            if !allowed {
                continue;
            }
        }
        let mut entry = Map::new();
        entry.insert("providerLabel".into(), json!(gatewayGroupTitle(Some(meta))));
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
            "isPrimary",
            "upstreamModelId",
            "sourceId",
            "sourceTenant",
            "sourceLabel",
            "sourceAccount",
            "sourceModelLabel",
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
                if constrained && !supports("image-generation") {
                    entry.insert("requiresImage".into(), json!(true));
                }
                if constrained && !supports("image-edit") {
                    entry.insert("mode".into(), json!(["text"]));
                } else if let Some(modes) = spec.get("modes").filter(|v| !v.is_null()) {
                    entry.insert("mode".into(), modes.clone());
                } else {
                    entry.insert("mode".into(), json!(["text", "singleImage", "multiReference"]));
                }
                for key in [
                    "imageSizes",
                    "imageRatios",
                    "qualities",
                    "outputFormats",
                    "maxReferences",
                    "supportsMask",
                ] {
                    if let Some(val) = spec.get(key)
                        && !val.is_null()
                    {
                        entry.insert(key.into(), val.clone());
                    }
                }
                let (sizes, ratios) = imageOptions(&resolveAdapterModelId(
                    &id,
                    meta.get("upstreamModelId").and_then(Value::as_str),
                ));
                entry.entry("imageSizes").or_insert_with(|| json!(sizes));
                entry.entry("imageRatios").or_insert_with(|| json!(ratios));
            }
            "video" => {
                if supports("video-generation") && !supports("openai-video") {
                    entry.insert("videoEndpoint".into(), json!("video-generation"));
                }
                let resolvedId = resolveAdapterModelId(
                    &id,
                    meta.get("upstreamModelId").and_then(Value::as_str),
                );
                let preset = compatVideoPreset(&resolvedId);
                let adapter = findVideoChannelAdapter(&resolvedId);
                let isChannelAdapter = adapter.is_some();
                let isFlow2Api =
                    matches!(adapter.as_ref().map(|a| a.kind), Some(AdapterKind::Flow2Api));
                if spec.get("adaptiveRequiresInput").and_then(Value::as_bool) == Some(true)
                    || adapter.as_ref().is_some_and(|a| a.kind == AdapterKind::Botcf)
                {
                    entry.insert("adaptiveRequiresInput".into(), json!(true));
                }
                let presetSpec = preset.or_else(|| adapter.map(|a| a.spec));
                let hasPresetOrAdapter = presetSpec.is_some();
                let ownedVendor = entry
                    .get("vendor")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| {
                        presetSpec
                            .as_ref()
                            .and_then(|s| s.vendor)
                            .map(str::to_owned)
                    })
                    .unwrap_or_else(|| {
                        resolveModelVendor(&resolvedId, "video", Some("newApiVideoAsync"), None)
                            .to_owned()
                    });
                entry
                    .entry("vendor".to_owned())
                    .or_insert_with(|| json!(ownedVendor));

                let modes = spec
                    .get("modes")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .or_else(|| presetSpec.as_ref().map(|s| s.modes.clone()))
                    .unwrap_or_else(|| defaultVideoModes(&ownedVendor));
                entry.insert("mode".into(), modes);

                let declaredMap = spec.get("durationResolutionMap")
                    .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()));
                let mut durResMap = spec
                    .get("durationResolutionMap")
                    .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
                    .cloned()
                    .or_else(|| presetSpec.as_ref().map(|s| s.durationResolutionMap.clone()))
                    .unwrap_or_else(|| {
                        json!([{
                            "duration": defaultVideoDurations,
                            "resolution": defaultVideoResolutions,
                        }])
                    });
                // 显式的逐时长规格和网关总表取交集；总表可覆盖本地预设。Flow 只按比例选尺寸。
                let gatewayResolutions = videoSizes(spec.get("resolutions"));
                let hasGatewayResolutions = !gatewayResolutions.is_empty();
                if let Some(entries) = durResMap.as_array_mut() {
                    entries.retain_mut(|item| {
                        if !item.is_object() {
                            return false;
                        }
                        let mut sizes = videoSizes(item.get("resolution"));
                        if isFlow2Api {
                            sizes.clear();
                        } else if hasGatewayResolutions {
                            if declaredMap && !sizes.is_empty() {
                                sizes.retain(|size| gatewayResolutions.iter().any(|allowed| {
                                    allowed.as_str().unwrap_or_default().eq_ignore_ascii_case(size.as_str().unwrap_or_default())
                                }));
                                if sizes.is_empty() {
                                    return false;
                                }
                            } else {
                                sizes.clone_from(&gatewayResolutions);
                            }
                        } else if sizes.is_empty() && isChannelAdapter {
                            sizes = presetSpec.as_ref()
                                .and_then(|preset| preset.durationResolutionMap.as_array()?.first())
                                .map(|entry| videoSizes(entry.get("resolution")))
                                .unwrap_or_default();
                        }
                        item["resolution"] = Value::Array(sizes);
                        true
                    });
                    if entries.is_empty() {
                        continue;
                    }
                }
                entry.insert("durationResolutionMap".into(), durResMap);

                let declaredRatios = spec.get("ratio").filter(|v| v.as_array().is_some_and(|a| !a.is_empty()));
                let ratio = declaredRatios
                    .cloned()
                    .or_else(|| presetSpec.as_ref().and_then(|s| s.ratios.clone()))
                    .unwrap_or_else(|| json!(defaultVideoRatiosForVendor(&ownedVendor)));
                entry.insert("ratio".into(), ratio);

                if let Some(audio) = spec.get("audio").filter(|v| !isFlow2Api && !v.is_null()) {
                    entry.insert("audio".into(), audio.clone());
                } else if let Some(a) = presetSpec.as_ref().and_then(|s| s.audio) {
                    entry.insert("audio".into(), videoAudioValue(a));
                } else if !hasPresetOrAdapter {
                    entry.insert("audio".into(), json!("optional"));
                }

                entry.insert("strictDurations".into(), json!(isChannelAdapter || declaredMap));
                entry.insert(
                    "strictResolutions".into(),
                    json!(isChannelAdapter || declaredMap || hasGatewayResolutions || hasPresetOrAdapter),
                );
                entry.insert("strictRatios".into(), json!(isChannelAdapter || declaredRatios.is_some()));
            }
            "audio" => {
                for key in ["voices", "formats", "sampleRates", "maxReferences"] {
                    if let Some(val) = spec.get(key) {
                        entry.insert(key.into(), val.clone());
                    }
                }
                if protocol == "newApiMusicAsync" {
                    let Some(Value::Object(mut music)) = spec.get("music").cloned() else {
                        continue;
                    };
                    if let Some(Value::Object(sources)) = music.get_mut("sources") {
                        let max = sources.get("max").and_then(Value::as_u64).unwrap_or(0);
                        let allowUpload = max > 0
                            && sources.get("upload").and_then(Value::as_bool) == Some(true);
                        sources.insert("upload".into(), json!(allowUpload));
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

/// 目录条目换成发给上游的模型编号：自定义供应商去掉供应商前缀，关联账号去掉关联前缀。
fn upstreamModel(mut model: Value, upstreamModelId: &str) -> Value {
    if let Some(obj) = model.as_object_mut() {
        obj.insert("modelId".into(), json!(upstreamModelId));
        if let Some(music) = obj.get_mut("music").and_then(Value::as_object_mut) {
            music.insert("modelId".into(), json!(upstreamModelId));
        }
    }
    model
}

fn upstreamRequest(mut req: Value, upstreamModelId: &str) -> Value {
    if req.get("kind").and_then(Value::as_str) == Some("music") {
        if let Some(input) = req.get_mut("input").and_then(Value::as_object_mut) {
            input.insert("modelId".into(), json!(upstreamModelId));
        }
    } else if let Some(obj) = req.as_object_mut() {
        obj.insert("modelId".into(), json!(upstreamModelId));
    }
    req
}

fn validateMediaRequestCompat(
    model: &Value,
    mediaType: &str,
    request: &Value,
) -> Result<(), MediaFailure> {
    if model.get("protocol").and_then(Value::as_str).is_none() {
        return Err(MediaFailure::bad("所选媒体模型缺少站点协议声明"));
    }
    if request.get("kind").and_then(Value::as_str) == Some("music") {
        if mediaType != "audio" {
            return Err(MediaFailure::bad("所选模型未声明音乐能力"));
        }
        let reqId = request["requestId"].as_str().unwrap_or_default();
        return assertCompatMusicRequest(model, reqId, &request["input"]);
    }
    let map = request
        .as_object()
        .ok_or_else(|| MediaFailure::bad("媒体请求参数无效"))?;
    match mediaType {
        "image" => assertCompatImageRequest(model, map),
        "video" => assertCompatVideoRequest(model, map),
        "audio" => assertCompatAudioRequest(model, map),
        _ => Err(MediaFailure::bad("不支持的媒体类型")),
    }
}

fn regularFile(path: &Path) -> Result<bool, MediaFailure> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_file() || meta.is_symlink() {
                return Err(MediaFailure::forbidden("生成素材或下载凭据必须是普通文件"));
            }
            Ok(true)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(MediaFailure::new(500, "文件状态读取失败")),
    }
}

fn readWorkspaceTasksSync(directory: &Path) -> Result<HashMap<String, LocalDesktopTask>, MediaFailure> {
    let mut map = HashMap::new();
    let target = resolveSafePath(directory, ".coda/tasks.json", true)?;
    let _guard = WriteQueue::global()
        .acquireLocal(
            &[PathKey::resolve(&target).map_err(|_| MediaFailure::unavailable("文件队列不可用"))?],
            LockKind::Read,
            true,
            None,
            None,
        )
        .map_err(|_| MediaFailure::conflict("媒体任务记录正在被占用"))?;
    // 首次落盘期间也要等写者释放，不能把尚未完成替换的文件当成空账本。
    if !regularFile(&target)? {
        return Ok(map);
    }
    let raw = fs::read_to_string(&target)
        .map_err(|_| MediaFailure::conflict("媒体任务记录无法读取，已保留原文件"))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|_| MediaFailure::conflict("媒体任务记录无法读取，已保留原文件"))?;
    let arr = parsed
        .as_array()
        .ok_or_else(|| MediaFailure::conflict("媒体任务记录格式无效，已保留原文件"))?;
    let dirStr = directory.to_string_lossy().into_owned();
    for item in arr {
        let mut task: LocalDesktopTask = serde_json::from_value(item.clone())
            .map_err(|_| MediaFailure::conflict("媒体任务记录格式无效，已保留原文件"))?;
        if !isValidUuid(&task.requestId)
            || map.contains_key(&task.requestId)
            || !matches!(
                task.state.as_str(),
                "queued" | "running" | "succeeded" | "failed" | "cancelled" | "unknown"
            )
        {
            return Err(MediaFailure::conflict("媒体任务记录格式无效，已保留原文件"));
        }
        if matches!(task.state.as_str(), "running" | "queued") {
            task.state = "unknown".to_owned();
        }
        task.directory = dirStr.clone();
        map.insert(task.requestId.clone(), task);
    }
    Ok(map)
}

fn saveWorkspaceTasksSync(
    directory: &Path,
    tasks: &HashMap<String, LocalDesktopTask>,
) -> Result<(), MediaFailure> {
    let folder = resolveSafePath(directory, ".coda", true)?;
    fs::create_dir_all(&folder).map_err(|_| MediaFailure::new(500, "创建任务目录失败"))?;
    let _ = resolveSafePath(directory, ".coda", false)?;
    let target = resolveSafePath(directory, ".coda/tasks.json", true)?;
    let _guard = WriteQueue::global()
        .acquireLocal(
            &[PathKey::resolve(&target).map_err(|_| MediaFailure::unavailable("文件队列不可用"))?],
            LockKind::Write,
            true,
            None,
            None,
        )
        .map_err(|_| MediaFailure::conflict("媒体任务记录正在被占用"))?;
    let mut entries: Vec<&LocalDesktopTask> = tasks.values().collect();
    entries.sort_by_key(|a| std::cmp::Reverse(a.createdAt));
    let bytes = serde_json::to_vec(&entries)
        .map_err(|_| MediaFailure::new(500, "序列化媒体任务失败"))?;
    writeAtomicFile(&target, &bytes, false, 0o600)
}

fn musicRecordPathSync(
    directory: &Path,
    requestId: &str,
    create: bool,
) -> Result<PathBuf, MediaFailure> {
    if !isValidUuid(requestId) {
        return Err(MediaFailure::bad("无效的请求标识"));
    }
    if create {
        let folder = resolveSafePath(directory, ".coda/music", true)?;
        fs::create_dir_all(&folder).map_err(|_| MediaFailure::new(500, "创建音乐记录目录失败"))?;
        let _ = resolveSafePath(directory, ".coda/music", false)?;
    }
    resolveSafePath(directory, &format!(".coda/music/{requestId}.json"), true)
}

fn readMusicRecordSync(
    path: &Path,
    requestId: &str,
) -> Result<Option<MusicSubmissionRecord>, MediaFailure> {
    if !regularFile(path)? {
        return Ok(None);
    }
    let raw = fs::read_to_string(path)
        .map_err(|_| MediaFailure::conflict("音乐任务记录无效，已保留原文件"))?;
    let record: MusicSubmissionRecord = serde_json::from_str(&raw)
        .map_err(|_| MediaFailure::conflict("音乐任务记录无效，已保留原文件"))?;
    if record.version != 1
        || record.requestId != requestId
        || !matches!(
            record.state.as_str(),
            "submitting"
                | "queued"
                | "running"
                | "succeeded"
                | "failed"
                | "unknown"
                | "cancelled"
                | "stopped"
                | "recovering"
        )
    {
        return Err(MediaFailure::conflict("音乐任务记录无效，已保留原文件"));
    }
    Ok(Some(record))
}

fn persistMusicSubmissionSync(
    directory: &Path,
    requestId: &str,
    input: &Value,
) -> Result<(), MediaFailure> {
    validateMusicInput(input).map_err(MediaFailure::bad)?;
    let path = musicRecordPathSync(directory, requestId, true)?;
    let _guard = WriteQueue::global()
        .acquireLocal(
            &[PathKey::resolve(&path).map_err(|_| MediaFailure::unavailable("文件队列不可用"))?],
            LockKind::Write,
            true,
            None,
            None,
        )
        .map_err(|_| MediaFailure::conflict("音乐任务记录正在被占用"))?;
    if readMusicRecordSync(&path, requestId)?.is_some() {
        return Err(MediaFailure::conflict("音乐请求标识已有本地记录，请查询原任务"));
    }
    let record = MusicSubmissionRecord {
        version: 1,
        requestId: requestId.to_owned(),
        state: "submitting".to_owned(),
        input: input.clone(),
        taskNotCreated: None,
        failureCode: None,
        failureMessage: None,
    };
    let bytes = serde_json::to_vec(&record)
        .map_err(|_| MediaFailure::new(500, "序列化音乐任务记录失败"))?;
    writeAtomicFile(&path, &bytes, true, 0o600)?;
    let saved = readMusicRecordSync(&path, requestId)?;
    if saved.is_none_or(|s| s.state != "submitting" || s.input != *input) {
        return Err(MediaFailure::conflict("音乐任务记录回读不一致"));
    }
    Ok(())
}

fn updateMusicRecordSync(
    directory: &Path,
    requestId: &str,
    state: &str,
    failure: Option<(u16, String)>,
) -> Result<(), MediaFailure> {
    let path = musicRecordPathSync(directory, requestId, false)?;
    if !regularFile(&path)? {
        return Ok(());
    }
    let _guard = WriteQueue::global()
        .acquireLocal(
            &[PathKey::resolve(&path).map_err(|_| MediaFailure::unavailable("文件队列不可用"))?],
            LockKind::Write,
            true,
            None,
            None,
        )
        .map_err(|_| MediaFailure::conflict("音乐任务记录正在被占用"))?;
    let Some(mut record) = readMusicRecordSync(&path, requestId)? else {
        return Ok(());
    };
    if record.taskNotCreated == Some(true) && failure.is_none() {
        return Ok(());
    }
    record.state = state.to_owned();
    if let Some((code, msg)) = failure {
        record.taskNotCreated = Some(true);
        record.failureCode = Some(code.clamp(400, 599));
        record.failureMessage = Some(msg.chars().take(2000).collect());
    }
    let bytes = serde_json::to_vec(&record)
        .map_err(|_| MediaFailure::new(500, "序列化音乐任务记录失败"))?;
    writeAtomicFile(&path, &bytes, false, 0o600)
}

fn probeWritableMusicDirs(directory: &Path) -> Result<(), MediaFailure> {
    let generated = resolveSafePath(directory, "assets/generated", true)?;
    fs::create_dir_all(&generated).map_err(|_| MediaFailure::conflict("生成素材目录无效"))?;
    let meta = fs::symlink_metadata(&generated)
        .map_err(|_| MediaFailure::conflict("生成素材目录无效"))?;
    if !meta.is_dir() || meta.is_symlink() {
        return Err(MediaFailure::conflict("生成素材目录无效"));
    }
    let _ = resolveSafePath(directory, "assets/generated", false)?;
    for parent in [directory, generated.as_path()] {
        let probe = parent.join(format!(".coda-write-{}", Uuid::new_v4()));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&probe)
            .map_err(|_| MediaFailure::new(500, "工作区不可写"))?;
        let writeRes = file.write_all(b"probe").and_then(|_| file.sync_all());
        drop(file);
        let _ = fs::remove_file(&probe);
        writeRes.map_err(|_| MediaFailure::new(500, "工作区不可写"))?;
    }
    Ok(())
}

impl MediaTaskEngine {
    pub fn new(
        account: Option<Arc<DesktopAccountAuthority>>,
        providers: Arc<OfflineProviderStore>,
    ) -> Arc<Self> {
        Self::create(account, providers, false)
    }

    pub(crate) fn forMobile(
        account: Option<Arc<DesktopAccountAuthority>>,
        providers: Arc<OfflineProviderStore>,
    ) -> Arc<Self> {
        Self::create(account, providers, true)
    }

    fn create(
        account: Option<Arc<DesktopAccountAuthority>>,
        providers: Arc<OfflineProviderStore>,
        onlineMusicOnly: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            account,
            providers,
            onlineMusicOnly,
            background: Arc::new(BackgroundActivity::default()),
            stopped: CancellationToken::new(),
            writes: Arc::new(tokio::sync::RwLock::new(())),
            workspaces: AsyncMutex::new(HashMap::new()),
            activeTasks: Mutex::new(HashMap::new()),
            pendingMusic: Mutex::new(HashSet::new()),
            autoRecoveryAt: Mutex::new(HashMap::new()),
            nextTaskSeq: std::sync::atomic::AtomicU64::new(1),
        })
    }

    pub fn account(&self) -> Option<&Arc<DesktopAccountAuthority>> {
        self.account.as_ref()
    }

    pub fn providers(&self) -> &Arc<OfflineProviderStore> {
        &self.providers
    }

    pub fn backgroundActivity(&self) -> &Arc<BackgroundActivity> {
        &self.background
    }

    /// 先封住写入与新预留，再取消本实例的上游等待。只等待已进入磁盘的工作，不等待网络。
    pub(crate) async fn shutdown(&self) {
        self.stopped.cancel();
        let tokens: Vec<_> = self.activeTasks.lock().values().map(|t| t.token.clone()).collect();
        for token in tokens {
            token.cancel();
        }
        let drain = self.writes.write();
        tokio::pin!(drain);
        if tokio::time::timeout(Duration::from_secs(3), &mut drain).await.is_err() {
            tracing::warn!("媒体任务写入仍在排空，继续等待磁盘事务结束");
            drop(drain.await);
        }
    }

    /// 一次本地提交或素材批次只领取一次，停服后仅允许已经受理的事务完成或回滚。
    fn writePermit(&self) -> Result<WritePermit, MediaFailure> {
        let guard = self.writes.clone().try_read_owned()
            .map_err(|_| MediaFailure::unavailable("媒体任务宿主正在停止"))?;
        if self.stopped.is_cancelled() {
            return Err(MediaFailure::unavailable("媒体任务宿主正在停止"));
        }
        Ok(Arc::new(guard))
    }

    async fn writeBlocking<T: Send + 'static>(
        &self,
        write: impl FnOnce() -> Result<T, MediaFailure> + Send + 'static,
    ) -> Result<T, MediaFailure> {
        Self::writeAdmitted(self.writePermit()?, write).await
    }

    /// 守卫随磁盘工作移动，调用方取消也不会提前让下一任宿主接管写入。
    async fn writeAdmitted<T: Send + 'static>(
        permit: WritePermit,
        write: impl FnOnce() -> Result<T, MediaFailure> + Send + 'static,
    ) -> Result<T, MediaFailure> {
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            write()
        })
        .await
        .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))?
    }

    async fn workspaceState(&self, directory: &Path) -> Result<WorkspaceTaskMap, MediaFailure> {
        if self.stopped.is_cancelled() {
            return Err(MediaFailure::unavailable("媒体任务宿主正在停止"));
        }
        let key = canonicalDir(directory)?;
        let mut outer = self.workspaces.lock().await;
        if let Some(existing) = outer.get(&key) {
            return Ok(Arc::clone(existing));
        }
        let dirClone = key.clone();
        let loaded = tokio::task::spawn_blocking(move || readWorkspaceTasksSync(&dirClone))
            .await
            .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        let arc = Arc::new(WorkspaceState {
            tasks: AsyncMutex::new(loaded),
            saveLock: Arc::new(AsyncMutex::new(())),
        });
        outer.insert(key, Arc::clone(&arc));
        Ok(arc)
    }

    async fn saveWorkspace(&self, directory: &Path) -> Result<(), MediaFailure> {
        let key = canonicalDir(directory)?;
        let state = {
            let outer = self.workspaces.lock().await;
            outer.get(&key).cloned()
        };
        let Some(state) = state else {
            return Ok(());
        };
        Self::saveSnapshot(key, state, self.writePermit()?).await
    }

    async fn saveSnapshot(
        key: PathBuf,
        state: WorkspaceTaskMap,
        permit: WritePermit,
    ) -> Result<(), MediaFailure> {
        let saveGuard = state.saveLock.clone().lock_owned().await;
        let snapshot = state.tasks.lock().await.clone();
        Self::writeAdmitted(permit, move || {
            let _saveGuard = saveGuard;
            saveWorkspaceTasksSync(&key, &snapshot)
        })
        .await
    }

    async fn listCustomMediaModels(&self) -> Vec<Value> {
        let Ok(list) = self.providers.list().await else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for p in list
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

    async fn resolveCustomMediaModel(
        &self,
        modelId: &str,
        mediaType: &str,
        expectedProviderId: Option<&str>,
    ) -> Option<(String, String, Value)> {
        let (providerId, upstream) = match parseCustomModelKey(modelId) {
            Some(pair) => pair,
            None => {
                let pid = expectedProviderId?.to_owned();
                (pid, modelId.to_owned())
            }
        };
        if let Some(exp) = expectedProviderId
            && exp != providerId
        {
            return None;
        }
        let providers = self.providers.list().await.ok()?;
        let p = providers
            .into_iter()
            .find(|p| p.id == providerId && p.enabled && p.protocol != OfflineProviderProtocol::Anthropic)?;
        let wanted = match mediaType {
            "image" => OfflineModelType::Image,
            "video" => OfflineModelType::Video,
            "audio" => OfflineModelType::Audio,
            _ => return None,
        };
        let m = p
            .models
            .into_iter()
            .find(|m| m.id == upstream && m.modelType == wanted)?;
        let entry = buildCustomMediaModelEntry(
            &p.id,
            &p.name,
            &m.id,
            &m.label,
            mediaType,
            m.videoCapabilities.as_ref(),
        );
        Some((p.id, upstream, entry))
    }

    async fn gatewayMediaModels(
        &self,
        project: Option<&DesktopProjectInfo>,
        siteId: Option<Tenant>,
        fresh: bool,
        pick: Pick<'_>,
    ) -> Result<AccountMedia, MediaFailure> {
        let bound = project.filter(|p| p.origin == "cloud");
        if bound.is_some_and(|p| p.boundSiteId.is_none() || p.userId.is_none()) {
            return Err(MediaFailure::conflict("工程尚未完成站点绑定，不能进行联网生产"));
        }
        let authority = self.account.as_ref().ok_or_else(|| MediaFailure::new(401, "尚未登录账号"))?;
        let tenant = bound.map(|p| p.siteId).or(siteId);
        // 手机本机只开放官方目录里的音乐。
        let whole = |catalog| AccountModels { catalog, pending: false };
        let found = match pick {
            _ if self.onlineMusicOnly => authority.listGatewayModels(tenant, fresh).await.map(whole),
            Pick::Model(modelId) => authority.mediaModel(tenant, fresh, modelId).await.map(whole),
            Pick::List { partial } => authority.listMediaModels(tenant, fresh, partial).await,
        };
        let AccountModels { catalog: mut result, pending } = found.map_err(accountFailure)?;
        let snapshot = result.snapshot.clone();
        if snapshot.issuer != authority.issuer()
            || result.user.id != snapshot.userId
            || result.user.tenant != snapshot.tenant
            || tenant.is_some_and(|site| site != snapshot.tenant)
        {
            return Err(MediaFailure::forbidden("登录身份不匹配"));
        }
        if bound.is_some_and(|p| p.userId.as_ref() != Some(&snapshot.userId)) {
            return Err(MediaFailure::conflict("工程绑定的账号已切换，请切回原账号"));
        }
        if matches!(pick, Pick::List { .. }) {
            result.modelIds = dedupAndSortGatewayModels(&result.modelIds, &result.modelMetadata);
        }
        let stale = result.stale == Some(true);
        let mut models = projectGatewayMediaModels(result)?;
        models.retain(|m| match m["type"].as_str() {
            Some("image" | "video") => !self.onlineMusicOnly,
            Some("audio") => {
                if m["protocol"] == "newApiMusicAsync" {
                    m["music"]["modelId"] == m["modelId"]
                        && validateMusicCapabilities(&m["music"]).is_ok()
                } else {
                    !self.onlineMusicOnly
                }
            }
            _ => false,
        });
        Ok(AccountMedia { models, snapshot, stale, pending })
    }

    async fn gatewayMusicModels(
        &self,
        project: Option<&DesktopProjectInfo>,
        siteId: Option<Tenant>,
        fresh: bool,
        pick: Pick<'_>,
    ) -> Result<AccountMedia, MediaFailure> {
        let mut media = self.gatewayMediaModels(project, siteId, fresh, pick).await?;
        media.models.retain(|m| {
            m["type"] == "audio"
                && m["protocol"] == "newApiMusicAsync"
                && m["music"]["modelId"] == m["modelId"]
                && validateMusicCapabilities(&m["music"]).is_ok()
        });
        Ok(media)
    }

    /// 与画布共用账号模型目录，提取前强制刷新并检查同一账号快照。音源归付费账号保管，
    /// 给出 `modelId` 时只看它所属的账号，不给时看所有能选的模型。
    pub(crate) async fn musicSourceUpload(
        &self,
        site: Tenant,
        expected: Option<&DesktopAccountSnapshot>,
        modelId: Option<&str>,
    ) -> Result<bool, MediaFailure> {
        let pick = modelId.map_or(Pick::List { partial: true }, Pick::Model);
        let AccountMedia { models, snapshot, stale, .. } = self
            .gatewayMusicModels(None, Some(site), expected.is_some(), pick)
            .await?;
        // 过期目录仅用于展示，不能据此批准新的来源请求。
        if stale && expected.is_some() {
            return Err(MediaFailure::unavailable("服务暂时不可用，请稍后再试"));
        }
        if expected.is_some_and(|account| account != &snapshot) {
            return Err(MediaFailure::conflict("音乐来源账号已切换"));
        }
        Ok(models.iter().any(|model| model["music"]["sources"]["upload"] == true))
    }

    /// 供插件 `media.listModels` 与 Agent 使用，只取这一次，等关联站点读完。
    pub async fn listMediaModels(
        &self,
        project: Option<&DesktopProjectInfo>,
        allowCustom: bool,
    ) -> Vec<Value> {
        self.mediaModels(project, None, allowCustom, false, Pick::List { partial: false }).await.0
    }

    /// 供页面的 `/api/ai/media/models` 使用。第二项表示还有关联站点没读到，过一会儿再取就有。
    pub async fn pageMediaModels(&self, siteId: Option<Tenant>, allowCustom: bool) -> (Vec<Value>, bool) {
        self.mediaModels(None, siteId, allowCustom, true, Pick::List { partial: true }).await
    }

    /// 按编号找模型，只认当前目录里的。
    pub async fn findMediaModel(
        &self,
        project: Option<&DesktopProjectInfo>,
        siteId: Option<Tenant>,
        allowCustom: bool,
        modelId: &str,
    ) -> Option<Value> {
        let (models, _) = self.mediaModels(project, siteId, allowCustom, false, Pick::Model(modelId)).await;
        models.into_iter().find(|model| model["modelId"] == modelId)
    }

    async fn mediaModels(
        &self,
        project: Option<&DesktopProjectInfo>,
        siteId: Option<Tenant>,
        allowCustom: bool,
        fresh: bool,
        pick: Pick<'_>,
    ) -> (Vec<Value>, bool) {
        let (mut models, pending) = self
            .gatewayMediaModels(project, siteId, fresh, pick)
            .await
            .map(|media| (media.models, media.pending))
            .unwrap_or_default();
        if allowCustom {
            models.extend(self.listCustomMediaModels().await);
        }
        (models, pending)
    }

    /// 供 `/api/ai/media/price` 使用。
    pub async fn estimatePrice(
        &self,
        directory: Option<&Path>,
        siteId: Option<Tenant>,
        mediaType: &str,
        req: &Map<String, Value>,
        allowCustom: bool,
    ) -> Value {
        let mut targetSite = siteId.unwrap_or(Tenant::Coda);
        if let Some(dir) = directory
            && let Ok(proj) = readProjectManifestAllowOffline(dir)
            && proj.origin == "cloud"
            && let Some(bound) = proj.boundSiteId
        {
            targetSite = bound;
        }
        let modelId = req.get("modelId").and_then(Value::as_str).unwrap_or_default();
        let model = self
            .findMediaModel(None, Some(targetSite), allowCustom, modelId)
            .await
            .filter(|item| item["type"] == mediaType);
        let (duration, resolution) = if mediaType == "video" {
            (
                req.get("duration").and_then(Value::as_f64),
                req.get("resolution").and_then(Value::as_str),
            )
        } else {
            (None, None)
        };
        estimateMediaPrice(model.as_ref().and_then(|m| m.get("pricing")), duration, resolution)
    }

    async fn projectSession(
        &self,
        project: &DesktopProjectInfo,
    ) -> Result<Option<DesktopAccountSnapshot>, MediaFailure> {
        let Some(authority) = &self.account else {
            return Ok(None);
        };
        let targetTenant = (project.origin == "cloud").then_some(project.siteId);
        let current = authority.currentAccount().await.map_err(accountFailure)?;
        if !current.signedIn {
            return Ok(None);
        }
        let Some(snap) = current.snapshot else {
            return Ok(None);
        };
        if let Some(expectedTenant) = targetTenant
            && snap.tenant != expectedTenant
        {
            return Err(MediaFailure::forbidden(
                "当前登录账号不属于所选租户，请切换租户重新登录",
            ));
        }
        if project.origin == "cloud"
            && let Some(ref boundUser) = project.userId
            && boundUser != &snap.userId
        {
            return Err(MediaFailure::conflict("工程绑定的账号已切换，请切回原账号"));
        }
        Ok(Some(snap))
    }

    async fn selectMediaModel(
        &self,
        project: &DesktopProjectInfo,
        modelId: &str,
        mediaType: &str,
        allowCustom: bool,
        music: bool,
    ) -> Result<(Value, Option<String>, Option<DesktopAccountSnapshot>), MediaFailure> {
        if parseCustomModelKey(modelId).is_some() {
            if !allowCustom {
                return Err(MediaFailure::forbidden(
                    "接力连接仅可使用当前登录账号有权限的模型",
                ));
            }
            let Some((providerId, upstream, model)) =
                self.resolveCustomMediaModel(modelId, mediaType, None).await
            else {
                return Err(MediaFailure::conflict(
                    "所选自定义供应商已停用或模型已移除，请重新选择",
                ));
            };
            return Ok((upstreamModel(model, &upstream), Some(providerId), None));
        }
        let linked = LinkedModel::parse(modelId).map_err(accountFailure)?;
        let pick = Pick::Model(modelId);
        let AccountMedia { models, snapshot, .. } = if music {
            self.gatewayMusicModels(Some(project), None, false, pick).await?
        } else {
            self.gatewayMediaModels(Some(project), None, false, pick).await?
        };
        let model = models
            .into_iter()
            .find(|m| m["modelId"] == modelId && (music || m["type"] == mediaType))
            .ok_or_else(|| {
                MediaFailure::bad(match (&linked, music) {
                    (Some(_), _) => "所选关联账号或模型不可用，请重新选择",
                    (None, true) => "当前账号没有可用的所选音乐模型，请刷新模型列表",
                    (None, false) => "当前账号没有可用的所选媒体模型，请刷新模型列表",
                })
            })?;
        let model = match linked {
            Some(linked) => upstreamModel(model, &linked.entry),
            None => model,
        };
        Ok((model, None, Some(snapshot)))
    }

    fn reserveActive(
        self: &Arc<Self>,
        dir: &Path,
        requestId: &str,
    ) -> Result<ActiveReservation, MediaFailure> {
        let key = (dir.to_path_buf(), requestId.to_owned());
        let reservation = {
            let mut guard = self.activeTasks.lock();
            if self.stopped.is_cancelled() {
                return Err(MediaFailure::unavailable("媒体任务宿主正在停止"));
            }
            if guard.contains_key(&key) {
                return Err(MediaFailure::conflict("任务正在处理中，请稍后再查询"));
            }
            let id = self.nextTaskSeq.fetch_add(1, Ordering::AcqRel);
            let token = CancellationToken::new();
            guard.insert(
                key,
                ActiveTask {
                    token: token.clone(),
                    id,
                },
            );
            ActiveReservation {
                engine: Arc::clone(self),
                dir: dir.to_path_buf(),
                requestId: requestId.to_owned(),
                id,
                token,
            }
        };
        Ok(reservation)
    }

    /// 若预留最初未链接父取消令牌，或需要独立取消令牌（例如复用既有任务），按需替换 `activeTasks` 中的令牌。
    fn relinkActiveToken(
        &self,
        reservation: &mut ActiveReservation,
        newToken: CancellationToken,
    ) {
        let key = (reservation.dir.clone(), reservation.requestId.clone());
        let mut guard = self.activeTasks.lock();
        if let Some(entry) = guard.get_mut(&key)
            && entry.id == reservation.id
        {
            if self.stopped.is_cancelled() || entry.token.is_cancelled() {
                newToken.cancel();
            }
            entry.token = newToken.clone();
            reservation.token = newToken;
        }
    }

    fn releaseActive(&self, dir: &Path, requestId: &str, expectedId: u64) {
        let key = (dir.to_path_buf(), requestId.to_owned());
        let mut guard = self.activeTasks.lock();
        if guard.get(&key).is_some_and(|task| task.id == expectedId) {
            guard.remove(&key);
        }
    }

    /// 对应 `submitDesktopMedia`。返回 `(taskId, created)`。
    pub async fn submitMedia(
        self: &Arc<Self>,
        directory: &Path,
        requestId: &str,
        mediaType: &str,
        request: Map<String, Value>,
        allowCustom: bool,
        callerCancel: &CancellationToken,
    ) -> Result<(String, bool), MediaFailure> {
        self.submitMediaInner(
            directory,
            requestId,
            mediaType,
            request,
            allowCustom,
            callerCancel,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn submitMediaInner(
        self: &Arc<Self>,
        directory: &Path,
        requestId: &str,
        mediaType: &str,
        request: Map<String, Value>,
        allowCustom: bool,
        callerCancel: &CancellationToken,
        linkCancelOnCreate: bool,
    ) -> Result<(String, bool), MediaFailure> {
        if callerCancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        if !isValidUuid(requestId) {
            return Err(MediaFailure::bad("无效的任务标识"));
        }
        let dir = canonicalDir(directory)?;
        let mut reservation = self.reserveActive(&dir, requestId).map_err(|_| {
            MediaFailure::conflict("请求标识正在用于媒体任务，请查询原任务")
        })?;
        let taskToken = reservation.token.clone();
        let dirForProj = dir.clone();
        let project = tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirForProj))
            .await
            .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        let ws = self.workspaceState(&dir).await?;
        let mapArc = &ws.tasks;
        if self.pendingMusic.lock().contains(&(dir.clone(), requestId.to_owned())) {
            return Err(MediaFailure::conflict("请求标识正在用于音乐任务"));
        }
        let reqVal = Value::Object(request.clone());
        let existing = mapArc.lock().await.get(requestId).cloned();
        if let Some(ex) = existing {
            if ex.projectId != project.projectId
                || (project.origin == "cloud" && ex.siteId != project.siteId.asStr())
                || ex.mediaType != mediaType
                || ex.kind.as_deref() == Some("music")
                || ex.request.as_ref() != Some(&reqVal)
            {
                return Err(MediaFailure::conflict("请求标识已用于其他媒体任务"));
            }
            let canRecover = ex.state == "unknown"
                && ex.request.is_some()
                && ex.model.is_some()
                && ((ex.mediaType == "video"
                    && (ex.customProviderId.is_none() || ex.upstreamTaskId.is_some()))
                    || (ex.mediaType == "audio" && ex.upstreamTaskId.is_some()));
            if canRecover {
                {
                    let mut map = mapArc.lock().await;
                    if let Some(t) = map.get_mut(requestId) {
                        t.state = "running".into();
                        t.result = None;
                        t.updatedAt = nowMillis();
                    }
                }
                self.saveWorkspace(&dir).await?;
                reservation.spawn(project, true, allowCustom);
            }
            return Ok((requestId.to_owned(), false));
        }
        let dirMusicCheck = dir.clone();
        let reqIdCheck = requestId.to_owned();
        let hasMusicRec = tokio::task::spawn_blocking(move || -> Result<bool, MediaFailure> {
            let p = musicRecordPathSync(&dirMusicCheck, &reqIdCheck, false)?;
            Ok(readMusicRecordSync(&p, &reqIdCheck)?.is_some())
        })
        .await
        .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        if hasMusicRec {
            return Err(MediaFailure::conflict("请求标识已有音乐任务，请查询原任务"));
        }

        let modelId = request["modelId"].as_str().unwrap_or_default().to_owned();
        let prompt = request["prompt"].as_str().map(str::to_owned);
        let selected = async {
            let sel = self
                .selectMediaModel(&project, &modelId, mediaType, allowCustom, false)
                .await?;
            let upModelId = sel.0["modelId"].as_str().unwrap_or(&modelId).to_owned();
            let upReq = upstreamRequest(reqVal.clone(), &upModelId);
            validateMediaRequestCompat(&sel.0, mediaType, &upReq)?;
            if callerCancel.is_cancelled() || taskToken.is_cancelled() {
                return Err(MediaFailure::new(499, "任务已取消"));
            }
            Ok(sel)
        }
        .await;

        let (model, customProviderId, session) = match selected {
            Ok(v) => v,
            Err(cause) => {
                let now = nowMillis();
                let rejected = LocalDesktopTask {
                    id: Uuid::new_v4().to_string(),
                    requestId: requestId.to_owned(),
                    projectId: project.projectId.clone(),
                    siteId: project.siteId.asStr().to_owned(),
                    userId: None,
                    directory: dir.to_string_lossy().into_owned(),
                    mediaType: mediaType.to_owned(),
                    kind: None,
                    modelId,
                    customProviderId: None,
                    prompt,
                    request: Some(reqVal),
                    model: None,
                    upstreamTaskId: None,
                    state: "failed".into(),
                    result: Some(envelopeError(cause.status, cause.clientMessage())),
                    createdAt: now,
                    updatedAt: now,
                };
                mapArc.lock().await.insert(requestId.to_owned(), rejected);
                if let Err(saveErr) = self.saveWorkspace(&dir).await {
                    mapArc.lock().await.remove(requestId);
                    return Err(saveErr);
                }
                let mut err = MediaFailure::new(cause.status, cause.clientMessage());
                err.taskNotCreated = Some(requestId.to_owned());
                return Err(err);
            }
        };

        let now = nowMillis();
        let task = LocalDesktopTask {
            id: Uuid::new_v4().to_string(),
            requestId: requestId.to_owned(),
            projectId: project.projectId.clone(),
            siteId: session
                .as_ref()
                .map(|s| s.tenant.asStr())
                .unwrap_or(project.siteId.asStr())
                .to_owned(),
            userId: session
                .as_ref()
                .filter(|_| customProviderId.is_none())
                .map(|s| s.userId.clone()),
            directory: dir.to_string_lossy().into_owned(),
            mediaType: mediaType.to_owned(),
            kind: None,
            modelId,
            customProviderId,
            prompt,
            request: Some(reqVal),
            model: Some(model),
            upstreamTaskId: None,
            state: "queued".into(),
            result: None,
            createdAt: now,
            updatedAt: now,
        };
        mapArc.lock().await.insert(requestId.to_owned(), task);
        if let Err(err) = self.saveWorkspace(&dir).await {
            mapArc.lock().await.remove(requestId);
            return Err(err);
        }
        if callerCancel.is_cancelled() || taskToken.is_cancelled() {
            {
                let mut map = mapArc.lock().await;
                if let Some(t) = map.get_mut(requestId)
                    && t.state == "queued"
                {
                    t.state = "cancelled".into();
                    t.result = Some(envelopeError(499, "任务已取消"));
                    t.updatedAt = nowMillis();
                }
            }
            let _ = self.saveWorkspace(&dir).await;
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        if linkCancelOnCreate {
            // 同步等待路径：请求取消令牌与后台任务取消令牌级联绑定，客户端断开或插件超时即时中止上游。
            self.relinkActiveToken(&mut reservation, callerCancel.child_token());
        }
        {
            let mut map = mapArc.lock().await;
            if let Some(t) = map.get_mut(requestId) {
                t.state = "running".into();
                t.updatedAt = nowMillis();
            }
        }
        reservation.spawn(project, false, allowCustom);
        Ok((requestId.to_owned(), true))
    }

    /// 对应 `submitDesktopMusic`。
    pub async fn submitMusic(
        self: &Arc<Self>,
        directory: &Path,
        requestId: &str,
        musicInput: Value,
        allowCustom: bool,
        callerCancel: &CancellationToken,
    ) -> Result<Value, MediaFailure> {
        if callerCancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        if !isValidUuid(requestId) {
            return Err(MediaFailure::bad("无效的请求标识"));
        }
        let dir = canonicalDir(directory)?;
        let dirForProj = dir.clone();
        let project = tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirForProj))
            .await
            .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        let ws = self.workspaceState(&dir).await?;
        let mapArc = &ws.tasks;
        let pendingKey = (dir.clone(), requestId.to_owned());
        if mapArc.lock().await.contains_key(requestId)
            || self.pendingMusic.lock().contains(&pendingKey)
        {
            return Err(MediaFailure::conflict("请求标识已有媒体任务，请查询原任务"));
        }
        let reservation = self.reserveActive(&dir, requestId).map_err(|_| {
            MediaFailure::conflict("请求标识已有媒体任务，请查询原任务")
        })?;
        let taskToken = reservation.token.clone();
        self.pendingMusic.lock().insert(pendingKey.clone());
        let _pendingGuard = PendingMusicGuard {
            engine: Arc::clone(self),
            key: pendingKey,
        };
        let op = musicInput["op"].as_str().unwrap_or_default().to_owned();
        if !matches!(op.as_str(), "lyrics" | "boost_style") {
            let dirProbe = dir.clone();
            self.writeBlocking(move || probeWritableMusicDirs(&dirProbe))
                .await?;
        }
        if callerCancel.is_cancelled() || taskToken.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        let dirRec = dir.clone();
        let reqIdRec = requestId.to_owned();
        let inputRec = musicInput.clone();
        self.writeBlocking(move || {
            persistMusicSubmissionSync(&dirRec, &reqIdRec, &inputRec)
        })
        .await?;

        let modelId = musicInput["modelId"].as_str().unwrap_or_default().to_owned();
        let selected = match self
            .selectMediaModel(&project, &modelId, "audio", allowCustom, true)
            .await
        {
            Ok(v) => v,
            Err(cause) => {
                let dirFail = dir.clone();
                let ridFail = requestId.to_owned();
                let code = cause.status.clamp(400, 599);
                let msg = cause.clientMessage().to_owned();
                let _ = self.writeBlocking(move || {
                    updateMusicRecordSync(&dirFail, &ridFail, "failed", Some((code, msg)))
                })
                .await;
                let mut err = MediaFailure::new(code, cause.clientMessage());
                err.taskNotCreated = Some(requestId.to_owned());
                return Err(err);
            }
        };
        let (model, customProviderId, session) = selected;
        if !model["music"].is_object() {
            let dirFail = dir.clone();
            let ridFail = requestId.to_owned();
            let _ = self.writeBlocking(move || {
                updateMusicRecordSync(
                    &dirFail,
                    &ridFail,
                    "failed",
                    Some((400, "所选模型不是音乐模型".into())),
                )
            })
            .await;
            let mut err = MediaFailure::bad("所选模型不是音乐模型");
            err.taskNotCreated = Some(requestId.to_owned());
            return Err(err);
        }
        let upModelId = model["modelId"].as_str().unwrap_or(&modelId).to_owned();
        let reqEnvelope = json!({ "kind": "music", "requestId": requestId, "input": musicInput });
        let upReq = upstreamRequest(reqEnvelope.clone(), &upModelId);
        if let Err(valErr) = validateMediaRequestCompat(&model, "audio", &upReq).and_then(|()| {
            resolveMusicVariant(&model["music"], musicInput["variantId"].as_str())
                .map(|_| ())
                .map_err(MediaFailure::bad)
        }) {
            let dirFail = dir.clone();
            let ridFail = requestId.to_owned();
            let msg = valErr.clientMessage().to_owned();
            let _ = self.writeBlocking(move || {
                updateMusicRecordSync(&dirFail, &ridFail, "failed", Some((400, msg)))
            })
            .await;
            let mut err = MediaFailure::bad(valErr.clientMessage());
            err.taskNotCreated = Some(requestId.to_owned());
            return Err(err);
        }

        let mut normalizedInput = musicInput.clone();
        let variantId = normalizedInput["variantId"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| model["music"]["defaultVariantId"].as_str().map(str::to_owned))
            .or_else(|| {
                model["music"]["variants"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .and_then(|v| v["id"].as_str())
                    .map(str::to_owned)
            });
        if let (Some(vid), Some(obj)) = (variantId, normalizedInput.as_object_mut()) {
            obj.insert("variantId".into(), json!(vid));
        }
        let normalizedReq = json!({
            "kind": "music",
            "requestId": requestId,
            "input": normalizedInput,
        });
        if callerCancel.is_cancelled() || taskToken.is_cancelled() {
            let dirFail = dir.clone();
            let ridFail = requestId.to_owned();
            let _ = self.writeBlocking(move || {
                updateMusicRecordSync(
                    &dirFail,
                    &ridFail,
                    "failed",
                    Some((499, "任务在提交前取消".into())),
                )
            })
            .await;
            let mut err = MediaFailure::new(499, "任务在提交前取消");
            err.taskNotCreated = Some(requestId.to_owned());
            return Err(err);
        }
        if mapArc.lock().await.contains_key(requestId) {
            let mut err = MediaFailure::conflict("请求标识已有媒体任务，请查询原任务");
            err.taskNotCreated = Some(requestId.to_owned());
            return Err(err);
        }
        let promptLabel = normalizedInput["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| normalizedInput["prompt"].as_str().filter(|s| !s.is_empty()))
            .or_else(|| normalizedInput["lyrics"].as_str().filter(|s| !s.is_empty()))
            .or(Some(op.as_str()))
            .map(str::to_owned);
        let now = nowMillis();
        let task = LocalDesktopTask {
            id: Uuid::new_v4().to_string(),
            requestId: requestId.to_owned(),
            projectId: project.projectId.clone(),
            siteId: session
                .as_ref()
                .map(|s| s.tenant.asStr())
                .unwrap_or(project.siteId.asStr())
                .to_owned(),
            userId: session
                .as_ref()
                .filter(|_| customProviderId.is_none())
                .map(|s| s.userId.clone()),
            directory: dir.to_string_lossy().into_owned(),
            mediaType: "audio".into(),
            kind: Some("music".into()),
            modelId,
            customProviderId,
            prompt: promptLabel,
            request: Some(normalizedReq),
            model: Some(model),
            upstreamTaskId: None,
            state: "queued".into(),
            result: None,
            createdAt: now,
            updatedAt: now,
        };
        mapArc.lock().await.insert(requestId.to_owned(), task);
        if let Err(err) = self.saveWorkspace(&dir).await {
            let mut map = mapArc.lock().await;
            if let Some(t) = map.get_mut(requestId) {
                t.state = "unknown".into();
                t.result = Some(envelopeError(503, "任务记录保存失败，请查询原请求，勿重复提交"));
            }
            return Err(err);
        }
        let dirRun = dir.clone();
        let ridRun = requestId.to_owned();
        let _ = self.writeBlocking(move || {
            updateMusicRecordSync(&dirRun, &ridRun, "running", None)
        })
        .await;
        {
            let mut map = mapArc.lock().await;
            if let Some(t) = map.get_mut(requestId) {
                t.state = "running".into();
                t.updatedAt = nowMillis();
            }
        }
        reservation.spawn(project, false, allowCustom);
        Ok(json!({ "taskId": requestId }))
    }

    /// 对应 `generateDesktopMedia`（同步等待结果，断开或取消时立即级联取消本次新建任务）。
    pub async fn generateMedia(
        self: &Arc<Self>,
        directory: &Path,
        mediaType: &str,
        request: Map<String, Value>,
        requestId: Option<String>,
        allowCustom: bool,
        cancel: &CancellationToken,
    ) -> Result<Value, MediaFailure> {
        let id = requestId.unwrap_or_else(|| Uuid::new_v4().to_string());
        let (taskId, created) = self
            .submitMediaInner(directory, &id, mediaType, request, allowCustom, cancel, true)
            .await?;
        let pollResult: Result<Value, MediaFailure> = async {
            loop {
                if cancel.is_cancelled() {
                    return Err(MediaFailure::new(499, "任务已取消"));
                }
                let statuses = self
                    .statusMedia(directory, std::slice::from_ref(&taskId), allowCustom)
                    .await?;
                let Some(status) = statuses.into_iter().next() else {
                    return Err(MediaFailure::badGateway("未找到原生成任务"));
                };
                if status["state"].as_str() == Some("unknown") && status.get("result").is_none() {
                    return Err(MediaFailure::conflict("原任务结果待确认，请勿重复提交"));
                }
                if let Some(res) = status.get("result").and_then(Value::as_object) {
                    let code = res.get("code").and_then(Value::as_u64).unwrap_or(500) as u16;
                    if code == 200
                        && let Some(data) = res.get("data")
                        && !data.is_null()
                    {
                        return Ok(data.clone());
                    }
                    let msg = res
                        .get("message")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("生成结果待确认，请勿重新提交");
                    return Err(MediaFailure::new(code, msg));
                }
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            }
        }
        .await;
        if pollResult.is_err() && cancel.is_cancelled() && created {
            let _ = self.cancelMedia(directory, &[taskId]).await;
        }
        pollResult
    }

    async fn rawStatuses(
        &self,
        dir: &Path,
        requestIds: &[String],
    ) -> Result<Vec<Value>, MediaFailure> {
        let ws = self.workspaceState(dir).await?;
        let map = ws.tasks.lock().await;
        Ok(requestIds
            .iter()
            .map(|reqId| {
                if let Some(local) = map.get(reqId) {
                    let mut entry = Map::new();
                    entry.insert("taskId".into(), json!(reqId));
                    entry.insert("state".into(), json!(local.state));
                    if let Some(ref res) = local.result {
                        entry.insert("result".into(), res.clone());
                    }
                    Value::Object(entry)
                } else {
                    json!({ "taskId": reqId, "result": envelopeError(404, "任务不存在") })
                }
            })
            .collect())
    }

    /// 对应 `statusDesktopMedia`。
    pub async fn statusMedia(
        self: &Arc<Self>,
        directory: &Path,
        requestIds: &[String],
        allowCustom: bool,
    ) -> Result<Vec<Value>, MediaFailure> {
        let dir = canonicalDir(directory)?;
        let ws = self.workspaceState(&dir).await?;
        let mapArc = &ws.tasks;
        let dirForProj = dir.clone();
        let project = tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirForProj))
            .await
            .ok()
            .and_then(Result::ok);
        if let Some(proj) = project {
            let now = Instant::now();
            for reqId in requestIds {
                let candidate = {
                    let map = mapArc.lock().await;
                    map.get(reqId).cloned()
                };
                let Some(local) = candidate else {
                    continue;
                };
                let eligible = local.state == "unknown"
                    && local.request.is_some()
                    && local.model.is_some()
                    && local.kind.as_deref() != Some("music")
                    && ((local.mediaType == "video"
                        && (local.customProviderId.is_none() || local.upstreamTaskId.is_some()))
                        || (local.mediaType == "audio" && local.upstreamTaskId.is_some()));
                if !eligible {
                    continue;
                }
                let key = (dir.clone(), reqId.clone());
                let cooledDown = {
                    let mut at = self.autoRecoveryAt.lock();
                    match at.get(&key) {
                        Some(&prev) if now.duration_since(prev) < autoRecoveryCooldown => false,
                        _ => {
                            at.insert(key.clone(), now);
                            true
                        }
                    }
                };
                if !cooledDown {
                    continue;
                }
                let Ok(reservation) = self.reserveActive(&dir, reqId) else {
                    continue;
                };
                {
                    let mut map = mapArc.lock().await;
                    if let Some(t) = map.get_mut(reqId) {
                        t.state = "running".into();
                        t.result = None;
                        t.updatedAt = nowMillis();
                    }
                }
                if self.saveWorkspace(&dir).await.is_ok() {
                    reservation.spawn(proj.clone(), true, allowCustom);
                }
            }
        }
        let statuses = self.rawStatuses(&dir, requestIds).await?;
        Ok(statuses
            .into_iter()
            .map(|mut status| {
                if let Some(res) = status.get("result")
                    && res.get("data").is_some_and(|d| !d.is_null() && !d.is_array())
                {
                    status["result"] = envelopeError(409, "音乐任务须使用音乐状态接口");
                }
                status
            })
            .collect())
    }

    /// 对应 `statusDesktopMusic`。
    pub async fn statusMusic(
        &self,
        directory: &Path,
        requestIds: &[String],
    ) -> Result<Vec<Value>, MediaFailure> {
        let dir = canonicalDir(directory)?;
        let statuses = self.rawStatuses(&dir, requestIds).await?;
        let mut results = Vec::with_capacity(statuses.len());
        for mut status in statuses {
            let tid = status["taskId"].as_str().unwrap_or_default().to_owned();
            if status["result"]["code"].as_u64() == Some(404) {
                let dirClone = dir.clone();
                let tidClone = tid.clone();
                let record = tokio::task::spawn_blocking(move || -> Result<_, MediaFailure> {
                    let p = musicRecordPathSync(&dirClone, &tidClone, false)?;
                    readMusicRecordSync(&p, &tidClone)
                })
                .await
                .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
                if let Some(rec) = record {
                    if rec.state == "failed" && rec.taskNotCreated == Some(true) {
                        results.push(json!({
                            "taskId": tid,
                            "state": "failed",
                            "result": envelopeError(
                                rec.failureCode.unwrap_or(409),
                                rec.failureMessage.as_deref().unwrap_or("音乐任务未创建"),
                            ),
                        }));
                        continue;
                    }
                    let activeSub = self
                        .pendingMusic
                        .lock()
                        .contains(&(dir.clone(), tid.clone()));
                    let nextState = if activeSub {
                        "submitting"
                    } else if matches!(
                        rec.state.as_str(),
                        "submitting" | "queued" | "running" | "recovering"
                    ) {
                        "unknown"
                    } else {
                        rec.state.as_str()
                    };
                    if nextState != rec.state {
                        let d2 = dir.clone();
                        let t2 = tid.clone();
                        let ns = nextState.to_owned();
                        let _ = self.writeBlocking(move || {
                            updateMusicRecordSync(&d2, &t2, &ns, None)
                        })
                        .await;
                    }
                    let mut entry = Map::new();
                    entry.insert("taskId".into(), json!(tid));
                    entry.insert("state".into(), json!(nextState));
                    if nextState == "unknown" {
                        entry.insert(
                            "result".into(),
                            envelopeError(
                                409,
                                "生成结果待确认，请勿重复提交；可保留原请求标识联系管理员查询",
                            ),
                        );
                    }
                    results.push(Value::Object(entry));
                    continue;
                }
                results.push(status);
                continue;
            }
            if let Some(st) = status["state"].as_str().map(str::to_owned) {
                let d2 = dir.clone();
                let t2 = tid.clone();
                let _ = self.writeBlocking(move || {
                    updateMusicRecordSync(&d2, &t2, &st, None)
                })
                .await;
            }
            if status["result"]["data"].is_array() {
                let assets = status["result"]["data"].take();
                status["result"]["data"] = json!({ "kind": "media", "assets": assets });
            }
            results.push(status);
        }
        Ok(results)
    }

    /// 对应 `recoverDesktopMusic`。
    pub async fn recoverMusic(
        self: &Arc<Self>,
        directory: &Path,
        requestId: &str,
        allowCustom: bool,
    ) -> Result<Value, MediaFailure> {
        let dir = canonicalDir(directory)?;
        let dirForProj = dir.clone();
        let project = tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirForProj))
            .await
            .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        let ws = self.workspaceState(&dir).await?;
        let mapArc = &ws.tasks;
        let local = mapArc.lock().await.get(requestId).cloned();
        if let Some(task) = local {
            let validForRecover = task.kind.as_deref() == Some("music")
                && task.request.as_ref().is_some_and(|r| {
                    r.get("kind").and_then(Value::as_str) == Some("music")
                        && r.get("requestId").and_then(Value::as_str) == Some(task.requestId.as_str())
                })
                && task.model.is_some()
                && (task.state == "unknown"
                    || (task.state == "failed" && task.upstreamTaskId.is_some()));
            if !validForRecover {
                return Err(MediaFailure::conflict("结果待确认，请查询原请求；勿重复提交"));
            }
            let reservation = self.reserveActive(&dir, requestId)?;
            let prevState = task.state.clone();
            let prevResult = task.result.clone();
            let prevUpdated = task.updatedAt;
            let dirRec = dir.clone();
            let ridRec = requestId.to_owned();
            self.writeBlocking(move || {
                updateMusicRecordSync(&dirRec, &ridRec, "recovering", None)
            })
            .await?;
            {
                let mut map = mapArc.lock().await;
                if let Some(t) = map.get_mut(requestId) {
                    t.state = "running".into();
                    t.result = None;
                    t.updatedAt = nowMillis();
                }
            }
            if let Err(err) = self.saveWorkspace(&dir).await {
                {
                    let mut map = mapArc.lock().await;
                    if let Some(t) = map.get_mut(requestId) {
                        t.state = prevState.clone();
                        t.result = prevResult;
                        t.updatedAt = prevUpdated;
                    }
                }
                let dirBack = dir.clone();
                let ridBack = requestId.to_owned();
                let backState = if prevState == "failed" {
                    "failed"
                } else {
                    "unknown"
                };
                let _ = self.writeBlocking(move || {
                    updateMusicRecordSync(&dirBack, &ridBack, backState, None)
                })
                .await;
                return Err(err);
            }
            reservation.spawn(project, true, allowCustom);
            return Ok(json!({ "taskId": requestId }));
        }
        let dirClone = dir.clone();
        let ridClone = requestId.to_owned();
        let record = tokio::task::spawn_blocking(move || -> Result<_, MediaFailure> {
            let p = musicRecordPathSync(&dirClone, &ridClone, false)?;
            readMusicRecordSync(&p, &ridClone)
        })
        .await
        .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        if let Some(rec) = record
            && rec.taskNotCreated == Some(true)
        {
            return Err(MediaFailure::conflict(
                rec.failureMessage.as_deref().unwrap_or("音乐任务未创建"),
            ));
        }
        if let Some(acc) = &self.account {
            acc.me().await.map_err(accountFailure)?;
        }
        Err(MediaFailure::conflict("结果待确认，请查询原请求；勿重复提交"))
    }

    /// 对应 `cancelDesktopMedia`。
    pub async fn cancelMedia(
        &self,
        directory: &Path,
        requestIds: &[String],
    ) -> Result<(), MediaFailure> {
        let dir = canonicalDir(directory)?;
        let ws = self.workspaceState(&dir).await?;
        let mapArc = &ws.tasks;
        let mut musicToStop = Vec::new();
        {
            let mut map = mapArc.lock().await;
            for reqId in requestIds {
                let runningToken = self
                    .activeTasks
                    .lock()
                    .get(&(dir.clone(), reqId.clone()))
                    .map(|t| t.token.clone());
                let isRunning = runningToken.is_some();
                if let Some(tok) = runningToken {
                    tok.cancel();
                }
                let local = map.get_mut(reqId);
                let isMusic = match local {
                    Some(task) => {
                        if !isRunning && matches!(task.state.as_str(), "running" | "queued") {
                            let uncertain = task.state == "running" || task.upstreamTaskId.is_some();
                            task.state = if uncertain { "unknown" } else { "cancelled" }.into();
                            task.result = Some(envelopeError(
                                499,
                                if uncertain {
                                    "任务已停止跟踪，结果待确认，请勿重复提交"
                                } else {
                                    "任务已取消"
                                },
                            ));
                            task.updatedAt = nowMillis();
                        }
                        task.kind.as_deref() == Some("music")
                    }
                    None => true,
                };
                if isMusic {
                    musicToStop.push(reqId.clone());
                }
            }
        }
        for reqId in musicToStop {
            let d = dir.clone();
            let _ = self.writeBlocking(move || {
                updateMusicRecordSync(&d, &reqId, "stopped", None)
            })
            .await;
        }
        self.saveWorkspace(&dir).await
    }

    /// 对应 `listDesktopMediaTasks`。
    pub async fn listTasks(
        &self,
        directory: &Path,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Value>, MediaFailure> {
        let dir = match canonicalDir(directory) {
            Ok(d) => d,
            Err(_) => return Ok(Vec::new()),
        };
        let dirForProj = dir.clone();
        let Ok(project) = tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirForProj))
            .await
            .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))?
        else {
            return Ok(Vec::new());
        };
        let ws = self.workspaceState(&dir).await?;
        let mapArc = &ws.tasks;
        let map = mapArc.lock().await;
        let mut items: Vec<&LocalDesktopTask> = map
            .values()
            .filter(|item| item.projectId == project.projectId)
            .collect();
        items.sort_by_key(|a| std::cmp::Reverse(a.createdAt));
        Ok(items
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|item| {
                let mut obj = Map::new();
                obj.insert("id".into(), json!(item.id));
                obj.insert("requestId".into(), json!(item.requestId));
                obj.insert("projectId".into(), json!(item.projectId));
                obj.insert("state".into(), json!(item.state));
                obj.insert("mediaType".into(), json!(item.mediaType));
                if item.kind.as_deref() == Some("music") {
                    obj.insert("kind".into(), json!("music"));
                }
                obj.insert("modelId".into(), json!(item.modelId));
                if let Some(ref p) = item.prompt {
                    obj.insert("prompt".into(), json!(p));
                }
                if let Some(ref r) = item.result {
                    obj.insert("result".into(), r.clone());
                }
                obj.insert("createdAt".into(), json!(item.createdAt));
                obj.insert("updatedAt".into(), json!(item.updatedAt));
                Value::Object(obj)
            })
            .collect())
    }
}

async fn readRefList(
    directory: &Path,
    list: Option<&Value>,
    expectedType: &'static str,
    cancel: &CancellationToken,
) -> Result<Vec<(String, String)>, MediaFailure> {
    let Some(arr) = list.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if cancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        let path = item["path"].as_str().unwrap_or_default().to_owned();
        let mime = item["mimeType"].as_str().unwrap_or_default().to_owned();
        let dir = directory.to_path_buf();
        let read = tokio::task::spawn_blocking(move || {
            readWorkspaceReference(&dir, &path, &mime, expectedType)
        })
        .await
        .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        out.push(read);
    }
    Ok(out)
}

async fn readSingleRef(
    directory: &Path,
    value: Option<&Value>,
    expectedType: &'static str,
    cancel: &CancellationToken,
) -> Result<Option<(String, String)>, MediaFailure> {
    let Some(item) = value else {
        return Ok(None);
    };
    if cancel.is_cancelled() {
        return Err(MediaFailure::new(499, "任务已取消"));
    }
    let path = item["path"].as_str().unwrap_or_default().to_owned();
    let mime = item["mimeType"].as_str().unwrap_or_default().to_owned();
    let dir = directory.to_path_buf();
    let read = tokio::task::spawn_blocking(move || {
        readWorkspaceReference(&dir, &path, &mime, expectedType)
    })
    .await
    .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
    Ok(Some(read))
}

async fn readImageRefs(
    directory: &Path,
    req: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<(Vec<(String, String)>, Option<(String, String)>), MediaFailure> {
    let images = readRefList(directory, req.get("images"), "image", cancel).await?;
    let mask = readSingleRef(directory, req.get("mask"), "image", cancel).await?;
    Ok((images, mask))
}

async fn readAudioRefs(
    directory: &Path,
    req: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<(Vec<(String, String)>, Vec<(String, String)>), MediaFailure> {
    let images = readRefList(directory, req.get("images"), "image", cancel).await?;
    let audios = readRefList(directory, req.get("audios"), "audio", cancel).await?;
    Ok((images, audios))
}

fn toVideoInput((b64, mime): (String, String)) -> VideoMediaInput {
    VideoMediaInput {
        kind: VideoInputKind::Base64,
        mimeType: mime,
        dataOrUrl: b64,
    }
}

async fn readVideoRefs(
    directory: &Path,
    req: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<CompatVideoRequest, MediaFailure> {
    let firstFrame = readSingleRef(directory, req.get("firstFrame"), "image", cancel)
        .await?
        .map(toVideoInput);
    let lastFrame = readSingleRef(directory, req.get("lastFrame"), "image", cancel)
        .await?
        .map(toVideoInput);
    let images = readRefList(directory, req.get("images"), "image", cancel)
        .await?
        .into_iter()
        .map(toVideoInput)
        .collect();
    let videos = readRefList(directory, req.get("videos"), "video", cancel)
        .await?
        .into_iter()
        .map(toVideoInput)
        .collect();
    let audios = readRefList(directory, req.get("audios"), "audio", cancel)
        .await?
        .into_iter()
        .map(toVideoInput)
        .collect();
    Ok(CompatVideoRequest {
        model: req["modelId"].as_str().unwrap_or_default().to_owned(),
        prompt: req["prompt"].as_str().unwrap_or_default().to_owned(),
        firstFrame,
        lastFrame,
        images,
        videos,
        audios,
        ratio: req.get("ratio").and_then(Value::as_str).map(str::to_owned),
        resolution: req
            .get("resolution")
            .and_then(Value::as_str)
            .map(str::to_owned),
        duration: req.get("duration").and_then(Value::as_f64),
        generateAudio: req.get("generateAudio").and_then(Value::as_bool),
        watermark: None,
        mode: req.get("mode").cloned(),
    })
}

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
use super::{
    compat::{
        CompatBackend, CompatTransport, MusicOutcome, MusicRecoverId, ReportTaskFn,
        assertCompatAudioRequest, assertCompatImageRequest, assertCompatMusicRequest,
        assertCompatVideoRequest, executeCompatAudio, executeCompatImage, executeCompatMusic,
        executeCompatVideo, recoverCompatAudio, recoverCompatMusic, recoverCompatVideo,
    },
    musicCatalog::{resolveMusicVariant, validateMusicInput},
    storage::{
        AssetFetcher, MediaFailure, RawMediaAsset, WorkspaceOutput, decodeMediaAsset,
        fetchPublicHttpsAsset, maxMediaSize, readWorkspaceReference, resolveSafePath,
        writeAtomicFile,
    },
    validation::{
        buildCustomMediaModelEntry, estimateMediaPrice, hasMediaModelPrice, isValidUuid,
        resolveModelVendor,
    },
    videoChannels::{CompatVideoRequest, VideoInputKind, VideoMediaInput},
};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountSnapshot, GatewayModelsResult},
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
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const autoRecoveryCooldown: Duration = Duration::from_secs(30);

/// 移动端前台服务保活回调；桌面端不安装，保持原路径无额外开销。
pub trait BackgroundActivityHost: Send + Sync {
    fn acquire(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(), crate::turn::TurnError>> + Send + '_>,
    >;
    fn changed(&self);
}

#[derive(Default)]
pub struct BackgroundActivity {
    host: parking_lot::RwLock<Option<std::sync::Weak<dyn BackgroundActivityHost>>>,
    pendingRequests: AtomicUsize,
}

impl BackgroundActivity {
    /// MobileHost 持有保活回调，回调本身持有媒体引擎，反向引用只在本次调用时升级。
    pub fn setHost(&self, host: Arc<dyn BackgroundActivityHost>) {
        *self.host.write() = Some(Arc::downgrade(&host));
    }

    pub fn notifyChanged(&self) {
        let host = self.host.read().as_ref().and_then(std::sync::Weak::upgrade);
        if let Some(h) = host {
            h.changed();
        }
    }

    pub fn pendingCount(&self) -> usize {
        self.pendingRequests.load(Ordering::Acquire)
    }

    pub async fn enter(
        self: &Arc<Self>,
    ) -> Result<BackgroundActivityGuard, crate::turn::TurnError> {
        let host = self.host.read().as_ref()
            .map(|host| host.upgrade().ok_or_else(crate::turn::shutdown::Shutdown::error))
            .transpose()?;
        let tracked = host.is_some();
        let guard = BackgroundActivityGuard {
            activity: Arc::clone(self),
            tracked,
        };
        if let Some(ref h) = host {
            self.pendingRequests.fetch_add(1, Ordering::AcqRel);
            h.changed();
            h.acquire().await?;
        }
        Ok(guard)
    }
}

pub struct BackgroundActivityGuard {
    activity: Arc<BackgroundActivity>,
    tracked: bool,
}

impl Drop for BackgroundActivityGuard {
    fn drop(&mut self) {
        if self.tracked {
            self.activity.pendingRequests.fetch_sub(1, Ordering::AcqRel);
            self.activity.notifyChanged();
        }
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
    armed: bool,
}

impl ActiveReservation {
    fn token(&self) -> CancellationToken {
        self.token.clone()
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for ActiveReservation {
    fn drop(&mut self) {
        if self.armed {
            self.engine
                .releaseActive(&self.dir, &self.requestId, self.id);
        }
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
    let origin = match obj.get("origin").and_then(Value::as_str) {
        Some("cloud") => "cloud".to_owned(),
        Some("desktop") => "desktop".to_owned(),
        _ => return Err(MediaFailure::conflict("项目清单无效，不能进行生产")),
    };
    let boundSiteId = match obj.get("siteId") {
        Some(Value::Null) => None,
        Some(Value::String(s)) => {
            Some(parseTenantStr(s).ok_or_else(|| MediaFailure::conflict("项目清单无效，不能进行生产"))?)
        }
        _ => return Err(MediaFailure::conflict("项目清单无效，不能进行生产")),
    };
    let userId = match obj.get("userId") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if isValidUuid(s) => Some(s.clone()),
        _ => return Err(MediaFailure::conflict("项目清单无效，不能进行生产")),
    };
    if boundSiteId.is_none() != userId.is_none() {
        return Err(MediaFailure::conflict("项目清单无效，不能进行生产"));
    }
    Ok(DesktopProjectInfo {
        projectId,
        origin,
        siteId: boundSiteId.unwrap_or(Tenant::Coda),
        boundSiteId,
        userId,
    })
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
        let mut entry = Map::new();
        entry.insert("providerLabel".into(), json!(formatProviderLabel(Some(meta))));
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

fn upstreamCustomModel(mut model: Value, upstreamModelId: &str) -> Value {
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
        Arc::new(Self {
            account,
            providers,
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

    pub fn countActiveTasks(&self) -> usize {
        self.activeTasks.lock().len()
    }

    pub fn countBackgroundActivity(&self) -> usize {
        self.background.pendingCount() + self.countActiveTasks()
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
                    &p.id, &p.name, &m.id, &m.label, kind,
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
        let entry = buildCustomMediaModelEntry(&p.id, &p.name, &m.id, &m.label, mediaType);
        Some((p.id, upstream, entry))
    }

    async fn mediaCatalog(
        &self,
        _project: Option<&DesktopProjectInfo>,
        _siteId: Option<Tenant>,
        allowCustom: bool,
        _fresh: bool,
    ) -> (Vec<Value>, Option<MediaFailure>) {
        // ACT: Rust 网关 MVP 仅开放文本模型，图片、视频、语音与音乐接口待第二期补齐；
        // 暂不列出线上账号网关媒体模型，避免页面展示后点击触发 404/503，本机离线自定义供应商照常可用。
        let custom = if allowCustom {
            self.listCustomMediaModels().await
        } else {
            Vec::new()
        };
        (custom, None)
    }

    /// 供 `/api/ai/media/models` 与插件 `media.listModels` 共用。
    pub async fn listMediaModels(
        &self,
        project: Option<&DesktopProjectInfo>,
        siteId: Option<Tenant>,
        allowCustom: bool,
        fresh: bool,
    ) -> Vec<Value> {
        let (models, _) = self.mediaCatalog(project, siteId, allowCustom, fresh).await;
        models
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
        let models = self
            .listMediaModels(None, Some(targetSite), allowCustom, false)
            .await;
        let modelId = req.get("modelId").and_then(Value::as_str).unwrap_or_default();
        let model = models
            .iter()
            .find(|item| item["modelId"].as_str() == Some(modelId) && item["type"].as_str() == Some(mediaType));
        let (duration, resolution) = if mediaType == "video" {
            (
                req.get("duration").and_then(Value::as_f64),
                req.get("resolution").and_then(Value::as_str),
            )
        } else {
            (None, None)
        };
        estimateMediaPrice(model.and_then(|m| m.get("pricing")), duration, resolution)
    }

    async fn projectSession(
        &self,
        project: &DesktopProjectInfo,
    ) -> Result<Option<DesktopAccountSnapshot>, MediaFailure> {
        let Some(authority) = &self.account else {
            return Ok(None);
        };
        let targetTenant = (project.origin == "cloud").then_some(project.siteId);
        let current = authority.currentAccount().await.map_err(|e| {
            MediaFailure::new(
                e.status(),
                if e.status() >= 500 {
                    "服务暂时不可用，请稍后再试"
                } else {
                    e.message()
                },
            )
        })?;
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
        _project: &DesktopProjectInfo,
        modelId: &str,
        mediaType: &str,
        allowCustom: bool,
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
            return Ok((upstreamCustomModel(model, &upstream), Some(providerId), None));
        }
        // ACT: Rust 网关 MVP 仅开放文本模型，线上账号的媒体生成待第二期开放。
        Err(MediaFailure::new(
            501,
            "当前线上账号暂未开放图片、视频、语音与音乐生成，可前往「设置 → 模型供应商」添加离线自定义供应商使用",
        ))
    }

    fn reserveActive(
        self: &Arc<Self>,
        dir: &Path,
        requestId: &str,
        parentCancel: Option<&CancellationToken>,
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
            let token = match parentCancel {
                Some(parent) => parent.child_token(),
                None => CancellationToken::new(),
            };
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
                armed: true,
            }
        };
        self.background.notifyChanged();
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
        let removed = {
            let mut guard = self.activeTasks.lock();
            if guard.get(&key).is_some_and(|t| t.id == expectedId) {
                guard.remove(&key).is_some()
            } else {
                false
            }
        };
        if removed {
            self.background.notifyChanged();
        }
    }

    fn spawnTaskExecution(
        self: &Arc<Self>,
        directory: PathBuf,
        project: DesktopProjectInfo,
        requestId: String,
        recovery: bool,
        allowCustom: bool,
        mut reservation: ActiveReservation,
    ) {
        let engine = Arc::clone(self);
        let cancel = reservation.token();
        // 把预留所有权移入后台任务：后台任务结束或被 abort 时由 Drop 自动释放。
        let bgReservation = ActiveReservation {
            engine: Arc::clone(self),
            dir: reservation.dir.clone(),
            requestId: reservation.requestId.clone(),
            id: reservation.id,
            token: cancel.clone(),
            armed: true,
        };
        reservation.disarm();
        tokio::spawn(async move {
            let _reservationGuard = bgReservation;
            if engine.stopped.is_cancelled() {
                return;
            }
            let bgGuard = match engine.background.enter().await {
                Ok(guard) => Some(guard),
                Err(err) => {
                    let _ = engine
                        .finalizeTaskOutcome(
                            &directory,
                            &requestId,
                            Err(MediaFailure::unavailable(err.message)),
                            &cancel,
                        )
                        .await;
                    return;
                }
            };
            let outcome = engine
                .runLocalTask(&directory, &project, &requestId, recovery, allowCustom, &cancel)
                .await;
            let _ = engine
                .finalizeTaskOutcome(&directory, &requestId, outcome, &cancel)
                .await;
            drop(bgGuard);
        });
    }

    async fn finalizeTaskOutcome(
        &self,
        directory: &Path,
        requestId: &str,
        outcome: Result<(Value, bool), MediaFailure>,
        cancel: &CancellationToken,
    ) -> Result<(), MediaFailure> {
        // 宿主关闭不是用户撤销，保留最近的队列/上游记录，下次只按原标识查询结果。
        if self.stopped.is_cancelled() {
            return Ok(());
        }
        let ws = self.workspaceState(directory).await?;
        let isMusic;
        let hasUpstream;
        {
            let mut map = ws.tasks.lock().await;
            let Some(task) = map.get_mut(requestId) else {
                return Ok(());
            };
            isMusic = task.kind.as_deref() == Some("music");
            hasUpstream = task.upstreamTaskId.is_some();
            match &outcome {
                Ok((payload, _)) => {
                    task.state = "succeeded".into();
                    task.result = Some(envelopeSuccess(payload.clone()));
                    task.updatedAt = nowMillis();
                }
                Err(err) => {
                    if cancel.is_cancelled() {
                        task.state = "unknown".into();
                        task.result = Some(envelopeError(
                            499,
                            "任务已取消，结果待确认，请勿重复提交",
                        ));
                    } else {
                        let rejected = err.isRejected();
                        task.state = if rejected { "failed" } else { "unknown" }.into();
                        task.result = Some(envelopeError(err.status, err.clientMessage()));
                    }
                    task.updatedAt = nowMillis();
                }
            }
        }

        if isMusic {
            let dirClone = directory.to_path_buf();
            let reqId = requestId.to_owned();
            let recordUpdate = match &outcome {
                Ok(_) => ("succeeded".to_owned(), None),
                Err(_) if cancel.is_cancelled() => ("stopped".to_owned(), None),
                Err(err) => {
                    let rejected = err.isRejected();
                    if rejected && !hasUpstream {
                        (
                            "failed".to_owned(),
                            Some((err.status, err.clientMessage().to_owned())),
                        )
                    } else if rejected {
                        ("failed".to_owned(), None)
                    } else {
                        ("unknown".to_owned(), None)
                    }
                }
            };
            let _ = self.writeBlocking(move || {
                updateMusicRecordSync(&dirClone, &reqId, &recordUpdate.0, recordUpdate.1)
            })
            .await;
        }

        if self.saveWorkspace(directory).await.is_err() {
            let mut map = ws.tasks.lock().await;
            if let Some(task) = map.get_mut(requestId) {
                task.state = "unknown".into();
                task.result = Some(envelopeError(
                    503,
                    "任务结果保存失败，结果待确认，请勿重复提交",
                ));
            }
        }
        Ok(())
    }

    async fn runLocalTask(
        self: &Arc<Self>,
        directory: &Path,
        project: &DesktopProjectInfo,
        requestId: &str,
        recovery: bool,
        allowCustom: bool,
        cancel: &CancellationToken,
    ) -> Result<(Value, bool), MediaFailure> {
        if cancel.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        let ws = self.workspaceState(directory).await?;
        let taskSnapshot = {
            let map = ws.tasks.lock().await;
            map.get(requestId)
                .cloned()
                .ok_or_else(|| MediaFailure::new(404, "任务不存在"))?
        };
        let rawModel = taskSnapshot
            .model
            .clone()
            .ok_or_else(|| MediaFailure::conflict("任务缺少模型信息"))?;
        let rawRequest = taskSnapshot
            .request
            .clone()
            .ok_or_else(|| MediaFailure::conflict("任务缺少请求信息"))?;
        let customProviderId = taskSnapshot.customProviderId.clone().or_else(|| {
            rawModel["customProviderId"]
                .as_str()
                .map(str::to_owned)
        });
        let useCustom = customProviderId.is_some();
        if useCustom && !allowCustom {
            return Err(
                MediaFailure::forbidden("接力连接仅可使用当前登录账号有权限的模型").terminal(),
            );
        }

        let (runModel, runRequest, backend, onlineSnapshot) = if let Some(ref providerId) = customProviderId {
            let Some((_, upstreamId, customModel)) = self
                .resolveCustomMediaModel(&taskSnapshot.modelId, &taskSnapshot.mediaType, Some(providerId))
                .await
            else {
                return Err(
                    MediaFailure::conflict("原自定义供应商已停用或模型已移除，无法执行该媒体任务")
                        .terminal(),
                );
            };
            if recovery && taskSnapshot.upstreamTaskId.is_none() {
                return Err(MediaFailure::conflict(
                    "自定义供应商异步任务未记录上游任务标识，结果待确认，请勿重复提交",
                ));
            }
            (
                upstreamCustomModel(customModel, &upstreamId),
                upstreamRequest(rawRequest, &upstreamId),
                CompatBackend::Custom {
                    providers: Arc::clone(&self.providers),
                    providerId: providerId.clone(),
                },
                None,
            )
        } else {
            let session = self
                .projectSession(project)
                .await?
                .ok_or_else(|| MediaFailure::new(401, "尚未登录账号"))?;
            let expectedUser = taskSnapshot.userId.as_deref().or(project.userId.as_deref());
            if expectedUser.is_none()
                || taskSnapshot.projectId != project.projectId
                || taskSnapshot.siteId != session.tenant.asStr()
                || expectedUser != Some(session.userId.as_str())
            {
                return Err(MediaFailure::conflict("该任务由其他账号提交，请切回原账号后查询"));
            }
            let authority = self
                .account
                .clone()
                .ok_or_else(|| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))?;
            (
                rawModel,
                rawRequest,
                CompatBackend::Online {
                    account: authority,
                    snapshot: session.clone(),
                },
                Some(session),
            )
        };

        let mut currentUpstreamTaskId = taskSnapshot.upstreamTaskId.clone();

        // 在线视频恢复（尚未记录 upstreamTaskId 时向网关查询 requestId 绑定）
        if !useCustom
            && recovery
            && taskSnapshot.mediaType == "video"
            && currentUpstreamTaskId.is_none()
        {
            if taskSnapshot.kind.as_deref() == Some("music")
                || runRequest.get("kind").is_some()
                || runRequest["modelId"].as_str() != Some(taskSnapshot.modelId.as_str())
                || runModel["modelId"].as_str() != Some(taskSnapshot.modelId.as_str())
                || runModel["type"].as_str() != Some("video")
            {
                return Err(MediaFailure::conflict("原视频任务记录不匹配"));
            }
            let authority = self
                .account
                .as_ref()
                .ok_or_else(|| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))?;
            let snap = onlineSnapshot.as_ref().expect("online snapshot");
            authority.assertAccountSnapshot(snap).await.map_err(|_| {
                MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
            })?;
            let found = authority
                .gatewayVideoRequest(&taskSnapshot.requestId, &taskSnapshot.modelId, Some(snap.tenant))
                .await
                .map_err(|err| {
                    let mut f = MediaFailure::new(
                        err.status(),
                        if err.status() >= 500 {
                            "服务暂时不可用，请稍后再试"
                        } else {
                            err.message()
                        },
                    );
                    if err.upstreamTerminal() {
                        f.upstreamTerminal = true;
                    }
                    f
                })?;
            if cancel.is_cancelled() {
                return Err(MediaFailure::new(499, "任务已取消"));
            }
            authority.assertAccountSnapshot(snap).await.map_err(|_| {
                MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
            })?;
            let dirClone = directory.to_path_buf();
            let refreshedProj =
                tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirClone))
                    .await
                    .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
            if refreshedProj.origin == "cloud"
                && (refreshedProj.siteId.asStr() != taskSnapshot.siteId
                    || refreshedProj.userId.as_deref() != Some(snap.userId.as_str()))
            {
                return Err(MediaFailure::conflict("工程绑定的账号已切换，请切回原账号"));
            }
            let Some(tid) = found else {
                return Err(MediaFailure::conflict(
                    "原视频任务是否已创建尚未确认，请勿重复提交",
                ));
            };
            currentUpstreamTaskId = Some(tid.clone());
            {
                let mut map = ws.tasks.lock().await;
                if let Some(t) = map.get_mut(requestId) {
                    t.upstreamTaskId = Some(tid);
                    t.updatedAt = nowMillis();
                }
            }
            self.saveWorkspace(directory).await?;
        }

        let sharedUpstream = Arc::new(Mutex::new(currentUpstreamTaskId.clone()));
        let reportEngine = Arc::clone(self);
        let reportDir = directory.to_path_buf();
        let reportReqId = requestId.to_owned();
        let reportUpstream = Arc::clone(&sharedUpstream);
        let reportWorkspace = ws.clone();
        let reportTask: ReportTaskFn = Arc::new(move |tid: String| {
            // 收到上游标识时即登记本地提交。等待同工作区前一笔落盘不丢失此次标识。
            let permit = reportEngine.writePermit();
            let ws = reportWorkspace.clone();
            let dir = reportDir.clone();
            let rid = reportReqId.clone();
            let up = Arc::clone(&reportUpstream);
            Box::pin(async move {
                let permit = permit?;
                *up.lock() = Some(tid.clone());
                {
                    let mut map = ws.tasks.lock().await;
                    if let Some(t) = map.get_mut(&rid) {
                        t.upstreamTaskId = Some(tid);
                        t.updatedAt = nowMillis();
                    }
                }
                Self::saveSnapshot(dir, ws, permit).await
            })
        });

        let endpointStyle = if useCustom {
            Some("auto")
        } else {
            Some("unified")
        };
        let transport = CompatTransport {
            backend,
            requestId: requestId.to_owned(),
            cancel: cancel.clone(),
            reportTask: Some(reportTask),
            outputSizeLimit: maxMediaSize,
        };

        let vendor = resolveModelVendor(
            runModel["modelId"].as_str().unwrap_or_default(),
            &taskSnapshot.mediaType,
            runModel["protocol"].as_str(),
            runModel["vendor"].as_str(),
        );
        let isMusicTask = taskSnapshot.kind.as_deref() == Some("music")
            || (taskSnapshot.mediaType == "audio"
                && vendor != "seedAudio"
                && runModel["protocol"].as_str() == Some("newApiMusicAsync"));
        let accountOpt = self.account.clone();
        let snapOpt = onlineSnapshot.clone();
        let mediaTypeStr = taskSnapshot.mediaType.clone();
        let reqIdOwned = requestId.to_owned();
        let cancelClone = cancel.clone();
        let upForFetch = Arc::clone(&sharedUpstream);

        let fetcher: AssetFetcher<'_> = Box::new(move |rawUrl: &str, maxBytes: usize| {
            let urlStr = rawUrl.to_owned();
            let account = accountOpt.clone();
            let snap = snapOpt.clone();
            let mType = mediaTypeStr.clone();
            let rid = reqIdOwned.clone();
            let c = cancelClone.clone();
            let up = Arc::clone(&upForFetch);
            Box::pin(async move {
                let isAsync = !useCustom
                    && (isMusicTask
                        || mType == "video"
                        || (mType == "audio" && vendor == "seedAudio" && up.lock().is_some()));
                if !isAsync {
                    if let (Some(acc), Some(s)) = (&account, &snap) {
                        acc.assertAccountSnapshot(s).await.map_err(|_| {
                            MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
                        })?;
                    }
                    let res = fetchPublicHttpsAsset(&urlStr, maxBytes, &c).await?;
                    if let (Some(acc), Some(s)) = (&account, &snap) {
                        acc.assertAccountSnapshot(s).await.map_err(|_| {
                            MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
                        })?;
                    }
                    return Ok(res);
                }
                let Some(acc) = &account else {
                    return Err(MediaFailure::unavailable("服务暂时不可用，请稍后再试"));
                };
                let Some(s) = &snap else {
                    return Err(MediaFailure::new(401, "尚未登录账号"));
                };
                acc.assertAccountSnapshot(s).await.map_err(|_| {
                    MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
                })?;
                let policy = acc
                    .gatewayDownloadPolicy(&rid, Some(s.tenant))
                    .await
                    .map_err(|e| {
                        MediaFailure::new(
                            e.status(),
                            if e.status() >= 500 {
                                "服务暂时不可用，请稍后再试"
                            } else {
                                e.message()
                            },
                        )
                    })?;
                let expectedType = if isMusicTask { "music" } else { mType.as_str() };
                let recordedUpstream = up.lock().clone();
                if policy.mediaType != expectedType
                    || recordedUpstream.as_deref() != Some(policy.taskId.as_str())
                {
                    return Err(MediaFailure::badGateway("生成素材下载策略与任务不匹配"));
                }
                acc.assertAccountSnapshot(s).await.map_err(|_| {
                    MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
                })?;
                let parsedUrl = url::Url::parse(&urlStr)
                    .map_err(|_| MediaFailure::bad("生成结果必须使用 HTTPS 地址"))?;
                let urlOrigin = parsedUrl.origin().ascii_serialization();
                if !policy.origins.iter().any(|o| o == &urlOrigin) {
                    return Err(MediaFailure::forbidden(
                        "生成素材下载来源未获允许，请联系管理员",
                    ));
                }
                let host = parsedUrl.host_str().unwrap_or("unknown").to_owned();
                let res = fetchPublicHttpsAsset(&urlStr, maxBytes, &c)
                    .await
                    .map_err(|err| {
                        if err.status == 409 {
                            return err;
                        }
                        let st = if err.status == 403 { 403 } else { 503 };
                        MediaFailure::new(
                            st,
                            format!(
                                "生成素材下载失败（{host}：{}），请检查网络后查询原任务",
                                err.message
                            ),
                        )
                    })?;
                acc.assertAccountSnapshot(s).await.map_err(|_| {
                    MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
                })?;
                Ok(res)
            })
        });

        // 音乐分支
        if runRequest.get("kind").and_then(Value::as_str) == Some("music") {
            let outcome = if recovery {
                let id = match currentUpstreamTaskId.as_deref() {
                    Some(tid) => MusicRecoverId::TaskId(tid),
                    None => MusicRecoverId::RequestId(requestId),
                };
                recoverCompatMusic(&transport, &runModel, id, endpointStyle).await?
            } else {
                executeCompatMusic(
                    &transport,
                    &runModel,
                    requestId,
                    &runRequest["input"],
                    endpointStyle,
                )
                .await?
            };
            let op = runRequest["input"]["op"].as_str().unwrap_or_default();
            if matches!(op, "lyrics" | "boost_style") {
                return match outcome {
                    MusicOutcome::Text { operation, versions } if operation == op => Ok((
                        json!({ "kind": "text", "operation": operation, "versions": versions }),
                        true,
                    )),
                    _ => Err(MediaFailure::bad("音乐任务返回了错误的结果类型")),
                };
            }
            let MusicOutcome::Media { assets } = outcome else {
                return Err(MediaFailure::bad("音乐任务返回了错误的结果类型"));
            };
            if assets.is_empty() {
                return Err(MediaFailure::bad("模型服务未返回生成结果"));
            }
            let saved = self
                .downloadAndSaveAssets(
                    directory,
                    project,
                    &assets,
                    None,
                    &fetcher,
                    cancel,
                    !useCustom,
                    onlineSnapshot.as_ref(),
                )
                .await?;
            return Ok((json!({ "kind": "media", "assets": saved }), true));
        }

        // 普通图片 / 视频 / 语音分支
        let rawAssets = match taskSnapshot.mediaType.as_str() {
            "image" => {
                let reqMap = runRequest
                    .as_object()
                    .ok_or_else(|| MediaFailure::bad("图片请求无效"))?;
                let (images, mask) =
                    readImageRefs(directory, reqMap, cancel).await?;
                executeCompatImage(&transport, &runModel, reqMap, &images, mask.as_ref()).await?
            }
            "video" => {
                if recovery {
                    let tid = currentUpstreamTaskId
                        .as_deref()
                        .ok_or_else(|| MediaFailure::conflict("原视频任务标识缺失"))?;
                    recoverCompatVideo(&transport, &runModel, tid, endpointStyle).await?
                } else {
                    let reqMap = runRequest
                        .as_object()
                        .ok_or_else(|| MediaFailure::bad("视频请求无效"))?;
                    let compatReq = readVideoRefs(directory, reqMap, cancel).await?;
                    executeCompatVideo(&transport, &runModel, reqMap, &compatReq, endpointStyle)
                        .await?
                }
            }
            "audio" => {
                if recovery {
                    let tid = currentUpstreamTaskId
                        .as_deref()
                        .ok_or_else(|| MediaFailure::conflict("原音频任务标识缺失"))?;
                    recoverCompatAudio(&transport, &runModel, tid, endpointStyle).await?
                } else {
                    let reqMap = runRequest
                        .as_object()
                        .ok_or_else(|| MediaFailure::bad("音频请求无效"))?;
                    let (images, audios) = readAudioRefs(directory, reqMap, cancel).await?;
                    executeCompatAudio(&transport, &runModel, reqMap, &images, &audios, endpointStyle)
                        .await?
                }
            }
            _ => return Err(MediaFailure::bad("不支持的媒体类型")),
        };

        if rawAssets.is_empty() {
            return Err(MediaFailure::bad("模型服务未返回生成结果"));
        }
        let checkAccount = !useCustom
            && (taskSnapshot.mediaType == "video"
                || (taskSnapshot.mediaType == "audio"
                    && vendor == "seedAudio"
                    && sharedUpstream.lock().is_some()));
        let saved = self
            .downloadAndSaveAssets(
                directory,
                project,
                &rawAssets,
                Some(&taskSnapshot.mediaType),
                &fetcher,
                cancel,
                checkAccount,
                onlineSnapshot.as_ref(),
            )
            .await?;
        Ok((Value::Array(saved), false))
    }

    #[allow(clippy::too_many_arguments)]
    async fn downloadAndSaveAssets(
        &self,
        directory: &Path,
        project: &DesktopProjectInfo,
        assets: &[RawMediaAsset],
        fixedMediaType: Option<&str>,
        fetcher: &AssetFetcher<'_>,
        cancel: &CancellationToken,
        checkSession: bool,
        onlineSnapshot: Option<&DesktopAccountSnapshot>,
    ) -> Result<Vec<Value>, MediaFailure> {
        let dirClone = directory.to_path_buf();
        let pid = project.projectId.clone();
        let cloud = project.origin == "cloud";
        let bound = project.boundSiteId.map(|t| t.asStr().to_owned());
        // 同一批素材的保存与补偿共享资格。网络等待可撤销，已经启动的磁盘保存必须等到结束。
        let batch = self.writePermit()?;
        let output = Arc::new(AsyncMutex::new(
            Self::writeAdmitted(batch.clone(), move || WorkspaceOutput::prepare(dirClone, pid, cloud, bound))
                .await?,
        ));
        let mut results = Vec::with_capacity(assets.len());
        let checkAccount = || async {
            if checkSession
                && let (Some(acc), Some(snap)) = (&self.account, onlineSnapshot)
            {
                tokio::select! {
                    biased;
                    _ = self.stopped.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    result = acc.assertAccountSnapshot(snap) => result.map_err(|_| {
                        MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询")
                    })?,
                };
            }
            Ok::<(), MediaFailure>(())
        };
        let saveStep: Result<(), MediaFailure> = async {
            for asset in assets {
                let expectedType = fixedMediaType.unwrap_or_else(|| asset.mediaType());
                let decoded = tokio::select! {
                    biased;
                    _ = self.stopped.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    result = decodeMediaAsset(asset, expectedType, maxMediaSize, fetcher) => result?,
                };
                checkAccount().await?;
                if self.stopped.is_cancelled() || cancel.is_cancelled() {
                    return Err(MediaFailure::new(499, "任务已取消"));
                }
                let outClone = Arc::clone(&output);
                let saved = Self::writeAdmitted(batch.clone(), move || {
                    let mut guard = outClone.blocking_lock();
                    guard.save(&decoded)
                })
                .await?;
                checkAccount().await?;
                let mut obj = Map::new();
                obj.insert("path".into(), json!(saved.relativePath));
                obj.insert("mimeType".into(), json!(saved.mimeType));
                obj.insert("mediaType".into(), json!(saved.mediaType));
                if let Some(musicMeta) = asset.musicMeta() {
                    obj.insert("music".into(), musicMeta.clone());
                }
                results.push(Value::Object(obj));
            }
            if self.stopped.is_cancelled() || cancel.is_cancelled() {
                return Err(MediaFailure::new(499, "任务已取消"));
            }
            Ok(())
        }
        .await;
        if let Err(err) = saveStep {
            let outClone = Arc::clone(&output);
            let _ = Self::writeAdmitted(batch, move || {
                let mut guard = outClone.blocking_lock();
                guard.rollback();
                Ok(())
            })
            .await;
            return Err(err);
        }
        Ok(results)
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
        let mut reservation = self.reserveActive(&dir, requestId, None).map_err(|_| {
            MediaFailure::conflict("请求标识正在用于媒体任务，请查询原任务")
        })?;
        let taskToken = reservation.token();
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
                self.spawnTaskExecution(
                    dir.clone(),
                    project,
                    requestId.to_owned(),
                    true,
                    allowCustom,
                    reservation,
                );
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
                .selectMediaModel(&project, &modelId, mediaType, allowCustom)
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
        self.spawnTaskExecution(
            dir.clone(),
            project,
            requestId.to_owned(),
            false,
            allowCustom,
            reservation,
        );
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
        let reservation = self.reserveActive(&dir, requestId, None).map_err(|_| {
            MediaFailure::conflict("请求标识已有媒体任务，请查询原任务")
        })?;
        let taskToken = reservation.token();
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
            .selectMediaModel(&project, &modelId, "audio", allowCustom)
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
        self.spawnTaskExecution(
            dir.clone(),
            project,
            requestId.to_owned(),
            false,
            allowCustom,
            reservation,
        );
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
                let Ok(reservation) = self.reserveActive(&dir, reqId, None) else {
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
                    self.spawnTaskExecution(
                        dir.clone(),
                        proj.clone(),
                        reqId.clone(),
                        true,
                        allowCustom,
                        reservation,
                    );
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
            let reservation = self.reserveActive(&dir, requestId, None)?;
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
            self.spawnTaskExecution(
                dir,
                project,
                requestId.to_owned(),
                true,
                allowCustom,
                reservation,
            );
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
            acc.me().await.map_err(|e| {
                MediaFailure::new(
                    e.status(),
                    if e.status() >= 500 {
                        "服务暂时不可用，请稍后再试"
                    } else {
                        e.message()
                    },
                )
            })?;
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

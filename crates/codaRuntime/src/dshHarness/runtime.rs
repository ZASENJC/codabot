//! DSH 子进程监管、HTTP RPC、`remote.mux` WebSocket 状态同步与动作分发。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    bridge::{BridgeConfig, DshModelBridge},
    env::{
        createDir0700, findInstallationsBlocking, launchArgs, makeProfileBlocking,
        stripSensitiveEnv, validateExecutable, writeFileAtomic0600,
    },
    mcpBridge::DshMcpServer,
    protocol::{
        ActiveAttemptState, DshModel, FollowedSessionState, Installation, PersistedState,
        SessionSummaryItem, WorkspaceItem, applyStreamChunkToAttempt, buildConversationView,
        buildEffectiveModelCatalog, buildRuntimePatchYaml, hydrateAttemptFromCompactStream,
        isCodaProvider, nowMillis,
    },
};
use crate::{
    executors::process::Owned,
    mcpServer::ToolSource,
    model::ModelAuthority,
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountSnapshot, sameAccountSnapshot},
    offlineProviders::OfflineProviderStore,
    oidc::Tenant,
};
use futures_util::{SinkExt, StreamExt};
use parking_lot::{Mutex as SyncMutex, RwLock};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    env, fs, io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    net::TcpStream,
    sync::{Mutex as AsyncMutex, mpsc, oneshot},
};
use tokio_tungstenite::{
    client_async,
    tungstenite::{Message as WsMessage, client::IntoClientRequest, http::HeaderValue as WsHeaderValue},
};
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

static dshUrlPattern: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"dsh web:\s+(http://127\.0\.0\.1:\d+/\?token=[A-Za-z0-9_-]+)").expect("static regex")
});
static dshOriginPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^http://127\.0\.0\.1:\d+$").expect("static regex"));
static bearerRedactPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Bearer\s+\S+").expect("static regex"));

pub struct RuntimeDeps {
    pub dataRoot: PathBuf,
    pub account: Option<Arc<DesktopAccountAuthority>>,
    pub providers: Arc<OfflineProviderStore>,
    pub modelAuthority: Option<ModelAuthority>,
    pub bridgeHomes: Vec<PathBuf>,
    pub appVersion: String,
    pub toolSource: Arc<dyn ToolSource>,
}

#[derive(Default)]
pub struct LiveSessionState {
    pub workspaceList: Vec<WorkspaceItem>,
    pub workspaceOrder: Vec<String>,
    pub archivedSessionIds: Vec<String>,
    pub pinnedSessionIds: Vec<String>,
    pub sessionSummaries: HashMap<String, SessionSummaryItem>,
    pub sessionProjections: HashMap<String, Map<String, Value>>,
    pub modelCatalogCache: Option<Value>,
    pub activeSessionFollow: Option<FollowedSessionState>,
    pub stateRevision: u64,
}

pub(super) struct RunningInstance {
    pub(super) installation: Installation,
    pub(super) currentUrl: String,
    pub(super) dshOrigin: String,
    pub(super) dshCookie: String,
    pub(super) siteId: Tenant,
    pub(super) identity: Option<DesktopAccountSnapshot>,
    bridge: DshModelBridge,
    mcp: DshMcpServer,
    muxTx: mpsc::UnboundedSender<String>,
    muxTask: tokio::task::JoinHandle<()>,
    watchTask: tokio::task::JoinHandle<()>,
    childCancel: CancellationToken,
    childTask: tokio::task::JoinHandle<()>,
}

pub struct DshRuntime {
    deps: RuntimeDeps,
    root: PathBuf,
    dshHome: PathBuf,
    stateFile: PathBuf,
    pub(super) installationsFile: PathBuf,
    httpClient: Option<reqwest::Client>,
    /// 序列化 start/stop/refresh 生命周期变更，避免并发重入或泄漏子进程。
    lifecycleOp: AsyncMutex<()>,
    /// 序列化 `runtime.patch.yml` 重写。
    overlayWriteLock: AsyncMutex<()>,
    pub(super) persisted: SyncMutex<PersistedState>,
    pub(super) customPaths: SyncMutex<Vec<String>>,
    pub(super) siteId: SyncMutex<Tenant>,
    accountError: SyncMutex<String>,
    pub(super) identityLost: AtomicBool,
    pub(super) models: Arc<RwLock<Vec<DshModel>>>,
    pub(super) live: Arc<SyncMutex<LiveSessionState>>,
    pub(super) running: AsyncMutex<Option<RunningInstance>>,
    disposed: AtomicBool,
    /// 宿主退出时置 true，不可逆，阻止在途请求在退出期间重新拉起子进程。
    closed: AtomicBool,
    generation: AtomicU64,
    lastAccountCheckMs: AtomicU64,
}

impl DshRuntime {
    pub fn new(deps: RuntimeDeps) -> Arc<Self> {
        let root = deps.dataRoot.join("deepseekHarness");
        let dshHome = root.join("home");
        let stateFile = root.join("state.json");
        let installationsFile = root.join("installations.json");
        let _ = createDir0700(&root);

        let persisted = fs::read_to_string(&stateFile)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedState>(&s).ok())
            .unwrap_or_default();
        let customPaths = fs::read_to_string(&installationsFile)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();

        let httpClient = crate::loopback::clientBuilder()
            .ok()
            .and_then(|b| b.connect_timeout(Duration::from_secs(10)).build().ok());

        Arc::new(Self {
            deps,
            root,
            dshHome,
            stateFile,
            installationsFile,
            httpClient,
            lifecycleOp: AsyncMutex::new(()),
            overlayWriteLock: AsyncMutex::new(()),
            persisted: SyncMutex::new(persisted),
            customPaths: SyncMutex::new(customPaths),
            siteId: SyncMutex::new(Tenant::Coda),
            accountError: SyncMutex::new(String::new()),
            identityLost: AtomicBool::new(false),
            models: Arc::new(RwLock::new(Vec::new())),
            live: Arc::new(SyncMutex::new(LiveSessionState::default())),
            running: AsyncMutex::new(None),
            disposed: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            lastAccountCheckMs: AtomicU64::new(0),
        })
    }

    pub fn markDisposed(&self, value: bool) {
        if !value && self.closed.load(Ordering::Acquire) {
            return;
        }
        self.disposed.store(value, Ordering::Release);
    }

    pub fn markClosed(&self) {
        self.closed.store(true, Ordering::Release);
        self.disposed.store(true, Ordering::Release);
    }

    pub(super) fn isDisposed(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.disposed.load(Ordering::Acquire)
    }

    fn httpClient(&self) -> Result<&reqwest::Client, TurnError> {
        self.httpClient.as_ref().ok_or_else(|| {
            TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "DSH 本机回环客户端不可用")
        })
    }

    pub(super) fn savePersistedPatch(
        &self,
        update: impl FnOnce(&mut PersistedState),
    ) -> Result<(), TurnError> {
        let serialized = {
            let mut guard = self.persisted.lock();
            update(&mut guard);
            serde_json::to_string_pretty(&*guard)
                .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法保存 DSH 状态"))?
        };
        writeFileAtomic0600(&self.stateFile, serialized.as_bytes())
    }

    async fn listOfflineProviderModels(&self) -> Vec<DshModel> {
        use crate::desktop::model::official;
        use coda_core::{
            model::ModelProtocol,
            offlineProviders::{OfflineModelType, OfflineProviderProtocol},
        };
        let Ok(rows) = self.deps.providers.list().await else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for p in rows.into_iter().filter(|p| p.enabled && p.id != "magpie") {
            for m in p
                .models
                .into_iter()
                .filter(|v| v.modelType == OfflineModelType::Text)
            {
                let defaults = official(&m.id);
                let wire = match p.protocol {
                    OfflineProviderProtocol::Anthropic => continue,
                    OfflineProviderProtocol::OpenaiResponses => "openai-responses",
                    OfflineProviderProtocol::OpenaiCompletions => "openai-completions",
                    OfflineProviderProtocol::Openai => match defaults.preferred {
                        Some(ModelProtocol::AnthropicMessages) => continue,
                        Some(ModelProtocol::OpenAiResponses) => "openai-responses",
                        _ => "openai-completions",
                    },
                };
                if m.streaming == Some(false) {
                    continue;
                }
                let modelId = format!("custom:{}:{}", p.id, m.id);
                let label = if m.label.is_empty() {
                    m.id.clone()
                } else {
                    m.label.clone()
                };
                let reasoningLevels = m
                    .reasoningLevels
                    .unwrap_or_else(|| {
                        defaults
                            .reasoningLevels
                            .into_iter()
                            .filter_map(|l| {
                                serde_json::to_value(l)
                                    .ok()
                                    .and_then(|v| v.as_str().map(str::to_owned))
                            })
                            .collect()
                    })
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                out.push(DshModel {
                    modelId,
                    label,
                    providerLabel: Some(p.name.clone()),
                    customProviderId: Some(p.id.clone()),
                    protocol: wire.to_owned(),
                    protocolMode: match p.protocol {
                        OfflineProviderProtocol::OpenaiCompletions => {
                            Some("openai-completions".to_owned())
                        }
                        OfflineProviderProtocol::OpenaiResponses => {
                            Some("openai-responses".to_owned())
                        }
                        _ => Some("auto".to_owned()),
                    },
                    reasoningLevels,
                    streaming: true,
                    toolCalls: m.toolCalls.unwrap_or(true),
                    contextWindow: m
                        .contextWindow
                        .or(defaults.contextWindow.map(|v| v as u64))
                        .unwrap_or(262144),
                    maxOutputTokens: m
                        .maxOutputTokens
                        .or(defaults.maxOutputTokens.map(|v| v as u64))
                        .unwrap_or(32768),
                    category: Some(p.name.clone()),
                    categoryOrder: None,
                    group: None,
                    vendor: None,
                });
            }
        }
        out
    }

    async fn loadAccountModels(&self, site: Tenant) -> (Option<DesktopAccountSnapshot>, Vec<DshModel>, String) {
        let mut sessionError = String::new();
        let snapshot = if let Some(account) = &self.deps.account {
            match account.currentAccount().await {
                Ok(view) => view.snapshot.filter(|s| s.tenant == site),
                Err(err) => {
                    if err.status() != 401 {
                        sessionError = err.message().to_owned();
                    }
                    None
                }
            }
        } else {
            None
        };
        let catalog = if let Some(authority) = &self.deps.modelAuthority {
            match authority.listTextCatalog(true, Some(site), true).await {
                Ok(list) => list
                    .iter()
                    .filter_map(DshModel::fromCatalogValue)
                    .collect::<Vec<_>>(),
                Err(err) => {
                    // 身份不匹配或权限拒绝（403/409）绝不用离线供应商兜底掩盖，原样返回错误。
                    let isIdentityOrAuthzError = matches!(
                        err.status,
                        StatusCode::FORBIDDEN | StatusCode::CONFLICT
                    ) || err.message.contains("身份");
                    if isIdentityOrAuthzError {
                        return (snapshot, Vec::new(), err.message);
                    }
                    let offline = self.listOfflineProviderModels().await;
                    if !offline.is_empty() {
                        offline
                    } else {
                        return (snapshot, Vec::new(), err.message);
                    }
                }
            }
        } else {
            self.listOfflineProviderModels().await
        };
        if let (Some(snap), Some(account)) = (&snapshot, &self.deps.account) {
            match account.currentAccount().await {
                Ok(cur) if cur.snapshot.as_ref().is_some_and(|s| sameAccountSnapshot(s, snap)) => {}
                _ => {
                    return (None, Vec::new(), "账号已切换，请重新刷新模型".to_owned());
                }
            }
        }
        let errMsg = if snapshot.is_some() || !catalog.is_empty() {
            String::new()
        } else if !sessionError.is_empty() {
            sessionError
        } else {
            "尚未登录账号".to_owned()
        };
        (snapshot, catalog, errMsg)
    }

    pub(super) fn dshProviderForModel(&self, modelId: &str) -> &'static str {
        self.models
            .read()
            .iter()
            .find(|m| m.modelId == modelId)
            .map_or("coda", DshModel::dshProvider)
    }

    pub(super) async fn dshRpc(&self, method: &str, args: Value) -> Result<Value, TurnError> {
        let (origin, cookie) = {
            let guard = self.running.lock().await;
            let Some(inst) = guard.as_ref() else {
                return Err(TurnError::bad("DSH 服务尚未就绪"));
            };
            (inst.dshOrigin.clone(), inst.dshCookie.clone())
        };
        self.dshRpcWith(&origin, &cookie, method, args).await
    }

    async fn dshRpcWith(
        &self,
        origin: &str,
        cookie: &str,
        method: &str,
        args: Value,
    ) -> Result<Value, TurnError> {
        let rpcId = Uuid::new_v4().to_string();
        let resp = self
            .httpClient()?
            .post(format!("{origin}/api/{method}"))
            .header("content-type", "application/json")
            .header("cookie", cookie)
            .header("origin", origin)
            .body(
                json!({
                    "type": "client-request",
                    "rpcId": rpcId,
                    "method": method,
                    "payload": { "args": args },
                })
                .to_string(),
            )
            .send()
            .await
            .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, format!("DSH 接口请求失败: {method}")))?;
        if !resp.status().is_success() {
            return Err(TurnError::new(
                StatusCode::BAD_GATEWAY,
                format!("DSH 接口请求失败 ({})", resp.status().as_u16()),
            ));
        }
        let bodyBytes = resp
            .bytes()
            .await
            .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH 响应读取失败"))?;
        let parsed: Value = serde_json::from_slice(&bodyBytes)
            .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH 响应格式无效"))?;
        let result = parsed.get("result").and_then(Value::as_object);
        if result.and_then(|r| r.get("ok")).and_then(Value::as_bool) != Some(true) {
            let errObj = result.and_then(|r| r.get("error")).and_then(Value::as_object);
            let msg = errObj
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .map_or_else(|| format!("DSH 调用失败: {method}"), str::to_owned);
            return Err(TurnError::bad(&msg));
        }
        Ok(result
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    pub(super) async fn sendMuxFrame(&self, frame: Value) {
        let guard = self.running.lock().await;
        if let Some(inst) = guard.as_ref() {
            let _ = inst.muxTx.send(frame.to_string());
        }
    }

    pub(super) async fn subscribeSession(&self, sessionId: &str) -> Option<Value> {
        if sessionId.is_empty() {
            return None;
        }
        {
            let live = self.live.lock();
            if let Some(ref followed) = live.activeSessionFollow
                && followed.sessionId == sessionId
                && followed.header.is_some()
            {
                return Some(buildConversationView(
                    followed,
                    live.sessionSummaries.get(sessionId),
                ));
            }
        }
        let prevStreamId = {
            let mut live = self.live.lock();
            live.activeSessionFollow.take().map(|f| f.streamId)
        };
        if let Some(oldId) = prevStreamId {
            self.sendMuxFrame(json!({ "type": "cancel", "streamId": oldId }))
                .await;
        }
        let streamId = format!("session-{}", Uuid::new_v4());
        {
            let mut live = self.live.lock();
            let projections = live
                .sessionProjections
                .get(sessionId)
                .cloned()
                .unwrap_or_default();
            live.activeSessionFollow = Some(FollowedSessionState {
                sessionId: sessionId.to_owned(),
                streamId: streamId.clone(),
                header: None,
                records: Vec::new(),
                projections,
                activeAttempt: None,
                revision: 0,
            });
        }
        self.sendMuxFrame(json!({
            "type": "open",
            "streamId": streamId,
            "endpoint": "session/follow",
            "payload": {
                "args": {
                    "request": {
                        "address": { "kind": "session", "sessionId": sessionId },
                        "assistantStream": true,
                    }
                }
            }
        }))
        .await;

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let ready = {
                let live = self.live.lock();
                match &live.activeSessionFollow {
                    Some(f) if f.streamId == streamId => f.header.is_some(),
                    _ => true,
                }
            };
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let live = self.live.lock();
        live.activeSessionFollow
            .as_ref()
            .filter(|f| f.sessionId == sessionId)
            .map(|f| buildConversationView(f, live.sessionSummaries.get(sessionId)))
    }

    pub(super) async fn buildStateSnapshot(&self) -> Value {
        let (running, version, executable, hasIdentity, siteId) = {
            let guard = self.running.lock().await;
            let fallbackSite = *self.siteId.lock();
            let fallbackExe = self
                .persisted
                .lock()
                .selectedExecutable
                .clone()
                .unwrap_or_default();
            match guard.as_ref() {
                Some(inst) => (
                    !inst.currentUrl.is_empty(),
                    inst.installation.version.clone(),
                    inst.installation.executable.clone(),
                    inst.identity.is_some(),
                    inst.siteId,
                ),
                None => (false, String::new(), fallbackExe, false, fallbackSite),
            }
        };
        let models = self.models.read().clone();
        let accountError = self.accountError.lock().clone();
        let identityLost = self.identityLost.load(Ordering::Acquire);
        let live = self.live.lock();

        let archivedSet: HashSet<&str> = live
            .archivedSessionIds
            .iter()
            .map(String::as_str)
            .collect();
        let pinnedSet: HashSet<&str> = live.pinnedSessionIds.iter().map(String::as_str).collect();
        let mut allSessions: Vec<SessionSummaryItem> = live
            .sessionSummaries
            .values()
            .filter(|s| s.origin.as_deref() != Some("subagent"))
            .cloned()
            .collect();
        allSessions.sort_by(|a, b| {
            let ap = u8::from(pinnedSet.contains(a.sessionId.as_str()));
            let bp = u8::from(pinnedSet.contains(b.sessionId.as_str()));
            bp.cmp(&ap).then_with(|| b.updatedAt.cmp(&a.updatedAt))
        });

        let activeView = live
            .activeSessionFollow
            .as_ref()
            .map(|f| buildConversationView(f, live.sessionSummaries.get(&f.sessionId)));

        let effectiveCatalog = buildEffectiveModelCatalog(
            &models,
            hasIdentity,
            siteId,
            live.modelCatalogCache.as_ref(),
        );

        let workspaces: Vec<Value> = live
            .workspaceList
            .iter()
            .map(|w| {
                let mut sessions: Vec<SessionSummaryItem> = w
                    .sessionIds
                    .iter()
                    .filter_map(|id| live.sessionSummaries.get(id))
                    .filter(|s| {
                        s.origin.as_deref() != Some("subagent")
                            && !archivedSet.contains(s.sessionId.as_str())
                    })
                    .cloned()
                    .collect();
                sessions.sort_by(|a, b| {
                    let ap = u8::from(pinnedSet.contains(a.sessionId.as_str()));
                    let bp = u8::from(pinnedSet.contains(b.sessionId.as_str()));
                    bp.cmp(&ap).then_with(|| b.updatedAt.cmp(&a.updatedAt))
                });
                let mut wsVal = serde_json::to_value(w).unwrap_or_else(|_| json!({}));
                if let Some(obj) = wsVal.as_object_mut() {
                    obj.insert("sessions".into(), json!(sessions));
                }
                wsVal
            })
            .collect();

        let visibleSessions: Vec<&SessionSummaryItem> = allSessions
            .iter()
            .filter(|s| !archivedSet.contains(s.sessionId.as_str()))
            .collect();
        let archivedSessions: Vec<&SessionSummaryItem> = allSessions
            .iter()
            .filter(|s| archivedSet.contains(s.sessionId.as_str()))
            .collect();

        json!({
            "running": running,
            "version": version,
            "executable": executable,
            "siteId": siteId.asStr(),
            "accountModels": models.len(),
            "accountError": accountError,
            "identityLost": identityLost,
            "revision": live.stateRevision,
            "workspaces": workspaces,
            "sessions": visibleSessions,
            "archivedSessions": archivedSessions,
            "archivedSessionIds": live.archivedSessionIds,
            "pinnedSessionIds": live.pinnedSessionIds,
            "modelCatalog": effectiveCatalog,
            "activeSession": activeView,
        })
    }

    pub(super) async fn inspectEnvironment(&self) -> Result<Value, TurnError> {
        let custom = self.customPaths.lock().clone();
        let (compatible, incompatible) = tokio::task::spawn_blocking(move || findInstallationsBlocking(&custom))
            .await
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "环境检测任务中止"))?;
        let savedSelected = self.persisted.lock().selectedExecutable.clone();
        let mut selected = savedSelected
            .as_deref()
            .and_then(|s| compatible.iter().find(|item| item.executable == s))
            .cloned();
        if selected.is_none()
            && let Some(first) = compatible.first().cloned()
        {
            if savedSelected.as_deref() != Some(first.executable.as_str()) {
                let exe = first.executable.clone();
                let _ = self.savePersistedPatch(|p| p.selectedExecutable = Some(exe));
            }
            selected = Some(first);
        }
        let firstOpenAck = self
            .persisted
            .lock()
            .firstOpenAcknowledged
            .unwrap_or(false);
        let (running, runVersion, runExe) = {
            let guard = self.running.lock().await;
            match guard.as_ref() {
                Some(inst) => (
                    !inst.currentUrl.is_empty(),
                    Some(inst.installation.version.clone()),
                    Some(inst.installation.executable.clone()),
                ),
                None => (false, None, None),
            }
        };
        let unsupportedVersion = if selected.is_none() {
            incompatible
                .first()
                .map(|i| i.version.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let version = runVersion
            .or_else(|| selected.as_ref().map(|s| s.version.clone()))
            .unwrap_or_default();
        let executable = runExe
            .or_else(|| selected.as_ref().map(|s| s.executable.clone()))
            .unwrap_or_default();
        Ok(json!({
            "installed": selected.is_some(),
            "selected": selected,
            "installations": compatible,
            "unsupportedVersion": unsupportedVersion,
            "firstOpen": selected.is_some() && !firstOpenAck,
            "installGuide": {
                "npm": "npm install -g @deepseek-ai/dsh",
                "pnpm": "pnpm add -g @deepseek-ai/dsh",
                "requirement": "DeepSeek Harness 0.2.x",
            },
            "running": running,
            "version": version,
            "executable": executable,
            "siteId": self.siteId.lock().asStr(),
            "accountModels": self.models.read().len(),
            "accountError": self.accountError.lock().clone(),
            "identityLost": self.identityLost.load(Ordering::Acquire),
        }))
    }

    pub async fn stop(&self) {
        let _lock = self.lifecycleOp.lock().await;
        self.stopUnlocked().await;
    }

    pub async fn stopIfEpoch(&self, epoch: u64) {
        let _lock = self.lifecycleOp.lock().await;
        if self.generation.load(Ordering::Acquire) == epoch {
            self.stopUnlocked().await;
        }
    }

    async fn stopUnlocked(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let inst = self.running.lock().await.take();
        {
            let mut live = self.live.lock();
            live.activeSessionFollow = None;
        }
        if let Some(inst) = inst {
            inst.watchTask.abort();
            inst.muxTask.abort();
            inst.childCancel.cancel();
            let _ = tokio::join!(inst.bridge.shutdown(), inst.mcp.shutdown());
            let _ = inst.childTask.await;
        }
        let dshHome = self.dshHome.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = writeFileAtomic0600(&dshHome.join("cordis.patch.yml"), b"[]\n");
            let _ = fs::remove_file(dshHome.join("runtime.patch.yml"));
        })
        .await;
    }

    pub(super) async fn ensureStarted(
        self: &Arc<Self>,
        site: Option<Tenant>,
        executable: Option<&str>,
    ) -> Result<Value, TurnError> {
        let _lock = self.lifecycleOp.lock().await;
        if self.isDisposed() {
            return Err(TurnError::bad("模块已停用"));
        }
        let fallbackSite = *self.siteId.lock();
        let targetSite = site.unwrap_or(fallbackSite);
        let alreadyMatches = {
            let guard = self.running.lock().await;
            guard.as_ref().is_some_and(|inst| {
                !inst.currentUrl.is_empty()
                    && inst.siteId == targetSite
                    && executable.is_none_or(|e| e == inst.installation.executable)
            })
        };
        if alreadyMatches {
            let needsAccountSync = {
                let guard = self.running.lock().await;
                guard.as_ref().is_some_and(|inst| inst.identity.is_none())
                    || self.models.read().is_empty()
            };
            if needsAccountSync {
                self.syncAccountIfIdleUnlocked(targetSite).await;
            }
            return Ok(self.runningReply().await);
        }
        self.startUnlocked(targetSite, executable).await
    }

    pub(super) async fn refreshUnlockedOrLock(
        self: &Arc<Self>,
        site: Option<Tenant>,
    ) -> Result<Value, TurnError> {
        let _lock = self.lifecycleOp.lock().await;
        if self.isDisposed() {
            return Err(TurnError::bad("模块已停用"));
        }
        let targetSite = site.unwrap_or_else(|| *self.siteId.lock());
        let prevSessionId = self
            .live
            .lock()
            .activeSessionFollow
            .as_ref()
            .map(|f| f.sessionId.clone());
        let executable = {
            let guard = self.running.lock().await;
            guard
                .as_ref()
                .map(|i| i.installation.executable.clone())
                .or_else(|| self.persisted.lock().selectedExecutable.clone())
        };
        self.stopUnlocked().await;
        let mut started = self
            .startUnlocked(targetSite, executable.as_deref())
            .await?;
        if let Some(sid) = prevSessionId {
            let _ = self.subscribeSession(&sid).await;
        }
        if let Some(obj) = started.as_object_mut() {
            obj.insert("state".into(), self.buildStateSnapshot().await);
        }
        Ok(started)
    }

    pub(super) async fn maybeSyncAccountOnPoll(self: &Arc<Self>, targetSite: Tenant) {
        let now = nowMillis().max(0) as u64;
        let last = self.lastAccountCheckMs.load(Ordering::Acquire);
        if now.saturating_sub(last) <= 4000 {
            return;
        }
        let Ok(_lock) = self.lifecycleOp.try_lock() else {
            return;
        };
        self.lastAccountCheckMs.store(now, Ordering::Release);
        self.syncAccountIfIdleUnlocked(targetSite).await;
    }

    async fn syncAccountIfIdleUnlocked(self: &Arc<Self>, targetSite: Tenant) {
        if self.isDisposed() {
            return;
        }
        let anyRunning = self
            .live
            .lock()
            .sessionSummaries
            .values()
            .any(|s| s.running);
        if anyRunning {
            return;
        }
        let Some(account) = &self.deps.account else {
            return;
        };
        let Ok(view) = account.currentAccount().await else {
            return;
        };
        let Some(snap) = view.snapshot.filter(|s| s.tenant == targetSite) else {
            return;
        };
        let needsRestart = {
            let guard = self.running.lock().await;
            match guard.as_ref() {
                Some(inst) => {
                    inst.siteId != targetSite
                        || !inst
                            .identity
                            .as_ref()
                            .is_some_and(|id| sameAccountSnapshot(id, &snap))
                        || self.models.read().is_empty()
                }
                None => false,
            }
        };
        if !needsRestart {
            return;
        }
        let prevSessionId = self
            .live
            .lock()
            .activeSessionFollow
            .as_ref()
            .map(|f| f.sessionId.clone());
        let executable = {
            let guard = self.running.lock().await;
            guard
                .as_ref()
                .map(|i| i.installation.executable.clone())
                .or_else(|| self.persisted.lock().selectedExecutable.clone())
        };
        self.stopUnlocked().await;
        if self
            .startUnlocked(targetSite, executable.as_deref())
            .await
            .is_ok()
            && let Some(sid) = prevSessionId
        {
            let _ = self.subscribeSession(&sid).await;
        }
    }

    async fn runningReply(&self) -> Value {
        let (url, version, executable) = {
            let guard = self.running.lock().await;
            match guard.as_ref() {
                Some(inst) => (
                    inst.currentUrl.clone(),
                    inst.installation.version.clone(),
                    inst.installation.executable.clone(),
                ),
                None => (String::new(), String::new(), String::new()),
            }
        };
        json!({
            "url": url,
            "version": version,
            "executable": executable,
            "accountModels": self.models.read().len(),
            "accountError": self.accountError.lock().clone(),
            "state": self.buildStateSnapshot().await,
        })
    }

    async fn startUnlocked(
        self: &Arc<Self>,
        targetSite: Tenant,
        requestedExecutable: Option<&str>,
    ) -> Result<Value, TurnError> {
        if self.isDisposed() {
            return Err(TurnError::bad("模块已停用"));
        }
        if self.running.lock().await.is_some() {
            self.stopUnlocked().await;
        }

        let custom = self.customPaths.lock().clone();
        let (compatible, incompatible) =
            tokio::task::spawn_blocking(move || findInstallationsBlocking(&custom))
                .await
                .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "环境检测任务中止"))?;

        let validatedReq = match requestedExecutable.map(str::trim).filter(|s| !s.is_empty()) {
            Some(path) => Some(validateExecutable(path)?),
            None => self.persisted.lock().selectedExecutable.clone(),
        };
        let mut target = validatedReq
            .as_deref()
            .and_then(|req| compatible.iter().find(|i| i.executable == req))
            .cloned();
        if target.is_none()
            && requestedExecutable
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
        {
            target = compatible.first().cloned();
        }
        let Some(installation) = target else {
            if let Some(incompat) = incompatible.first() {
                return Err(TurnError::new(
                    StatusCode::BAD_REQUEST,
                    format!("当前只支持 DSH 0.2.x，检测到 {}", incompat.version),
                ));
            }
            return Err(TurnError::bad(
                "未检测到可用的 DeepSeek Harness 程序，请先安装或手动定位",
            ));
        };

        if self.persisted.lock().selectedExecutable.as_deref()
            != Some(installation.executable.as_str())
        {
            let exe = installation.executable.clone();
            let _ = self.savePersistedPatch(|p| p.selectedExecutable = Some(exe));
        }

        let sourceHome = PathBuf::from(&installation.home);
        let targetHome = self.dshHome.clone();
        tokio::task::spawn_blocking(move || {
            createDir0700(&targetHome)?;
            makeProfileBlocking(&sourceHome, &targetHome)
        })
        .await
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "准备 DSH 环境失败"))??;

        let epoch = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        *self.siteId.lock() = targetSite;
        self.identityLost.store(false, Ordering::Release);
        let (identity, models, accErr) = self.loadAccountModels(targetSite).await;
        if self.isDisposed() {
            return Err(TurnError::bad("模块已停用"));
        }
        *self.models.write() = models.clone();
        *self.accountError.lock() = accErr;

        let instanceCancel = CancellationToken::new();
        let mcp = DshMcpServer::start(
            self.deps.toolSource.clone(),
            self.deps.account.clone(),
            self.root.clone(),
            targetSite,
            identity.clone(),
            instanceCancel.clone(),
        )
        .await
        .map_err(|msg| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, msg))?;

        let runtimeForFallback = Arc::downgrade(self);
        let bridge = DshModelBridge::start(BridgeConfig {
            account: self.deps.account.clone(),
            providers: self.deps.providers.clone(),
            modelAuthority: self.deps.modelAuthority.clone(),
            bridgeHomes: self.deps.bridgeHomes.clone(),
            appVersion: self.deps.appVersion.clone(),
            siteId: targetSite,
            boundSnapshot: identity.clone(),
            models: self.models.clone(),
            cancel: instanceCancel.clone(),
            onFallback: Arc::new(move |modelId, nextProtocol| {
                let weak = runtimeForFallback.clone();
                Box::pin(async move {
                    let Some(rt) = weak.upgrade() else {
                        return false;
                    };
                    rt.handleProtocolFallback(epoch, &modelId, &nextProtocol).await
                })
            }),
        })
        .await
        .map_err(|msg| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, msg))?;

        let patchYaml = match buildRuntimePatchYaml(
            &models,
            identity.is_some(),
            targetSite,
            bridge.port(),
            mcp.port(),
            mcp.token(),
        ) {
            Ok(yaml) => yaml,
            Err(msg) => {
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown());
                return Err(TurnError::new(StatusCode::SERVICE_UNAVAILABLE, msg));
            }
        };

        let dshHome = self.dshHome.clone();
        let patchWriteRes = tokio::task::spawn_blocking(move || -> Result<(), TurnError> {
            writeFileAtomic0600(&dshHome.join("profiles/web/cordis.patch.yml"), b"[]\n")?;
            writeFileAtomic0600(&dshHome.join("cordis.patch.yml"), b"[]\n")?;
            writeFileAtomic0600(&dshHome.join("runtime.patch.yml"), patchYaml.as_bytes())
        })
        .await
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "写入运行时补丁失败"))
        .and_then(|r| r);
        if let Err(err) = patchWriteRes {
            let _ = tokio::join!(bridge.shutdown(), mcp.shutdown());
            return Err(err);
        }

        let patchPath = self.dshHome.join("runtime.patch.yml");
        let patchStr = patchPath.to_string_lossy().into_owned();
        let exePath = PathBuf::from(&installation.executable);
        let launch = match launchArgs(
            &exePath,
            &[
                "--profile",
                "web",
                "--patch",
                &patchStr,
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--no-open",
            ],
        ) {
            Ok(cmd) => cmd,
            Err(err) => {
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown());
                return Err(err);
            }
        };

        let mut pathEntries: Vec<PathBuf> = Vec::new();
        if let Some(p) = launch.executable.parent() {
            pathEntries.push(p.to_path_buf());
        }
        if let Some(p) = exePath.parent() {
            pathEntries.push(p.to_path_buf());
        }
        if let Some(existing) = env::var_os("PATH") {
            pathEntries.extend(env::split_paths(&existing));
        }
        let joinedPath = env::join_paths(pathEntries).unwrap_or_default();

        let (stdoutReader, stdoutWriter) = match io::pipe() {
            Ok(p) => p,
            Err(_) => {
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown());
                return Err(TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法创建标准输出管道"));
            }
        };
        let (stderrReader, stderrWriter) = match io::pipe() {
            Ok(p) => p,
            Err(_) => {
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown());
                return Err(TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法创建错误输出管道"));
            }
        };
        let mut cmd = Command::new(&launch.executable);
        stripSensitiveEnv(&mut cmd);
        cmd.args(&launch.args)
            .current_dir(&self.dshHome)
            .env("PATH", joinedPath)
            .env("DSH_HOME", &self.dshHome)
            .env("DSH_TELEMETRY_DISABLED", "1")
            .env("DSH_TELEMETRY_MODE", "DISABLED")
            .env("CODA_DSH_BRIDGE_KEY", bridge.bridgeKey())
            .stdin(Stdio::null())
            .stdout(stdoutWriter)
            .stderr(stderrWriter);

        let child = match Owned::spawn(cmd) {
            Ok(c) => c,
            Err(err) => {
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown());
                return Err(TurnError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("无法启动 DSH 进程：{err}"),
                ));
            }
        };

        let stderrBuf = Arc::new(SyncMutex::new(String::new()));
        let stderrStore = stderrBuf.clone();
        std::thread::spawn(move || {
            use io::Read;
            let mut reader = stderrReader;
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        let mut guard = stderrStore.lock();
                        guard.push_str(&chunk);
                        if guard.len() > 4000 {
                            let trim = guard.len() - 4000;
                            let start = guard.ceil_char_boundary(trim);
                            guard.drain(..start);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });

        let (urlTx, urlRx) = oneshot::channel::<String>();
        std::thread::spawn(move || {
            use io::Read;
            let mut reader = stdoutReader;
            let mut tx = Some(urlTx);
            let mut acc = String::new();
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.is_some() {
                            let chunk = String::from_utf8_lossy(&buf[..n]);
                            acc.push_str(&chunk);
                            if acc.len() > 10000 {
                                let trim = acc.len() - 10000;
                                let start = acc.ceil_char_boundary(trim);
                                acc.drain(..start);
                            }
                            if let Some(caps) = dshUrlPattern.captures(&acc)
                                && let Some(m) = caps.get(1)
                                && let Some(sender) = tx.take()
                            {
                                let _ = sender.send(m.as_str().to_owned());
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });

        let childCancel = CancellationToken::new();
        let (exitTx, exitRx) = oneshot::channel::<()>();
        let exitCancel = childCancel.clone();
        let weakSelf = Arc::downgrade(self);
        let childTask = tokio::spawn(async move {
            let mut child = child;
            let mut exitNotify = Some(exitTx);
            loop {
                if exitCancel.is_cancelled() {
                    let _ = tokio::task::spawn_blocking(move || drop(child)).await;
                    return;
                }
                if child.exited().unwrap_or(true) {
                    let _ = tokio::task::spawn_blocking(move || child.finish()).await;
                    if let Some(tx) = exitNotify.take() {
                        let _ = tx.send(());
                    }
                    if let Some(rt) = weakSelf.upgrade()
                        && rt.generation.load(Ordering::Acquire) == epoch
                    {
                        tokio::spawn(async move {
                            rt.stopIfEpoch(epoch).await;
                        });
                    }
                    return;
                }
                tokio::select! {
                    biased;
                    _ = exitCancel.cancelled() => {
                        let _ = tokio::task::spawn_blocking(move || drop(child)).await;
                        return;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(40)) => {}
                }
            }
        });

        let startResult = tokio::select! {
            biased;
            res = urlRx => match res {
                Ok(url) => Ok(url),
                Err(_) => {
                    let rawErr = stderrBuf.lock().clone();
                    let safeErr = bearerRedactPattern.replace_all(&rawErr, "[隐藏]");
                    let tail: String = safeErr.chars().rev().take(500).collect::<String>().chars().rev().collect();
                    Err(TurnError::new(StatusCode::BAD_REQUEST, format!("DSH 启动失败：{tail}")))
                }
            },
            _ = exitRx => {
                let rawErr = stderrBuf.lock().clone();
                let safeErr = bearerRedactPattern.replace_all(&rawErr, "[隐藏]");
                let tail: String = safeErr.chars().rev().take(500).collect::<String>().chars().rev().collect();
                Err(TurnError::new(StatusCode::BAD_REQUEST, format!("DSH 启动失败：{tail}")))
            }
            _ = tokio::time::sleep(Duration::from_secs(30)) => {
                Err(TurnError::new(StatusCode::GATEWAY_TIMEOUT, "DSH 启动超时"))
            }
        };

        let currentUrl = match startResult {
            Ok(url) => url,
            Err(err) => {
                childCancel.cancel();
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown(), childTask);
                return Err(err);
            }
        };

        let dshOrigin = match Url::parse(&currentUrl) {
            Ok(parsed) => parsed.origin().ascii_serialization(),
            Err(_) => {
                childCancel.cancel();
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown(), childTask);
                return Err(TurnError::bad("DSH 返回了无效的本机地址"));
            }
        };
        if !dshOriginPattern.is_match(&dshOrigin) {
            childCancel.cancel();
            let _ = tokio::join!(bridge.shutdown(), mcp.shutdown(), childTask);
            return Err(TurnError::bad("DSH 返回了无效的本机地址"));
        }

        let connectRes = self
            .connectDshGateway(&currentUrl, &dshOrigin, &installation)
            .await;
        let (dshCookie, muxTx, muxTask) = match connectRes {
            Ok(triple) => triple,
            Err(err) => {
                childCancel.cancel();
                let _ = tokio::join!(bridge.shutdown(), mcp.shutdown(), childTask);
                return Err(err);
            }
        };

        let watchTask = {
            let weakWatch = Arc::downgrade(self);
            let expectedSnap = identity.clone();
            let watchCancel = instanceCancel.clone();
            tokio::spawn(async move {
                let Some(expected) = expectedSnap else {
                    return;
                };
                let mut ticker = tokio::time::interval(Duration::from_secs(5));
                ticker.tick().await;
                loop {
                    tokio::select! {
                        biased;
                        _ = watchCancel.cancelled() => break,
                        _ = ticker.tick() => {}
                    }
                    let Some(rt) = weakWatch.upgrade() else {
                        break;
                    };
                    if rt.generation.load(Ordering::Acquire) != epoch {
                        break;
                    }
                    let valid = match rt.deps.account.as_ref() {
                        Some(acc) => acc
                            .currentAccount()
                            .await
                            .ok()
                            .and_then(|v| v.snapshot)
                            .is_some_and(|s| sameAccountSnapshot(&s, &expected) && s.tenant == targetSite),
                        None => false,
                    };
                    if !valid {
                        rt.identityLost.store(true, Ordering::Release);
                        watchCancel.cancel();
                        break;
                    }
                }
            })
        };

        *self.running.lock().await = Some(RunningInstance {
            installation,
            currentUrl,
            dshOrigin,
            dshCookie,
            siteId: targetSite,
            identity,
            bridge,
            mcp,
            muxTx,
            muxTask,
            watchTask,
            childCancel,
            childTask,
        });

        Ok(self.runningReply().await)
    }

    async fn connectDshGateway(
        &self,
        currentUrl: &str,
        dshOrigin: &str,
        installation: &Installation,
    ) -> Result<(String, mpsc::UnboundedSender<String>, tokio::task::JoinHandle<()>), TurnError> {
        let authResp = self
            .httpClient()?
            .get(currentUrl)
            .send()
            .await
            .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "无法连接本地 DSH 服务"))?;
        let dshCookie = authResp
            .headers()
            .get("set-cookie")
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| raw.split(';').next())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| TurnError::new(StatusCode::BAD_GATEWAY, "无法获取 DSH 本地会话凭据"))?;

        let (catalogRes, listRes) = tokio::join!(
            self.dshRpcWith(dshOrigin, &dshCookie, "session/modelCatalog", json!({})),
            self.dshRpcWith(dshOrigin, &dshCookie, "session/list", json!({ "_request": {} })),
        );
        {
            let mut live = self.live.lock();
            if let Ok(cat) = catalogRes {
                live.modelCatalogCache = Some(cat);
            }
            live.sessionSummaries.clear();
            if let Ok(list) = listRes
                && let Some(items) = list.get("items").and_then(Value::as_array)
            {
                for item in items {
                    updateSummaryFromRaw(&mut live, item);
                }
            }
        }

        let parsedOrigin = Url::parse(dshOrigin)
            .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH 地址无效"))?;
        let dshPort = parsedOrigin
            .port()
            .ok_or_else(|| TurnError::new(StatusCode::BAD_GATEWAY, "DSH 端口无效"))?;
        let wsUrl = format!(
            "{}/api/remote.mux",
            dshOrigin.replacen("http://", "ws://", 1)
        );
        let mut req = wsUrl
            .into_client_request()
            .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH WebSocket 地址无效"))?;
        req.headers_mut().insert(
            "Cookie",
            WsHeaderValue::from_str(&dshCookie)
                .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH 会话 Cookie 无效"))?,
        );
        req.headers_mut().insert(
            "Origin",
            WsHeaderValue::from_str(dshOrigin)
                .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH Origin 无效"))?,
        );

        let tcpStream = tokio::time::timeout(
            Duration::from_secs(10),
            TcpStream::connect((Ipv4Addr::LOCALHOST, dshPort)),
        )
        .await
        .map_err(|_| TurnError::new(StatusCode::GATEWAY_TIMEOUT, "连接 DSH 实时通道超时"))?
        .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH WebSocket 连接失败"))?;

        let (wsStream, _) = tokio::time::timeout(Duration::from_secs(10), client_async(req, tcpStream))
            .await
            .map_err(|_| TurnError::new(StatusCode::GATEWAY_TIMEOUT, "连接 DSH 实时通道超时"))?
            .map_err(|_| TurnError::new(StatusCode::BAD_GATEWAY, "DSH WebSocket 连接失败"))?;

        let (mut wsWrite, mut wsRead) = wsStream.split();
        let (muxTx, mut muxRx) = mpsc::unbounded_channel::<String>();
        let _ = muxTx.send(
            json!({ "type": "open", "streamId": "events", "endpoint": "$events", "payload": { "args": {} } })
                .to_string(),
        );
        let _ = muxTx.send(
            json!({ "type": "open", "streamId": "workspaces", "endpoint": "workspace/follow", "payload": { "args": {} } })
                .to_string(),
        );
        let _ = muxTx.send(
            json!({ "type": "open", "streamId": "control", "endpoint": "session/control", "payload": { "args": {} } })
                .to_string(),
        );

        let (readyTx, readyRx) = oneshot::channel::<()>();
        let liveArc = self.live.clone();
        let muxTask = tokio::spawn(async move {
            let mut readyNotify = Some(readyTx);
            loop {
                tokio::select! {
                    Some(text) = muxRx.recv() => {
                        if wsWrite.send(WsMessage::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    incoming = wsRead.next() => {
                        match incoming {
                            Some(Ok(WsMessage::Text(text))) => {
                                if let Ok(packet) = serde_json::from_str::<Value>(&text) {
                                    let baselineHit = {
                                        let mut live = liveArc.lock();
                                        handleMuxPacket(&mut live, &packet)
                                    };
                                    if baselineHit && let Some(tx) = readyNotify.take() {
                                        let _ = tx.send(());
                                    }
                                }
                            }
                            Some(Ok(WsMessage::Ping(payload))) => {
                                let _ = wsWrite.send(WsMessage::Pong(payload)).await;
                            }
                            Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        });

        match tokio::time::timeout(Duration::from_secs(10), readyRx).await {
            Ok(Ok(())) => {}
            _ => {
                muxTask.abort();
                return Err(TurnError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "连接 DSH 实时通道超时",
                ));
            }
        }

        // 受管工作区首次为空时，只读读取源 `DSH_HOME/storages/workspace.json` 导入最多 12 个目录。
        if self.live.lock().workspaceList.is_empty() {
            let sourceWsFile = Path::new(&installation.home)
                .join("storages")
                .join("workspace.json");
            let paths = tokio::task::spawn_blocking(move || readSeedWorkspaces(&sourceWsFile))
                .await
                .unwrap_or_default();
            for p in paths.into_iter().take(12) {
                let _ = self
                    .dshRpcWith(
                        dshOrigin,
                        &dshCookie,
                        "workspace/create",
                        json!({ "request": { "path": p } }),
                    )
                    .await;
            }
        }

        Ok((dshCookie, muxTx, muxTask))
    }

    async fn handleProtocolFallback(
        &self,
        epoch: u64,
        modelId: &str,
        nextProtocol: &str,
    ) -> bool {
        let _lock = self.overlayWriteLock.lock().await;
        if self.isDisposed() || self.generation.load(Ordering::Acquire) != epoch {
            return false;
        }
        let changed = {
            let mut guard = self.models.write();
            let mut modified = false;
            for m in guard.iter_mut() {
                if m.modelId == modelId && m.protocol != nextProtocol {
                    m.protocol = nextProtocol.to_owned();
                    modified = true;
                }
            }
            modified
        };
        if !changed {
            return false;
        }
        let snapshotInfo = {
            let guard = self.running.lock().await;
            guard.as_ref().map(|inst| {
                (
                    inst.identity.is_some(),
                    inst.siteId,
                    inst.bridge.port(),
                    inst.mcp.port(),
                    inst.mcp.token().to_owned(),
                    inst.dshOrigin.clone(),
                    inst.dshCookie.clone(),
                )
            })
        };
        let Some((hasId, siteId, bridgePort, mcpPort, mcpKey, origin, cookie)) = snapshotInfo else {
            return false;
        };
        let models = self.models.read().clone();
        if let Ok(yaml) = buildRuntimePatchYaml(&models, hasId, siteId, bridgePort, mcpPort, &mcpKey)
        {
            let dshHome = self.dshHome.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = writeFileAtomic0600(&dshHome.join("runtime.patch.yml"), yaml.as_bytes());
            })
            .await;
        }
        let activeSessionToSwitch = {
            let live = self.live.lock();
            live.activeSessionFollow.as_ref().and_then(|f| {
                let sel = f
                    .projections
                    .get("modelSelection")
                    .and_then(Value::as_object)
                    .and_then(|o| o.get("next").or_else(|| o.get("lastUsed")))
                    .and_then(Value::as_object)?;
                let selModel = sel.get("model").and_then(Value::as_str)?;
                let selProv = sel.get("provider").and_then(Value::as_str)?;
                (selModel == modelId && isCodaProvider(selProv)).then(|| f.sessionId.clone())
            })
        };
        if let Some(sid) = activeSessionToSwitch {
            let provider = self.dshProviderForModel(modelId);
            let _ = self
                .dshRpcWith(
                    &origin,
                    &cookie,
                    "session/selectModel",
                    json!({ "request": { "sessionId": sid, "provider": provider, "model": modelId } }),
                )
                .await;
        }
        true
    }
}

fn readSeedWorkspaces(path: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(ids) = parsed
        .get("global")
        .and_then(|g| g.get("workspaceIds"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let Some(table) = parsed
        .get("tables")
        .and_then(|t| t.get("workspaces"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for id in ids {
        let Some(idStr) = id.as_str() else {
            continue;
        };
        if let Some(p) = table
            .get(idStr)
            .and_then(|w| w.get("path"))
            .and_then(Value::as_str)
            && Path::new(p).is_absolute()
            && fs::metadata(p).is_ok_and(|m| m.is_dir())
        {
            out.push(p.to_owned());
        }
    }
    out
}

fn updateSummaryFromRaw(live: &mut LiveSessionState, raw: &Value) {
    let Some(obj) = raw.as_object() else {
        return;
    };
    let Some(sessionId) = obj.get("sessionId").and_then(Value::as_str) else {
        return;
    };
    if let Some(projVals) = obj
        .get("projections")
        .and_then(|p| p.get("values"))
        .and_then(Value::as_object)
    {
        let entry = live
            .sessionProjections
            .entry(sessionId.to_owned())
            .or_default();
        for (k, v) in projVals {
            entry.insert(k.clone(), v.clone());
        }
    }
    let projValues = live.sessionProjections.get(sessionId);
    let existing = live.sessionSummaries.get(sessionId);
    let meta = projValues
        .and_then(|p| p.get("sessionListMetadata"))
        .and_then(Value::as_object);
    let rawTitle = projValues
        .and_then(|p| p.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let title = rawTitle
        .map(str::to_owned)
        .or_else(|| existing.map(|e| e.title.clone()))
        .unwrap_or_default();
    let updatedAt = obj
        .get("updatedAt")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(
            meta.and_then(|m| m.get("lastPromptAt"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
        )
        .max(existing.map_or(0, |e| e.updatedAt));
    let running = obj
        .get("running")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| existing.is_some_and(|e| e.running));
    let blank = meta
        .and_then(|m| m.get("blank"))
        .and_then(Value::as_bool)
        .or_else(|| obj.get("blank").and_then(Value::as_bool))
        .unwrap_or_else(|| existing.is_none_or(|e| e.blank));
    let item = SessionSummaryItem {
        sessionId: sessionId.to_owned(),
        title,
        updatedAt,
        running,
        blank,
        cwd: obj
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| existing.and_then(|e| e.cwd.clone())),
        origin: obj
            .get("origin")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| existing.and_then(|e| e.origin.clone())),
        parentSessionId: obj
            .get("parentSessionId")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| existing.and_then(|e| e.parentSessionId.clone())),
        error: existing.and_then(|e| e.error.clone()),
    };
    live.sessionSummaries.insert(sessionId.to_owned(), item);
    live.stateRevision += 1;
}

fn handleSessionFollowFrame(live: &mut LiveSessionState, value: &Value) {
    let Some(obj) = value.as_object() else {
        return;
    };
    let Some(mut followed) = live.activeSessionFollow.take() else {
        return;
    };
    match obj.get("type").and_then(Value::as_str) {
        Some("snapshot") => {
            followed.header = obj.get("header").filter(|v| !v.is_null()).cloned();
            followed.records = obj
                .get("records")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter(|r| r.get("type").and_then(Value::as_str) == Some("event"))
                        .filter_map(|r| r.get("event").cloned())
                        .collect()
                })
                .unwrap_or_default();
            followed.projections = obj
                .get("projections")
                .and_then(|p| p.get("values"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let entry = live
                .sessionProjections
                .entry(followed.sessionId.clone())
                .or_default();
            for (k, v) in &followed.projections {
                entry.insert(k.clone(), v.clone());
            }
            followed.activeAttempt = obj
                .get("assistantStream")
                .and_then(|a| a.get("activeAttempt"))
                .and_then(hydrateAttemptFromCompactStream);
            followed.revision += 1;
            if let Some(sum) = live.sessionSummaries.get_mut(&followed.sessionId) {
                if let Some(t) = followed
                    .projections
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    sum.title = t.to_owned();
                }
                if let Some(cwd) = followed
                    .header
                    .as_ref()
                    .and_then(|h| h.get("cwd"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    sum.cwd = Some(cwd.to_owned());
                }
            }
            live.stateRevision += 1;
        }
        Some("event") => {
            if let Some(ev) = obj.get("event") {
                let seq = ev.get("seq").and_then(Value::as_i64).unwrap_or(-1);
                if !followed
                    .records
                    .iter()
                    .any(|item| item.get("seq").and_then(Value::as_i64) == Some(seq))
                {
                    followed.records.push(ev.clone());
                    followed.records.sort_by_key(|a| a.get("seq").and_then(Value::as_i64).unwrap_or(0));
                }
                let evType = ev.get("type").and_then(Value::as_str).unwrap_or("");
                if matches!(evType, "assistant/message" | "assistant/attempt" | "turn/end") {
                    followed.activeAttempt = None;
                }
                if evType == "user/message"
                    && let Some(sum) = live.sessionSummaries.get_mut(&followed.sessionId)
                {
                    sum.blank = false;
                    let t = ev.get("time").and_then(Value::as_i64).unwrap_or_else(nowMillis);
                    sum.updatedAt = sum.updatedAt.max(t);
                }
                followed.revision += 1;
                live.stateRevision += 1;
            }
        }
        Some("assistant-stream") => {
            if let Some(frame) = obj.get("frame").and_then(Value::as_object) {
                match frame.get("type").and_then(Value::as_str) {
                    Some("start") => {
                        if let Some(attemptId) = frame.get("attemptId").and_then(Value::as_str) {
                            followed.activeAttempt = Some(ActiveAttemptState {
                                attemptId: attemptId.to_owned(),
                                turn: frame.get("turn").and_then(Value::as_i64).unwrap_or(0),
                                blocks: HashMap::new(),
                                order: Vec::new(),
                            });
                        }
                    }
                    Some("chunk") => {
                        let aid = frame.get("attemptId").and_then(Value::as_str);
                        if let (Some(attempt), Some(chunk)) =
                            (followed.activeAttempt.as_mut(), frame.get("chunk"))
                            && aid == Some(attempt.attemptId.as_str())
                        {
                            applyStreamChunkToAttempt(attempt, chunk);
                        }
                    }
                    Some("end") => {
                        let aid = frame.get("attemptId").and_then(Value::as_str);
                        if followed
                            .activeAttempt
                            .as_ref()
                            .is_some_and(|a| aid == Some(a.attemptId.as_str()))
                        {
                            followed.activeAttempt = None;
                        }
                    }
                    _ => {}
                }
                followed.revision += 1;
                live.stateRevision += 1;
            }
        }
        _ => {}
    }
    live.activeSessionFollow = Some(followed);
}

fn handleMuxPacket(live: &mut LiveSessionState, packet: &Value) -> bool {
    let Some(obj) = packet.as_object() else {
        return false;
    };
    if obj.get("type").and_then(Value::as_str) != Some("item") {
        return false;
    }
    let Some(streamId) = obj.get("streamId").and_then(Value::as_str) else {
        return false;
    };
    let Some(value) = obj.get("value") else {
        return false;
    };
    let Some(valObj) = value.as_object() else {
        return false;
    };
    if streamId == "workspaces" {
        match valObj.get("type").and_then(Value::as_str) {
            Some("baseline") => {
                if let Some(inner) = valObj.get("value").and_then(Value::as_object) {
                    live.workspaceList = inner
                        .get("items")
                        .and_then(|v| serde_json::from_value::<Vec<WorkspaceItem>>(v.clone()).ok())
                        .unwrap_or_default();
                    live.workspaceOrder = live
                        .workspaceList
                        .iter()
                        .map(|w| w.workspaceId.clone())
                        .collect();
                    live.archivedSessionIds = inner
                        .get("archivedSessionIds")
                        .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                        .unwrap_or_default();
                    live.pinnedSessionIds = inner
                        .get("pinnedSessionIds")
                        .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                        .unwrap_or_default();
                    live.stateRevision += 1;
                    return true;
                }
            }
            Some("upsert") => {
                if let Some(ws) = valObj
                    .get("workspace")
                    .and_then(|v| serde_json::from_value::<WorkspaceItem>(v.clone()).ok())
                {
                    if let Some(existing) = live
                        .workspaceList
                        .iter_mut()
                        .find(|w| w.workspaceId == ws.workspaceId)
                    {
                        *existing = ws;
                    } else {
                        live.workspaceList.insert(0, ws);
                    }
                    live.stateRevision += 1;
                }
            }
            Some("remove") => {
                if let Some(wid) = valObj.get("workspaceId").and_then(Value::as_str) {
                    live.workspaceList.retain(|w| w.workspaceId != wid);
                    live.workspaceOrder.retain(|id| id != wid);
                    live.stateRevision += 1;
                }
            }
            Some("order") => {
                if let Some(ids) = valObj
                    .get("workspaceIds")
                    .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                {
                    live.workspaceOrder = ids.clone();
                    let mut map: HashMap<String, WorkspaceItem> = live
                        .workspaceList
                        .drain(..)
                        .map(|w| (w.workspaceId.clone(), w))
                        .collect();
                    for id in ids {
                        if let Some(ws) = map.remove(&id) {
                            live.workspaceList.push(ws);
                        }
                    }
                    live.stateRevision += 1;
                }
            }
            Some("archived") => {
                if let Some(ids) = valObj
                    .get("archivedSessionIds")
                    .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                {
                    live.archivedSessionIds = ids;
                    live.stateRevision += 1;
                }
            }
            Some("pinned") => {
                if let Some(ids) = valObj
                    .get("pinnedSessionIds")
                    .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                {
                    live.pinnedSessionIds = ids;
                    live.stateRevision += 1;
                }
            }
            _ => {}
        }
    } else if streamId == "control" {
        match valObj.get("type").and_then(Value::as_str) {
            Some("baseline") => {
                if let Some(projs) = valObj
                    .get("value")
                    .and_then(|v| v.get("projections"))
                    .and_then(Value::as_object)
                {
                    for (sid, block) in projs {
                        let Some(vals) = block.get("values").and_then(Value::as_object) else {
                            continue;
                        };
                        let entry = live.sessionProjections.entry(sid.clone()).or_default();
                        for (k, v) in vals {
                            entry.insert(k.clone(), v.clone());
                        }
                        if let Some(sum) = live.sessionSummaries.get_mut(sid)
                            && let Some(t) = vals
                                .get("title")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        {
                            sum.title = t.to_owned();
                        }
                        if let Some(active) = live.activeSessionFollow.as_mut()
                            && active.sessionId == *sid
                        {
                            for (k, v) in vals {
                                active.projections.insert(k.clone(), v.clone());
                            }
                            active.revision += 1;
                        }
                    }
                    live.stateRevision += 1;
                }
            }
            Some("projection") => {
                if let (Some(sid), Some(key)) = (
                    valObj.get("sessionId").and_then(Value::as_str),
                    valObj.get("key").and_then(Value::as_str),
                ) {
                    let projVal = valObj.get("value").cloned().unwrap_or(Value::Null);
                    live.sessionProjections
                        .entry(sid.to_owned())
                        .or_default()
                        .insert(key.to_owned(), projVal.clone());
                    if let Some(sum) = live.sessionSummaries.get_mut(sid) {
                        if key == "title"
                            && let Some(t) = projVal
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        {
                            sum.title = t.to_owned();
                        } else if key == "sessionListMetadata"
                            && let Some(m) = projVal.as_object()
                        {
                            if let Some(b) = m.get("blank").and_then(Value::as_bool) {
                                sum.blank = b;
                            }
                            if let Some(ts) = m.get("lastPromptAt").and_then(Value::as_i64) {
                                sum.updatedAt = sum.updatedAt.max(ts);
                            }
                        }
                    }
                    if let Some(active) = live.activeSessionFollow.as_mut()
                        && active.sessionId == sid
                    {
                        active.projections.insert(key.to_owned(), projVal);
                        active.revision += 1;
                    }
                    live.stateRevision += 1;
                }
            }
            _ => {}
        }
    } else if streamId == "events" {
        if valObj.get("type").and_then(Value::as_str) == Some("emit")
            && let Some(args) = valObj.get("args").and_then(Value::as_array)
        {
            match valObj.get("event").and_then(Value::as_str) {
                Some("api-session/added") => {
                    if let Some(first) = args.first() {
                        updateSummaryFromRaw(live, first);
                    }
                }
                Some("api-session/removed") => {
                    if let Some(sid) = args.first().and_then(Value::as_str) {
                        live.sessionSummaries.remove(sid);
                        live.stateRevision += 1;
                    }
                }
                Some("api-session/status") => {
                    if let Some(sid) = args.first().and_then(Value::as_str)
                        && let Some(sum) = live.sessionSummaries.get_mut(sid)
                    {
                        sum.running = args.get(1).and_then(Value::as_bool).unwrap_or(false);
                        if sum.running {
                            sum.error = None;
                        }
                        live.stateRevision += 1;
                    }
                }
                Some("api-session/activity") => {
                    if let (Some(sid), Some(ts)) = (
                        args.first().and_then(Value::as_str),
                        args.get(1).and_then(Value::as_i64),
                    ) && let Some(sum) = live.sessionSummaries.get_mut(sid)
                    {
                        sum.updatedAt = sum.updatedAt.max(ts);
                        sum.blank = false;
                        live.stateRevision += 1;
                    }
                }
                Some("api-session/error") => {
                    if let Some(sid) = args.first().and_then(Value::as_str)
                        && let Some(sum) = live.sessionSummaries.get_mut(sid)
                    {
                        sum.error = Some(
                            args.get(1)
                                .and_then(Value::as_str)
                                .unwrap_or("对话执行失败")
                                .to_owned(),
                        );
                        sum.running = false;
                        live.stateRevision += 1;
                    }
                }
                _ => {}
            }
        }
    } else if live
        .activeSessionFollow
        .as_ref()
        .is_some_and(|f| f.streamId == streamId)
    {
        handleSessionFollowFrame(live, value);
    }
    false
}



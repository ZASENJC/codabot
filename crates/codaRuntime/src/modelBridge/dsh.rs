//! `dsh` 入口（立项 harnessDshDesign §5）：登记、一次性引导令牌换运行令牌、事件流（目录与会话操作）、插件上报、生成、联网搜索，
//! 以及面向 `AcpHub` 的 `DshModelHost` 实现。凭据与上游请求全留在 Rust 里，插件只拿到本机回环上的运行令牌。

use super::{
    catalog::{self, Computed},
    codex::Codex,
    failure::Failure,
    generate,
    inputs::DirInputs,
    request::Wire,
    server::{Call, Entrance, Grant, Kind, Server, errorResponse, randomToken, sameToken, streamResponse},
};
use crate::{
    builtinTools::webSearch::searchForKernel,
    model::{BoundModel, ModelAuthority},
};
use axum::{
    body::Body,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use coda_core::modelId::isLinked;
use coda_local_kernel::{
    acp::dshHost::{BoxFuture as HostFuture, DshLiveEvent, DshLiveKind, DshModelHost, DshPluginEvent, DshTicket},
    codex::host::{BoxFuture as CodexHostFuture, CodexBridgeTicket, CodexCodaCatalog, CodexModelHost, RetrySink, SearchGate},
};
use coda_kernel::{KernelError, embedded::BoxFuture};
use futures_util::stream;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

/// 同时存在的登记数上限（每个运行中的 `dsh` 进程一个）。
const maxRegistrations: usize = 64;
/// 每个登记的事件流连接数上限（插件只会开一条，重连时旧连接可能还没被发现断开）。
const maxSinks: usize = 4;
/// 登记后没来换令牌、或事件流断开超过这个时间，就认为插件丢了。
const lostAfter: Duration = Duration::from_secs(30);
/// 没有变化时事件流的保活间隔。
const keepAlive: Duration = Duration::from_secs(15);
/// 目录周期重算间隔（只对有插件在线的登记）。
const pollEvery: Duration = Duration::from_secs(20);
/// 同一登记缓存的已授权模型上限与空闲时限。
const maxBound: usize = 16;
const boundIdle: Duration = Duration::from_secs(30 * 60);
const generateBodyLimit: usize = 32 * 1024 * 1024;
const smallBodyLimit: usize = 64 * 1024;
/// 插件上报：会话操作的结果里可能有整份任务输出，文件改动带前后内容（插件侧各有上限）。
const reportBodyLimit: usize = 8 * 1024 * 1024;
/// 实时分片一批的请求体上限与条数上限（插件约每 50 毫秒发一批，同一块的增量已合并）。
const liveBodyLimit: usize = 1024 * 1024;
const maxLiveEvents: usize = 512;

struct State {
    /// 插件换过运行令牌。
    connected: bool,
    /// 已向中枢报过 `Lost`，之后插件重新连上会再报 `Connected`。
    lost: bool,
    /// 每次连上或断开都加一，让过期的「30 秒后检查」作废。
    epoch: u64,
    rev: u64,
    computed: Computed,
    sinks: Vec<mpsc::Sender<Bytes>>,
}

struct Cached {
    session: String,
    modelId: String,
    bound: Arc<BoundModel>,
    used: Instant,
}

pub(super) struct Registration {
    pub id: String,
    directory: PathBuf,
    detachedId: String,
    events: Arc<dyn Fn(DshPluginEvent) + Send + Sync>,
    grant: Grant,
    bootstrap: Mutex<Option<Zeroizing<String>>>,
    state: Mutex<State>,
    pending: Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
    bound: Mutex<Vec<Cached>>,
    refreshing: AtomicBool,
}

impl Registration {
    pub(super) fn emit(&self, event: DshPluginEvent) {
        (self.events)(event);
    }

    fn revoked(&self) -> bool {
        self.grant.cancel.is_cancelled()
    }

    /// 向全部事件流推一条事件；返回是否因此没有连接了（满队列与已关闭的连接被剔除）。
    fn broadcast(&self, event: &str, data: &Value) -> bool {
        let frame = Bytes::from(format!("event: {event}\ndata: {data}\n\n"));
        let mut state = self.state.lock();
        let had = !state.sinks.is_empty();
        state.sinks.retain(|tx| tx.try_send(frame.clone()).is_ok());
        had && state.sinks.is_empty()
    }

    fn push(self: &Arc<Self>, event: &str, data: &Value) {
        if self.broadcast(event, data) {
            self.armGap();
        }
    }

    /// 30 秒后如果还没有事件流连接，就报 `Lost`（登记后没来换令牌、事件流断开不再回来都走这里）。
    fn armGap(self: &Arc<Self>) {
        let epoch = {
            let mut state = self.state.lock();
            state.epoch += 1;
            state.epoch
        };
        let this = self.clone();
        spawn(async move {
            tokio::select! {
                _ = this.grant.cancel.cancelled() => return,
                _ = tokio::time::sleep(lostAfter) => {}
            }
            let lost = {
                let mut state = this.state.lock();
                let lost = state.epoch == epoch && state.sinks.is_empty() && !state.lost;
                state.lost |= lost;
                lost
            };
            if lost {
                tracing::info!("dsh 模型路由插件超过 30 秒没有连上模型桥");
                this.emit(DshPluginEvent::Lost);
            }
        });
    }

    fn catalogJson(&self) -> Value {
        let state = self.state.lock();
        json!({ "rev": state.rev, "routes": state.computed.routes })
    }
}

fn spawn(future: impl std::future::Future<Output = ()> + Send + 'static) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(future);
    }
}

pub(super) struct Dsh {
    pub model: Option<ModelAuthority>,
    /// 数据目录：联网搜索按这里的设置选服务。
    data: PathBuf,
    server: Arc<Server>,
    regs: Mutex<HashMap<String, Arc<Registration>>>,
    poller: AtomicBool,
    stop: CancellationToken,
    me: Weak<Dsh>,
}

impl Dsh {
    pub fn new(model: Option<ModelAuthority>, data: PathBuf, server: Arc<Server>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            model,
            data,
            server,
            regs: Mutex::new(HashMap::new()),
            poller: AtomicBool::new(false),
            stop: CancellationToken::new(),
            me: me.clone(),
        })
    }

    fn arc(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    fn lookup(&self, id: &str) -> Option<Arc<Registration>> {
        self.regs.lock().get(id).cloned()
    }

    pub fn shutdown(&self) {
        self.stop.cancel();
        self.server.shutdown();
        let regs: Vec<_> = self.regs.lock().drain().map(|(_, reg)| reg).collect();
        for reg in regs {
            self.release(&reg);
        }
    }

    fn release(&self, reg: &Registration) {
        reg.grant.cancel.cancel();
        self.server.revoke(&reg.id);
        *reg.bootstrap.lock() = None;
        reg.pending.lock().clear();
        reg.bound.lock().clear();
        reg.state.lock().sinks.clear();
    }

    async fn register(
        self: &Arc<Self>,
        directory: String,
        events: Arc<dyn Fn(DshPluginEvent) + Send + Sync>,
        entrances: Vec<Arc<dyn Entrance>>,
    ) -> Result<DshTicket, String> {
        let Some(model) = &self.model else {
            return Err("本机还没有接入 Coda 账号与模型服务，无法使用 Coda 模型".to_owned());
        };
        let path = PathBuf::from(&directory);
        if !path.is_absolute() || !tokio::fs::metadata(&path).await.is_ok_and(|meta| meta.is_dir()) {
            return Err("工程目录无效".to_owned());
        }
        if self.regs.lock().len() >= maxRegistrations {
            return Err("同时运行的 dsh 进程过多".to_owned());
        }
        let computed = catalog::compute(model, &path, None).await.unwrap_or_else(Computed::unavailable);
        let port = self.server.listen(entrances).await?;
        let id = Uuid::new_v4().simple().to_string();
        let bootstrap = randomToken()?;
        let imageModel = computed.imageModel.clone();
        let reg = Arc::new(Registration {
            id: id.clone(),
            directory: path,
            detachedId: Uuid::new_v4().to_string(),
            events,
            grant: Grant::new(Kind::Dsh, id.clone()),
            bootstrap: Mutex::new(Some(bootstrap.clone())),
            state: Mutex::new(State { connected: false, lost: false, epoch: 0, rev: 1, computed, sinks: Vec::new() }),
            pending: Mutex::new(HashMap::new()),
            bound: Mutex::new(Vec::new()),
            refreshing: AtomicBool::new(false),
        });
        let catalog = reg.catalogJson();
        {
            let mut regs = self.regs.lock();
            if regs.len() >= maxRegistrations {
                return Err("同时运行的 dsh 进程过多".to_owned());
            }
            regs.insert(id.clone(), reg.clone());
        }
        reg.armGap();
        tracing::info!(registration = %id, "dsh 模型桥登记");
        Ok(DshTicket { id, bridgeUrl: format!("http://127.0.0.1:{port}"), bootstrap: bootstrap.to_string(), catalog, imageModel })
    }

    fn revoke(&self, id: &str) {
        let Some(reg) = self.regs.lock().remove(id) else { return };
        self.release(&reg);
        tracing::info!(registration = %id, "dsh 模型桥吊销");
    }

    async fn call(&self, id: &str, sessionId: &str, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let reg = self.lookup(id).ok_or("dsh 已经退出")?;
        if reg.state.lock().sinks.is_empty() {
            return Err(coda_local_kernel::acp::dshHost::pluginAbsent.to_owned());
        }
        let callId = Uuid::new_v4().simple().to_string();
        let (tx, rx) = oneshot::channel();
        reg.pending.lock().insert(callId.clone(), tx);
        reg.push("call", &json!({ "id": callId, "sessionId": sessionId, "method": method, "params": params }));
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("dsh 已经退出".to_owned()),
            Err(_) => {
                reg.pending.lock().remove(&callId);
                Err("dsh 没有在限定时间内回应".to_owned())
            }
        }
    }

    fn refreshCatalog(&self, id: &str) {
        let (Some(dsh), Some(reg)) = (self.arc(), self.lookup(id)) else { return };
        spawn(async move { dsh.refresh(&reg).await });
    }

    /// 重算目录，有变化才推：模型有增减就升修订并推事件流，只有「为什么没有模型」的原因变了只通知中枢。
    async fn refresh(&self, reg: &Arc<Registration>) {
        let Some(model) = &self.model else { return };
        if reg.refreshing.swap(true, Ordering::AcqRel) {
            return;
        }
        let previous = reg.state.lock().computed.clone();
        let next = catalog::compute(model, &reg.directory, Some(&previous)).await;
        reg.refreshing.store(false, Ordering::Release);
        let Some(next) = next else { return };
        if reg.revoked() {
            return;
        }
        let (modelsChanged, summaryChanged) = {
            let mut state = reg.state.lock();
            let modelsChanged = state.computed.routes != next.routes;
            let summaryChanged = state.computed.summary != next.summary;
            if modelsChanged {
                state.rev += 1;
            }
            state.computed = next.clone();
            (modelsChanged, summaryChanged)
        };
        if modelsChanged {
            reg.push("catalog", &reg.catalogJson());
        }
        if modelsChanged || summaryChanged {
            reg.emit(DshPluginEvent::Catalog { routes: next.summary });
        }
    }

    /// ACT: 账号登录态与自定义供应商没有变更通知，目录只在这几处重算：登记时、`refreshCatalog`（中枢在打开模型弹层、
    /// 页面聚焦、发提示词前调用）和这里的低频轮询。轮询只对有插件在线的登记做，没有就退出，下次连上再起；
    /// 变化最迟约 20 秒（轮询间隔）加 30 秒（账号模型表缓存）后可见。
    fn ensurePoller(self: &Arc<Self>) {
        if self.poller.swap(true, Ordering::AcqRel) {
            return;
        }
        let dsh = self.clone();
        spawn(async move {
            loop {
                tokio::select! {
                    _ = dsh.stop.cancelled() => break,
                    _ = tokio::time::sleep(pollEvery) => {}
                }
                let online: Vec<_> = dsh.regs.lock().values().filter(|reg| reg.state.lock().connected).cloned().collect();
                if online.is_empty() {
                    dsh.poller.store(false, Ordering::Release);
                    // 退出与新连上之间可能有空窗：再看一眼，有就接着跑。
                    let again = dsh.regs.lock().values().any(|reg| reg.state.lock().connected);
                    if again && !dsh.poller.swap(true, Ordering::AcqRel) {
                        continue;
                    }
                    break;
                }
                for reg in online {
                    dsh.refresh(&reg).await;
                }
            }
        });
    }

    /// 取这个会话的已授权模型：同一会话同一模型复用，原因见下。
    ///
    /// ACT: Anthropic 的签名思考块与 Responses 的推理项由 `DesktopModelTransport` 私有保存、只在同一次运行的工具续接里使用，
    /// 取不出也塞不回（`ModelReply` 没有签名，改要动 codaKernel）。折中：每个 dsh 会话和模型留一个 `BoundModel`，
    /// 续接请求落在同一个传输实例上，行为与 Coda 自带对话一致；因此插件不回传 `replayState`，dsh 进程重启后续接会丢签名
    /// （上游照常接受没有签名的历史）。授权每次先复核，失效即换新。
    pub(super) async fn bind(&self, reg: &Arc<Registration>, wire: &Wire, cancel: &CancellationToken) -> Result<Arc<BoundModel>, Failure> {
        let Some(model) = &self.model else {
            return Err(Failure::server("模型服务不可用"));
        };
        let session = wire.sessionId.clone().unwrap_or_default();
        if !self.inCatalog(reg, wire).await {
            return Err(reg.state.lock().computed.absent(&wire.provider));
        }
        let cached = {
            let mut cache = reg.bound.lock();
            cache.retain(|entry| entry.used.elapsed() < boundIdle);
            cache.iter_mut().find(|e| e.session == session && e.modelId == wire.model).map(|entry| {
                entry.used = Instant::now();
                entry.bound.clone()
            })
        };
        if let Some(bound) = cached {
            match bound.revalidate(cancel).await {
                Ok(()) => return Ok(bound),
                Err(error) if error.downcast_ref::<KernelError>().is_some_and(|e| e.0 == "MODEL_GRANT_CHANGED") => {
                    reg.bound.lock().retain(|e| !Arc::ptr_eq(&e.bound, &bound));
                }
                Err(error) => return Err(error.into()),
            }
        }
        // ACT: `workspace` 传空串：内核传输在工作区路径长度大于 1 时会把请求里的路径换成 `{workspace}`，
        // 而 dsh 的工具结果与提示词里是真实路径，换掉会让模型读不到真实文件位置。
        let inputs = Arc::new(DirInputs { directory: reg.directory.clone(), modelId: wire.model.clone(), detachedId: reg.detachedId.clone() });
        let bound = Arc::new(model.open(inputs, "", cancel).await?);
        let mut cache = reg.bound.lock();
        cache.retain(|e| !(e.session == session && e.modelId == wire.model));
        if cache.len() >= maxBound
            && let Some(oldest) = cache.iter().enumerate().min_by_key(|(_, e)| e.used).map(|(i, _)| i)
        {
            cache.swap_remove(oldest);
        }
        cache.push(Cached { session, modelId: wire.model.clone(), bound: bound.clone(), used: Instant::now() });
        Ok(bound)
    }

    /// 模型必须在当前目录里；不在时先重算一次再判（刚加的供应商或刚登录的账号）。
    /// 只判断在不在：这份目录可能旧，换算后的编号不能拿去打开模型，否则会落到别的分组。
    /// 关联账号的模型打开时按它自己的来源核对，不看这份目录：站点慢时里面可能还没有它。
    async fn inCatalog(&self, reg: &Arc<Registration>, wire: &Wire) -> bool {
        let has = || isLinked(&wire.model) || reg.state.lock().computed.currentId(&wire.provider, &wire.model).is_some();
        if has() {
            return true;
        }
        self.refresh(reg).await;
        has()
    }

    // ---------- 路由 ----------

    async fn route(self: Arc<Self>, call: Call) -> Response {
        let Call { method, path, body, grant } = call;
        match (method, path.as_str(), grant) {
            (Method::POST, "/dsh/v1/token", None) => self.exchange(&body).await,
            (Method::GET, "/dsh/v1/events", Some(grant)) => match self.lookup(&grant.owner) {
                Some(reg) => self.events(reg).await,
                None => unauthorized(),
            },
            (Method::POST, "/dsh/v1/report", Some(grant)) => match self.lookup(&grant.owner) {
                Some(reg) => self.report(&reg, &body),
                None => unauthorized(),
            },
            (Method::POST, "/dsh/v1/generate", Some(grant)) => match self.lookup(&grant.owner) {
                Some(reg) => generate::handle(self, reg, grant, body).await,
                None => unauthorized(),
            },
            (Method::POST, "/dsh/v1/live", Some(grant)) => match self.lookup(&grant.owner) {
                Some(reg) => live(&reg, &body),
                None => unauthorized(),
            },
            (Method::POST, "/dsh/v1/search", Some(grant)) => match self.lookup(&grant.owner) {
                Some(_) => self.search(&body).await,
                None => unauthorized(),
            },
            (_, "/dsh/v1/token" | "/dsh/v1/events" | "/dsh/v1/report" | "/dsh/v1/generate" | "/dsh/v1/live" | "/dsh/v1/search", _) => {
                errorResponse(StatusCode::METHOD_NOT_ALLOWED, "NOT_FOUND", "请求方法不被允许", None)
            }
            _ => errorResponse(StatusCode::NOT_FOUND, "NOT_FOUND", "没有这个接口", None),
        }
    }

    /// `POST /search`：`dsh` 的 `web_search` 用 Coda 里选好的搜索服务，返回 `dsh` 的来源列表格式。
    async fn search(&self, body: &[u8]) -> Response {
        let input = serde_json::from_slice::<Value>(body).unwrap_or_default();
        let settings = crate::productState::readSettingsJson(&self.data);
        let limit = input["maxResults"].as_u64().and_then(|n| usize::try_from(n).ok());
        let account = self.model.as_ref().map(|model| model.account());
        match searchForKernel(&settings, input["query"].as_str().unwrap_or_default(), limit, account).await {
            Ok(found) => axum::Json(found).into_response(),
            Err(error) => {
                let status = u16::try_from(error.status).ok().and_then(|n| StatusCode::from_u16(n).ok());
                errorResponse(status.filter(|s| !s.is_success()).unwrap_or(StatusCode::BAD_GATEWAY), "SEARCH", &error.message, None)
            }
        }
    }

    /// 引导令牌换运行令牌：一次性，用过或不认识都是 401；比较全程常量时间且不提前退出。
    async fn exchange(self: &Arc<Self>, body: &[u8]) -> Response {
        let provided = serde_json::from_slice::<Value>(body).ok().and_then(|v| v["bootstrap"].as_str().map(str::to_owned));
        let Some(provided) = provided.filter(|token| token.len() <= 256) else { return unauthorized() };
        let mut matched: Option<Arc<Registration>> = None;
        let regs: Vec<_> = self.regs.lock().values().cloned().collect();
        for reg in regs {
            let mut slot = reg.bootstrap.lock();
            if slot.as_deref().is_some_and(|expected| sameToken(expected, &provided)) && matched.is_none() {
                *slot = None;
                drop(slot);
                matched = Some(reg);
            }
        }
        let Some(reg) = matched else { return unauthorized() };
        let token = match self.server.issue(&reg.grant) {
            Ok(token) => token,
            Err(_) => return errorResponse(StatusCode::INTERNAL_SERVER_ERROR, "SERVER", "无法签发令牌", None),
        };
        // 签发前后进程恰好退出、登记已被吊销：把刚签的令牌也收回，不留有效令牌。
        if reg.revoked() {
            self.server.revoke(&reg.id);
            return unauthorized();
        }
        let summary = {
            let mut state = reg.state.lock();
            state.connected = true;
            state.lost = false;
            state.computed.summary.clone()
        };
        // 换到令牌后 30 秒内必须连上事件流，否则同样按丢失处理。
        reg.armGap();
        self.ensurePoller();
        reg.emit(DshPluginEvent::Connected);
        reg.emit(DshPluginEvent::Catalog { routes: summary });
        tracing::info!(registration = %reg.id, "dsh 模型路由插件已换取运行令牌");
        axum::Json(json!({ "token": token.as_str() })).into_response()
    }

    /// `GET /events`：先发当前目录，之后只推变化；每 15 秒一条保活注释。
    async fn events(&self, reg: Arc<Registration>) -> Response {
        let (tx, rx) = mpsc::channel::<Bytes>(32);
        let reconnected = {
            let mut state = reg.state.lock();
            if state.sinks.len() >= maxSinks {
                drop(state);
                return errorResponse(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMIT", "事件流连接过多", Some(1000));
            }
            state.epoch += 1;
            let first = format!("event: catalog\ndata: {}\n\n", json!({ "rev": state.rev, "routes": state.computed.routes }));
            let _ = tx.try_send(Bytes::from(first));
            state.sinks.push(tx);
            std::mem::take(&mut state.lost)
        };
        if reconnected {
            reg.emit(DshPluginEvent::Connected);
        }
        struct Sse {
            rx: mpsc::Receiver<Bytes>,
            ticker: tokio::time::Interval,
            cancel: CancellationToken,
            _guard: Gone,
        }
        /// 响应体被丢弃（插件断开）时，剔除已关闭的连接，没有连接了就开始 30 秒倒计时。
        struct Gone(Arc<Registration>);
        impl Drop for Gone {
            fn drop(&mut self) {
                let empty = {
                    let mut state = self.0.state.lock();
                    state.sinks.retain(|tx| !tx.is_closed());
                    state.sinks.is_empty()
                };
                if empty && !self.0.revoked() {
                    self.0.armGap();
                }
            }
        }
        let sse = Sse {
            rx,
            ticker: tokio::time::interval_at(tokio::time::Instant::now() + keepAlive, keepAlive),
            cancel: reg.grant.cancel.clone(),
            _guard: Gone(reg),
        };
        let body = stream::unfold(sse, |mut sse| async move {
            tokio::select! {
                biased;
                _ = sse.cancel.cancelled() => None,
                item = sse.rx.recv() => item.map(|bytes| (Ok::<Bytes, std::io::Error>(bytes), sse)),
                _ = sse.ticker.tick() => Some((Ok(Bytes::from_static(b": keepalive\n\n")), sse)),
            }
        });
        streamResponse("text/event-stream", body)
    }

    /// `POST /report`：插件上报。未知种类忽略；字段做长度截断，不信任内容。
    fn report(&self, reg: &Arc<Registration>, body: &[u8]) -> Response {
        let ok = || Response::builder().status(StatusCode::NO_CONTENT).body(Body::empty()).unwrap_or_default();
        let Ok(mut value) = serde_json::from_slice::<Value>(body) else {
            return errorResponse(StatusCode::BAD_REQUEST, "INVALID_REQUEST", "上报内容不是有效的 JSON", None);
        };
        let short = |v: &Value| v.as_str().map(|s| s.chars().take(300).collect::<String>());
        match value["kind"].as_str() {
            Some("registered") => {
                let routes = value["routes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(16)
                    .filter_map(|r| Some((short(&r["id"])?, r["ok"] == true, short(&r["error"]))))
                    .collect();
                reg.emit(DshPluginEvent::Registered { routes });
            }
            Some("catalog-applied") => tracing::debug!(registration = %reg.id, rev = value["rev"].as_u64().unwrap_or(0), "dsh 插件已应用目录"),
            Some("presets") => {
                let options = value["options"].as_array().into_iter().flatten().take(32).filter_map(short).collect();
                reg.emit(DshPluginEvent::Presets { options, defaultPreset: short(&value["defaultPreset"]) });
            }
            Some("session-preset") => {
                if let (Some(sessionId), Some(preset)) = (short(&value["sessionId"]), short(&value["preset"])) {
                    reg.emit(DshPluginEvent::SessionPreset { sessionId, preset });
                }
            }
            Some("reply") => {
                if let Some(tx) = reg.pending.lock().remove(value["id"].as_str().unwrap_or_default()) {
                    let result = if value["ok"] == true { Ok(value["result"].take()) } else { Err(short(&value["error"]).unwrap_or_else(|| "dsh 没有完成这个操作".to_owned())) };
                    let _ = tx.send(result);
                }
            }
            Some("session") => {
                if let (Some(sessionId), Some(kind)) = (short(&value["sessionId"]), short(&value["type"])) {
                    reg.emit(DshPluginEvent::Session { sessionId, kind, data: value["data"].take() });
                }
            }
            Some("log") => {
                let message = short(&value["message"]).unwrap_or_default();
                match value["level"].as_str() {
                    Some("error") => tracing::error!(registration = %reg.id, %message, "dsh 模型路由插件日志"),
                    Some("warn") => tracing::warn!(registration = %reg.id, %message, "dsh 模型路由插件日志"),
                    _ => tracing::debug!(registration = %reg.id, %message, "dsh 模型路由插件日志"),
                }
            }
            _ => {}
        }
        ok()
    }
}

fn unauthorized() -> Response {
    errorResponse(StatusCode::UNAUTHORIZED, "AUTH", "令牌无效或已吊销", None)
}

/// `POST /live`：插件转述的实时生成分片，整批交给中枢。只做形状与长度校验，内容不信任、不记日志；
/// 坏条目跳过，不让整批失败（实时流只是预览，定稿仍以 ACP 为准）。
fn live(reg: &Arc<Registration>, body: &[u8]) -> Response {
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return errorResponse(StatusCode::BAD_REQUEST, "INVALID_REQUEST", "实时分片不是有效的 JSON", None);
    };
    let id = |v: &Value| v.as_str().filter(|s| !s.is_empty() && s.len() <= 200).map(str::to_owned);
    let events: Vec<_> = value["events"]
        .as_array()
        .into_iter()
        .flatten()
        .take(maxLiveEvents)
        .filter_map(|item| {
            let (sessionId, attempt) = (id(&item["sessionId"])?, id(&item["attempt"])?);
            match item["type"].as_str()? {
                "start" => Some(DshLiveEvent::Start { sessionId, attempt }),
                "delta" => {
                    let kind = match item["kind"].as_str()? {
                        "thinking" => DshLiveKind::Thinking,
                        "text" => DshLiveKind::Text,
                        "tool" => DshLiveKind::Tool,
                        _ => return None,
                    };
                    let text = item["text"].as_str()?.to_owned();
                    let toolName = id(&item["toolName"]);
                    // 工具块的首个分片常常只有名字、参数还是空的：也转过去，让页面先显示这一行。
                    if text.is_empty() && !(kind == DshLiveKind::Tool && toolName.is_some()) {
                        return None;
                    }
                    Some(DshLiveEvent::Delta {
                        sessionId,
                        attempt,
                        block: u32::try_from(item["block"].as_u64()?).ok()?,
                        kind,
                        text,
                        toolCallId: id(&item["toolCallId"]),
                        toolName,
                    })
                }
                "end" => Some(DshLiveEvent::End { sessionId, attempt, committed: item["committed"] == true, messageId: id(&item["messageId"]) }),
                _ => None,
            }
        })
        .collect();
    if !events.is_empty() {
        reg.emit(DshPluginEvent::Live { events });
    }
    Response::builder().status(StatusCode::NO_CONTENT).body(Body::empty()).unwrap_or_default()
}

impl Entrance for Dsh {
    fn kind(&self) -> Kind {
        Kind::Dsh
    }
    fn isOpen(&self, method: &Method, path: &str) -> bool {
        method == Method::POST && path == "/dsh/v1/token"
    }
    fn bodyLimit(&self, path: &str) -> usize {
        match path {
            "/dsh/v1/generate" => generateBodyLimit,
            "/dsh/v1/live" => liveBodyLimit,
            "/dsh/v1/report" => reportBodyLimit,
            _ => smallBodyLimit,
        }
    }
    fn handle(self: Arc<Self>, call: Call) -> BoxFuture<'static, Response> {
        Box::pin(self.route(call))
    }
}

/// 面向 `AcpHub` / `CodexHub` 的统一模型桥；由 `Control` 懒创建，进程内一份，共用同一回环监听端口。
pub struct ModelBridge {
    dsh: Arc<Dsh>,
    codex: Arc<Codex>,
    grok: Arc<Codex>,
    claude: Arc<Codex>,
}

impl ModelBridge {
    /// `data` 是数据目录（`settings.json` 所在）。
    pub fn new(model: Option<ModelAuthority>, data: &Path) -> Arc<Self> {
        let server = Arc::new(Server::default());
        Arc::new(Self {
            dsh: Dsh::new(model.clone(), data.to_owned(), server.clone()),
            codex: Codex::new(Kind::Codex, model.clone(), data.to_owned(), server.clone()),
            claude: Codex::new(Kind::Claude, model.clone(), data.to_owned(), server.clone()),
            grok: Codex::new(Kind::Grok, model, data.to_owned(), server),
        })
    }

    pub(crate) fn browserModel(
        &self,
        vendor: coda_local_kernel::acp::AcpVendorId,
        ticket: &str,
        id: String,
    ) -> Option<crate::builtinTools::BrowserModel> {
        use coda_local_kernel::acp::AcpVendorId;
        match vendor {
            AcpVendorId::Claude => self.claude.browserModel(ticket, id),
            AcpVendorId::Grok => self.grok.browserModel(ticket, id),
            _ => None,
        }
    }

    fn entrances(&self) -> Vec<Arc<dyn Entrance>> {
        vec![self.dsh.clone(), self.codex.clone(), self.grok.clone(), self.claude.clone()]
    }

    /// 停监听、吊销全部令牌并取消在途生成。
    pub fn shutdown(&self) {
        self.dsh.shutdown();
        self.codex.shutdown();
        self.grok.shutdown();
        self.claude.shutdown();
    }
}

impl Drop for ModelBridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl DshModelHost for ModelBridge {
    fn register(&self, directory: String, events: Arc<dyn Fn(DshPluginEvent) + Send + Sync>) -> HostFuture<'_, Result<DshTicket, String>> {
        let dsh = self.dsh.clone();
        let entrances = self.entrances();
        Box::pin(async move { dsh.register(directory, events, entrances).await })
    }
    fn revoke(&self, ticketId: &str) {
        self.dsh.revoke(ticketId);
    }
    fn call(&self, ticketId: &str, sessionId: &str, method: &'static str, params: Value, timeout: Duration) -> HostFuture<'_, Result<Value, String>> {
        let (dsh, ticketId, sessionId) = (self.dsh.clone(), ticketId.to_owned(), sessionId.to_owned());
        Box::pin(async move { dsh.call(&ticketId, &sessionId, method, params, timeout).await })
    }
    fn refreshCatalog(&self, ticketId: &str) {
        self.dsh.refreshCatalog(ticketId);
    }
    fn currentModel(&self, ticketId: &str, route: &str, modelId: &str) -> Option<String> {
        let reg = self.dsh.lookup(ticketId)?;
        let state = reg.state.lock();
        state.computed.currentId(route, modelId).map(str::to_owned)
    }
}

impl coda_local_kernel::acp::grok::GrokModelHost for ModelBridge {
    fn issueClaude(&self, ticket: &str, model: &str) -> Result<Zeroizing<String>, String> {
        self.claude.issueClaude(ticket, model)
    }
    fn releaseClaude(&self, token: &str) {
        self.claude.releaseClaude(token);
    }

    fn registerClaude(&self, directory: String) -> CodexHostFuture<'_, Result<CodexBridgeTicket, String>> {
        let claude = self.claude.clone();
        let entrances = self.entrances();
        Box::pin(async move { claude.register(directory, entrances).await })
    }

    fn revokeClaude(&self, ticketId: &str) {
        self.claude.revoke(ticketId);
    }

    fn registerGrok(&self, directory: String) -> CodexHostFuture<'_, Result<CodexBridgeTicket, String>> {
        let grok = self.grok.clone();
        let entrances = self.entrances();
        Box::pin(async move { grok.register(directory, entrances).await })
    }

    fn revokeGrok(&self, ticketId: &str) {
        self.grok.revoke(ticketId);
    }
}

impl CodexModelHost for ModelBridge {
    fn register(&self, directory: String) -> CodexHostFuture<'_, Result<CodexBridgeTicket, String>> {
        let codex = self.codex.clone();
        let entrances = self.entrances();
        Box::pin(async move { codex.register(directory, entrances).await })
    }
    fn revoke(&self, ticketId: &str) {
        self.codex.revoke(ticketId);
    }
    fn onRetry(&self, sink: RetrySink) {
        self.codex.onRetry(sink);
    }

    fn onSearch(&self, gate: SearchGate) {
        self.codex.onSearch(gate);
    }
    fn catalog(&self, directory: String) -> CodexHostFuture<'_, CodexCodaCatalog> {
        let codex = self.codex.clone();
        Box::pin(async move { codex.catalog(&directory).await })
    }
}

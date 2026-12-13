//! 持久回合属于宿主，页面只拥有一次订阅。准备、执行和收尾期间都可以停止。
#![allow(non_snake_case)]
mod background;
pub(crate) mod shutdown;
use shutdown::Shutdown;
mod input;
mod paired;
pub use paired::PairedRoots;
pub mod single;

use crate::{
    events::{self, EventWriter, StreamKind},
    request::{RequestContext, RequestSource},
};
use async_trait::async_trait;
use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
pub use input::TurnInput;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Bot,
    Work,
}

pub use crate::turnError::TurnError;

impl TurnError {
    pub(crate) fn response(self) -> Response {
        let data = self.code.as_ref().map(|code| json!({"code":code}));
        let mut response = (
            self.status,
            Json(json!({"code":self.status.as_u16(), "data":data, "message":self.message})),
        )
            .into_response();
        if let Some(code) = self.code {
            response.extensions_mut().insert(ErrorCode(code));
        }
        response
    }
}

/// 随响应扩展带出业务错误码，供路由入口写诊断日志。
#[derive(Clone)]
pub(crate) struct ErrorCode(pub(crate) String);

pub struct TurnRequest {
    pub background: Option<crate::delegation::background::BackgroundTurn>,
    pub entry: Entry,
    pub context: RequestContext,
    pub input: TurnInput,
    /// Coda 内部追踪与收据使用该线程；向页面发布的 session.file 仍使用外部名字。
    pub botThread: Option<String>,
}

#[derive(Clone, Default)]
pub struct TurnSignals {
    /// Work 画布 / Coda 工作台桥的寿命。
    pub pageReleased: CancellationToken,
    /// Coda 的答卡在断页后仍存活，停止或回合结束才释放。
    pub questionsReleased: CancellationToken,
    pub cancelled: CancellationToken,
    /// 页面流断开或显式释放工作区租约触发的断页信号（独立于 cancelled）。
    pub detached: CancellationToken,
    /// 工作区租约被其他客户端强制接管触发的失租信号（独立于 cancelled）。
    pub leaseLost: CancellationToken,
    /// 宿主停服信号（cancelled 的父令牌）；会话目标据此区分应用退出与主人停止。
    pub shutdown: CancellationToken,
}
impl TurnSignals {
    fn detach(&self, entry: Entry) {
        if !self.cancelled.is_cancelled() {
            self.detached.cancel();
        }
        self.pageReleased.cancel();
        if entry == Entry::Work {
            self.stop();
        }
    }
    pub(crate) fn loseLease(&self) {
        self.leaseLost.cancel();
        self.stop();
    }
    fn stop(&self) {
        self.cancelled.cancel();
        self.releaseBridges();
    }
    fn releaseBridges(&self) {
        self.pageReleased.cancel();
        self.questionsReleased.cancel();
    }
}

pub struct PreparedTurn {
    /// 预检须返回已授权的规范化工作区和实际会话文件名，新建 Work 时由历史模块分配。
    pub workspace: PathBuf,
    pub file: String,
    pub execution: Arc<dyn TurnExecution>,
}

#[async_trait]
pub trait TurnHost: Send + Sync {
    /// 返回连接被授予的规范化绝对根；宿主未装配共享目录时拒绝配对入口。
    async fn pairedRoots(&self, _peer: &str) -> Result<PairedRoots, TurnError> {
        Err(TurnError::forbidden("共享连接未获得工作区授权"))
    }
    /// 解析并校验 Work 请求目录，供显式停止与预检期 pending 登记定位同一规范化工作区。
    fn resolveWorkDirectory(
        &self,
        _context: &RequestContext,
        _directory: &str,
    ) -> Result<PathBuf, TurnError> {
        Err(TurnError::forbidden("工作区不可用"))
    }
    /// 在发头前校验工作区/lease、配对设备目录和引用、附件/提及/画布结构与请求模型。
    /// 显式追加只验证输入，不加载请求里选的模型。不得在此开始内核或追加历史。
    async fn preflight(
        &self,
        request: &TurnRequest,
        signals: &TurnSignals,
    ) -> Result<PreparedTurn, TurnError>;
}

#[async_trait]
pub trait TurnExecution: Send + Sync {
    /// 配对目录与附件授权通过后才读取会话历史，冲突仍能在发出流响应头前返回。
    fn preflightHistory(&self, request: &TurnRequest) -> Result<(), TurnError>;
    /// Coda 按来源建 profile；Work 绑定工程与两座页面桥。
    async fn run(
        &self,
        request: &TurnRequest,
        signals: &TurnSignals,
        output: &mut TurnOutput,
    ) -> Result<(), TurnError>;
    /// 仅在同一活跃回合内执行，内核未准备好或存在待答卡时拒绝。不得重新选择模型。
    async fn append(&self, text: &str) -> Result<(), TurnError> {
        let steering = self
            .steering()
            .ok_or_else(|| TurnError::busy("内核正在准备本轮会话，请稍后再发"))?;
        steering.accept(text, text.to_owned()).await
    }
    /// 内核会话就绪后始终返回属于本持久回合的同一队列。
    fn steering(&self) -> Option<Arc<crate::steering::Steering>> {
        None
    }
    /// 宿主内部发起的 bot 转达，与已认证的跨设备连接是两个不同来源。
    fn relayedMessage(&self) -> bool {
        false
    }
    /// Work 主线程不能插话；持有父会话的子线程由历史适配器明确开启。
    fn appendableChild(&self) -> bool {
        false
    }
    fn pendingQuestion(&self) -> bool;
    #[cfg(feature = "harness")]
    fn harnessOwner(&self) -> Option<crate::interactions::Owner> {
        None
    }
    /// 由历史权威跟踪事件；收据须和首次 userMessage（含 id）或 accepted 一起记入实际线程。
    async fn record(&self, event: &Value, receipt: Option<Uuid>) -> Result<(), TurnError>;
}

pub struct TurnOutput {
    deviceTurn: bool,
    writer: EventWriter,
    execution: Arc<dyn TurnExecution>,
    receipt: Option<Uuid>,
    publicBot: Option<String>,
    signals: TurnSignals,
    terminal: Option<Result<Value, TurnError>>,
    terminalNoCharge: bool,
    historyCursor: Option<String>,
    admission: Option<Arc<tokio::sync::Mutex<()>>>,
    ending: Option<CancellationToken>,
}
impl TurnOutput {
    /// G 在原生事件循环内逐帧调用，追加收据和已投递文字共用准入锁。
    pub async fn kernelFrame(
        &mut self,
        frame: coda_kernel::RunFrame,
        mapper: &mut events::EventMapper,
    ) -> Result<(), TurnError> {
        let _guard = if matches!(frame, coda_kernel::RunFrame::InputDelivered(_)) {
            match self.admission.clone() {
                Some(lock) => Some(lock.lock_owned().await),
                None => None,
            }
        } else {
            None
        };
        let steering = self
            .execution
            .steering()
            .ok_or_else(|| TurnError::busy("内核会话尚未建立"))?;
        let mut cursor = self.historyCursor.clone();
        for event in steering.publicFrames(frame, mapper, &mut cursor)? {
            self.emit(event).await?;
        }
        self.historyCursor = cursor.or(self.historyCursor.take());
        Ok(())
    }
    /// 先登记再推送，订阅已断开也会完成历史跟踪。终态只由入口产生。
    pub async fn emit(&mut self, event: Value) -> Result<(), TurnError> {
        if self.terminal.is_some() {
            return Err(TurnError::bad("回合结束后收到事件"));
        }
        if matches!(event["type"].as_str(), Some("done" | "error")) {
            if let Some(ending) = &self.ending {
                ending.cancel();
            }
            if event["type"] == "error" && event["noCharge"].as_bool() == Some(true) {
                self.terminalNoCharge = true;
            }
            self.terminal = Some(if event["type"] == "error" {
                Err(TurnError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    message: event["message"]
                        .as_str()
                        .unwrap_or("服务暂时不可用，请稍后再试")
                        .into(),
                    code: event["code"].as_str().map(str::to_owned),
                })
            } else {
                Ok(event)
            });
            return Ok(());
        }
        self.publish(event).await
    }
    async fn publish(&mut self, mut event: Value) -> Result<(), TurnError> {
        let receipt = matches!(event["type"].as_str(), Some("userMessage" | "accepted"))
            .then_some(self.receipt)
            .flatten();
        self.execution.record(&event, receipt).await?;
        if self.deviceTurn && event["type"] == "question" {
            crate::interactions::projectDeviceCard(&mut event);
        }
        if event["type"] == "userMessage"
            && let Some(id) = event["id"].as_str()
        {
            self.historyCursor = Some(id.into());
        }
        if receipt.is_some() {
            self.receipt = None;
        }
        if event["type"] == "session"
            && let Some(bot) = &self.publicBot
        {
            event["file"] = json!(bot);
        }
        if event["type"] == "goalEvent" {
            self.writer.send(&event).await;
        } else {
            tokio::select! { biased; _ = self.signals.pageReleased.cancelled() => {}, _ = self.writer.send(&event) => {} }
        }
        Ok(())
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
enum Key {
    Bot(String),
    Work(PathBuf, String),
}
impl Key {
    fn bot(file: &str) -> Self {
        Self::Bot(sessionName(file))
    }
    fn work(cwd: PathBuf, file: String) -> Self {
        Self::Work(workspaceKey(&cwd), sessionName(&file))
    }
}
fn workspaceKey(cwd: &std::path::Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(cwd.to_string_lossy().to_lowercase())
    } else {
        cwd.to_path_buf()
    }
}
fn sessionName(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_owned()
    }
}

struct Running {
    source: RequestSource,
    botPeer: Option<String>,
    harnessEpoch: Option<Uuid>,
    lease: Option<String>,
    ending: CancellationToken,
    admission: Arc<tokio::sync::Mutex<()>>,
    failure: Mutex<Option<TurnError>>,
    localOwner: bool,
    signals: TurnSignals,
    execution: Arc<dyn TurnExecution>,
    settled: CancellationToken,
    repair: Mutex<Option<Arc<crate::steering::Steering>>>,
}
type Runs = Arc<Mutex<HashMap<Key, Arc<Running>>>>;
struct Lease {
    runs: Runs,
    key: Key,
    active: Arc<Running>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.active.signals.releaseBridges();
        if self.active.repair.lock().unwrap().is_none() {
            self.runs.lock().unwrap().remove(&self.key);
        }
        self.active.settled.cancel();
    }
}
enum Slot {
    New(Lease),
    Existing(Arc<Running>),
    Ended,
}

struct Pending {
    key: Key,
    source: RequestSource,
    botPeer: Option<String>,
    harnessEpoch: Option<Uuid>,
    localOwner: bool,
    lease: Option<String>,
    signals: TurnSignals,
}
type PendingRuns = Arc<Mutex<HashMap<Uuid, Pending>>>;
struct Registration(PendingRuns, Uuid);
impl Drop for Registration {
    fn drop(&mut self) {
        self.0.lock().unwrap().remove(&self.1);
    }
}

#[derive(Clone)]
pub struct Turns {
    pub(crate) shutdown: Shutdown,
    host: Arc<dyn TurnHost>,
    runs: Runs,
    pending: PendingRuns,
    background: Arc<std::sync::OnceLock<Arc<crate::media::BackgroundActivity>>>,
}
impl Turns {
    pub fn new(host: Arc<dyn TurnHost>) -> Self {
        Self {
            host,
            runs: Default::default(),
            pending: Default::default(),
            shutdown: Default::default(),
            background: Arc::new(std::sync::OnceLock::new()),
        }
    }
    pub fn setBackground(&self, bg: Arc<crate::media::BackgroundActivity>) {
        let _ = self.background.set(bg);
    }
    pub fn activeCount(&self) -> usize {
        let running = self.runs.lock().unwrap().len();
        let pending = self.pending.lock().unwrap().len();
        running + pending
    }
    pub(crate) fn signals(&self) -> TurnSignals {
        let cancelled = self.shutdown.stopped.child_token();
        TurnSignals {
            pageReleased: cancelled.child_token(),
            questionsReleased: cancelled.child_token(),
            cancelled,
            detached: CancellationToken::new(),
            leaseLost: CancellationToken::new(),
            shutdown: self.shutdown.stopped.clone(),
        }
    }
    pub(crate) async fn detachWorkspace(&self, workspace: &std::path::Path, client: &str) {
        let target = workspaceKey(workspace);
        let settled: Vec<CancellationToken> = {
            let pending = self.pending.lock().unwrap();
            for item in pending.values() {
                if let Key::Work(cwd, _) = &item.key
                    && cwd == &target
                    && item.lease.as_deref() == Some(client)
                {
                    item.signals.detach(Entry::Work);
                }
            }
            let runs = self.runs.lock().unwrap();
            runs.iter()
                .filter_map(|(key, active)| match key {
                    Key::Work(cwd, _)
                        if cwd == &target && active.lease.as_deref() == Some(client) =>
                    {
                        active.signals.detach(Entry::Work);
                        Some(active.settled.clone())
                    }
                    _ => None,
                })
                .collect()
        };
        if settled.is_empty() {
            return;
        }
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            for token in settled {
                token.cancelled().await;
            }
        })
        .await;
    }
    pub(crate) fn revokeWorkspace(&self, workspace: &std::path::Path, newClient: &str) {
        let target = workspaceKey(workspace);
        let pending = self.pending.lock().unwrap();
        for item in pending.values() {
            if let Key::Work(cwd, _) = &item.key
                && cwd == &target
                && item.lease.as_deref() != Some(newClient)
            {
                item.signals.loseLease();
            }
        }
        let runs = self.runs.lock().unwrap();
        for (key, active) in runs.iter() {
            if let Key::Work(cwd, _) = key
                && cwd == &target
                && active.lease.as_deref() != Some(newClient)
            {
                active.signals.loseLease();
            }
        }
    }
    pub(crate) async fn settleRepairs(&self) -> Result<(), TurnError> {
        let runs: Vec<_> = self
            .runs
            .lock()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut error = None;
        for (key, run) in runs {
            if let Err(e) = self.repair(&key, &run).await {
                error = Some(e);
            }
        }
        error.map_or(Ok(()), Err)
    }
    fn register(&self, key: Key, context: &RequestContext, signals: &TurnSignals) -> Registration {
        let id = Uuid::new_v4();
        self.pending.lock().unwrap().insert(
            id,
            Pending {
                key,
                source: context.source.clone(),
                botPeer: context.botPermit.as_ref().map(|p| p.peer.clone()),
                harnessEpoch: context.harnessEpoch,
                localOwner: context.localOwner,
                lease: context.lease.clone(),
                signals: signals.clone(),
            },
        );
        Registration(self.pending.clone(), id)
    }
    fn reserve(
        &self,
        key: Key,
        req: &TurnRequest,
        signals: &TurnSignals,
        execution: &Arc<dyn TurnExecution>,
    ) -> Slot {
        let mut runs = self.runs.lock().unwrap();
        if let Some(run) = runs.get(&key) {
            return Slot::Existing(run.clone());
        }
        if req.input.append {
            return Slot::Ended;
        }
        let active = Arc::new(Running {
            source: req.context.source.clone(),
            botPeer: req.context.botPermit.as_ref().map(|p| p.peer.clone()),
            harnessEpoch: req.context.harnessEpoch,
            lease: req.context.lease.clone(),
            ending: CancellationToken::new(),
            admission: Default::default(),
            failure: Default::default(),
            localOwner: req.context.localOwner,
            signals: signals.clone(),
            execution: execution.clone(),
            settled: CancellationToken::new(),
            repair: Default::default(),
        });
        runs.insert(key.clone(), active.clone());
        Slot::New(Lease {
            runs: self.runs.clone(),
            key,
            active,
        })
    }
    // 补写失败时保留原队列；下次普通请求先修复，再允许新回合使用同一会话。
    // 调用方持有 admission，settled 保证旧 Lease 已释放。
    async fn repair(&self, key: &Key, active: &Arc<Running>) -> Result<(), TurnError> {
        let pending = active.repair.lock().unwrap().clone();
        if let Some(steering) = pending {
            steering.finish().await?;
            active.repair.lock().unwrap().take();
            let mut runs = self.runs.lock().unwrap();
            if runs.get(key).is_some_and(|run| Arc::ptr_eq(run, active)) {
                runs.remove(key);
            }
        }
        Ok(())
    }
    /// 仅从已验证设备及控制代次的专用入口到达，不改变原回合执行身份。
    #[cfg(feature = "harness")]
    pub(crate) async fn controlHarness(
        &self,
        directory: &std::path::Path,
        file: &str,
        source: &RequestSource,
        action: &str,
        input: &Value,
        hub: &crate::interactions::Interactions,
    ) -> Result<(), TurnError> {
        let key = Key::work(directory.to_owned(), file.to_owned());
        let active = self
            .runs
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or_else(TurnError::ended)?;
        let _turn = active.admission.lock().await;
        if active.settled.is_cancelled()
            || active.signals.cancelled.is_cancelled()
            || !active.localOwner
            || active.execution.relayedMessage()
            || !(matches!(active.source, RequestSource::Local)
                || active.harnessEpoch.is_some() && active.source == *source)
        {
            return Err(TurnError::ended());
        }
        let owner = active
            .execution
            .harnessOwner()
            .ok_or_else(TurnError::ended)?;
        if owner.directory != directory {
            return Err(TurnError::forbidden("工程已变化"));
        }
        match action {
            "cancel" => active.signals.stop(),
            "prompt" => {
                if active.execution.pendingQuestion() {
                    return Err(TurnError::busy("请先处理待答问题"));
                }
                let text = input["text"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && s.len() <= 128000)
                    .ok_or_else(|| TurnError::bad("输入内容无效"))?;
                active.execution.append(text).await?;
            }
            "answer" => {
                let mut body = input.clone();
                body.as_object_mut()
                    .ok_or_else(|| TurnError::bad("无效答复"))?
                    .insert("directory".into(), json!(directory));
                let (_, callId, answer) = crate::interactions::parseAnswerBody(&body)?;
                hub.answerHarness(&owner, &callId, source, &answer)?;
            }
            _ => return Err(TurnError::bad("未知会话操作")),
        }
        Ok(())
    }

    async fn stop(&self, key: &Key, context: &RequestContext) -> Response {
        let isWork = matches!(key, Key::Work(_, _));
        let mayStopBot = |peer: Option<&str>| match (peer, context.botPermit.as_ref()) {
            (None, None) => true,
            (Some(_), None) => context.localOwner && matches!(context.source, RequestSource::Local),
            (Some(key), Some(proof)) => context.botKernelOwner() && proof.peer == key,
            (None, Some(_)) => false,
        };
        // 可信接力发起的在途任务不归普通同账号接力。电脑本机收回后可从本机页面停止，
        // 当前获准的手机则只能走已核验代次的 controlHarness。
        let canStop =
            |source: &RequestSource, owner: bool, lease: &Option<String>, epoch: Option<Uuid>| {
                if epoch.is_some() {
                    return context.localOwner && matches!(context.source, RequestSource::Local);
                }
                source == &context.source && owner == context.localOwner && lease == &context.lease
            };
        let active = {
            let pending = self.pending.lock().unwrap();
            let requests = pending.values().filter(|item| &item.key == key);
            if matches!(context.source, RequestSource::Paired(_))
                && requests.clone().any(|item| item.source != context.source)
            {
                return context.error(TurnError::forbidden("共享连接不能停止其他设备的对话"));
            }
            if isWork
                && requests.clone().any(|item| {
                    !canStop(
                        &item.source,
                        item.localOwner,
                        &item.lease,
                        item.harnessEpoch,
                    )
                })
            {
                return context.error(TurnError::forbidden("不能停止其他客户端的对话"));
            }
            let active = self.runs.lock().unwrap().get(key).cloned();
            if !isWork
                && (requests
                    .clone()
                    .any(|item| !mayStopBot(item.botPeer.as_deref()))
                    || active
                        .as_ref()
                        .is_some_and(|item| !mayStopBot(item.botPeer.as_deref())))
            {
                return context.error(TurnError::forbidden("请在发起此对话的设备或电脑上停止"));
            }
            for item in requests {
                item.signals.stop();
            }
            active
        };
        if let Some(active) = active {
            if matches!(context.source, RequestSource::Paired(_)) && context.source != active.source
            {
                return context.error(TurnError::forbidden("共享连接不能停止其他设备的对话"));
            }
            if isWork
                && !canStop(
                    &active.source,
                    active.localOwner,
                    &active.lease,
                    active.harnessEpoch,
                )
            {
                return context.error(TurnError::forbidden("不能停止其他客户端的对话"));
            }
            if active.settled.is_cancelled() {
                let _guard = active.admission.lock().await;
                if let Err(err) = self.repair(key, &active).await {
                    return context.error(err);
                }
                return Json(json!({"code":200,"data":null})).into_response();
            }
            active.signals.stop();
            active.settled.cancelled().await;
            if let Some(err) = active.failure.lock().unwrap().clone() {
                return context.error(err);
            }
        }
        Json(json!({"code":200,"data":null})).into_response()
    }

    pub async fn handle(&self, entry: Entry, context: RequestContext, body: Value) -> Response {
        let input = match TurnInput::parse(entry, body) {
            Ok(input) => input,
            Err(err) => return context.error(err),
        };
        if (input.localKernel.is_some() || context.botPermit.is_some()) && !context.botKernelOwner()
        {
            return context.error(TurnError::forbidden("仅限本机主人或已授权的主工作机接力"));
        }
        let paired = matches!(context.source, RequestSource::Paired(_));
        if paired && input.goal.is_some() {
            return context.error(TurnError::forbidden("共享连接不支持会话目标"));
        }
        let botThread = (entry == Entry::Bot)
            .then_some(input.sessionFile.as_ref())
            .flatten()
            .map(|file| {
                if paired {
                    format!("devices/{file}")
                } else {
                    file.clone()
                }
            });
        let botKey = botThread.as_deref().map(Key::bot);
        if let Some(key) = &botKey
            && input.stop
        {
            return self.stop(key, &context).await;
        }
        let workKey = if entry == Entry::Work {
            if input.stop {
                let workspace = match self
                    .host
                    .resolveWorkDirectory(&context, input.directory.as_deref().unwrap_or_default())
                {
                    Ok(ws) => ws,
                    Err(err) => return context.error(err),
                };
                let Some(file) = input.sessionFile.clone() else {
                    return context.error(TurnError::bad("参数错误"));
                };
                let key = Key::work(workspace, file);
                return self.stop(&key, &context).await;
            }
            input
                .directory
                .as_deref()
                .and_then(|dir| self.host.resolveWorkDirectory(&context, dir).ok())
                .map(|ws| Key::work(ws, input.sessionFile.clone().unwrap_or_default()))
        } else {
            None
        };
        // 显式追加绑定请求进入时的活动回合。异步预检期间即使同名会话重开也不会串轮。
        let appendTarget = if input.append {
            botKey
                .as_ref()
                .and_then(|key| self.runs.lock().unwrap().get(key).cloned())
        } else {
            None
        };
        let bgGuard = if entry == Entry::Bot && matches!(context.source, RequestSource::Local) {
            if let Some(bg) = self.background.get() {
                match bg.enter().await {
                    Ok(guard) => Some(guard),
                    Err(err) => return context.error(err),
                }
            } else {
                None
            }
        } else {
            None
        };
        let request = TurnRequest {
            background: None,
            entry,
            context: context.clone(),
            input,
            botThread,
        };
        let signals = self.signals();
        let pending = botKey
            .or(workKey)
            .map(|key| self.register(key, &context, &signals));
        self.start(request, signals, pending, appendTarget, bgGuard)
            .await
    }
    async fn start(
        &self,
        request: TurnRequest,
        signals: TurnSignals,
        pending: Option<Registration>,
        appendTarget: Option<Arc<Running>>,
        bgGuard: Option<crate::media::tasks::BackgroundActivityGuard>,
    ) -> Response {
        let entry = request.entry;
        let background = request.background.is_some();
        let context = request.context.clone();
        let worker = match self.shutdown.enter() {
            Ok(guard) => guard,
            Err(err) => return context.error(err),
        };
        let detach = signals.clone();
        let (writer, response) = events::channelUntil(
            StreamKind::Persistent,
            self.shutdown.stopped.clone(),
            move || {
                if background {
                    detach.stop()
                } else {
                    detach.detach(entry)
                }
            },
        );
        let (head, ready) = oneshot::channel();
        let turns = self.clone();
        tokio::spawn(async move {
            let _worker = worker;
            let _bgGuard = bgGuard;
            // 已批准的手机回合独立于响应连接存活，但只能在同一份设备授权下运行。
            let revoked = request
                .context
                .botPermit
                .as_ref()
                .map(|p| p.revoked.clone());
            let stop = signals.clone();
            let execution = turns.serve(request, signals, pending, appendTarget, writer, head);
            tokio::pin!(execution);
            if let Some(revoked) = revoked {
                tokio::select! {biased;
                    _=revoked.cancelled()=>{stop.stop();execution.await;}
                    _=&mut execution=>{}
                }
            } else {
                execution.await;
            }
        });
        match ready.await {
            Ok(Ok(())) => response,
            Ok(Err(err)) => context.error(err),
            Err(_) => context.error(TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "服务暂时不可用，请稍后再试",
            )),
        }
    }
    async fn serve(
        &self,
        request: TurnRequest,
        signals: TurnSignals,
        pending: Option<Registration>,
        appendTarget: Option<Arc<Running>>,
        writer: EventWriter,
        head: oneshot::Sender<Result<(), TurnError>>,
    ) {
        let prepared = match self.host.preflight(&request, &signals).await {
            Err(err) => {
                let _ = head.send(Err(err));
                return;
            }
            Ok(prepared) => prepared,
        };
        if let RequestSource::Paired(peer) = &request.context.source {
            let allowed = self
                .host
                .pairedRoots(peer)
                .await
                .and_then(|roots| roots.authorize(&request, &prepared));
            if let Err(err) = allowed {
                let _ = head.send(Err(err));
                return;
            }
        }
        if let Err(err) = prepared.execution.preflightHistory(&request) {
            let _ = head.send(Err(err));
            return;
        }
        let key = request
            .botThread
            .as_deref()
            .map(Key::bot)
            .unwrap_or_else(|| Key::work(prepared.workspace, prepared.file));
        let mut slot = if request.input.append {
            appendTarget.map_or(Slot::Ended, Slot::Existing)
        } else {
            self.reserve(key.clone(), &request, &signals, &prepared.execution)
        };
        let _ = head.send(Ok(()));
        // 追加与终态落盘互斥；遇收尾，普通消息等释放后重新抢占，显式追加只属于原轮。
        let mut admission = None;
        let mut repairError = None;
        while let Slot::Existing(active) = &slot {
            let guard = active.admission.clone().lock_owned().await;
            if signals.cancelled.is_cancelled()
                || active.source != request.context.source
                || active.botPeer.as_deref()
                    != request.context.botPermit.as_ref().map(|p| p.peer.as_str())
                || active.harnessEpoch != request.context.harnessEpoch
                || active.localOwner != request.context.localOwner
            {
                break;
            }
            if request.background.is_some() || prepared.execution.relayedMessage() {
                break;
            }
            // 远程联调来信只开新回合：不并入进行中的回合，也不打断等提问的回合
            if request.input.linkMessageId.is_some() {
                break;
            }
            let ending = active.ending.is_cancelled() || active.signals.cancelled.is_cancelled();
            if ending && request.input.append {
                slot = Slot::Ended;
                break;
            }
            if active.settled.is_cancelled()
                && let Err(err) = self.repair(&key, active).await
            {
                repairError = Some(err);
                break;
            }
            if !ending {
                // 已签名回合不可被新的普通发送打断，特别是仍在等待真人授权的阶段。
                if active.botPeer.is_some()
                    || request.context.botPermit.is_some()
                    || request.input.localKernel.is_some()
                {
                    break;
                }
                if request.input.append
                    || request.input.goal.is_some()
                    || !active.execution.pendingQuestion()
                {
                    admission = Some(guard);
                    break;
                }
                active.signals.stop();
            }
            drop(guard);
            tokio::select! { _ = signals.cancelled.cancelled() => break, _ = active.settled.cancelled() => {} }
            slot = self.reserve(key.clone(), &request, &signals, &prepared.execution);
        }
        let execution = prepared.execution;
        let mut output = TurnOutput {
            deviceTurn: request.context.botPermit.is_some(),
            writer: writer.clone(),
            execution: execution.clone(),
            receipt: request.input.clientRequestId,
            publicBot: if request.botThread.is_some() {
                request.input.sessionFile.clone()
            } else {
                None
            },
            signals: signals.clone(),
            terminal: None,
            terminalNoCharge: false,
            historyCursor: None,
            admission: if let Slot::New(lease) = &slot {
                Some(lease.active.admission.clone())
            } else {
                None
            },
            ending: if let Slot::New(lease) = &slot {
                Some(lease.active.ending.clone())
            } else {
                None
            },
        };
        let mut outcome = if let Some(err) = repairError {
            Err(err)
        } else if signals.cancelled.is_cancelled() {
            Ok(())
        } else {
            match &slot {
                Slot::Ended => Err(TurnError::ended()),
                Slot::Existing(_) if request.background.is_some() || execution.relayedMessage() => {
                    Err(crate::steering::relayBusy())
                }
                Slot::Existing(active)
                    if active.botPeer.is_some()
                        || request.context.botPermit.is_some()
                        || request.input.localKernel.is_some() =>
                {
                    Err(TurnError::busy("请等待当前回复完成后再发送或切换内核"))
                }
                Slot::Existing(_) if request.input.linkMessageId.is_some() => Err(Self::linkBusy()),
                Slot::Existing(active) => Self::append(active, &request, &mut output).await,
                Slot::New(lease) => {
                    lease
                        .active
                        .execution
                        .run(&request, &signals, &mut output)
                        .await
                }
            }
        };
        if let Slot::New(lease) = &slot {
            lease.active.ending.cancel();
            admission = Some(lease.active.admission.clone().lock_owned().await);
            if let Some(steering) = lease.active.execution.steering() {
                let saved = async {
                    if let Err(err) = steering.finish().await {
                        *lease.active.repair.lock().unwrap() = Some(steering.clone());
                        return Err(err);
                    }
                    let mut cursor = output.historyCursor.clone();
                    for event in steering.deliveredSince(&mut cursor)? {
                        output.publish(event).await?;
                    }
                    Ok(())
                }
                .await;
                if saved.is_err() {
                    outcome = saved;
                }
            }
        }
        // 正常中止由执行器完成清理后返回 Ok；补写或落盘失败必须保留为 error。
        let noCharge = output.terminalNoCharge;
        let completion = outcome.and(
            output
                .terminal
                .unwrap_or_else(|| Ok(json!({"type":"done"}))),
        );
        let mut terminal = match &completion {
            Err(err) => errorEvent(request.entry, err),
            Ok(_) if signals.cancelled.is_cancelled() => json!({"type":"done","cancelled":true}),
            Ok(done) => done.clone(),
        };
        if terminal["type"] == "error" && noCharge && !terminal["noCharge"].is_boolean() {
            terminal["noCharge"] = json!(true);
        }
        let mut failure = completion.err();
        if let Err(err) = output.execution.record(&terminal, None).await {
            terminal = errorEvent(request.entry, &err);
            failure = Some(err);
        }
        if let Slot::New(lease) = &slot {
            *lease.active.failure.lock().unwrap() = failure;
        }
        drop(admission);
        drop(slot);
        drop(pending);
        signals.releaseBridges();
        if terminal["type"] == "error"
            && let Some(msg) = terminal["message"].as_str()
        {
            terminal["message"] = json!(request.context.translate(msg));
        }
        writer.send(&terminal).await;
    }
    /// 联调会话正在运行回合：来信留在队列里，页面在回合结束后重试投递。
    fn linkBusy() -> TurnError {
        TurnError::busy("联调会话正在运行回合，远端来信将在回合结束后投递")
    }

    async fn append(
        active: &Running,
        req: &TurnRequest,
        output: &mut TurnOutput,
    ) -> Result<(), TurnError> {
        if req.input.goal.is_some() {
            return Err(crate::goal::goalRunningError(
                "对话正在进行中，请先停止当前回复",
            ));
        }
        if active.source != req.context.source
            || active.harnessEpoch != req.context.harnessEpoch
            || active.localOwner != req.context.localOwner
        {
            return Err(TurnError::busy("这轮对话由其他设备发起，请等本轮结束"));
        }
        if active.execution.relayedMessage() {
            return Err(crate::steering::relayBusy());
        }
        if req.entry == Entry::Work && !active.execution.appendableChild() {
            return Err(TurnError::busy("对话正在运行，请等待回复完成"));
        }
        if matches!(req.context.source, RequestSource::Paired(_)) {
            return Err(TurnError::forbidden("只有本机主人能在回复中追加消息"));
        }
        if req.input.hasReferences() || req.input.resendFrom.is_some() {
            return Err(TurnError::bad("回复进行中只能追加文字"));
        }
        if req.input.text().is_empty() {
            return Err(TurnError::bad("请输入消息"));
        }
        let execution = active.execution.clone();
        if execution.pendingQuestion() {
            return Err(TurnError::busy("请先回答提问或授权，再追加消息"));
        }
        execution.append(req.input.text()).await?;
        output.execution = execution;
        output.emit(json!({"type":"accepted"})).await
    }
}

fn errorEvent(entry: Entry, err: &TurnError) -> Value {
    let mut event = json!({"type":"error","message":err.message});
    if let Some(code) = &err.code
        && (entry == Entry::Bot
            || matches!(
                code.as_str(),
                "leaseLost"
                    | "GOAL_ALREADY_EXISTS"
                    | "GOAL_CONFLICT"
                    | "GOAL_RUNNING"
                    | "REQUEST_LIMIT"
                    | "MODEL_COMPLETE"
                    | "MODEL_CONTEXT_LIMIT"
                    | "MODEL_OUTPUT_TRUNCATED"
                    | "MODEL_STREAM_TIMEOUT"
                    | "MODEL_CONTENT_REFUSED"
                    | "MODEL_INVALID_RESPONSE"
            ))
    {
        event["code"] = json!(code);
    }
    event
}

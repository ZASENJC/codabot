//! SSH 连接池：每主机一条 `russh` 连接（`nodelay`、keepalive、断线指数退避重连、会话通道配额），
//! 认证（agent / keyFile / vaultKey / password / keyboard-interactive）、主机公钥校验，
//! 拒绝一切服务端发起的通道，并按 [`super::pty::PtySpec`] 打开 PTY 通道（设计 §3.1、§4.1）。

use super::api::{ConnectRequest, ConnectResult, ConnectionStatus, Event, HostState, KnownHostsMatch};
use super::auth::{self, AuthStep, KiPrompt};
use super::hosts::{HostRecord, HostStore};
use super::knownHosts::{UserKnownHosts, checkUserKnownHosts};
use super::ptyChannel::{self, OpenFail};
use super::execStream::{ExecStream, StreamClass};
use super::remoteExec::{self, ExecOptions, ExecOutput, execTimeout};
use super::pty::{PtyIo, PtySpec};
use super::stream::StreamRegistry;
use super::transport::{self, ClientHandler, DialError, Presented, Via};
use super::{RemoteError, SecretStore};
use parking_lot::Mutex;
use russh::Disconnect;
use russh::Channel;
use russh::client::{Handle, Msg};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore, broadcast, watch};
use tokio::task::JoinHandle;

/// 远端 `MaxSessions` 临时紧张时，等待通道释放的重试次数与退避间隔。
const channelRetryMax: usize = 5;
const channelRetryDelay: Duration = Duration::from_millis(120);
/// 没有瞬时后台通道在途时，`openPty` 遇拒绝仍重试一次以避开刚关闭通道的远端回收竞态。
const ptyIdleRetryMax: usize = 1;
/// 半认证（等待用户作答）会话的保留时间。
const promptTtl: Duration = Duration::from_secs(120);
const reconnectFirst: Duration = Duration::from_secs(1);
const reconnectMax: Duration = Duration::from_secs(60);
const rttInterval: Duration = Duration::from_secs(30);
/// `verify` 探活的等待上限：睡眠唤醒或切换网络后，半死连接须在此时间内被识别并重连。
const verifyTimeout: Duration = Duration::from_secs(3);
/// 打开会话通道的等待上限：服务端不回应时及时超时并归还信号量许可或辅助通道配额。
const channelOpenTimeout: Duration = Duration::from_secs(20);
/// 同一主机同时在途的短命令数（设计 §4.1：短命令排队复用，并发上限 4，通道紧张时退让重试）。
const shortCommandsMax: usize = 4;
/// 长驻辅助通道（常驻 SFTP 与改动监听各 1 个）的上限。
const auxMax: u32 = 2;
/// 同步引擎的流式通道：改动监听最多 2 条（多绑定时多余的退回轮询）、批量传输最多 2 条（设计 §6.12）。
const watchStreamsMax: usize = 2;
const bulkStreamsMax: usize = 2;
/// 中栏会话记录跟读的流式通道配额（每主机）。
const tailStreamsMax: usize = 4;

/// 连接池对内事件：终端层据此接回 tmux 会话或标记重连中，上传与转发层据此清扫、重建状态。
#[derive(Clone, Debug)]
pub(crate) enum PoolEvent {
    /// 认证完成、连接可用（含自动重连成功）。
    Connected { hostId: String },
    /// 连接意外中断；`retrying` 为正在自动重连，`false` 表示已放弃（需用户手动重连）。
    Lost { hostId: String, retrying: bool },
    /// 用户断开或删除主机。
    Disconnected { hostId: String },
}

/// 长驻辅助会话通道（如常驻 SFTP）；丢弃时归还配额。连接代次变化后该通道随旧连接失效。
pub(crate) struct AuxChannel {
    pub channel: Channel<Msg>,
    /// 打开时的连接代次，供调用方判断缓存是否属于当前连接。
    pub epoch: u64,
    _guard: AuxGuard,
}

struct AuxGuard {
    conn: Arc<HostConn>,
    epoch: u64,
}

impl Drop for AuxGuard {
    fn drop(&mut self) {
        let mut d = self.conn.data.lock();
        if d.epoch == self.epoch {
            d.aux = d.aux.saturating_sub(1);
        }
    }
}

type SshHandle = Handle<ClientHandler>;

#[derive(Clone)]
pub(crate) struct ConnectionPool {
    inner: Arc<PoolInner>,
}

struct PoolInner {
    /// 凭据由 [`HostStore`] 统一读取；此处仅持有以满足构造签名与保持生命周期一致。
    _secrets: Arc<dyn SecretStore>,
    streams: Arc<StreamRegistry>,
    conns: Mutex<HashMap<String, Arc<HostConn>>>,
    attempts: Mutex<HashMap<String, Attempt>>,
    events: broadcast::Sender<PoolEvent>,
}

struct HostConn {
    hostId: String,
    data: Mutex<ConnData>,
    /// 短命令并发配额（跨连接代次共用）。
    shortCommands: Arc<Semaphore>,
    /// 同步引擎的流式通道配额：常驻改动监听与批量传输各自独立。
    watchSlots: Arc<Semaphore>,
    bulkSlots: Arc<Semaphore>,
    tailSlots: Arc<Semaphore>,
    /// 唤醒退避等待中的重连任务，立即进行下一次重试；正在拨号时记下一次，该次失败后马上再试。
    retryNow: Notify,
    /// 每次对外发布状态（含一次重连尝试失败）时变化，供 `verify` 等到结果。
    changes: watch::Sender<()>,
}

struct ConnData {
    status: ConnectionStatus,
    error: Option<String>,
    used: u32,
    /// 已占用的长驻辅助通道数（不计入终端数）。
    aux: u32,
    /// 服务端拒绝开通道时观测到的单连接会话上限（仅用于后台并发退让与状态汇报，不拦截新终端）。
    observedLimit: Option<u32>,
    rttMs: Option<u32>,
    handle: Option<Arc<SshHandle>>,
    /// 连接代次：用户操作或新连接建立都会递增，使旧监控、旧通道与旧重连任务自动失效。
    epoch: u64,
    /// 本次连接经过了人工交互认证（断线后不能静默重连）。
    interactive: bool,
    store: Option<HostStore>,
    reconnect: Option<JoinHandle<()>>,
}

impl ConnData {
    fn new() -> Self {
        Self {
            status: ConnectionStatus::Disconnected,
            error: None,
            used: 0,
            aux: 0,
            observedLimit: None,
            rttMs: None,
            handle: None,
            epoch: 0,
            interactive: false,
            store: None,
            reconnect: None,
        }
    }
}

/// 等待用户作答 keyboard-interactive 的半认证会话。
struct Attempt {
    hostId: String,
    handle: SshHandle,
    closed: watch::Receiver<bool>,
    promptCount: usize,
    epoch: u64,
    timer: JoinHandle<()>,
}

/// 第一段承载：可以拨号，或跳板链上某一跳在等用户确认指纹 / 作答（该跳的结果原样交给前端）。
enum Carrier {
    Ready(Via),
    Pending(ConnectResult),
}

/// 开始连接前的判定。
enum Begin {
    AlreadyConnected(HostState),
    /// `resuming`：打断了正在进行的自动重连，因网络类原因失败时须回到重连循环。
    Go { epoch: u64, resuming: bool },
}

/// 重连尝试的结局，附原因。
enum Retry {
    Again(String),
    Stop(String),
}

impl Retry {
    fn of(e: RemoteError) -> Self {
        if retryable(&e) { Self::Again(e.message) } else { Self::Stop(e.message) }
    }
}

/// 自动重连可以继续重试的失败：网络类与钥匙串暂时不可用；认证失败、指纹变更、需要确认或作答则停下等用户。
fn retryable(e: &RemoteError) -> bool {
    matches!(e.code, Some("CONNECT_FAILED" | "VAULT_UNAVAILABLE"))
}

fn connectFailed(message: impl Into<String>) -> RemoteError {
    RemoteError::new(502, Some("CONNECT_FAILED"), message)
}

fn notConnected() -> RemoteError {
    RemoteError::conflict("NOT_CONNECTED", "主机尚未连接")
}

fn promptExpired() -> RemoteError {
    RemoteError::conflict("PROMPT_EXPIRED", "验证已过期，请重新连接")
}

fn sessionLimit(terminals: u32) -> RemoteError {
    let message = if terminals > 0 {
        format!("服务器 SSH 会话通道已满（当前已开 {terminals} 个终端，文件与后台任务共用配额），可关闭闲置终端，或在服务器 sshd_config 调大 MaxSessions 后重连")
    } else {
        "服务器 SSH 会话通道已满（文件与后台任务已占满配额），请稍后重试，或在服务器 sshd_config 调大 MaxSessions 后重连".to_owned()
    };
    RemoteError::conflict("SESSION_LIMIT", message)
}

fn channelExhausted() -> RemoteError {
    RemoteError::conflict("SESSION_LIMIT", "服务器 SSH 会话通道已满，请关闭闲置终端后重试，或在服务器 sshd_config 调大 MaxSessions 后重连")
}

fn activeNonPtyCount(conn: &HostConn, d: &ConnData) -> u32 {
    let shortInFlight = shortCommandsMax.saturating_sub(conn.shortCommands.available_permits());
    let watchInFlight = watchStreamsMax.saturating_sub(conn.watchSlots.available_permits());
    let bulkInFlight = bulkStreamsMax.saturating_sub(conn.bulkSlots.available_permits());
    let tailInFlight = tailStreamsMax.saturating_sub(conn.tailSlots.available_permits());
    let streams = (shortInFlight + watchInFlight + bulkInFlight + tailInFlight).min(u32::MAX as usize) as u32;
    d.aux.saturating_add(streams)
}

impl ConnectionPool {
    pub(crate) fn new(secrets: Arc<dyn SecretStore>, streams: Arc<StreamRegistry>) -> Self {
        let (events, _) = broadcast::channel(64);
        Self { inner: Arc::new(PoolInner { _secrets: secrets, streams, conns: Mutex::new(HashMap::new()), attempts: Mutex::new(HashMap::new()), events }) }
    }

    // ---- 状态 ----

    fn conn(&self, hostId: &str) -> Arc<HostConn> {
        let mut conns = self.inner.conns.lock();
        conns.entry(hostId.to_owned()).or_insert_with(|| Arc::new(HostConn { hostId: hostId.to_owned(), data: Mutex::new(ConnData::new()), shortCommands: Arc::new(Semaphore::new(shortCommandsMax)), watchSlots: Arc::new(Semaphore::new(watchStreamsMax)), bulkSlots: Arc::new(Semaphore::new(bulkStreamsMax)), tailSlots: Arc::new(Semaphore::new(tailStreamsMax)), retryNow: Notify::new(), changes: watch::channel(()).0 })).clone()
    }

    fn existing(&self, hostId: &str) -> Option<Arc<HostConn>> {
        self.inner.conns.lock().get(hostId).cloned()
    }

    /// 某主机当前的连接状态；从未连接过为 `None`。
    pub(crate) fn status(&self, hostId: &str) -> Option<ConnectionStatus> {
        self.existing(hostId).map(|conn| conn.data.lock().status)
    }

    fn snapshot(conn: &HostConn) -> HostState {
        let d = conn.data.lock();
        Self::stateOf(&conn.hostId, &d, activeNonPtyCount(conn, &d))
    }

    fn stateOf(hostId: &str, d: &ConnData, nonPty: u32) -> HostState {
        let sessionsLimit = d.observedLimit.map_or(0, |limit| limit.saturating_sub(nonPty).max(d.used));
        HostState { hostId: hostId.to_owned(), status: d.status, error: d.error.clone(), sessionsUsed: d.used, sessionsLimit, rttMs: d.rttMs }
    }

    fn publish(&self, conn: &HostConn) {
        self.inner.streams.broadcast(Event::HostState { state: Self::snapshot(conn) });
        conn.changes.send_replace(());
    }

    /// 各主机的当前状态（未连接过的主机返回默认的 `disconnected`）。
    pub(crate) fn states(&self, hostIds: &[String]) -> Vec<HostState> {
        hostIds
            .iter()
            .map(|id| match self.existing(id) {
                Some(conn) => Self::snapshot(&conn),
                None => Self::stateOf(id, &ConnData::new(), 0),
            })
            .collect()
    }

    /// 仅当代次未变时修改状态（过期的后台任务不得覆盖用户之后的操作）。
    fn setStatus(&self, conn: &HostConn, epoch: Option<u64>, status: ConnectionStatus, error: Option<String>) -> bool {
        {
            let mut d = conn.data.lock();
            if epoch.is_some_and(|e| e != d.epoch) {
                return false;
            }
            d.status = status;
            d.error = error;
        }
        self.publish(conn);
        true
    }

    // ---- 连接 ----

    pub(crate) async fn connect(&self, store: &HostStore, record: HostRecord, request: ConnectRequest) -> Result<ConnectResult, RemoteError> {
        let conn = self.conn(&record.hostId);
        if request.attemptId.is_none() && request.verify && let Some(result) = self.verifyConnection(&conn).await {
            return result;
        }
        let task = self.connectTask(&conn, store, record, request);
        let result = task.await.unwrap_or_else(|_| Err(RemoteError::new(500, None, "连接过程被中断")));
        // 只记主机编号与错误码：主机地址、用户名与说明文字不进日志（反馈可能附带 warn 日志）。
        match &result {
            Ok(ConnectResult::Connected { .. }) => tracing::info!(host = %conn.hostId, "远程主机已连接"),
            Ok(_) => {}
            Err(error) => tracing::warn!(
                host = %conn.hostId,
                status = error.status,
                code = error.code.unwrap_or("-"),
                "远程主机连接失败"
            ),
        }
        result
    }

    /// 连接放进独立任务，调用方只等结果：请求断开、工具调用被停止或重连循环被打断时，连接照常走完并落到确定的状态，
    /// 不会停在「正在连接」；期间用户断开则由代次作废。
    fn connectTask(&self, conn: &Arc<HostConn>, store: &HostStore, record: HostRecord, request: ConnectRequest) -> JoinHandle<Result<ConnectResult, RemoteError>> {
        let (pool, conn, store) = (self.clone(), conn.clone(), store.clone());
        tokio::spawn(async move {
            match request.attemptId.clone() {
                Some(attemptId) => pool.resume(&record.hostId, &attemptId, request.answers).await,
                None => pool.connectFresh(&conn, &store, record, request).await,
            }
        })
    }

    async fn connectFresh(&self, conn: &Arc<HostConn>, store: &HostStore, record: HostRecord, request: ConnectRequest) -> Result<ConnectResult, RemoteError> {
        let conn = conn.clone();
        let (epoch, resuming) = match self.begin(&conn, store)? {
            Begin::AlreadyConnected(state) => return Ok(ConnectResult::Connected { host: state }),
            Begin::Go { epoch, resuming } => (epoch, resuming),
        };
        let result = self.runConnect(&conn, store, &record, request.trustFingerprint, epoch).await;
        match &result {
            // 等用户确认指纹（本主机或跳板链上的某一跳），或等某一跳作答：本主机回到未连接，确认 / 作答后由前端重新发起。
            Ok(ConnectResult::HostKeyUntrusted { .. }) => {
                self.setStatus(&conn, Some(epoch), ConnectionStatus::Disconnected, None);
            }
            Ok(ConnectResult::Prompt { hostId, .. }) if *hostId != record.hostId => {
                self.setStatus(&conn, Some(epoch), ConnectionStatus::Disconnected, None);
            }
            // 用户在自动重连途中手动连接：网络仍不通时继续自动重连，错误照常返回给用户。
            Err(e) if resuming && retryable(e) => {
                if self.setStatus(&conn, Some(epoch), ConnectionStatus::Reconnecting, Some(e.message.clone())) {
                    self.startReconnect(&conn, store.clone(), epoch);
                }
            }
            Err(e) => {
                // 自动重连到此为止：旧连接上的 tmux 终端不必再等，随即结束。
                if self.setStatus(&conn, Some(epoch), ConnectionStatus::Failed, Some(e.message.clone())) && resuming {
                    let _ = self.inner.events.send(PoolEvent::Lost { hostId: conn.hostId.clone(), retrying: false });
                }
            }
            Ok(_) => {}
        }
        result
    }

    fn begin(&self, conn: &Arc<HostConn>, store: &HostStore) -> Result<Begin, RemoteError> {
        let pending = self.inner.attempts.lock().values().any(|a| a.hostId == conn.hostId);
        let (epoch, resuming) = {
            let mut d = conn.data.lock();
            if d.status == ConnectionStatus::Connected && d.handle.as_ref().is_some_and(|h| !h.is_closed()) {
                return Ok(Begin::AlreadyConnected(Self::stateOf(&conn.hostId, &d, activeNonPtyCount(conn, &d))));
            }
            if d.status == ConnectionStatus::Connecting && !pending {
                return Err(RemoteError::new(409, None, "该主机正在连接中"));
            }
            let resuming = d.status == ConnectionStatus::Reconnecting;
            d.epoch += 1;
            if let Some(task) = d.reconnect.take() {
                task.abort();
            }
            d.handle = None;
            d.status = ConnectionStatus::Connecting;
            d.error = None;
            d.used = 0;
            d.observedLimit = None;
            d.rttMs = None;
            d.store = Some(store.clone());
            (d.epoch, resuming)
        };
        self.dropAttempts(&conn.hostId);
        self.publish(conn);
        Ok(Begin::Go { epoch, resuming })
    }

    async fn runConnect(&self, conn: &Arc<HostConn>, store: &HostStore, record: &HostRecord, trust: Option<String>, epoch: u64) -> Result<ConnectResult, RemoteError> {
        let confirmed = store.knownGet(&record.host, record.port).await?.map(|k| k.fingerprint);
        let via = match self.openVia(store, record, true).await? {
            Carrier::Ready(via) => via,
            Carrier::Pending(result) => return Ok(result),
        };
        let dialed = match transport::dial(&record.host, record.port, confirmed.clone(), trust, via).await {
            Ok(d) => d,
            Err(DialError::Untrusted(p)) => return untrusted(record, *p).await,
            Err(DialError::Changed(p)) => return Err(keyChanged(record, &p)),
            Err(DialError::Failed(m)) => return Err(connectFailed(m)),
        };
        if confirmed.is_none()
            && let Err(e) = self.persistTrust(store, record, &dialed.presented).await
        {
            closeHandle(&dialed.handle).await;
            return Err(e);
        }
        let mut handle = dialed.handle;
        match auth::authenticate(&mut handle, record, store).await {
            Ok(AuthStep::Authenticated) => self.finalize(conn, handle, dialed.closed, epoch, false),
            Ok(AuthStep::Prompt(p)) => Ok(self.stash(&record.hostId, handle, dialed.closed, epoch, None, p)),
            Err(e) => {
                closeHandle(&handle).await;
                Err(e)
            }
        }
    }

    async fn persistTrust(&self, store: &HostStore, record: &HostRecord, p: &Presented) -> Result<(), RemoteError> {
        // 即使带着用户的信任指纹，也要再对照一次本机 known_hosts：不一致一律阻断。
        let source = match userKnownHosts(record, p).await {
            UserKnownHosts::Mismatch => return Err(knownHostsChanged(record, p)),
            UserKnownHosts::Match => "knownHosts",
            UserKnownHosts::Absent => "user",
        };
        store.knownPut(&record.host, record.port, &p.keyType, &p.fingerprint, source).await
    }

    /// 保存半认证会话并启动过期计时；`reuse` 为继续作答时沿用的 attemptId。
    fn stash(&self, hostId: &str, handle: SshHandle, closed: watch::Receiver<bool>, epoch: u64, reuse: Option<String>, p: KiPrompt) -> ConnectResult {
        let attemptId = reuse.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
        let timer = self.expiryTimer(attemptId.clone());
        let attempt = Attempt { hostId: hostId.to_owned(), handle, closed, promptCount: p.prompts.len(), epoch, timer };
        self.inner.attempts.lock().insert(attemptId.clone(), attempt);
        ConnectResult::Prompt { hostId: hostId.to_owned(), attemptId, name: p.name, instructions: p.instructions, prompts: p.prompts }
    }

    fn expiryTimer(&self, attemptId: String) -> JoinHandle<()> {
        let pool = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(promptTtl).await;
            let attempt = pool.inner.attempts.lock().remove(&attemptId);
            if let Some(a) = attempt {
                closeHandle(&a.handle).await;
                if let Some(conn) = pool.existing(&a.hostId) {
                    pool.setStatus(&conn, Some(a.epoch), ConnectionStatus::Failed, Some("验证已超时".to_owned()));
                }
            }
        })
    }

    fn dropAttempts(&self, hostId: &str) {
        let removed: Vec<Attempt> = {
            let mut attempts = self.inner.attempts.lock();
            let ids: Vec<String> = attempts.iter().filter(|(_, a)| a.hostId == hostId).map(|(id, _)| id.clone()).collect();
            ids.iter().filter_map(|id| attempts.remove(id)).collect()
        };
        for a in removed {
            a.timer.abort();
            tokio::spawn(async move { closeHandle(&a.handle).await });
        }
    }

    /// 用户对 keyboard-interactive 提示作答后继续认证。
    async fn resume(&self, hostId: &str, attemptId: &str, answers: Option<Vec<String>>) -> Result<ConnectResult, RemoteError> {
        let taken = {
            let mut attempts = self.inner.attempts.lock();
            match attempts.get(attemptId) {
                Some(a) if a.hostId == hostId => attempts.remove(attemptId),
                _ => None,
            }
        };
        let mut attempt = taken.ok_or_else(promptExpired)?;
        attempt.timer.abort();
        let conn = self.conn(hostId);
        let valid = answers.as_ref().is_some_and(|a| a.len() == attempt.promptCount);
        if !valid {
            attempt.timer = self.expiryTimer(attemptId.to_owned());
            self.inner.attempts.lock().insert(attemptId.to_owned(), attempt);
            return Err(RemoteError::bad("回答数量与提示数量不一致"));
        }
        let step = auth::kiRespond(&mut attempt.handle, answers.unwrap_or_default()).await;
        match step {
            Ok(AuthStep::Authenticated) => {
                let result = self.finalize(&conn, attempt.handle, attempt.closed, attempt.epoch, true);
                self.failOnError(&conn, attempt.epoch, &result);
                result
            }
            Ok(AuthStep::Prompt(p)) => Ok(self.stash(hostId, attempt.handle, attempt.closed, attempt.epoch, Some(attemptId.to_owned()), p)),
            Err(e) => {
                closeHandle(&attempt.handle).await;
                self.setStatus(&conn, Some(attempt.epoch), ConnectionStatus::Failed, Some(e.message.clone()));
                Err(e)
            }
        }
    }

    fn failOnError(&self, conn: &HostConn, epoch: u64, result: &Result<ConnectResult, RemoteError>) {
        if let Err(e) = result {
            self.setStatus(conn, Some(epoch), ConnectionStatus::Failed, Some(e.message.clone()));
        }
    }

    /// 认证完成：登记句柄、启动监控并广播。若期间用户已断开或重连（代次变化），丢弃这条连接。
    fn finalize(&self, conn: &Arc<HostConn>, handle: SshHandle, closed: watch::Receiver<bool>, epoch: u64, interactive: bool) -> Result<ConnectResult, RemoteError> {
        let handle = Arc::new(handle);
        let (state, newEpoch) = {
            let mut d = conn.data.lock();
            if d.epoch != epoch {
                drop(d);
                let h = handle.clone();
                tokio::spawn(async move { closeHandle(&h).await });
                return Err(RemoteError::new(409, None, "连接已被取消"));
            }
            d.epoch += 1;
            d.handle = Some(handle.clone());
            d.status = ConnectionStatus::Connected;
            d.error = None;
            d.interactive = interactive;
            (Self::stateOf(&conn.hostId, &d, activeNonPtyCount(conn, &d)), d.epoch)
        };
        self.publish(conn);
        tokio::spawn(self.clone().monitor(conn.clone(), handle, closed, newEpoch));
        let _ = self.inner.events.send(PoolEvent::Connected { hostId: conn.hostId.clone() });
        Ok(ConnectResult::Connected { host: state })
    }

    // ---- 探活与多跳 ProxyJump ----

    /// `verify`：已连接时 ping（3 秒），失效则转入自动重连；已在自动重连时只唤醒重连任务，两者都等这一次重试有了结果再返回。
    /// 从不另起一次拨号，所以不会打断重连；网络仍不通时返回失败，重连照常继续。
    /// 既没有连接也不在重连时返回 `None`，由调用方按普通连接处理。
    async fn verifyConnection(&self, conn: &Arc<HostConn>) -> Option<Result<ConnectResult, RemoteError>> {
        let live = {
            let d = conn.data.lock();
            match (&d.handle, d.status) {
                (Some(h), ConnectionStatus::Connected) => Some((h.clone(), d.epoch)),
                (_, ConnectionStatus::Reconnecting) => None,
                _ => return None,
            }
        };
        if let Some((handle, epoch)) = live {
            // `send_ping` 在会话结束时也会返回成功，故再核对一次 `is_closed`。
            let replied = tokio::time::timeout(verifyTimeout, handle.send_ping()).await;
            if matches!(replied, Ok(Ok(()))) && !handle.is_closed() {
                return Some(Self::verified(conn));
            }
            self.onClosed(conn, epoch);
            tokio::spawn(async move { closeHandle(&handle).await });
        }
        let mut changes = conn.changes.subscribe();
        if conn.data.lock().status == ConnectionStatus::Reconnecting {
            conn.retryNow.notify_one();
            let _ = changes.changed().await;
        }
        Some(Self::verified(conn))
    }

    /// 核实之后的连接状态；探活或重试期间用户可能已断开或另行连接，以当下为准，不替用户重新连接。
    fn verified(conn: &HostConn) -> Result<ConnectResult, RemoteError> {
        let state = Self::snapshot(conn);
        let reason = state.error.clone();
        match state.status {
            ConnectionStatus::Connected => Ok(ConnectResult::Connected { host: state }),
            ConnectionStatus::Reconnecting => Err(connectFailed(format!("{}，仍在自动重连", reason.as_deref().unwrap_or("连接已中断")))),
            ConnectionStatus::Failed => Err(connectFailed(reason.unwrap_or_else(|| "连接已断开".to_owned()))),
            ConnectionStatus::Connecting | ConnectionStatus::Disconnected => Err(notConnected()),
        }
    }

    /// 第一段承载：无跳板直连；有跳板则先确保整条跳板链已连接，再经最近一跳的 `direct-tcpip` 通道到达目标。
    /// `interactive`（用户发起的连接）时，跳板链上某一跳要确认指纹或作答则返回该跳的结果，见 [`Self::ensureJump`]。
    async fn openVia(&self, store: &HostStore, record: &HostRecord, interactive: bool) -> Result<Carrier, RemoteError> {
        if record.jumpHostId.is_none() {
            return Ok(Carrier::Ready(Via::Direct));
        }
        let chain = store.jumpChain(record).await?;
        if let Some(pending) = self.ensureJump(store, &chain, interactive).await? {
            return Ok(Carrier::Pending(pending));
        }
        let channel = self.openDirectTcpip(&chain[0].hostId, &record.host, record.port, 0).await.map_err(|e| connectFailed(format!("经跳板主机连接 {}:{} 失败（{}）", record.host, record.port, e.message)))?;
        Ok(Carrier::Ready(Via::Jump(channel)))
    }

    /// 重连路径同样经跳板链：任一上游跳板在重连则稍后再试；用户已断开任一上游跳板则停止；其余按需无交互地连接。
    async fn reconnectVia(&self, store: &HostStore, record: &HostRecord) -> Result<Via, Retry> {
        if record.jumpHostId.is_some() {
            let chain = store.jumpChain(record).await.map_err(|e| Retry::Stop(e.message))?;
            for hop in &chain {
                match self.status(&hop.hostId) {
                    Some(ConnectionStatus::Reconnecting | ConnectionStatus::Connecting) => return Err(Retry::Again(format!("正在等待跳板主机「{}」", hop.alias))),
                    Some(ConnectionStatus::Disconnected) => return Err(Retry::Stop(format!("跳板主机「{}」已断开", hop.alias))),
                    _ => {}
                }
            }
        }
        match self.openVia(store, record, false).await {
            Ok(Carrier::Ready(via)) => Ok(via),
            Ok(Carrier::Pending(_)) => Err(Retry::Stop("跳板主机需要确认，请重新连接".to_owned())),
            Err(e) => Err(Retry::of(e)),
        }
    }

    /// 确保最近一跳（`chain[0]`）已连接；其自身的上游跳板由它的连接流程递归处理，所以最先连的是最远的未连接跳板。
    /// 用户发起的连接（`interactive`）里，某一跳要确认指纹或交互作答时原样返回该跳的结果（`hostId` 即该跳），
    /// 由前端请用户确认或作答，该跳连上后再重新连接目标，逐跳推进，不必先单独连接跳板。
    /// 自动重连不打扰用户：只自动连接指纹已确认且无需交互的跳板，否则停下，等用户重新连接。
    async fn ensureJump(&self, store: &HostStore, chain: &[HostRecord], interactive: bool) -> Result<Option<ConnectResult>, RemoteError> {
        let invalid = |message: String| RemoteError::conflict("JUMP_HOST_INVALID", message);
        let jump = &chain[0];
        if self.status(&jump.hostId) == Some(ConnectionStatus::Connected) {
            return Ok(None);
        }
        if !interactive {
            // 已连接的一跳之外的更上游无需再连；其余按由远及近检查，优先点名最远的那一跳。
            let pending = chain.iter().position(|hop| self.status(&hop.hostId) == Some(ConnectionStatus::Connected)).unwrap_or(chain.len());
            for hop in chain[..pending].iter().rev() {
                if store.knownGet(&hop.host, hop.port).await?.is_none() {
                    return Err(invalid(format!("跳板主机「{}」的指纹尚未确认，请重新连接", hop.alias)));
                }
            }
        }
        match Box::pin(self.connect(store, jump.clone(), ConnectRequest::default())).await {
            Ok(ConnectResult::Connected { .. }) => Ok(None),
            Ok(pending) if interactive => Ok(Some(pending)),
            Ok(ConnectResult::Prompt { hostId, .. }) => {
                self.dropAttempts(&hostId);
                if let Some(conn) = self.existing(&hostId) {
                    self.setStatus(&conn, None, ConnectionStatus::Disconnected, None);
                }
                let alias = chain.iter().find(|hop| hop.hostId == hostId).map_or(&jump.alias, |hop| &hop.alias);
                Err(invalid(format!("跳板主机「{alias}」需要交互验证，请重新连接")))
            }
            Ok(ConnectResult::HostKeyUntrusted { .. }) => Err(invalid(format!("跳板主机「{}」的指纹尚未确认，请重新连接", jump.alias))),
            Err(e) if e.code == Some("JUMP_HOST_INVALID") => Err(e),
            // 指纹变化保留错误码与出错的那一跳（`hostId`），前端可就地忘记该跳的旧指纹；更上游的一跳已由它的下游点过名。
            Err(e) if e.code == Some("HOST_KEY_CHANGED") => {
                let own = e.hostId.as_deref() == Some(jump.hostId.as_str());
                Err(if own { RemoteError { message: format!("跳板主机「{}」：{}", jump.alias, e.message), ..e } } else { e })
            }
            // 保留错误码：跳板认证失败与网络不通不同，自动重连须停下而不是反复重试。
            Err(e) => {
                let e = if e.code.is_some() { e } else { connectFailed(e.message) };
                Err(RemoteError { message: format!("跳板主机「{}」连接失败：{}", jump.alias, e.message), ..e })
            }
        }
    }

    // ---- 监控与重连 ----

    /// 定期测量往返延迟，并在连接结束时触发断线处理。
    async fn monitor(self, conn: Arc<HostConn>, handle: Arc<SshHandle>, mut closed: watch::Receiver<bool>, epoch: u64) {
        let mut wait = Duration::from_secs(1);
        loop {
            tokio::select! {
                _ = async { let _ = closed.wait_for(|c| *c).await; } => break,
                () = tokio::time::sleep(wait) => {
                    wait = rttInterval;
                    self.updateRtt(&conn, &handle, epoch).await;
                }
            }
        }
        self.onClosed(&conn, epoch);
    }

    async fn updateRtt(&self, conn: &HostConn, handle: &SshHandle, epoch: u64) {
        let started = Instant::now();
        let replied = tokio::time::timeout(Duration::from_secs(5), handle.send_ping()).await;
        if !matches!(replied, Ok(Ok(()))) {
            return;
        }
        let rtt = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
        let changed = {
            let mut d = conn.data.lock();
            if d.epoch != epoch {
                return;
            }
            let changed = d.rttMs.is_none_or(|old| old.abs_diff(rtt) > 20);
            d.rttMs = Some(rtt);
            changed
        };
        if changed {
            self.publish(conn);
        }
    }

    /// 连接意外结束：无需交互的认证走指数退避重连，否则标记失败。
    fn onClosed(&self, conn: &Arc<HostConn>, epoch: u64) {
        let retry = {
            let mut d = conn.data.lock();
            if d.epoch != epoch {
                return;
            }
            d.epoch += 1;
            d.handle = None;
            d.used = 0;
            d.aux = 0;
            d.observedLimit = None;
            d.rttMs = None;
            let store = d.store.clone().filter(|_| !d.interactive);
            match &store {
                Some(_) => {
                    d.status = ConnectionStatus::Reconnecting;
                    d.error = None;
                }
                None => {
                    d.status = ConnectionStatus::Failed;
                    d.error = Some("连接已断开；登录需要交互验证，请重新连接".to_owned());
                }
            }
            store.map(|s| (s, d.epoch))
        };
        self.publish(conn);
        let _ = self.inner.events.send(PoolEvent::Lost { hostId: conn.hostId.clone(), retrying: retry.is_some() });
        if let Some((store, epoch)) = retry {
            self.startReconnect(conn, store, epoch);
        }
    }

    fn startReconnect(&self, conn: &Arc<HostConn>, store: HostStore, epoch: u64) {
        let task = tokio::spawn(self.clone().reconnectLoop(conn.clone(), store, epoch));
        let mut d = conn.data.lock();
        if d.epoch == epoch {
            d.reconnect = Some(task);
        } else {
            task.abort();
        }
    }

    async fn reconnectLoop(self, conn: Arc<HostConn>, store: HostStore, epoch: u64) {
        let mut delay = reconnectFirst;
        loop {
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                () = conn.retryNow.notified() => delay = reconnectFirst,
            }
            if conn.data.lock().epoch != epoch {
                return;
            }
            match self.reestablish(&conn, &store, epoch).await {
                Ok(()) => return,
                Err(Retry::Again(reason)) => {
                    delay = (delay * 2).min(reconnectMax);
                    if !self.setStatus(&conn, Some(epoch), ConnectionStatus::Reconnecting, Some(reason)) {
                        return;
                    }
                }
                Err(Retry::Stop(message)) => {
                    if self.setStatus(&conn, Some(epoch), ConnectionStatus::Failed, Some(message)) {
                        let _ = self.inner.events.send(PoolEvent::Lost { hostId: conn.hostId.clone(), retrying: false });
                    }
                    return;
                }
            }
        }
    }

    async fn reestablish(&self, conn: &Arc<HostConn>, store: &HostStore, epoch: u64) -> Result<(), Retry> {
        let record = store.get(&conn.hostId).await.map_err(|_| Retry::Stop("主机档案已不存在".to_owned()))?;
        let confirmed = store.knownGet(&record.host, record.port).await.ok().flatten().map(|k| k.fingerprint);
        let Some(confirmed) = confirmed else {
            return Err(Retry::Stop("服务器公钥尚未确认，请手动重新连接".to_owned()));
        };
        let via = self.reconnectVia(store, &record).await?;
        let dialed = match transport::dial(&record.host, record.port, Some(confirmed), None, via).await {
            Ok(d) => d,
            Err(DialError::Failed(m)) => return Err(Retry::Again(m)),
            Err(_) => return Err(Retry::Stop("服务器公钥已变化，已阻断重连".to_owned())),
        };
        let mut handle = dialed.handle;
        let step = auth::authenticate(&mut handle, &record, store).await;
        let outcome = match step {
            Ok(AuthStep::Authenticated) => Ok(()),
            Ok(AuthStep::Prompt(_)) => Err(Retry::Stop("服务器要求交互验证，请手动重新连接".to_owned())),
            Err(e) => Err(Retry::of(e)),
        };
        if let Err(e) = outcome {
            closeHandle(&handle).await;
            return Err(e);
        }
        self.finalize(conn, handle, dialed.closed, epoch, false).map(|_| ()).map_err(|e| Retry::Stop(e.message))
    }

    // ---- 断开 ----

    /// 断开主机连接；该主机上的通道随之关闭（终端层收到 `Closed`）。
    pub(crate) async fn disconnect(&self, hostId: &str) {
        self.dropAttempts(hostId);
        let Some(conn) = self.existing(hostId) else { return };
        let handle = {
            let mut d = conn.data.lock();
            d.epoch += 1;
            if let Some(task) = d.reconnect.take() {
                task.abort();
            }
            d.status = ConnectionStatus::Disconnected;
            d.error = None;
            d.used = 0;
            d.aux = 0;
            d.observedLimit = None;
            d.rttMs = None;
            d.handle.take()
        };
        self.publish(&conn);
        let _ = self.inner.events.send(PoolEvent::Disconnected { hostId: hostId.to_owned() });
        if let Some(h) = handle {
            closeHandle(&h).await;
        }
    }

    /// 删除主机时清除其连接条目（调用前应已 [`disconnect`](Self::disconnect)）。
    pub(crate) fn forget(&self, hostId: &str) {
        self.inner.conns.lock().remove(hostId);
    }

    pub(crate) async fn shutdown(&self) {
        let ids: Vec<String> = self.inner.conns.lock().keys().cloned().collect();
        for id in ids {
            self.disconnect(&id).await;
        }
    }

    // ---- PTY ----

    /// 在已连接的主机上打开 PTY 会话通道（客户端不设硬上限，以服务器 `MaxSessions` 为准）；
    /// 未连接返回 `NOT_CONNECTED`，服务端通道已满（经短暂退避重试仍被拒）返回 `SESSION_LIMIT`。
    pub(crate) async fn openPty(&self, hostId: &str, spec: PtySpec) -> Result<PtyIo, RemoteError> {
        let conn = self.existing(hostId).ok_or_else(notConnected)?;
        let (mut handle, epoch) = self.reserveSlot(&conn)?;
        self.publish(&conn);
        let release = {
            let (pool, conn) = (self.clone(), conn.clone());
            Arc::new(move || pool.releaseSlot(&conn, epoch))
        };
        let mut retries = 0usize;
        loop {
            let onClose = {
                let release = release.clone();
                Box::new(move || release()) as Box<dyn FnOnce() + Send>
            };
            match ptyChannel::open(&handle, &spec, onClose).await {
                Ok(io) => {
                    self.noteChannelOpened(&conn, epoch);
                    return Ok(io);
                }
                Err(OpenFail::Refused) => {
                    let busyTransient = conn.shortCommands.available_permits() < shortCommandsMax || conn.bulkSlots.available_permits() < bulkStreamsMax;
                    let maxRetries = if busyTransient { channelRetryMax } else { ptyIdleRetryMax };
                    if retries < maxRetries {
                        retries += 1;
                        tokio::time::sleep(channelRetryDelay).await;
                        match Self::liveHandle(&conn) {
                            Ok((nextHandle, nextEpoch)) if nextEpoch == epoch => {
                                handle = nextHandle;
                                continue;
                            }
                            _ => {
                                release();
                                return Err(notConnected());
                            }
                        }
                    }
                    let error = self.onPtyRefused(&conn, epoch);
                    release();
                    return Err(error);
                }
                Err(OpenFail::Other(e)) => {
                    release();
                    return Err(e);
                }
            }
        }
    }

    fn reserveSlot(&self, conn: &HostConn) -> Result<(Arc<SshHandle>, u64), RemoteError> {
        let mut d = conn.data.lock();
        let handle = match (&d.handle, d.status) {
            (Some(h), ConnectionStatus::Connected) if !h.is_closed() => h.clone(),
            _ => return Err(notConnected()),
        };
        d.used += 1;
        Ok((handle, d.epoch))
    }

    fn releaseSlot(&self, conn: &HostConn, epoch: u64) {
        {
            let mut d = conn.data.lock();
            if d.epoch != epoch {
                return;
            }
            d.used = d.used.saturating_sub(1);
        }
        self.publish(conn);
    }

    /// 打开通道成功后若实际活跃会话数已超过此前观测到的上限，清除旧观测值（说明先前只是瞬时拥挤）。
    fn noteChannelOpened(&self, conn: &HostConn, epoch: u64) {
        let changed = {
            let mut d = conn.data.lock();
            if d.epoch != epoch {
                return;
            }
            let active = d.used.saturating_add(activeNonPtyCount(conn, &d));
            if d.observedLimit.is_some_and(|limit| active > limit) {
                d.observedLimit = None;
                true
            } else {
                false
            }
        };
        if changed {
            self.publish(conn);
        }
    }

    /// 服务端拒绝打开 PTY 通道：记录观测到的通道上限（仅作后台并发退让参考，不阻止后续新建终端）。
    fn onPtyRefused(&self, conn: &HostConn, epoch: u64) -> RemoteError {
        let mut d = conn.data.lock();
        if d.epoch != epoch {
            return notConnected();
        }
        let inUse = d.used.saturating_sub(1);
        let totalActive = inUse.saturating_add(activeNonPtyCount(conn, &d));
        if totalActive == 0 {
            return connectFailed("服务器拒绝打开终端会话通道");
        }
        d.observedLimit = Some(totalActive);
        sessionLimit(inUse)
    }

    /// 后台通道遇服务端拒绝时更新观测上限（不拦截后续终端，仅用于后台并发退让）。
    fn noteChannelRefused(&self, conn: &HostConn, epoch: u64, activeOffset: u32) {
        let changed = {
            let mut d = conn.data.lock();
            if d.epoch != epoch {
                return;
            }
            let active = d.used.saturating_add(activeNonPtyCount(conn, &d)).saturating_sub(activeOffset);
            if active > 0 && d.observedLimit != Some(active) {
                d.observedLimit = Some(active);
                true
            } else {
                false
            }
        };
        if changed {
            self.publish(conn);
        }
    }
}

impl ConnectionPool {
    // ---- 短命令、辅助通道与转发通道 ----

    /// 订阅连接池对内事件。
    pub(crate) fn events(&self) -> broadcast::Receiver<PoolEvent> {
        self.inner.events.subscribe()
    }

    /// 当前已连接时的连接代次；未连接为 `None`。
    pub(crate) fn epoch(&self, hostId: &str) -> Option<u64> {
        let conn = self.existing(hostId)?;
        let d = conn.data.lock();
        (d.status == ConnectionStatus::Connected).then_some(d.epoch)
    }

    /// 根据主机当前 RTT、观测到的剩余会话通道与短命令并发槽位，动态给出远端历史批量验证的 `(并发度, 单批工作区数)`，
    /// 始终为交互终端与前台命令保留至少 1 个短命令通道。
    pub(crate) fn adaptiveHistoryBudget(&self, hostId: &str) -> (usize, usize) {
        let Some(conn) = self.existing(hostId) else {
            return (1, 4);
        };
        let (rttMs, headroom) = {
            let d = conn.data.lock();
            if d.status != ConnectionStatus::Connected {
                return (1, 4);
            }
            let active = d.used.saturating_add(activeNonPtyCount(&conn, &d));
            let headroom = d.observedLimit.map(|limit| limit.saturating_sub(active));
            (d.rttMs, headroom)
        };
        let freeExec = conn.shortCommands.available_permits();
        if headroom.is_some_and(|h| h <= 2) || freeExec <= 1 || rttMs.is_some_and(|ms| ms >= 350) {
            (1, 4)
        } else if headroom.is_some_and(|h| h <= 4) || freeExec <= 2 || rttMs.is_some_and(|ms| ms >= 120) {
            (2, 6)
        } else {
            (3, 8)
        }
    }

    fn liveHandle(conn: &HostConn) -> Result<(Arc<SshHandle>, u64), RemoteError> {
        let d = conn.data.lock();
        match (&d.handle, d.status) {
            (Some(h), ConnectionStatus::Connected) if !h.is_closed() => Ok((h.clone(), d.epoch)),
            _ => Err(notConnected()),
        }
    }

    /// 执行一条远端短命令（同一主机同时最多 4 条，其余排队；排队时间计入 `options.timeout`）。
    /// 远端 `MaxSessions` 临时紧张且同时有其他短命令在途时短暂退避重试，避免并发短命令互挤报 `SESSION_LIMIT`。
    pub(crate) async fn exec(&self, hostId: &str, command: &str, options: ExecOptions) -> Result<ExecOutput, RemoteError> {
        let conn = self.existing(hostId).ok_or_else(notConnected)?;
        let started = Instant::now();
        let permit = tokio::time::timeout(options.timeout, conn.shortCommands.clone().acquire_owned()).await.map_err(|_| execTimeout())?;
        let _permit = permit.map_err(|_| notConnected())?;
        let mut retries = 0usize;
        let channel = loop {
            let (handle, epoch) = Self::liveHandle(&conn)?;
            let remaining = options.timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(execTimeout());
            }
            match tokio::time::timeout(channelOpenTimeout.min(remaining), handle.channel_open_session()).await {
                Ok(Ok(ch)) => {
                    self.noteChannelOpened(&conn, epoch);
                    break ch;
                }
                Ok(Err(russh::Error::ChannelOpenFailure(_)))
                    if retries < channelRetryMax
                        && conn.shortCommands.available_permits() + 1 < shortCommandsMax
                        && started.elapsed() + channelRetryDelay < options.timeout =>
                {
                    retries += 1;
                    tokio::time::sleep(channelRetryDelay).await;
                }
                Ok(Err(russh::Error::ChannelOpenFailure(_))) => {
                    self.noteChannelRefused(&conn, epoch, 1);
                    return Err(channelExhausted());
                }
                Ok(Err(_)) => return Err(connectFailed("打开远端会话通道失败")),
                Err(_) => return Err(execTimeout()),
            }
        };
        let remaining = options.timeout.saturating_sub(started.elapsed());
        remoteExec::run(channel, command, &options, remaining).await
    }

    /// 打开长驻辅助会话通道（如常驻 SFTP 子系统），不占终端配额；同一主机同时最多 2 个。
    pub(crate) async fn openAux(&self, hostId: &str) -> Result<AuxChannel, RemoteError> {
        let conn = self.existing(hostId).ok_or_else(notConnected)?;
        let (handle, epoch) = {
            let (handle, epoch) = Self::liveHandle(&conn)?;
            let mut d = conn.data.lock();
            if d.epoch != epoch || d.aux >= auxMax {
                return Err(RemoteError::conflict("SESSION_LIMIT", "辅助通道已达上限"));
            }
            d.aux += 1;
            (handle, epoch)
        };
        let guard = AuxGuard { conn: conn.clone(), epoch };
        let channel = match tokio::time::timeout(channelOpenTimeout, handle.channel_open_session()).await {
            Ok(Ok(ch)) => ch,
            Ok(Err(russh::Error::ChannelOpenFailure(_))) => {
                self.noteChannelRefused(&conn, epoch, 1);
                return Err(channelExhausted());
            }
            Ok(Err(_)) => return Err(connectFailed("打开远端会话通道失败")),
            Err(_) => return Err(RemoteError::new(504, None, "打开远端会话通道超时")),
        };
        self.noteChannelOpened(&conn, epoch);
        Ok(AuxChannel { channel, epoch, _guard: guard })
    }

    /// 打开流式 `exec`：命令经 `/bin/sh -c` 执行，输出以事件流送出，丢弃返回值即取消。
    /// 批量类最多等待 `wait`（配额被占满时），监听类不等待。
    pub(crate) async fn openStream(&self, hostId: &str, script: &str, class: StreamClass, wait: Duration) -> Result<ExecStream, RemoteError> {
        let conn = self.existing(hostId).ok_or_else(notConnected)?;
        let slots = match class {
            StreamClass::Watch => conn.watchSlots.clone(),
            StreamClass::Bulk => conn.bulkSlots.clone(),
            StreamClass::Tail => conn.tailSlots.clone(),
        };
        let permit = match tokio::time::timeout(wait, slots.acquire_owned()).await {
            Ok(Ok(permit)) => permit,
            _ => return Err(RemoteError::conflict("SESSION_LIMIT", "同步通道已用尽，稍后重试")),
        };
        let (handle, epoch) = Self::liveHandle(&conn)?;
        let channel = match tokio::time::timeout(channelOpenTimeout, handle.channel_open_session()).await {
            Ok(Ok(ch)) => ch,
            Ok(Err(russh::Error::ChannelOpenFailure(_))) => {
                self.noteChannelRefused(&conn, epoch, 1);
                return Err(channelExhausted());
            }
            Ok(Err(_)) => return Err(connectFailed("打开远端会话通道失败")),
            Err(_) => return Err(RemoteError::new(504, None, "打开远端会话通道超时")),
        };
        self.noteChannelOpened(&conn, epoch);
        Ok(ExecStream::start(channel, permit, format!("/bin/sh -c {}", super::remoteShell::shellQuote(script))))
    }

    /// 打开 `direct-tcpip` 通道（本机正向转发或跳板第二段），不占会话配额。
    pub(crate) async fn openDirectTcpip(&self, hostId: &str, host: &str, port: u16, originPort: u16) -> Result<Channel<Msg>, RemoteError> {
        let conn = self.existing(hostId).ok_or_else(notConnected)?;
        let (handle, _) = Self::liveHandle(&conn)?;
        handle
            .channel_open_direct_tcpip(host.to_owned(), u32::from(port), "127.0.0.1".to_owned(), u32::from(originPort))
            .await
            .map_err(|_| RemoteError::new(502, Some("FORWARD_FAILED"), format!("远端拒绝连接 {host}:{port}")))
    }
}

async fn closeHandle(handle: &SshHandle) {
    let _ = tokio::time::timeout(Duration::from_secs(3), handle.disconnect(Disconnect::ByApplication, "", "en")).await;
}

async fn userKnownHosts(record: &HostRecord, p: &Presented) -> UserKnownHosts {
    let (host, port, key) = (record.host.clone(), record.port, p.key.clone());
    tokio::task::spawn_blocking(move || checkUserKnownHosts(&host, port, &key)).await.unwrap_or(UserKnownHosts::Absent)
}

/// 首次连接：与本机 known_hosts 一致或无记录时请用户确认；不一致按指纹变更硬阻断（设计 §3.1）。
async fn untrusted(record: &HostRecord, p: Presented) -> Result<ConnectResult, RemoteError> {
    let knownHosts = match userKnownHosts(record, &p).await {
        UserKnownHosts::Mismatch => return Err(knownHostsChanged(record, &p)),
        UserKnownHosts::Match => KnownHostsMatch::Match,
        UserKnownHosts::Absent => KnownHostsMatch::Absent,
    };
    Ok(ConnectResult::HostKeyUntrusted { hostId: record.hostId.clone(), keyType: p.keyType, fingerprint: p.fingerprint, knownHosts })
}

fn knownHostsChanged(record: &HostRecord, p: &Presented) -> RemoteError {
    RemoteError::conflict(
        "HOST_KEY_CHANGED",
        format!("服务器 {}:{} 的公钥与本机 known_hosts 中的记录不一致（现为 {}）。若确认是服务器重装，请先更新本机 known_hosts（Coda 不会改写该文件）后再连接", record.host, record.port, p.fingerprint),
    )
    .forHost(&record.hostId)
}

fn keyChanged(record: &HostRecord, p: &Presented) -> RemoteError {
    RemoteError::conflict(
        "HOST_KEY_CHANGED",
        format!("服务器 {}:{} 的公钥与已确认的指纹不一致（现为 {}）。若确认是服务器重装，请先在主机设置中移除旧指纹再重新确认", record.host, record.port, p.fingerprint),
    )
    .forHost(&record.hostId)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroize::Zeroizing;

    struct DummySecrets;

    impl SecretStore for DummySecrets {
        fn store(&self, _secret: &str) -> Result<String, RemoteError> {
            Ok("dummy".to_owned())
        }
        fn load(&self, _handle: &str) -> Result<Zeroizing<String>, RemoteError> {
            Ok(Zeroizing::new(String::new()))
        }
        fn remove(&self, _handle: &str) -> Result<(), RemoteError> {
            Ok(())
        }
    }

    fn testPool() -> ConnectionPool {
        ConnectionPool::new(Arc::new(DummySecrets), Arc::new(StreamRegistry::new()))
    }

    #[test]
    fn sessionLimitCopyReflectsServerQuota() {
        let withTerms = sessionLimit(6);
        assert_eq!(withTerms.status, 409);
        assert_eq!(withTerms.code, Some("SESSION_LIMIT"));
        assert!(withTerms.message.contains("当前已开 6 个终端"));
        assert!(withTerms.message.contains("MaxSessions"));

        let noTerms = sessionLimit(0);
        assert_eq!(noTerms.code, Some("SESSION_LIMIT"));
        assert!(noTerms.message.contains("文件与后台任务已占满配额"));
    }

    #[test]
    fn ptyRefusalRecordsAdvisoryLimitWithoutBlockingLaterOpens() {
        let pool = testPool();
        let conn = pool.conn("host1");
        {
            let mut d = conn.data.lock();
            d.status = ConnectionStatus::Connected;
            d.epoch = 3;
            // 模拟已开 8 个终端（超过原 6 个硬顶），第 9 个刚预留后被服务端拒绝，且还有 2 个辅助通道。
            d.used = 9;
            d.aux = 2;
        }
        let err = pool.onPtyRefused(&conn, 3);
        assert_eq!(err.code, Some("SESSION_LIMIT"));
        assert!(err.message.contains("当前已开 8 个终端"));
        {
            let mut d = conn.data.lock();
            assert_eq!(d.observedLimit, Some(10));
            d.used = 8;
        }
        let state = ConnectionPool::snapshot(&conn);
        assert_eq!(state.sessionsUsed, 8);
        assert_eq!(state.sessionsLimit, 8);
        assert_eq!(pool.adaptiveHistoryBudget("host1"), (1, 4));

        // 后续成功打开更多通道时，旧观测上限自动清除，不再误报受限。
        {
            let mut d = conn.data.lock();
            d.used = 10;
        }
        pool.noteChannelOpened(&conn, 3);
        assert_eq!(conn.data.lock().observedLimit, None);
        let cleared = ConnectionPool::snapshot(&conn);
        assert_eq!(cleared.sessionsUsed, 10);
        assert_eq!(cleared.sessionsLimit, 0);
        assert_eq!(pool.adaptiveHistoryBudget("host1"), (3, 8));
    }

    #[test]
    fn ptyRefusalWithZeroActiveReportsConnectFailed() {
        let pool = testPool();
        let conn = pool.conn("host2");
        {
            let mut d = conn.data.lock();
            d.status = ConnectionStatus::Connected;
            d.epoch = 1;
            d.used = 1;
        }
        let err = pool.onPtyRefused(&conn, 1);
        assert_eq!(err.status, 502);
        assert_eq!(err.code, Some("CONNECT_FAILED"));
        assert_eq!(conn.data.lock().observedLimit, None);
    }
}

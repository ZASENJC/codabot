//! 远程联调（设计 `docs/harnessRemoteLinkDesign.md`）：主人按同步绑定开启后，远端进程经 `coda-local`
//! 读写本机同步工作区、请求执行本机命令，并与本机 Harness 主会话双向联动。
//!
//! 通道复用远端助手（`H-D16`）的 `exec` 通道（本机发起，`L-D2`）：助手在远端监听 Unix 套接字，把每个请求作为
//! `link` 事件转过来；本机按本模块的规则处理，经 `linkSend` 把输出逐帧送回。不实现 `-R`，本机不转发到任何本机端口。
//! 能做什么全部在这里判定：工作区边界与排除清单（[`paths`]）、文件读写（[`files`]）、命令（[`run`]）、来信（[`talk`]）。

mod align;
mod files;
pub mod host;
mod paths;
mod run;
pub(crate) mod talk;

pub use host::{LinkCommandReview, LinkFuture, LinkHost, LinkJudgement, LinkReviewRequest, LinkRunOutcome, LinkRunRequest};
pub use talk::{LinkTurnOutcome, LinkTurnStart};

use super::api::Event;
use super::helper::HelperSession;
use super::linkApi::{LinkAuditEntry, LinkCommandMode, LinkConfig, LinkEnableRequest, LinkRunView, LinkSettings, LinkStatus, fullAccessChoices};
use super::remoteShell::{cacheRootExpr, shellQuote};
use super::sync::remoteScan::runSh;
use super::syncApi::SyncBinding;
use super::terminal::Terminal;
use super::toolkit::ApprovalAsk;
use super::{RemoteError, RemoteHub};
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Semaphore, mpsc, watch};

/// 退出码（sysexits 约定，设计 §5）。
pub(crate) const exitUsage: i32 = 64;
pub(crate) const exitData: i32 = 65;
pub(crate) const exitUnavailable: i32 = 69;
pub(crate) const exitTemp: i32 = 75;
pub(crate) const exitDenied: i32 = 77;

/// 每台主机的并发上限（设计 §8、§14）。
const maxReads: usize = 8;
const maxRuns: usize = 4;
const maxCards: usize = 5;
/// 审计只留最近 200 条。
const auditMax: usize = 200;
/// 一个联调最多选中的终端数。
const terminalMax: usize = 64;
/// 判断模型设置（§16.4），与主机配置同目录。
const linkConfigFile: &str = "linkConfig.json";
/// 单帧载荷（助手侧上限 8 MiB）。
const chunkBytes: usize = 1 << 20;
/// 一帧送回远端的时限：超时说明通道已坏（助手会话随之作废）。助手按顺序处理请求，同步的 `list` / `hash` / `delta`
/// 单次最长 300 秒，其间联调的回传要排队等，所以时限须超过它，否则大仓库扫描时会误判通道已坏、停掉整台主机的联调。
const frameTimeout: Duration = Duration::from_secs(360);

pub(crate) fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// 请求失败：退出码与给远端看的说明。
#[derive(Debug)]
pub(crate) struct LinkFail {
    pub code: i32,
    pub message: String,
}

impl LinkFail {
    pub(crate) fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub(crate) fn usage(message: impl Into<String>) -> Self {
        Self::new(exitUsage, message)
    }
    pub(crate) fn outside(message: impl Into<String>) -> Self {
        Self::new(exitData, message)
    }
    pub(crate) fn notFound(message: impl Into<String>) -> Self {
        Self::new(exitData, message)
    }
    pub(crate) fn io(message: impl Into<String>) -> Self {
        Self::new(exitData, message)
    }
    pub(crate) fn unavailable(message: impl Into<String>) -> Self {
        Self::new(exitUnavailable, message)
    }
    pub(crate) fn temp(message: impl Into<String>) -> Self {
        Self::new(exitTemp, message)
    }
    pub(crate) fn denied(message: impl Into<String>) -> Self {
        Self::new(exitDenied, message)
    }
}

/// 远端发来的一个请求（助手 `link` 事件，宽松解析，严格校验在各处理函数里）。
pub(crate) struct LinkRaw {
    pub reqId: u64,
    pub op: String,
    pub cwd: String,
    pub terminal: String,
    pub args: Value,
    pub payload: Vec<u8>,
}

pub(crate) enum LinkInbound {
    Request(LinkRaw),
    Cancel(u64),
}

/// 取消标记：请求被远端取消、联调停止或通道断开时置位。
#[derive(Clone)]
pub(crate) struct Cancel(Arc<watch::Sender<bool>>);

impl Cancel {
    pub(crate) fn new() -> Self {
        Self(Arc::new(watch::channel(false).0))
    }
    pub(crate) fn cancel(&self) {
        self.0.send_replace(true);
    }
    pub(crate) fn isCancelled(&self) -> bool {
        *self.0.borrow()
    }
    pub(crate) async fn cancelled(&self) {
        let mut rx = self.0.subscribe();
        let _ = rx.wait_for(|v| *v).await;
    }
}

/// 一台主机上的联调通道。
pub(crate) struct HostLink {
    session: Arc<HelperSession>,
    pub(crate) reads: Arc<Semaphore>,
    pub(crate) runs: Arc<Semaphore>,
    pub(crate) cards: AtomicUsize,
    inflight: Mutex<HashMap<u64, (String, Cancel)>>,
}

/// 一个绑定的联调。
pub(crate) struct LinkState {
    pub bindingId: String,
    pub hostId: String,
    pub startedAt: u64,
    pub settings: Mutex<LinkSettings>,
    pub(crate) exclusions: Mutex<Arc<paths::Exclusions>>,
    /// 「本次联调都允许」的命令：（命令原文，相对执行目录）。
    pub(crate) allowed: Mutex<HashSet<(String, String)>>,
    /// 智能允许下判断模型放行过的命令（同上的键）；改模式或联调结束时清空（§16.3）。
    pub(crate) judged: Mutex<HashSet<(String, String)>>,
    /// 有时限的完全访问到期时间（Unix 毫秒）。
    pub(crate) fullUntil: Mutex<Option<u64>>,
    /// 完全访问到期的定时任务（改模式或联调结束时撤销）。
    expiry: Mutex<Option<tokio::task::JoinHandle<()>>>,
    audit: Mutex<VecDeque<LinkAuditEntry>>,
    pub(crate) runs: Mutex<BTreeMap<u64, LinkRunView>>,
    pub(crate) cancel: Cancel,
    pub(crate) talk: talk::TalkState,
    pub(crate) barrier: run::BarrierSlot,
    /// 主人在两端没有按 Git 对齐时仍然开启：直接同步不要求两端在同一分支。
    pub(crate) unaligned: bool,
}

struct Stopped {
    hostId: String,
    reason: String,
    audit: Vec<LinkAuditEntry>,
}

#[derive(Default)]
pub(crate) struct LinkHub {
    links: Mutex<HashMap<String, Arc<LinkState>>>,
    hosts: Mutex<HashMap<String, Arc<HostLink>>>,
    /// 已停止的联调：原因与最后的审计（停止后仍可回看，下次开启时清除）。
    stopped: Mutex<HashMap<String, Stopped>>,
    host: RwLock<Option<Arc<dyn LinkHost>>>,
    gate: tokio::sync::Mutex<()>,
    /// 属于联调会话的运行中回合（`runId` → 联调）。
    pub(crate) turnRuns: Mutex<HashMap<String, talk::LinkTurnRun>>,
}

/// 送回远端的应答通道。
pub(crate) struct Reply {
    session: Arc<HelperSession>,
    reqId: u64,
    bytes: AtomicU64,
}

impl Reply {
    async fn frame(&self, frame: Value, payload: Vec<u8>, close: bool) -> bool {
        self.bytes.fetch_add(payload.len() as u64, Ordering::Relaxed);
        let request = json!({"op": "linkSend", "reqId": self.reqId, "frame": frame, "close": close});
        self.session.call(request, payload, frameTimeout).await.is_ok()
    }

    /// 标准输出（分块）。
    pub(crate) async fn out(&self, data: &[u8]) -> bool {
        for chunk in data.chunks(chunkBytes) {
            if !self.frame(json!({"t": "out"}), chunk.to_vec(), false).await {
                return false;
            }
        }
        true
    }

    pub(crate) async fn text(&self, text: &str) -> bool {
        self.out(text.as_bytes()).await
    }

    /// 进度或说明（远端打到标准错误 / MCP 进度通知）。
    pub(crate) async fn note(&self, text: &str) -> bool {
        self.frame(json!({"t": "note", "text": text}), Vec::new(), false).await
    }

    async fn end(&self, code: i32, error: &str) {
        let frame = if error.is_empty() { json!({"t": "end", "code": code}) } else { json!({"t": "end", "code": code, "error": error}) };
        self.frame(frame, Vec::new(), true).await;
    }

    fn sent(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }
}

/// 一次请求的处理环境。
pub(crate) struct Ctx {
    pub hub: Arc<RemoteHub>,
    pub hostLink: Arc<HostLink>,
    pub link: Arc<LinkState>,
    pub binding: SyncBinding,
    /// 本机工作区根（真实路径）。
    pub root: PathBuf,
    pub cwd: String,
    pub terminal: String,
    pub source: String,
    pub reply: Reply,
    pub cancel: Cancel,
    pub reqId: u64,
    /// `run` 的放行来源（写进审计，§16.5）。
    pub grant: Mutex<Option<&'static str>>,
}

impl Ctx {
    pub(crate) fn linkHost(&self) -> Result<Arc<dyn LinkHost>, LinkFail> {
        self.hub.link.host.read().clone().ok_or_else(|| LinkFail::unavailable("宿主未提供联调能力"))
    }

    pub(crate) fn exclusions(&self) -> Arc<paths::Exclusions> {
        self.link.exclusions.lock().clone()
    }

    /// 回传前的密钥特征扫描：命中时弹外传卡，主人允许才继续（设计 §6.2）。
    pub(crate) async fn guardOutgoing(&self, text: &str, what: &str) -> Result<(), LinkFail> {
        let hits = self.linkHost()?.secretHits(text);
        if hits.is_empty() {
            return Ok(());
        }
        let question = format!("{source} 要读取的{what}含疑似密钥（{kinds}），发往远端后无法收回。允许发送吗？", source = self.source, kinds = hits.join("、"));
        let choice = self.askOwner("远端联调：内容含疑似密钥", &question, &["允许", "拒绝"], json!({"what": what, "categories": hits})).await?;
        if choice == "允许" { Ok(()) } else { Err(LinkFail::denied(format!("{what}含疑似密钥（{}），主人未允许发往远端", hits.join("、")))) }
    }

    /// 弹主人卡（只在 Coda 桌面，`T-D3`）：每台主机同时最多 5 张，远端取消即撤卡。
    pub(crate) async fn askOwner(&self, title: &str, question: &str, options: &[&str], args: Value) -> Result<String, LinkFail> {
        if self.hostLink.cards.fetch_add(1, Ordering::SeqCst) >= maxCards {
            self.hostLink.cards.fetch_sub(1, Ordering::SeqCst);
            return Err(LinkFail::temp("待主人处理的联调卡片已有 5 张，请稍后再试"));
        }
        self.hub.link.emit(&self.hub, &self.link);
        let ask = ApprovalAsk {
            source: format!("远端联调 · {} · {}", self.hub.hostAlias(&self.link.hostId).await, self.source),
            title: title.to_owned(),
            question: question.to_owned(),
            options: options.iter().map(|o| (*o).to_owned()).collect(),
            toolArgs: args,
        };
        let outcome = tokio::select! {
            answer = self.hub.toolkit.ask(ask) => answer.map_err(|e| LinkFail::denied(e.message)),
            () = self.cancel.cancelled() => Err(LinkFail::new(exitDenied, "请求已取消")),
        };
        self.hostLink.cards.fetch_sub(1, Ordering::SeqCst);
        self.hub.link.emit(&self.hub, &self.link);
        outcome
    }
}

impl LinkState {
    /// 主人是否为这个终端开启了联调（`key` 见 [`terminalKey`]）。
    pub(crate) fn allows(&self, key: &str) -> bool {
        !key.is_empty() && self.settings.lock().terminals.iter().any(|t| t == key)
    }
}

impl LinkHub {
    pub(crate) fn find(&self, bindingId: &str) -> Option<Arc<LinkState>> {
        self.links.lock().get(bindingId).cloned()
    }

    fn statusOf(&self, link: &LinkState, active: bool, reason: Option<String>) -> LinkStatus {
        let cards = self.hosts.lock().get(&link.hostId).map_or(0, |h| h.cards.load(Ordering::SeqCst));
        LinkStatus {
            bindingId: link.bindingId.clone(),
            hostId: link.hostId.clone(),
            active,
            startedAt: link.startedAt,
            settings: link.settings.lock().clone(),
            runs: link.runs.lock().values().cloned().collect(),
            pendingCards: cards as u32,
            queuedMessages: link.talk.queued(),
            paused: link.talk.paused(),
            allowedCommands: link.allowed.lock().len() as u32,
            fullAccessUntil: *link.fullUntil.lock(),
            reason,
        }
    }

    /// 推送开启中的联调状态。已停止的联调不再推送：命令、授权卡的收尾可能晚于停止，否则界面会退回「联调中」。
    /// 核对与推送在同一把锁内，保证停止通知总是最后一条。
    pub(crate) fn emit(&self, hub: &RemoteHub, link: &LinkState) {
        let links = self.links.lock();
        if !links.get(&link.bindingId).is_some_and(|current| std::ptr::eq(Arc::as_ptr(current), link)) {
            return;
        }
        hub.streams.broadcast(Event::LinkState { status: Box::new(self.statusOf(link, true, None)) });
    }
}

/// 读写所需的绑定信息。
fn bindingRoot(binding: &SyncBinding) -> Result<PathBuf, LinkFail> {
    dunce::canonicalize(&binding.localDirectory).map_err(|_| LinkFail::unavailable("本机工作区目录不存在"))
}

/// 联调只对主人选中的终端开放，至少要选一个。
fn checkTerminals(settings: &LinkSettings) -> Result<(), RemoteError> {
    if settings.terminals.is_empty() || settings.terminals.len() > terminalMax || settings.terminals.iter().any(|t| t.is_empty() || t.len() > 200) {
        return Err(RemoteError::bad("请选择要开启联调的终端"));
    }
    Ok(())
}

/// 终端在联调里的稳定标识，与终端环境里的 `CODA_LINK_TERMINAL` 一致：tmux 终端用会话名（重新接入后终端编号会变）。
pub(crate) fn terminalKey(terminal: &Terminal) -> String {
    terminal.tmux().map_or_else(|| terminal.terminalId().to_owned(), |b| format!("tmux:{}", b.sessionName))
}

fn wrapperScript(version: &str) -> String {
    format!(
        "#!/bin/sh\n# Coda Harness 远程联调的 coda-local 命令（harnessRemoteLinkDesign §5），可随时删除，开启联调时会重新生成。\nexec \"${{XDG_CACHE_HOME:-$HOME/.cache}}/coda-harness/agent/{version}/codaHarnessAgent\" link \"$@\"\n"
    )
}

impl RemoteHub {
    /// 宿主注入联调能力（命令执行、密钥扫描、来信投递）。
    pub fn setLinkHost(&self, host: Arc<dyn LinkHost>) {
        *self.link.host.write() = Some(host);
    }

    pub(crate) async fn hostAlias(&self, hostId: &str) -> String {
        self.hosts.get(hostId).await.map(|h| h.alias).unwrap_or_else(|_| hostId.to_owned())
    }

    /// 本 Coda 实例在远端的套接字名。
    pub(crate) async fn linkSocketName(&self) -> Result<String, RemoteError> {
        Ok(format!("link-{}.sock", self.hosts.localId().await?))
    }

    /// `GET /link`：全部开启中的联调与最近停止的联调。
    pub fn linkList(&self) -> Vec<LinkStatus> {
        let mut list: Vec<LinkStatus> = self.link.links.lock().values().map(|l| self.link.statusOf(l, true, None)).collect();
        list.sort_by_key(|s| s.startedAt);
        list
    }

    /// `GET /sync/bindings/:id/link`。
    pub fn linkStatus(&self, bindingId: &str) -> Option<LinkStatus> {
        if let Some(link) = self.link.find(bindingId) {
            return Some(self.link.statusOf(&link, true, None));
        }
        let (hostId, reason) = self.link.stopped.lock().get(bindingId).map(|s| (s.hostId.clone(), s.reason.clone()))?;
        Some(LinkStatus {
            bindingId: bindingId.to_owned(),
            hostId,
            active: false,
            startedAt: 0,
            settings: LinkSettings::default(),
            runs: Vec::new(),
            pendingCards: 0,
            queuedMessages: 0,
            paused: false,
            allowedCommands: 0,
            fullAccessUntil: None,
            reason: Some(reason),
        })
    }

    /// `GET /sync/bindings/:id/link/audit`。
    pub fn linkAudit(&self, bindingId: &str) -> Vec<LinkAuditEntry> {
        if let Some(link) = self.link.find(bindingId) {
            return link.audit.lock().iter().rev().cloned().collect();
        }
        self.link.stopped.lock().get(bindingId).map(|s| s.audit.clone()).unwrap_or_default()
    }

    /// `POST /sync/bindings/:id/link`：开启联调（设计 §3）。
    pub async fn linkEnable(&self, bindingId: &str, request: LinkEnableRequest) -> Result<LinkStatus, RemoteError> {
        if !request.riskAccepted {
            return Err(RemoteError::bad("开启联调前需要确认风险说明"));
        }
        checkTerminals(&request.settings)?;
        if let Some(line) = paths::invalidExclude(&request.settings.excludes) {
            return Err(RemoteError::bad(format!("排除规则无效：{line}")));
        }
        let mut request = request;
        self.checkCommandMode(&mut request.settings).await?;
        if self.link.host.read().is_none() {
            return Err(RemoteError::unavailable("LINK_UNAVAILABLE", "宿主未提供联调能力"));
        }
        let hub = self.arcSelf()?;
        let _gate = self.link.gate.lock().await;
        // 通道已断而收尾还没轮到：先停掉旧的，按新开启处理
        let stale = self.link.find(bindingId).and_then(|l| self.link.hosts.lock().get(&l.hostId).cloned().filter(|h| !h.session.alive()).map(|h| (l.hostId.clone(), h)));
        if let Some((hostId, hostLink)) = stale {
            self.linkHostLost(&hostId, &hostLink, hostLostReason).await;
        }
        if let Some(link) = self.link.find(bindingId) {
            self.applySettings(&link, request.settings);
            return Ok(self.link.statusOf(&link, true, None));
        }
        let binding = self.bindingStatus(bindingId).await?.binding;
        let hostId = binding.hostId.clone();
        if self.connections.epoch(&hostId).is_none() {
            return Err(RemoteError::unavailable("HOST_NOT_CONNECTED", "主机未连接"));
        }
        let problems = align::problems(self, &binding).await?;
        if !problems.is_empty() && !request.allowUnaligned {
            return Err(RemoteError::conflict("LINK_NOT_ALIGNED", format!("两边没有按 Git 对齐：\n· {}", problems.join("\n· "))));
        }
        let rt = self.runtimeFor(bindingId)?;
        crate::remote::sync::handoff::startDirect(&hub, &rt).await?;
        let existing = self.link.hosts.lock().get(&hostId).cloned().filter(|h| h.session.alive());
        if existing.is_none() {
            self.openHostLink(&hub, &hostId).await?;
        }
        let link = Arc::new(LinkState {
            bindingId: bindingId.to_owned(),
            hostId: hostId.clone(),
            startedAt: nowMs(),
            exclusions: Mutex::new(Arc::new(paths::Exclusions::new(&request.settings.excludes))),
            settings: Mutex::new(LinkSettings::default()),
            allowed: Mutex::new(HashSet::new()),
            judged: Mutex::new(HashSet::new()),
            fullUntil: Mutex::new(None),
            expiry: Mutex::new(None),
            audit: Mutex::new(VecDeque::new()),
            runs: Mutex::new(BTreeMap::new()),
            cancel: Cancel::new(),
            talk: talk::TalkState::default(),
            barrier: run::BarrierSlot::default(),
            unaligned: !problems.is_empty(),
        });
        self.link.stopped.lock().remove(bindingId);
        self.link.links.lock().insert(bindingId.to_owned(), link.clone());
        self.applyCommandMode(&link, &request.settings);
        *link.settings.lock() = request.settings;
        let status = self.link.statusOf(&link, true, None);
        self.streams.broadcast(Event::LinkState { status: Box::new(status.clone()) });
        Ok(status)
    }

    /// `PATCH /sync/bindings/:id/link`：改联调会话、接管选项、追加排除与命令授权模式。
    pub async fn linkUpdate(&self, bindingId: &str, settings: LinkSettings) -> Result<LinkStatus, RemoteError> {
        if let Some(line) = paths::invalidExclude(&settings.excludes) {
            return Err(RemoteError::bad(format!("排除规则无效：{line}")));
        }
        checkTerminals(&settings)?;
        let mut settings = settings;
        self.checkCommandMode(&mut settings).await?;
        let link = self.link.find(bindingId).ok_or_else(|| RemoteError::notFound("LINK_NOT_ACTIVE", "联调未开启"))?;
        self.applySettings(&link, settings);
        Ok(self.link.statusOf(&link, true, None))
    }

    fn applySettings(&self, link: &Arc<LinkState>, settings: LinkSettings) {
        *link.exclusions.lock() = Arc::new(paths::Exclusions::new(&settings.excludes));
        // 换了联调终端时一并交还接管，之后按新的终端重新确认
        let takeoverOff = {
            let current = link.settings.lock();
            current.takeover && (!settings.takeover || current.terminals != settings.terminals)
        };
        self.applyCommandMode(link, &settings);
        *link.settings.lock() = settings;
        if takeoverOff {
            self.linkReleaseTakeover(&link.bindingId);
        }
        self.link.emit(self, link);
    }

    /// `GET /link/config`：联调的全局设置（判断模型，§16.4）。
    pub async fn linkConfig(&self) -> Result<LinkConfig, RemoteError> {
        self.hosts.read(linkConfigFile).await
    }

    /// `POST /link/config`。清空判断模型后，正在用智能允许的联调每条命令都会弹卡并说明原因；
    /// 判断模型换了或清空时，各联调「模型已放行」的记录一并清空，之后的命令按新设置重新判定。
    pub async fn linkSetConfig(&self, config: LinkConfig) -> Result<LinkConfig, RemoteError> {
        let reviewModelId = config.reviewModelId.map(|id| id.trim().to_owned()).filter(|id| !id.is_empty());
        if reviewModelId.as_ref().is_some_and(|id| id.len() > 512 || id.chars().any(char::is_control)) {
            return Err(RemoteError::bad("判断模型标识无效"));
        }
        let previous = self.linkConfig().await.ok().and_then(|c| c.reviewModelId);
        let config = LinkConfig { reviewModelId };
        self.hosts.write(linkConfigFile, &config).await?;
        if previous != config.reviewModelId {
            for link in self.link.links.lock().values() {
                link.judged.lock().clear();
            }
        }
        Ok(config)
    }

    /// 开启或修改联调时核对命令授权模式：智能允许须已选判断模型，完全访问的时长只能是 1 小时、4 小时或到联调结束。
    async fn checkCommandMode(&self, settings: &mut LinkSettings) -> Result<(), RemoteError> {
        match settings.commandMode {
            LinkCommandMode::Smart if self.linkConfig().await?.reviewModelId.is_none() => {
                return Err(RemoteError::bad("智能允许需要先在「设置 → 模块 → Harness」里选择判断模型"));
            }
            LinkCommandMode::Full if settings.fullAccessMinutes.is_some_and(|m| !fullAccessChoices.contains(&m)) => {
                return Err(RemoteError::bad("完全访问的时长只能是 1 小时、4 小时或到联调结束"));
            }
            _ => {}
        }
        if settings.commandMode != LinkCommandMode::Full {
            settings.fullAccessMinutes = None;
        }
        Ok(())
    }

    /// 应用新的命令授权模式（在写入 `settings` 之前调用）：模式变了就清空「模型已放行」清单；
    /// 完全访问按时长重新计时（模式与时长都没变时保留原到期时间），并安排到期降级。
    fn applyCommandMode(&self, link: &Arc<LinkState>, next: &LinkSettings) {
        let (mode, minutes) = {
            let current = link.settings.lock();
            (current.commandMode, current.fullAccessMinutes)
        };
        if mode != next.commandMode {
            link.judged.lock().clear();
        }
        let unchanged = mode == next.commandMode && minutes == next.fullAccessMinutes && link.expiry.lock().is_some();
        if next.commandMode == LinkCommandMode::Full && unchanged {
            return;
        }
        if let Some(task) = link.expiry.lock().take() {
            task.abort();
        }
        let until = match (next.commandMode, next.fullAccessMinutes) {
            (LinkCommandMode::Full, Some(m)) => Some(nowMs() + u64::from(m) * 60_000),
            _ => None,
        };
        *link.fullUntil.lock() = until;
        if let (Some(until), Ok(hub)) = (until, self.arcSelf()) {
            let bindingId = link.bindingId.clone();
            let wait = Duration::from_millis(until.saturating_sub(nowMs()));
            *link.expiry.lock() = Some(tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                // 定时器按单调时钟睡，到期按墙钟判：墙钟被往回调或减速时会早醒，没到期就睡到剩余时间再判
                loop {
                    hub.linkCommandMode(&bindingId).await;
                    let left = hub.link.find(&bindingId).and_then(|l| *l.fullUntil.lock()).map(|t| t.saturating_sub(nowMs()));
                    match left {
                        Some(ms) if ms > 0 => tokio::time::sleep(Duration::from_millis(ms)).await,
                        _ => break,
                    }
                }
            }));
        }
    }

    /// 当前生效的命令授权模式：有时限的完全访问到期后降为智能允许（没设判断模型时降为逐条确认），记一条审计并推送状态。
    pub(crate) async fn linkCommandMode(&self, bindingId: &str) -> LinkCommandMode {
        let Some(link) = self.link.find(bindingId) else { return LinkCommandMode::Ask };
        let mode = link.settings.lock().commandMode;
        let expired = mode == LinkCommandMode::Full && link.fullUntil.lock().is_some_and(|t| t <= nowMs());
        if !expired {
            return mode;
        }
        let next = match self.linkConfig().await {
            Ok(LinkConfig { reviewModelId: Some(_) }) => LinkCommandMode::Smart,
            _ => LinkCommandMode::Ask,
        };
        {
            let mut settings = link.settings.lock();
            if settings.commandMode != LinkCommandMode::Full {
                return settings.commandMode;
            }
            settings.commandMode = next;
            settings.fullAccessMinutes = None;
        }
        *link.fullUntil.lock() = None;
        link.judged.lock().clear();
        if let Some(task) = link.expiry.lock().take() {
            task.abort();
        }
        let label = if next == LinkCommandMode::Smart { "智能允许" } else { "逐条确认" };
        self.audit(&link, LinkAuditEntry { at: nowMs(), source: "Coda".to_owned(), op: "mode".to_owned(), target: String::new(), outcome: format!("完全访问到期，改为{label}"), bytes: 0 });
        self.link.emit(self, &link);
        next
    }

    /// `DELETE /sync/bindings/:id/link`：主人停止联调。
    pub async fn linkDisable(&self, bindingId: &str) -> Result<(), RemoteError> {
        let _gate = self.link.gate.lock().await;
        self.linkStop(bindingId, "主人已停止联调").await;
        Ok(())
    }

    /// 停止一个绑定的联调：取消在途请求、停止远端触发的命令、作废排队来信、交还联调接管；主机上没有别的联调时关闭监听。
    pub(crate) async fn linkStop(&self, bindingId: &str, reason: &str) {
        let Some(link) = self.link.links.lock().remove(bindingId) else { return };
        link.cancel.cancel();
        if let Some(task) = link.expiry.lock().take() {
            task.abort();
        }
        link.talk.close(self, &link);
        self.link.turnRuns.lock().retain(|_, r| r.bindingId != bindingId);
        self.linkReleaseTakeover(bindingId);
        // 进行中的那次同步不再写剩下的文件，收尾后清掉逐文件记录；这里等不到时由那次同步自己清
        if let Some(rt) = self.sync.runtime(bindingId)
            && let Ok(_op) = tokio::time::timeout(Duration::from_secs(5), rt.op.lock()).await
        {
            let _ = crate::remote::sync::handoff::clearDirect(&rt);
            crate::remote::sync::handoff::settleState(self, &rt);
        }
        let hostId = link.hostId.clone();
        let hostLink = self.link.hosts.lock().get(&hostId).cloned();
        if let Some(hostLink) = &hostLink {
            for (owner, cancel) in hostLink.inflight.lock().values() {
                if owner == bindingId {
                    cancel.cancel();
                }
            }
        }
        let others = self.link.links.lock().values().any(|l| l.hostId == hostId);
        let closing = if others { None } else { self.link.hosts.lock().remove(&hostId) };
        if let Some(hostLink) = closing {
            // 撤下接收方后分发循环自然结束；助手关闭监听并删除套接字
            hostLink.session.setLinkSink(None);
            let _ = hostLink.session.call(json!({"op": "linkClose"}), Vec::new(), frameTimeout).await;
        }
        let audit = link.audit.lock().iter().rev().cloned().collect();
        self.link.stopped.lock().insert(bindingId.to_owned(), Stopped { hostId, reason: reason.to_owned(), audit });
        let status = self.linkStatus(bindingId);
        if let Some(status) = status {
            self.streams.broadcast(Event::LinkState { status: Box::new(status) });
        }
    }

    /// 主人在联调面板里停止一条远端触发的命令。
    pub fn linkStopRun(&self, bindingId: &str, reqId: &str) -> Result<(), RemoteError> {
        let link = self.link.find(bindingId).ok_or_else(|| RemoteError::notFound("LINK_NOT_ACTIVE", "联调未开启"))?;
        let id: u64 = reqId.parse().map_err(|_| RemoteError::bad("请求编号无效"))?;
        let hostLink = self.link.hosts.lock().get(&link.hostId).cloned();
        let cancel = hostLink.and_then(|h| h.inflight.lock().get(&id).filter(|(owner, _)| owner == bindingId).map(|(_, c)| c.clone()));
        let cancel = cancel.ok_or_else(|| RemoteError::notFound("LINK_RUN_NOT_FOUND", "命令已结束"))?;
        cancel.cancel();
        Ok(())
    }

    /// 同步绑定被删除时停止它的联调。
    pub(crate) async fn linkBindingRemoved(&self, bindingId: &str) {
        self.linkStop(bindingId, "同步绑定已删除").await;
        self.link.stopped.lock().remove(bindingId);
    }

    /// 通道断开：停止该主机上的全部联调。调用方持有 `gate`，避免收尾时关掉刚重新开启的通道；通道已换新时不处理。
    async fn linkHostLost(&self, hostId: &str, lost: &Arc<HostLink>, reason: &str) {
        if !self.link.hosts.lock().get(hostId).is_some_and(|h| Arc::ptr_eq(h, lost)) {
            return;
        }
        let ids: Vec<String> = self.link.links.lock().values().filter(|l| l.hostId == hostId).map(|l| l.bindingId.clone()).collect();
        for id in ids {
            self.linkStop(&id, reason).await;
        }
        self.link.hosts.lock().remove(hostId);
    }

    /// 应用退出时停止全部联调（远端套接字随助手退出删除）。
    pub(crate) async fn linkShutdown(&self) {
        let ids: Vec<String> = self.link.links.lock().keys().cloned().collect();
        for id in ids {
            self.linkStop(&id, "Coda 已退出").await;
        }
    }

    /// 为主机打开联调通道：启动（或复用）助手、打开远端监听、写 `coda-local` 包装脚本、开始分发。
    async fn openHostLink(&self, hub: &Arc<RemoteHub>, hostId: &str) -> Result<Arc<HostLink>, RemoteError> {
        self.helper.retryNow(hostId);
        let Some(session) = self.helperSession(hostId).await else {
            let status = self.helperStatus(hostId).await?;
            let reason = status.reason.unwrap_or_else(|| "远端助手未启用，请先在这台主机的「远端助手」卡片里同意使用".to_owned());
            return Err(RemoteError::unavailable("LINK_HELPER_UNAVAILABLE", format!("联调需要远端助手：{reason}")));
        };
        let version = self.helperDeployed(hostId).ok_or_else(|| RemoteError::unavailable("LINK_HELPER_UNAVAILABLE", "远端助手版本未知"))?;
        if !super::helper::validVersion(&version) {
            return Err(RemoteError::unavailable("LINK_HELPER_UNAVAILABLE", "远端助手版本号无效"));
        }
        let socket = self.linkSocketName().await?;
        session.call(json!({"op": "linkOpen", "socket": socket}), Vec::new(), frameTimeout).await.map_err(|e| {
            self.helperNoteError(hostId, &e);
            RemoteError::unavailable("LINK_HELPER_UNAVAILABLE", format!("远端助手未能打开联调监听：{}", e.text()))
        })?;
        let script = wrapperScript(&version);
        let install = format!(
            "umask 077\nB=\"{cacheRootExpr}/bin\"\nmkdir -p \"$B\" && printf '%s' {body} > \"$B/.coda-local.$$\" && chmod 700 \"$B/.coda-local.$$\" && mv -f \"$B/.coda-local.$$\" \"$B/coda-local\"\nexit $?\n",
            body = shellQuote(&script)
        );
        runSh(self, hostId, &install, None, Duration::from_secs(20)).await.map_err(|e| RemoteError::unavailable("LINK_HELPER_UNAVAILABLE", format!("无法在远端写入 coda-local：{}", e.message)))?;
        let (tx, rx) = mpsc::unbounded_channel();
        session.setLinkSink(Some(tx));
        let hostLink = Arc::new(HostLink {
            session,
            reads: Arc::new(Semaphore::new(maxReads)),
            runs: Arc::new(Semaphore::new(maxRuns)),
            cards: AtomicUsize::new(0),
            inflight: Mutex::new(HashMap::new()),
        });
        tokio::spawn(dispatchLoop(hub.clone(), hostId.to_owned(), hostLink.clone(), rx));
        self.link.hosts.lock().insert(hostId.to_owned(), hostLink.clone());
        Ok(hostLink)
    }

    /// 远端给出的终端标识换成当前的终端编号：tmux 终端按会话名（`tmux:<会话名>`）找，找不到时原样返回。
    fn linkTerminal(&self, hostId: &str, raw: &str) -> String {
        let Some(name) = raw.strip_prefix("tmux:") else { return raw.to_owned() };
        self.terminals
            .all()
            .into_iter()
            .find(|t| t.hostId() == hostId && t.tmux().is_some_and(|b| b.sessionName == name))
            .map_or_else(|| raw.to_owned(), |t| t.terminalId().to_owned())
    }

    /// 来源终端的展示名。
    fn linkSource(&self, hostId: &str, terminalId: &str) -> String {
        match self.terminals.find(terminalId) {
            Some(t) if t.hostId() == hostId => {
                // 进主人授权卡与外发确认卡：用不含远端推出标题的展示名。
                let agentTitle = t.agentTitle();
                let title = if agentTitle.trim().is_empty() { "终端".to_owned() } else { agentTitle.trim().chars().take(40).collect() };
                format!("「{title}」")
            }
            _ => "远端进程".to_owned(),
        }
    }

    /// 只在为来源终端开启的联调里找。再按调用方的远端目录找到绑定：远端绑定目录包含 `cwd` 的优先（最长匹配）；都不包含且主机上只有一个联调时用它。
    fn linkFor(&self, hostId: &str, cwd: &str, terminal: &str) -> Result<(Arc<LinkState>, SyncBinding), LinkFail> {
        let links: Vec<Arc<LinkState>> = self.link.links.lock().values().filter(|l| l.hostId == hostId).cloned().collect();
        if links.is_empty() {
            return Err(LinkFail::unavailable("联调未开启：请主人在 Coda 的同步状态条里开启「联调」"));
        }
        let links: Vec<Arc<LinkState>> = links.into_iter().filter(|l| l.allows(terminal)).collect();
        if links.is_empty() {
            return Err(LinkFail::unavailable("这个终端没有开启联调：请主人在 Coda 的「远程联调设置」里勾选它"));
        }
        let mut best: Option<(usize, Arc<LinkState>, SyncBinding)> = None;
        let mut only = None;
        for link in &links {
            let Some(rt) = self.sync.runtimes.read().get(&link.bindingId).cloned() else { continue };
            let binding = rt.binding();
            if let Some(_rel) = paths::remoteRel(&binding.remotePath, cwd) {
                let depth = binding.remotePath.len();
                if best.as_ref().is_none_or(|(d, _, _)| depth > *d) {
                    best = Some((depth, link.clone(), binding.clone()));
                }
            }
            only = Some((link.clone(), binding));
        }
        if let Some((_, link, binding)) = best {
            return Ok((link, binding));
        }
        match (links.len(), only) {
            (1, Some((link, binding))) => Ok((link, binding)),
            (1, None) => Err(LinkFail::unavailable("同步绑定不可用")),
            _ => Err(LinkFail::unavailable("当前目录不在开启联调的同步绑定里，且这台主机上有多个联调：请进入要访问的绑定目录再调用")),
        }
    }

    fn audit(&self, link: &LinkState, entry: LinkAuditEntry) {
        {
            let mut audit = link.audit.lock();
            if audit.len() >= auditMax {
                audit.pop_front();
            }
            audit.push_back(entry.clone());
        }
        self.streams.broadcast(Event::LinkAudit { bindingId: link.bindingId.clone(), entry });
    }
}

fn clip(text: &str, max: usize) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control() || *c == ' ').take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

const hostLostReason: &str = "远端助手通道已断开（连接断开或助手退出）";

/// 一台主机的请求分发：每个请求单独一个任务；通道断开时停止这台主机上的全部联调。
async fn dispatchLoop(hub: Arc<RemoteHub>, hostId: String, hostLink: Arc<HostLink>, mut rx: mpsc::UnboundedReceiver<LinkInbound>) {
    while let Some(item) = rx.recv().await {
        match item {
            LinkInbound::Request(raw) => {
                // 先登记再派发：远端随后送来的取消（客户端已退出）不会因处理任务尚未登记而丢失
                let cancel = Cancel::new();
                hostLink.inflight.lock().insert(raw.reqId, (String::new(), cancel.clone()));
                let hub = hub.clone();
                let hostId = hostId.clone();
                let hostLink = hostLink.clone();
                tokio::spawn(async move { handle(hub, hostId, hostLink, raw, cancel).await });
            }
            LinkInbound::Cancel(reqId) => {
                if let Some((_, cancel)) = hostLink.inflight.lock().remove(&reqId) {
                    cancel.cancel();
                }
            }
        }
    }
    let _gate = hub.link.gate.lock().await;
    hub.linkHostLost(&hostId, &hostLink, hostLostReason).await;
}

/// 请求结束（含提前返回）时撤下登记。
struct Inflight<'a>(&'a HostLink, u64);

impl Drop for Inflight<'_> {
    fn drop(&mut self) {
        self.0.inflight.lock().remove(&self.1);
    }
}

async fn handle(hub: Arc<RemoteHub>, hostId: String, hostLink: Arc<HostLink>, raw: LinkRaw, cancel: Cancel) {
    let _inflight = Inflight(&hostLink, raw.reqId);
    let reply = Reply { session: hostLink.session.clone(), reqId: raw.reqId, bytes: AtomicU64::new(0) };
    let (link, binding) = match hub.linkFor(&hostId, &raw.cwd, &raw.terminal) {
        Ok(found) => found,
        Err(fail) => return reply.end(fail.code, &fail.message).await,
    };
    let root = match bindingRoot(&binding) {
        Ok(root) => root,
        Err(fail) => return reply.end(fail.code, &fail.message).await,
    };
    // 联调停止或远端取消都取消本请求
    if let Some(entry) = hostLink.inflight.lock().get_mut(&raw.reqId) {
        entry.0 = link.bindingId.clone();
    }
    let linkCancel = link.cancel.clone();
    let watcher = {
        let cancel = cancel.clone();
        tokio::spawn(async move {
            linkCancel.cancelled().await;
            cancel.cancel();
        })
    };
    let terminal = hub.linkTerminal(&hostId, &raw.terminal);
    let source = hub.linkSource(&hostId, &terminal);
    let ctx = Ctx {
        hub: hub.clone(),
        hostLink: hostLink.clone(),
        link: link.clone(),
        binding,
        root,
        cwd: raw.cwd.clone(),
        terminal,
        source: source.clone(),
        reply,
        cancel: cancel.clone(),
        reqId: raw.reqId,
        grant: Mutex::new(None),
    };
    let op = raw.op.clone();
    let target = clip(&targetOf(&op, &raw.args), 200);
    let outcome = match op.as_str() {
        "status" => files::status(&ctx).await,
        "ls" | "read" | "tail" | "write" => {
            let permit = tokio::select! {
                p = hostLink.reads.clone().acquire_owned() => p.ok(),
                () = cancel.cancelled() => None,
            };
            match (permit, op.as_str()) {
                (None, _) => Err(LinkFail::denied("请求已取消")),
                (Some(_p), "ls") => files::list(&ctx, &raw.args).await,
                (Some(_p), "read") => files::read(&ctx, &raw.args).await,
                (Some(_p), "tail") => files::tail(&ctx, &raw.args).await,
                (Some(_p), _) => files::write(&ctx, &raw.args, raw.payload).await,
            }
        }
        "run" => run::run(&ctx, &raw.args).await,
        "ask" | "tell" => talk::send(&ctx, &raw.args, op == "ask").await,
        "wait" => talk::wait(&ctx, &raw.args).await,
        "inbox" => talk::inbox(&ctx).await,
        _ => Err(LinkFail::usage(format!("未知命令 {op}"))),
    };
    watcher.abort();
    hostLink.inflight.lock().remove(&raw.reqId);
    let (code, error, text) = match outcome {
        Ok(code) => {
            let text = match (op.as_str(), *ctx.grant.lock()) {
                ("run", Some(grant)) => format!("{grant} · 退出码 {code}"),
                ("run", None) => format!("退出码 {code}"),
                _ => "完成".to_owned(),
            };
            (code, String::new(), text)
        }
        Err(fail) => {
            let text = if cancel.isCancelled() && !link.cancel.isCancelled() { "已取消".to_owned() } else { format!("未完成：{}", clip(&fail.message, 120)) };
            (fail.code, fail.message, text)
        }
    };
    // 远端已断开时助手找不到客户端，这一帧照常成功、不会送出
    ctx.reply.end(code, &error).await;
    hub.audit(&link, LinkAuditEntry { at: nowMs(), source, op, target, outcome: text, bytes: ctx.reply.sent() });
}

fn targetOf(op: &str, args: &Value) -> String {
    let field = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    match op {
        "run" => field("command"),
        "ask" | "tell" => field("message"),
        "wait" => field("id"),
        "status" | "inbox" => String::new(),
        _ => field("path"),
    }
}

/// 助手事件的宽松解析（`helper/session.rs` 调用）。
pub(crate) fn parseInbound(value: &Value, payload: Vec<u8>) -> Option<LinkInbound> {
    let reqId = value.get("reqId").and_then(Value::as_u64)?;
    match value.get("event").and_then(Value::as_str)? {
        "linkCancel" => Some(LinkInbound::Cancel(reqId)),
        "link" => {
            let text = |k: &str| value.get(k).and_then(Value::as_str).unwrap_or("").chars().take(4096).collect::<String>();
            Some(LinkInbound::Request(LinkRaw {
                reqId,
                op: text("op"),
                cwd: text("cwd"),
                terminal: text("terminal"),
                args: value.get("args").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({})),
                payload,
            }))
        }
        _ => None,
    }
}

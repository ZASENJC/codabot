//! 远程 VPS 侧边栏后端：主机档案与凭据句柄、SSH 连接池、PTY 终端与单条多路复用事件流（见 `docs/harnessRemoteDesign.md` §3–§4）。
//!
//! 分层：`hosts` / `connection`（主机档案、认证、指纹与连接）向 `terminal` / `stream`（`PtyHub` 与事件分发）
//! 只经 [`pty`] 中的 PTY 接口交互；路由层（`crates/codaRuntime/src/routes/harnessRemote/`）只调用 [`RemoteHub`] 的公开方法。

mod adapter;
mod agentCtx;
pub mod agentApi;
pub mod api;
mod agentRead;
mod agyTui;
mod auth;
mod ccSessions;
mod claudeTui;
mod codexTui;
mod connection;
pub mod convApi;
mod convCache;
mod execStream;
mod forwards;
mod hosts;
mod helper;
mod hubAgent;
mod browseOps;
mod browseXfer;
mod hubBrowse;
mod hubConversation;
mod hubSync;
mod hubFiles;
mod hubForwards;
mod hubHosts;
mod hubTerminals;
mod housekeeping;
mod idleClose;
mod keys;
mod knownHosts;
mod link;
pub mod linkApi;
mod liveRegion;
mod opCancel;
mod persist;
mod portHints;
mod portScan;
mod probe;
mod procTree;
pub mod pty;
mod ptyChannel;
mod remoteExec;
mod remoteShell;
mod screen;
mod selfHost;
mod sendPipeline;
mod sftp;
mod sshConfig;
mod stageCache;
pub mod stream;
pub mod gitApi;
mod gitReview;
pub mod syncApi;
pub mod syncTools;
mod sync;
mod sweep;
pub mod terminal;
mod tmux;
pub mod toolkit;
mod tracker;
mod transcript;
mod transcriptTail;
mod transcriptView;
mod transport;
mod uploads;
mod usage;

pub use helper::{protocolVersion as helperProtocol, storeDir as helperStoreDir};
pub use link::{LinkCommandReview, LinkFuture, LinkHost, LinkJudgement, LinkReviewRequest, LinkRunOutcome, LinkRunRequest, LinkTurnOutcome, LinkTurnStart};

use std::path::PathBuf;
use std::sync::Arc;
use zeroize::Zeroizing;

/// 凭据存取（由宿主以系统钥匙串实现；明文只在 Rust 内流转，不落盘、不回传前端）。
/// 实现可能阻塞（钥匙串访问），调用方须放进 `spawn_blocking`。
pub trait SecretStore: Send + Sync {
    /// 存入新凭据，返回 43 字符随机句柄。
    fn store(&self, secret: &str) -> Result<String, RemoteError>;
    fn load(&self, handle: &str) -> Result<Zeroizing<String>, RemoteError>;
    fn remove(&self, handle: &str) -> Result<(), RemoteError>;
}

/// 路由可直接映射为 `{ code, data, message }` 信封的错误。
#[derive(Clone, Debug)]
pub struct RemoteError {
    /// HTTP 状态码。
    pub status: u16,
    /// 契约错误码（见 `HarnessRemoteErrorCode`）。
    pub code: Option<&'static str>,
    /// 面向用户的中文说明（不含凭据）。
    pub message: String,
    /// 出错的主机，供前端就地处理（目前只有 `HOST_KEY_CHANGED` 填写：经跳板连接时可能是途经的一跳）。
    pub hostId: Option<String>,
}

impl RemoteError {
    pub fn new(status: u16, code: Option<&'static str>, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), hostId: None }
    }
    pub fn forHost(self, hostId: &str) -> Self {
        Self { hostId: Some(hostId.to_owned()), ..self }
    }
    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, None, message)
    }
    pub fn notFound(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(404, Some(code), message)
    }
    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(409, Some(code), message)
    }
    pub fn unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(503, Some(code), message)
    }
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RemoteError {}

/// 应用级常驻的远程 VPS 中枢：连接与终端不随工作区切换或侧边栏卸载而断开。
pub struct RemoteHub {
    pub(crate) hosts: hosts::HostStore,
    pub(crate) connections: connection::ConnectionPool,
    pub(crate) terminals: terminal::TerminalRegistry,
    pub(crate) streams: Arc<stream::StreamRegistry>,
    pub(crate) files: uploads::FilesState,
    pub(crate) forwards: forwards::ForwardRegistry,
    pub(crate) borrows: hubAgent::BorrowBook,
    pub(crate) sync: sync::SyncHub,
    pub(crate) helper: helper::HelperHub,
    /// 外部授权收件箱（远程工具包对外开放，设计 harnessRemoteToolkitDesign §4）。
    pub(crate) toolkit: toolkit::ToolkitApprovals,
    /// 远程联调（设计 harnessRemoteLinkDesign）。
    pub(crate) link: link::LinkHub,
    /// 中栏会话记录跟读（设计 harnessTermViewDesign §4.3）。
    pub(crate) convTails: transcriptTail::ConvTails,
    /// 中栏 CC 会话索引（`<data>/harness/ccSessions.json`）。
    pub(crate) ccIndex: ccSessions::CcIndex,
    /// 中栏会话记录的本机缓存（`<data>/harness/ccCache/`，`TV-D20`）。
    pub(crate) convCache: convCache::ConvCache,
    /// 接入已有受管 tmux 会话时串行：先查本机是否已有终端接着它，避免并发接入出两个相同的标签。
    pub(crate) attachLock: tokio::sync::Mutex<()>,
    /// 正在续接的会话（`<hostId>/<会话 id>`）：同一会话同时只续接一次，免得两个 CLI 写同一份会话记录。
    pub(crate) ccResuming: parking_lot::Mutex<std::collections::HashSet<String>>,
    /// `(hostId, sessionId) -> (epoch, 远端会话文件路径)` 内存路径缓存（按连接代次失效，不落盘）。
    pub(crate) transcriptPaths: parking_lot::Mutex<std::collections::HashMap<(String, String), (u64, String)>>,
    /// `(hostId, adapter) -> 账号额度` 内存缓存（仅驻留内存，不落盘）。
    pub(crate) usageCache: parking_lot::Mutex<std::collections::HashMap<(String, api::Adapter), crate::quota::AccountQuota>>,
    /// 串行化远程额度查询，避免并发重复执行远端命令或争抢同一终端。
    pub(crate) usageLock: tokio::sync::Mutex<()>,
}

impl RemoteHub {
    /// 外部授权收件箱。
    pub fn toolkitApprovals(&self) -> &toolkit::ToolkitApprovals {
        &self.toolkit
    }

    /// `harnessDir` 为 `<data>/harness/`（与模块包共用目录，只放本模块自有文件，见设计 §3.1）。
    pub fn new(harnessDir: PathBuf, secrets: Arc<dyn SecretStore>) -> Arc<Self> {
        let streams = Arc::new(stream::StreamRegistry::new());
        let syncHub = sync::SyncHub::new(&harnessDir);
        let approvals = toolkit::ToolkitApprovals::new(streams.clone());
        let ccIndex = ccSessions::CcIndex::new(harnessDir.clone());
        let convCache = convCache::ConvCache::new(&harnessDir);
        let hub = Arc::new(Self {
            hosts: hosts::HostStore::new(harnessDir, secrets.clone()),
            connections: connection::ConnectionPool::new(secrets, streams.clone()),
            terminals: terminal::TerminalRegistry::new(streams.clone()),
            streams,
            files: uploads::FilesState::new(),
            forwards: forwards::ForwardRegistry::new(),
            borrows: hubAgent::BorrowBook::default(),
            sync: syncHub,
            helper: helper::HelperHub::default(),
            toolkit: approvals,
            link: link::LinkHub::default(),
            convTails: transcriptTail::ConvTails::default(),
            ccIndex,
            convCache,
            attachLock: tokio::sync::Mutex::new(()),
            ccResuming: parking_lot::Mutex::new(std::collections::HashSet::new()),
            transcriptPaths: parking_lot::Mutex::new(std::collections::HashMap::new()),
            usageCache: parking_lot::Mutex::new(std::collections::HashMap::new()),
            usageLock: tokio::sync::Mutex::new(()),
        });
        hub.startSync();
        housekeeping::start(&hub);
        hub
    }

    /// 以本机设备标识派生本机短标识（受管会话名前缀），须在首次使用远程能力之前调用；不调用时按数据目录各自生成。
    pub fn useMachineId(&self, machineId: &str) {
        self.hosts.seedLocalId(machineId);
    }

    /// 应用退出时优雅关闭全部终端与 SSH 连接。
    pub async fn shutdown(&self) {
        self.linkShutdown().await;
        self.shutdownSync();
        self.terminals.shutdown().await;
        self.connections.shutdown().await;
    }

    /// 读取内存里缓存的远端会话文件路径（仅当主机连接代次未变时有效）。
    pub(crate) fn cachedTranscriptPath(&self, hostId: &str, sessionId: &str) -> Option<String> {
        let epoch = self.connections.epoch(hostId)?;
        let cache = self.transcriptPaths.lock();
        cache.get(&(hostId.to_owned(), sessionId.to_owned())).filter(|(e, _)| *e == epoch).map(|(_, p)| p.clone())
    }

    pub(crate) fn rememberTranscriptPath(&self, hostId: &str, sessionId: &str, path: &str) {
        let Some(epoch) = self.connections.epoch(hostId) else { return };
        let mut cache = self.transcriptPaths.lock();
        if cache.len() >= 512 {
            cache.retain(|_, (e, _)| *e == epoch);
            if cache.len() >= 512 {
                cache.clear();
            }
        }
        cache.insert((hostId.to_owned(), sessionId.to_owned()), (epoch, path.to_owned()));
    }

    pub(crate) fn forgetTranscriptPath(&self, hostId: &str, sessionId: &str) {
        self.transcriptPaths.lock().remove(&(hostId.to_owned(), sessionId.to_owned()));
    }

    /// 按需读取主机别名映射，仅在存在活跃终端时供脉冲摘要使用。
    pub async fn hostAliases(&self) -> std::collections::HashMap<String, String> {
        self.hosts
            .records()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.hostId, r.alias))
            .collect()
    }
}

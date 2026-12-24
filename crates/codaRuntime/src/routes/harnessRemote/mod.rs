//! Harness 远程 VPS 原生路由（`/api/harness/remote/*`：主机档案、连接、终端、单条多路复用事件流、远端文件栏与工作树镜像同步）。
//!
//! 仅在 `harness` feature 下编译；路由只做守卫、正文解析与错误映射，业务全在 `coda_harness::remote::RemoteHub`。
//! 每个路由（含 GET 与事件流）都先过 `devicePolicy`，再过严格本机守卫 `guard::strictLocal`。
mod helperFetch;
mod link;
mod secrets;
mod toolkit;

pub(super) use link::RuntimeLinkHost;
pub(super) use secrets::VaultSecrets;

use super::{Caller, Control, Fail, Out, guard};
use crate::{
    events::{self, StreamKind},
    turn::TurnError,
};
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode, header, request::Parts},
};
use coda_harness::remote::{
    RemoteError, RemoteHub,
    api::{
        Adapter, CloseMode, ConnectRequest, ForwardRequest, HelperConsent, HelperConsentRequest,
        HostInput, HostPatch, ImportRequest, OpenTerminal, Resize, Subscribe, TerminalInput,
        UploadRequest,
    },
    convApi::{CcAttach, CcCreate, CcHistoryBatchRequest, CcHistoryRequest, CcPatch, ComposeRequest, HistoryLookup},
    gitApi::{GitDiffRequest, GitStatusRequest},
    syncApi::{
        FileCancelRequest, FileDeleteRequest, FileDownloadRequest, FileListRequest, FileMkdirRequest,
        FilePreviewRequest, FileStageRequest, FileStatRequest, FileUploadRequest, SyncApproveRequest,
        SyncBindingInput, SyncBindingPatch, SyncConflictOriginsRequest, SyncDiffRequest, SyncHandoffRequest,
        SyncHistoryRequest, SyncPreflightRequest, SyncResolveConflictRequest,
        SyncResolvePauseRequest, SyncRestoreRequest, SyncWorktreeDismissRequest,
        SyncWorktreeSwitchRequest, SyncWorktreeProjectRequest, SyncWorktreeProjectSource,
        SyncArchiveRequest,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;

const routeBase: &str = "/api/harness/remote";
/// 普通请求正文上限（主机档案含最长 16 KiB 的私钥正文）。
const maxBodyBytes: usize = 64 * 1024;
/// 终端输入正文上限（大段粘贴）。
const maxInputBytes: usize = 1536 * 1024;
/// 文件上传正文上限（粘贴图片等内存内容以 base64 内联；拖入的本机文件只传路径，由 Rust 流式读取）。
const maxUploadBytes: usize = 40 * 1024 * 1024;
const maxIdLength: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Hosts,
    HostCreate,
    HostUpdate,
    HostDelete,
    HostImport,
    HostConnect,
    HostDisconnect,
    Events,
    Subscribe,
    Terminals,
    TerminalOpen,
    TerminalClose,
    TerminalInput,
    TerminalResize,
    HostProbe,
    HostUsage,
    SessionKill,
    Footprint,
    FootprintClear,
    Helper,
    HelperSet,
    Forwards,
    Ports,
    ForwardOpen,
    ForwardClose,
    TerminalHistory,
    TerminalFiles,
    TerminalReclaim,
    Conversation,
    ConversationItem,
    ConversationSubagent,
    Compose,
    CcSessions,
    CcCreate,
    CcPatch,
    CcDelete,
    CcAttach,
    CcHistory,
    CcHistoryBatch,
    CcConversation,
    FileList,
    FilePreview,
    FileStat,
    FileUpload,
    FileDownload,
    FileStage,
    FileCancel,
    StageDrop,
    StageDrag,
    FileMkdir,
    FileDelete,
    GitStatus,
    GitDiff,
    Bindings,
    BindingCreate,
    Preflight,
    BindingStatus,
    BindingUpdate,
    BindingDelete,
    BindingPause,
    BindingResume,
    BindingHandoff,
    BindingResolvePause,
    BindingResolveConflict,
    BindingApproveReview,
    BindingRestore,
    BindingConflicts,
    BindingTrash,
    BindingPending,
    BindingDiff,
    BindingConflictOrigins,
    BindingHistoryPull,
    BindingWorktrees,
    BindingSwitchWorktree,
    BindingDismissWorktrees,
    BindingWorktreeProject,
    BindingArchive,
    ToolkitApprovals,
    ToolkitApprove,
    ToolkitGrants,
    ToolkitGrantCreate,
    ToolkitGrantRevoke,
    SelfCheck,
    Links,
    LinkConfig,
    LinkConfigSet,
    LinkStatus,
    LinkAudit,
    LinkEnable,
    LinkUpdate,
    LinkDisable,
    LinkResume,
    LinkStopRun,
    LinkDeleteMessage,
}

/// 路径已被 `Route::lookup` 转成小写，主机、终端与事件流标识只含小写字母、数字、`-` 与 `_`。
fn validId(id: &str) -> bool {
    (1..=maxIdLength).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn segments(path: &str) -> Option<Vec<&str>> {
    let rest = path.strip_prefix(routeBase)?.strip_prefix('/')?;
    Some(rest.split('/').collect())
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        // 未编入 Harness 的构建根本不会编译本模块；编入后也只在 Harness 路由前缀内匹配。
        if !coda_harness::isHarnessRoutePath(path) {
            return None;
        }
        let parts = segments(path)?;
        Some(match (method.as_str(), parts.as_slice()) {
            ("GET", ["hosts"]) => Self::Hosts,
            ("POST", ["hosts"]) => Self::HostCreate,
            ("POST", ["hosts", "import"]) => Self::HostImport,
            ("PATCH", ["hosts", id]) if validId(id) => Self::HostUpdate,
            ("DELETE", ["hosts", id]) if validId(id) => Self::HostDelete,
            ("POST", ["hosts", id, "connect"]) if validId(id) => Self::HostConnect,
            ("POST", ["hosts", id, "disconnect"]) if validId(id) => Self::HostDisconnect,
            ("GET", ["events"]) => Self::Events,
            ("POST", ["events", id, "subscribe"]) if validId(id) => Self::Subscribe,
            ("GET", ["terminals"]) => Self::Terminals,
            ("POST", ["terminals"]) => Self::TerminalOpen,
            ("DELETE", ["terminals", id]) if validId(id) => Self::TerminalClose,
            ("POST", ["terminals", id, "input"]) if validId(id) => Self::TerminalInput,
            ("POST", ["terminals", id, "resize"]) if validId(id) => Self::TerminalResize,
            ("GET", ["terminals", id, "history"]) if validId(id) => Self::TerminalHistory,
            ("POST", ["terminals", id, "files"]) if validId(id) => Self::TerminalFiles,
            ("POST", ["terminals", id, "reclaim"]) if validId(id) => Self::TerminalReclaim,
            ("GET", ["terminals", id, "conversation"]) if validId(id) => Self::Conversation,
            ("GET", ["terminals", id, "conversation", "item"]) if validId(id) => Self::ConversationItem,
            ("GET", ["terminals", id, "conversation", "subagent"]) if validId(id) => Self::ConversationSubagent,
            ("POST", ["terminals", id, "compose"]) if validId(id) => Self::Compose,
            ("GET", ["cc", "sessions"]) => Self::CcSessions,
            ("POST", ["cc", "sessions"]) => Self::CcCreate,
            ("PATCH", ["cc", "sessions", id]) if validId(id) => Self::CcPatch,
            ("DELETE", ["cc", "sessions", id]) if validId(id) => Self::CcDelete,
            ("POST", ["cc", "attach"]) => Self::CcAttach,
            ("POST", ["hosts", id, "cc", "history"]) if validId(id) => Self::CcHistory,
            ("POST", ["hosts", id, "cc", "history", "batch"]) if validId(id) => {
                Self::CcHistoryBatch
            }
            ("GET", ["cc", "sessions", id, "conversation"]) if validId(id) => Self::CcConversation,
            ("GET", ["hosts", id, "probe"]) if validId(id) => Self::HostProbe,
            ("GET", ["hosts", id, "usage"]) if validId(id) => Self::HostUsage,
            ("DELETE", ["hosts", id, "sessions", name]) if validId(id) && validId(name) => Self::SessionKill,
            ("GET", ["hosts", id, "footprint"]) if validId(id) => Self::Footprint,
            ("GET", ["hosts", id, "selfcheck"]) if validId(id) => Self::SelfCheck,
            ("DELETE", ["hosts", id, "footprint"]) if validId(id) => Self::FootprintClear,
            ("GET", ["hosts", id, "helper"]) if validId(id) => Self::Helper,
            ("POST", ["hosts", id, "helper"]) if validId(id) => Self::HelperSet,
            ("GET", ["hosts", id, "forwards"]) if validId(id) => Self::Forwards,
            ("GET", ["hosts", id, "ports"]) if validId(id) => Self::Ports,
            ("POST", ["hosts", id, "forwards"]) if validId(id) => Self::ForwardOpen,
            ("DELETE", ["forwards", id]) if validId(id) => Self::ForwardClose,
            ("POST", ["hosts", id, "files", action]) if validId(id) => Self::fileOp(action)?,
            ("POST", ["hosts", id, "git", action]) if validId(id) => Self::gitOp(action)?,
            ("DELETE", ["stages", id]) if validId(id) => Self::StageDrop,
            ("POST", ["stages", "drag"]) => Self::StageDrag,
            ("GET", ["sync", "bindings"]) => Self::Bindings,
            ("POST", ["sync", "bindings"]) => Self::BindingCreate,
            ("POST", ["sync", "preflight"]) => Self::Preflight,
            ("GET", ["sync", "bindings", id]) if validId(id) => Self::BindingStatus,
            ("PATCH", ["sync", "bindings", id]) if validId(id) => Self::BindingUpdate,
            ("DELETE", ["sync", "bindings", id]) if validId(id) => Self::BindingDelete,
            ("GET", ["link"]) => Self::Links,
            ("GET", ["link", "config"]) => Self::LinkConfig,
            ("POST", ["link", "config"]) => Self::LinkConfigSet,
            ("PATCH", ["sync", "bindings", id, "link"]) if validId(id) => Self::LinkUpdate,
            ("DELETE", ["sync", "bindings", id, "link"]) if validId(id) => Self::LinkDisable,
            ("GET", ["sync", "bindings", id, view]) if validId(id) => Self::bindingView(view)?,
            ("POST", ["sync", "bindings", id, action]) if validId(id) => {
                Self::bindingAction(action)?
            }
            ("GET", ["toolkit", "approvals"]) => Self::ToolkitApprovals,
            ("POST", ["toolkit", "approvals", id]) if validId(id) => Self::ToolkitApprove,
            ("GET", ["toolkit", "grants"]) => Self::ToolkitGrants,
            ("POST", ["toolkit", "grants"]) => Self::ToolkitGrantCreate,
            ("DELETE", ["toolkit", "grants", id]) if validId(id) => Self::ToolkitGrantRevoke,
            _ => return None,
        })
    }

    /// `POST /hosts/:hostId/files/<action>`（路径已转小写）。
    fn fileOp(action: &str) -> Option<Self> {
        Some(match action {
            "list" => Self::FileList,
            "preview" => Self::FilePreview,
            "stat" => Self::FileStat,
            "upload" => Self::FileUpload,
            "download" => Self::FileDownload,
            "stage" => Self::FileStage,
            "cancel" => Self::FileCancel,
            "mkdir" => Self::FileMkdir,
            "delete" => Self::FileDelete,
            _ => return None,
        })
    }

    /// `POST /hosts/:hostId/git/<action>`（远端 git 审阅，只读）。
    fn gitOp(action: &str) -> Option<Self> {
        Some(match action {
            "status" => Self::GitStatus,
            "diff" => Self::GitDiff,
            _ => return None,
        })
    }

    /// `GET /sync/bindings/:bindingId/<view>`。
    fn bindingView(view: &str) -> Option<Self> {
        Some(match view {
            "conflicts" => Self::BindingConflicts,
            "trash" => Self::BindingTrash,
            "pending" => Self::BindingPending,
            "worktrees" => Self::BindingWorktrees,
            "link" => Self::LinkStatus,
            "linkaudit" => Self::LinkAudit,
            _ => return None,
        })
    }

    /// `POST /sync/bindings/:bindingId/<action>`（路径已转小写，驼峰动作名按小写匹配）。
    fn bindingAction(action: &str) -> Option<Self> {
        Some(match action {
            "pause" => Self::BindingPause,
            "resume" => Self::BindingResume,
            "handoff" => Self::BindingHandoff,
            "resolvepause" => Self::BindingResolvePause,
            "resolveconflict" => Self::BindingResolveConflict,
            "approvereview" => Self::BindingApproveReview,
            "restore" => Self::BindingRestore,
            "diff" => Self::BindingDiff,
            "conflictorigins" => Self::BindingConflictOrigins,
            "historypull" => Self::BindingHistoryPull,
            "switchworktree" => Self::BindingSwitchWorktree,
            "dismissworktrees" => Self::BindingDismissWorktrees,
            "worktreeproject" => Self::BindingWorktreeProject,
            "archive" => Self::BindingArchive,
            "link" => Self::LinkEnable,
            "linkresume" => Self::LinkResume,
            "linkstoprun" => Self::LinkStopRun,
            "linkdeletemessage" => Self::LinkDeleteMessage,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        // 事件流自行携带 `Cache-Control: no-cache, no-transform`，不被外层覆盖。
        self != Self::Events
    }

    fn bodyLimit(self) -> usize {
        match self {
            Self::TerminalInput | Self::Compose => maxInputBytes,
            Self::TerminalFiles => maxUploadBytes,
            _ => maxBodyBytes,
        }
    }
}

/// `RemoteError` 映射为 `{ code, data: { code }, message }` 信封（与 `TurnError.code` 同一渲染）。
pub(super) fn remoteFail(error: RemoteError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let code = error.code.map(str::to_owned);
    // 带出错主机时信封 `data` 为 `{ code, hostId }`（如经跳板连接时指纹变化的那一跳），其余同 `TurnError` 的 `{ code }`。
    let data = error.hostId.map(|hostId| Box::new(json!({ "code": code, "hostId": hostId })));
    Fail {
        error: TurnError { status, message: error.message, code },
        data,
    }
}

fn invalidBody() -> Fail {
    Fail {
        error: TurnError::bad("参数错误"),
        data: Some(Box::new(json!(["请求正文不是有效的参数对象"]))),
    }
}

/// 读取并限长；非空正文必须声明为 JSON，避免跨站简单请求。
async fn readBody(parts: &Parts, body: Body, limit: usize) -> Result<Vec<u8>, Fail> {
    let tooLarge =
        || -> Fail { TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大").into() };
    let declared = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if declared.is_some_and(|n| n > limit) {
        return Err(tooLarge());
    }
    let bytes = to_bytes(body, limit).await.map_err(|error| {
        if std::error::Error::source(&error)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            tooLarge()
        } else {
            TurnError::bad("读取请求正文失败").into()
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    let json = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        });
    if !json {
        return Err(invalidBody());
    }
    Ok(bytes.to_vec())
}

/// 必填正文；解析错误不回显 serde 文本（可能夹带用户输入）。
async fn required<T: DeserializeOwned>(op: Op, parts: &Parts, body: Body) -> Result<T, Fail> {
    let bytes = readBody(parts, body, op.bodyLimit()).await?;
    serde_json::from_slice(&bytes).map_err(|_| invalidBody())
}

/// 可选正文：空正文取默认值。
async fn optional<T: DeserializeOwned + Default>(
    op: Op,
    parts: &Parts,
    body: Body,
) -> Result<T, Fail> {
    let bytes = readBody(parts, body, op.bodyLimit()).await?;
    if bytes.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalidBody())
}

fn data(value: &impl Serialize) -> Result<Out, Fail> {
    serde_json::to_value(value)
        .map(Out::Data)
        .map_err(|_| super::unavailable())
}

fn ok() -> Result<Out, Fail> {
    Ok(Out::Data(json!({ "ok": true })))
}

/// 取路径中第 `index` 个分段（已在 `lookup` 校验为合法标识）。
fn idAt(parts: &Parts, index: usize) -> Result<String, Fail> {
    let path = parts.uri.path().to_ascii_lowercase();
    segments(path.strip_suffix('/').unwrap_or(&path))
        .and_then(|list| list.get(index).map(|s| (*s).to_owned()))
        .ok_or_else(invalidBody)
}

/// 读取查询参数（值只允许固定枚举，无需百分号解码）。
fn queryParam<'a>(parts: &'a Parts, key: &str) -> Option<&'a str> {
    parts.uri.query()?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (k == key).then_some(v)
    })
}

/// 可选的非负整数查询参数；给了却不是数字时按参数错误处理。
fn numParam(parts: &Parts, key: &str) -> Result<Option<u64>, Fail> {
    match queryParam(parts, key) {
        None | Some("") => Ok(None),
        Some(text) => text.parse::<u64>().map(Some).map_err(|_| invalidBody()),
    }
}

fn closeMode(parts: &Parts) -> Result<Option<CloseMode>, Fail> {
    match queryParam(parts, "mode") {
        None => Ok(None),
        Some("detach") => Ok(Some(CloseMode::Detach)),
        Some("kill") => Ok(Some(CloseMode::Kill)),
        Some(_) => Err(invalidBody()),
    }
}

/// 严格按 `%XX` 解码 UTF-8 查询值（不把 `+` 当空格，保留路径中的 `+`）。
fn percentDecode(raw: &str) -> Result<String, Fail> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(invalidBody());
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(|_| invalidBody())?;
            let val = u8::from_str_radix(hex, 16).map_err(|_| invalidBody())?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| invalidBody())
}

fn historyLookup(parts: &Parts) -> Result<Option<HistoryLookup>, Fail> {
    let hostId = queryParam(parts, "hostId").filter(|v| !v.is_empty());
    let adapter = queryParam(parts, "adapter").filter(|v| !v.is_empty());
    let cwd = queryParam(parts, "cwd").filter(|v| !v.is_empty());
    if hostId.is_none() && adapter.is_none() && cwd.is_none() {
        return Ok(None);
    }
    let hostId = hostId.filter(|id| validId(id)).ok_or_else(invalidBody)?;
    let adapter = match adapter {
        None | Some("claudeCode") => Adapter::ClaudeCode,
        Some("agy") => Adapter::Agy,
        Some("codex") => Adapter::Codex,
        Some(_) => return Err(invalidBody()),
    };
    let cwd = match cwd {
        Some(raw) => Some(percentDecode(raw)?),
        None => None,
    };
    Ok(Some(HistoryLookup { hostId: hostId.to_owned(), adapter, cwd }))
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocal(caller)?;
    let hub = control.harnessHub();
    match op {
        Op::Hosts => data(&hub.listHosts().await.map_err(remoteFail)?),
        Op::HostCreate => {
            let input: HostInput = required(op, parts, body).await?;
            data(&hub.createHost(input).await.map_err(remoteFail)?)
        }
        Op::HostUpdate => {
            let patch: HostPatch = required(op, parts, body).await?;
            let hostId = idAt(parts, 1)?;
            data(&hub.updateHost(&hostId, patch).await.map_err(remoteFail)?)
        }
        Op::HostDelete => {
            hub.deleteHost(&idAt(parts, 1)?).await.map_err(remoteFail)?;
            ok()
        }
        Op::HostImport => {
            let request: ImportRequest = optional(op, parts, body).await?;
            data(&hub.importHosts(request).await.map_err(remoteFail)?)
        }
        Op::HostConnect => {
            let request: ConnectRequest = optional(op, parts, body).await?;
            let hostId = idAt(parts, 1)?;
            data(&hub.connect(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::HostDisconnect => {
            hub.disconnect(&idAt(parts, 1)?).await.map_err(remoteFail)?;
            ok()
        }
        Op::Events => {
            let stream = hub.openStream();
            let streamId = stream.streamId;
            let closer = hub.clone();
            // 页面断开时响应体被丢弃，借此释放该事件流及其订阅。
            let response = events::pipe(StreamKind::Persistent, stream.lines, move || {
                closer.closeStream(&streamId)
            });
            Ok(Out::Raw(response))
        }
        Op::Subscribe => {
            let request: Subscribe = required(op, parts, body).await?;
            hub.subscribe(&idAt(parts, 1)?, request).map_err(remoteFail)?;
            ok()
        }
        Op::Terminals => data(&hub.listTerminals().await),
        Op::TerminalOpen => {
            let request: OpenTerminal = required(op, parts, body).await?;
            data(&hub.openTerminal(request).await.map_err(remoteFail)?)
        }
        Op::TerminalClose => {
            let mode = closeMode(parts)?;
            let id = idAt(parts, 1)?;
            control.harnessRelay.reclaim(&super::harnessRelay::terminalKey(&id));
            hub.closeTerminal(&id, mode)
                .await
                .map_err(remoteFail)?;
            ok()
        }
        Op::TerminalInput => {
            let input: TerminalInput = required(op, parts, body).await?;
            let terminalId = idAt(parts, 1)?;
            let resource = super::harnessRelay::terminalKey(&terminalId);
            if matches!(input.origin, coda_harness::remote::api::InputOrigin::Key | coda_harness::remote::api::InputOrigin::Paste) {
                if control.harnessRelay.reclaim(&resource) {
                    return Ok(Out::Data(json!({"applied":input.inputSeq,"reclaimed":true})));
                }
            } else if control.harnessRelay.hasControl(&resource) {
                return Ok(Out::Data(json!({"applied":input.inputSeq,"reclaimed":false})));
            }
            data(&hub.input(&terminalId, input).await.map_err(remoteFail)?)
        }
        Op::TerminalResize => {
            let size: Resize = required(op, parts, body).await?;
            let id = idAt(parts, 1)?;
            if !control.harnessRelay.hasControl(&super::harnessRelay::terminalKey(&id)) {
                hub.resize(&id, size).await.map_err(remoteFail)?;
            }
            ok()
        }
        Op::TerminalHistory => data(&hub.history(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::TerminalReclaim => {
            let id = idAt(parts, 1)?;
            control.harnessRelay.reclaim(&super::harnessRelay::terminalKey(&id));
            data(&hub.reclaim(&id).await.map_err(remoteFail)?)
        }
        Op::Conversation => {
            let before = numParam(parts, "before")?;
            let after = numParam(parts, "after")?;
            let limit = numParam(parts, "limit")?.map(|n| n.min(10_000) as usize);
            let page = match after {
                Some(offset) if before.is_none() => hub.conversationAfter(&idAt(parts, 1)?, offset, limit).await.map_err(remoteFail)?,
                _ => hub.conversationPage(&idAt(parts, 1)?, before, limit).await.map_err(remoteFail)?,
            };
            data(&page)
        }
        Op::Compose => {
            let request: ComposeRequest = required(op, parts, body).await?;
            let terminalId = idAt(parts, 1)?;
            if control.harnessRelay.reclaim(&super::harnessRelay::terminalKey(&terminalId)) {
                return Err(TurnError::busy("已收回终端，请确认后重新发送").into());
            }
            data(&hub.compose(&terminalId, request).await.map_err(remoteFail)?)
        }
        Op::CcSessions => data(&hub.ccSessions().map_err(remoteFail)?),
        Op::CcCreate => {
            let request: CcCreate = required(op, parts, body).await?;
            data(&hub.ccCreate(request).await.map_err(remoteFail)?)
        }
        Op::CcPatch => {
            let patch: CcPatch = required(op, parts, body).await?;
            data(&hub.ccPatch(&idAt(parts, 2)?, patch).map_err(remoteFail)?)
        }
        Op::CcDelete => {
            let mode = closeMode(parts)?;
            hub.ccDelete(&idAt(parts, 2)?, mode).await.map_err(remoteFail)?;
            ok()
        }
        Op::CcAttach => {
            let request: CcAttach = required(op, parts, body).await?;
            data(&hub.ccAttach(request).await.map_err(remoteFail)?)
        }
        Op::CcHistory => {
            let request: CcHistoryRequest = required(op, parts, body).await?;
            data(
                &hub.ccHistoryFor(
                    &idAt(parts, 1)?,
                    &request.cwd,
                    request.adapter,
                    request.filterByCwd,
                    request.limit,
                )
                .await
                .map_err(remoteFail)?,
            )
        }
        Op::CcHistoryBatch => {
            let request: CcHistoryBatchRequest = required(op, parts, body).await?;
            data(
                &hub.ccHistoryBatch(&idAt(parts, 1)?, request)
                    .await
                    .map_err(remoteFail)?,
            )
        }
        Op::CcConversation => {
            let before = numParam(parts, "before")?;
            let after = numParam(parts, "after")?;
            let limit = numParam(parts, "limit")?.map(|n| n.min(10_000) as usize);
            let lookup = historyLookup(parts)?;
            let page = match after {
                Some(offset) if before.is_none() => hub
                    .ccConversationAfterWithLookup(&idAt(parts, 2)?, offset, limit, lookup)
                    .await
                    .map_err(remoteFail)?,
                _ => hub
                    .ccConversationPageWithLookup(&idAt(parts, 2)?, before, limit, lookup)
                    .await
                    .map_err(remoteFail)?,
            };
            data(&page)
        }
        Op::ConversationItem => {
            let offset = numParam(parts, "offset")?.ok_or_else(invalidBody)?;
            let index = numParam(parts, "index")?.unwrap_or(0).min(1024) as usize;
            data(&hub.conversationItem(&idAt(parts, 1)?, offset, index).await.map_err(remoteFail)?)
        }
        Op::ConversationSubagent => {
            let agentId = queryParam(parts, "agentId").unwrap_or_default();
            data(&hub.conversationSubagent(&idAt(parts, 1)?, agentId).await.map_err(remoteFail)?)
        }
        Op::TerminalFiles => {
            let request: UploadRequest = required(op, parts, body).await?;
            let terminalId = idAt(parts, 1)?;
            data(&hub.upload(&terminalId, request).await.map_err(remoteFail)?)
        }
        Op::HostProbe => data(&hub.probe(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::HostUsage => {
            let adapter = match queryParam(parts, "adapter") {
                Some("agy") => Adapter::Agy,
                Some("claudeCode") => Adapter::ClaudeCode,
                _ => return Err(invalidBody()),
            };
            let terminalId = match queryParam(parts, "terminalId").filter(|v| !v.is_empty()) {
                Some(raw) if validId(&raw.to_ascii_lowercase()) => Some(raw.to_ascii_lowercase()),
                Some(_) => return Err(invalidBody()),
                None => None,
            };
            let force = queryParam(parts, "force") == Some("1");
            data(
                &hub.hostUsage(&idAt(parts, 1)?, adapter, terminalId.as_deref(), force)
                    .await
                    .map_err(remoteFail)?,
            )
        }
        Op::SelfCheck => data(&hub.selfHostCheck(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::SessionKill => {
            hub.killSession(&idAt(parts, 1)?, &idAt(parts, 3)?).await.map_err(remoteFail)?;
            ok()
        }
        Op::Footprint => data(&hub.footprint(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::FootprintClear => {
            let killSessions = queryParam(parts, "sessions") == Some("kill");
            let hostId = idAt(parts, 1)?;
            data(&hub.clearFootprint(&hostId, killSessions).await.map_err(remoteFail)?)
        }
        Op::Helper => data(&hub.helperStatus(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::HelperSet => {
            let request: HelperConsentRequest = required(op, parts, body).await?;
            let hostId = idAt(parts, 1)?;
            let allowed = request.consent == HelperConsent::Allowed;
            let status = hub.setHelperConsent(&hostId, request).await.map_err(remoteFail)?;
            if allowed && status.artifact.is_none() {
                helperFetch::fetchInBackground(control, &hub.harnessDir());
            }
            data(&status)
        }
        Op::Links => link::list(&hub),
        Op::LinkConfig => data(&hub.linkConfig().await.map_err(remoteFail)?),
        Op::LinkConfigSet => {
            let config: coda_harness::remote::linkApi::LinkConfig = required(op, parts, body).await?;
            data(&hub.linkSetConfig(config).await.map_err(remoteFail)?)
        }
        Op::ToolkitApprovals => data(&hub.toolkitApprovals().list()),
        Op::ToolkitApprove => {
            let reply: toolkit::ApprovalReply = required(op, parts, body).await?;
            toolkit::answer(&hub, &idAt(parts, 2)?, reply)
        }
        Op::ToolkitGrants => toolkit::list(control),
        Op::ToolkitGrantCreate => {
            let request: toolkit::GrantCreate = required(op, parts, body).await?;
            toolkit::create(control, &hub, request).await
        }
        Op::ToolkitGrantRevoke => toolkit::revoke(control, &idAt(parts, 2)?),
        Op::Forwards => data(&hub.listForwards(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::Ports => data(&hub.listeningPorts(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::ForwardOpen => {
            let request: ForwardRequest = required(op, parts, body).await?;
            let hostId = idAt(parts, 1)?;
            data(&hub.openForward(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::ForwardClose => {
            hub.closeForward(&idAt(parts, 1)?).await.map_err(remoteFail)?;
            ok()
        }
        Op::FileList
        | Op::FilePreview
        | Op::FileStat
        | Op::FileUpload
        | Op::FileDownload
        | Op::FileStage
        | Op::FileCancel
        | Op::FileMkdir
        | Op::FileDelete => handleFiles(op, &hub, parts, body).await,
        Op::GitStatus | Op::GitDiff => handleGit(op, &hub, parts, body).await,
        Op::StageDrop => {
            hub.dropStage(&idAt(parts, 1)?).await.map_err(remoteFail)?;
            ok()
        }
        Op::StageDrag => {
            let request: StageDragRequest = required(op, parts, body).await?;
            let paths = hub.validateDragPaths(request.paths).await.map_err(remoteFail)?;
            // 只在系统拖拽结束（放下或取消）后返回；校验已保证路径都在拖拽暂存目录内。
            control.shell.startFileDrag(paths).await.map_err(|message| {
                TurnError::new(StatusCode::SERVICE_UNAVAILABLE, format!("无法发起系统拖拽：{message}"))
            })?;
            ok()
        }
        _ => handleSync(op, &hub, parts, body).await,
    }
}

/// `POST /stages/drag` 正文：待拖出的暂存路径（`files/stage` 返回的 `localPaths`）。
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StageDragRequest {
    paths: Vec<String>,
}

/// 远端文件栏：`POST /hosts/:hostId/files/<action>`。
async fn handleFiles(
    op: Op,
    hub: &RemoteHub,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let hostId = idAt(parts, 1)?;
    match op {
        Op::FileList => {
            let request: FileListRequest = optional(op, parts, body).await?;
            data(&hub.listFiles(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::FilePreview => {
            let request: FilePreviewRequest = required(op, parts, body).await?;
            data(&hub.previewFile(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::FileStat => {
            let request: FileStatRequest = required(op, parts, body).await?;
            data(&hub.statFiles(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::FileUpload => {
            let request: FileUploadRequest = required(op, parts, body).await?;
            data(&hub.uploadFiles(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::FileDownload => {
            let request: FileDownloadRequest = required(op, parts, body).await?;
            data(&hub.downloadFiles(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::FileStage => {
            let request: FileStageRequest = required(op, parts, body).await?;
            data(&hub.stageFiles(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::FileCancel => {
            let request: FileCancelRequest = required(op, parts, body).await?;
            data(&hub.cancelTransfer(&hostId, &request.opId))
        }
        Op::FileMkdir => {
            let request: FileMkdirRequest = required(op, parts, body).await?;
            data(&hub.makeDir(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::FileDelete => {
            let request: FileDeleteRequest = required(op, parts, body).await?;
            data(&hub.deleteFiles(&hostId, request).await.map_err(remoteFail)?)
        }
        _ => Err(invalidBody()),
    }
}

/// 远端 git 审阅：`POST /hosts/:hostId/git/<action>`。
async fn handleGit(op: Op, hub: &RemoteHub, parts: &Parts, body: Body) -> Result<Out, Fail> {
    let hostId = idAt(parts, 1)?;
    match op {
        Op::GitStatus => {
            let request: GitStatusRequest = required(op, parts, body).await?;
            data(&hub.gitStatus(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::GitDiff => {
            let request: GitDiffRequest = required(op, parts, body).await?;
            data(&hub.gitDiff(&hostId, request).await.map_err(remoteFail)?)
        }
        _ => Err(invalidBody()),
    }
}

/// 工作树镜像同步：`/sync/*`。
async fn handleSync(op: Op, hub: &RemoteHub, parts: &Parts, body: Body) -> Result<Out, Fail> {
    let fail = remoteFail;
    match op {
        Op::Bindings => data(&hub.listBindings().await.map_err(fail)?),
        Op::BindingCreate => {
            let input: SyncBindingInput = required(op, parts, body).await?;
            data(&hub.createBinding(input).await.map_err(fail)?)
        }
        Op::Preflight => {
            let request: SyncPreflightRequest = required(op, parts, body).await?;
            data(&hub.preflight(request).await.map_err(fail)?)
        }
        _ => handleBinding(op, hub, &idAt(parts, 2)?, parts, body).await,
    }
}

/// 单个绑定：`/sync/bindings/:bindingId[/<action>]`。
async fn handleBinding(
    op: Op,
    hub: &RemoteHub,
    id: &str,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let fail = remoteFail;
    match op {
        Op::BindingStatus => data(&hub.bindingStatus(id).await.map_err(fail)?),
        Op::BindingUpdate => {
            let patch: SyncBindingPatch = required(op, parts, body).await?;
            data(&hub.updateBinding(id, patch).await.map_err(fail)?)
        }
        Op::BindingDelete => {
            hub.deleteBinding(id).await.map_err(fail)?;
            ok()
        }
        Op::BindingPause => data(&hub.pauseBinding(id).await.map_err(fail)?),
        Op::BindingResume => data(&hub.resumeBinding(id).await.map_err(fail)?),
        Op::BindingHandoff => {
            let request: SyncHandoffRequest = optional(op, parts, body).await?;
            data(&hub.handoff(id, request).await.map_err(fail)?)
        }
        Op::BindingResolvePause => {
            let request: SyncResolvePauseRequest = required(op, parts, body).await?;
            data(&hub.resolvePause(id, request).await.map_err(fail)?)
        }
        Op::BindingResolveConflict => {
            let request: SyncResolveConflictRequest = required(op, parts, body).await?;
            data(&hub.resolveConflict(id, request).await.map_err(fail)?)
        }
        Op::BindingApproveReview => {
            let request: SyncApproveRequest = required(op, parts, body).await?;
            data(&hub.approveReview(id, request).await.map_err(fail)?)
        }
        Op::BindingRestore => {
            let request: SyncRestoreRequest = required(op, parts, body).await?;
            data(&hub.restoreTrash(id, request).await.map_err(fail)?)
        }
        Op::BindingConflicts => data(&hub.listConflicts(id).await.map_err(fail)?),
        Op::BindingTrash => data(&hub.listTrash(id).await.map_err(fail)?),
        Op::BindingPending => data(&hub.pendingWithOrigins(id).await.map_err(fail)?),
        Op::BindingDiff => {
            let request: SyncDiffRequest = required(op, parts, body).await?;
            data(&hub.syncDiff(id, request).await.map_err(fail)?)
        }
        Op::BindingConflictOrigins => {
            let request: SyncConflictOriginsRequest = required(op, parts, body).await?;
            data(&hub.conflictOrigins(id, request).await.map_err(fail)?)
        }
        Op::BindingHistoryPull => {
            let request: SyncHistoryRequest = required(op, parts, body).await?;
            data(&hub.historyPull(id, request).await.map_err(fail)?)
        }
        Op::BindingWorktrees => data(&hub.listWorktrees(id).await.map_err(fail)?),
        Op::BindingSwitchWorktree => {
            let request: SyncWorktreeSwitchRequest = required(op, parts, body).await?;
            data(&hub.switchWorktree(id, request).await.map_err(fail)?)
        }
        Op::BindingDismissWorktrees => {
            let request: SyncWorktreeDismissRequest = required(op, parts, body).await?;
            data(&hub.dismissWorktrees(id, request).await.map_err(fail)?)
        }
        Op::BindingWorktreeProject => {
            let request: SyncWorktreeProjectRequest = required(op, parts, body).await?;
            data(&hub.openWorktreeProject(id, request, SyncWorktreeProjectSource::Ui).await.map_err(fail)?)
        }
        Op::BindingArchive => {
            let request: SyncArchiveRequest = required(op, parts, body).await?;
            data(&hub.archiveWorktreeProject(id, request, SyncWorktreeProjectSource::Ui).await.map_err(fail)?)
        }
        Op::LinkStatus
        | Op::LinkAudit
        | Op::LinkEnable
        | Op::LinkUpdate
        | Op::LinkDisable
        | Op::LinkResume
        | Op::LinkStopRun
        | Op::LinkDeleteMessage => link::handle(op, hub, id, parts, body).await,
        _ => Err(invalidBody()),
    }
}


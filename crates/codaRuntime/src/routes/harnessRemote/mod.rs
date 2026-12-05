//! H1a-1：Harness 远程 VPS 原生路由（`/api/harness/remote/*`，主机档案、连接、终端与单条多路复用事件流）。
//!
//! 仅在 `harness` feature 下编译；路由只做守卫、正文解析与错误映射，业务全在 `coda_harness::remote::RemoteHub`。
//! 每个路由（含 GET 与事件流）都先过 `devicePolicy`，再过严格本机守卫 `guard::strictLocal`。
mod secrets;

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
    RemoteError,
    api::{
        CloseMode, ConnectRequest, ForwardRequest, HostInput, HostPatch, ImportRequest,
        OpenTerminal, Resize, Subscribe, TerminalInput, UploadRequest,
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
    Footprint,
    FootprintClear,
    Forwards,
    ForwardOpen,
    ForwardClose,
    TerminalHistory,
    TerminalFiles,
    TerminalReclaim,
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
            ("GET", ["hosts", id, "probe"]) if validId(id) => Self::HostProbe,
            ("GET", ["hosts", id, "footprint"]) if validId(id) => Self::Footprint,
            ("DELETE", ["hosts", id, "footprint"]) if validId(id) => Self::FootprintClear,
            ("GET", ["hosts", id, "forwards"]) if validId(id) => Self::Forwards,
            ("POST", ["hosts", id, "forwards"]) if validId(id) => Self::ForwardOpen,
            ("DELETE", ["forwards", id]) if validId(id) => Self::ForwardClose,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        // 事件流自行携带 `Cache-Control: no-cache, no-transform`，不被外层覆盖。
        self != Self::Events
    }

    fn bodyLimit(self) -> usize {
        match self {
            Self::TerminalInput => maxInputBytes,
            Self::TerminalFiles => maxUploadBytes,
            _ => maxBodyBytes,
        }
    }
}

/// `RemoteError` 映射为 `{ code, data: { code }, message }` 信封（与 `TurnError.code` 同一渲染）。
fn remoteFail(error: RemoteError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: error.message,
        code: error.code.map(str::to_owned),
    }
    .into()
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

fn closeMode(parts: &Parts) -> Result<Option<CloseMode>, Fail> {
    match queryParam(parts, "mode") {
        None => Ok(None),
        Some("detach") => Ok(Some(CloseMode::Detach)),
        Some("kill") => Ok(Some(CloseMode::Kill)),
        Some(_) => Err(invalidBody()),
    }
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
            hub.closeTerminal(&idAt(parts, 1)?, mode)
                .await
                .map_err(remoteFail)?;
            ok()
        }
        Op::TerminalInput => {
            let input: TerminalInput = required(op, parts, body).await?;
            let terminalId = idAt(parts, 1)?;
            data(&hub.input(&terminalId, input).await.map_err(remoteFail)?)
        }
        Op::TerminalResize => {
            let size: Resize = required(op, parts, body).await?;
            hub.resize(&idAt(parts, 1)?, size).await.map_err(remoteFail)?;
            ok()
        }
        Op::TerminalHistory => data(&hub.history(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::TerminalReclaim => data(&hub.reclaim(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::TerminalFiles => {
            let request: UploadRequest = required(op, parts, body).await?;
            let terminalId = idAt(parts, 1)?;
            data(&hub.upload(&terminalId, request).await.map_err(remoteFail)?)
        }
        Op::HostProbe => data(&hub.probe(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::Footprint => data(&hub.footprint(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::FootprintClear => {
            let killSessions = queryParam(parts, "sessions") == Some("kill");
            let hostId = idAt(parts, 1)?;
            data(&hub.clearFootprint(&hostId, killSessions).await.map_err(remoteFail)?)
        }
        Op::Forwards => data(&hub.listForwards(&idAt(parts, 1)?).await.map_err(remoteFail)?),
        Op::ForwardOpen => {
            let request: ForwardRequest = required(op, parts, body).await?;
            let hostId = idAt(parts, 1)?;
            data(&hub.openForward(&hostId, request).await.map_err(remoteFail)?)
        }
        Op::ForwardClose => {
            hub.closeForward(&idAt(parts, 1)?).await.map_err(remoteFail)?;
            ok()
        }
    }
}


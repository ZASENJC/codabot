//! 受信原生客户端单独使用的 Harness 接力。普通 ACP、VPS 与设备管理接口仍然只给电脑本机。
mod access;
mod attach;
mod bot;
mod coda;
mod kernels;
mod message;
mod terminal;
mod tui;
pub(super) use coda::checkDesktopInput;
pub(super) use kernels::key as kernelKey;
pub(super) use terminal::key as terminalKey;

use super::{Caller, Control, ControlRoutes, Fail, Out, guard, unavailable};
use crate::{request::RequestSource, turn::TurnError};
pub(super) use access::Manager;
use access::{Client, Decision, Holder};
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode, request::Parts},
};
use coda_core::credentials::harnessDevice::{Grants, Proof};
use coda_harness::acp::AcpVendorId;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    State,
    Manage,
    Pair,
    Command,
    Events,
    BotState,
    BotManage,
    BotPair,
    BotTurn,
    BotAnswer,
    BotSnapshot,
    BotKernelCatalog,
    BotSync,
    BotList,
    BotKernel,
    BotEvents,
}
impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        match (method.as_str(), path.to_ascii_lowercase().as_str()) {
            ("GET", "/api/bot/relay/manage") => Some(Self::BotState),
            ("POST", "/api/bot/relay/manage") => Some(Self::BotManage),
            ("POST", "/api/bot/relay/pair") => Some(Self::BotPair),
            ("POST", "/api/bot/relay/turn") => Some(Self::BotTurn),
            ("POST", "/api/bot/relay/snapshot") => Some(Self::BotSnapshot),
            ("POST", "/api/bot/relay/kernelcatalog") => Some(Self::BotKernelCatalog),
            ("POST", "/api/bot/relay/answer") => Some(Self::BotAnswer),
            ("POST", "/api/bot/relay/sync") => Some(Self::BotSync),
            ("POST", "/api/bot/relay/list") => Some(Self::BotList),
            ("POST", "/api/bot/relay/kernel") => Some(Self::BotKernel),
            ("POST", "/api/bot/relay/events") => Some(Self::BotEvents),
            ("GET", "/api/harness/relay/manage") => Some(Self::State),
            ("POST", "/api/harness/relay/manage") => Some(Self::Manage),
            ("POST", "/api/harness/relay/pair") => Some(Self::Pair),
            ("POST", "/api/harness/relay/command") => Some(Self::Command),
            ("POST", "/api/harness/relay/events") => Some(Self::Events),
            _ => None,
        }
    }
}

fn bad() -> Fail {
    TurnError::bad("无效的可信设备请求").into()
}
fn expired() -> Fail {
    TurnError::busy("当前控制权已失效，请重新接管").into()
}
fn denied() -> Fail {
    TurnError::forbidden("此设备尚未获准或授权已失效，请重新连接电脑").into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Command {
    action: String,
    #[serde(default)]
    vendor: String,
    #[serde(default)]
    directory: String,
    #[serde(default)]
    sessionId: String,
    epoch: Option<Uuid>,
    #[serde(default)]
    input: Value,
}

impl Command {
    fn resource(&self) -> Result<String, Fail> {
        if self.sessionId.is_empty()
            || self.sessionId.len() > 256
            || self.sessionId.contains(['/', '\\', '\0'])
        {
            return Err(bad());
        }
        match self.vendor.as_str() {
            "coda" => Ok(coda::key(Path::new(&self.directory), &self.sessionId)),
            "terminal" => Ok(terminal::key(&self.sessionId)),
            vendor => Ok(kernels::key(
                AcpVendorId::parse(vendor).ok_or_else(bad)?,
                &self.sessionId,
            )),
        }
    }
}

pub(super) fn projects(control: &Control) -> Result<Vec<Value>, Fail> {
    let settings = Value::Object(control.settings.read().map_err(|_| unavailable())?);
    // Harness 单独管理工程，不用 Work 的 knownProjects 或接力主工作区扩大目录授权。
    let list = settings["settings"]["stores"][super::settings::harnessProjectKey]["projectList"]
        .as_array();
    Ok(list
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let stored = item["directory"].as_str()?;
            let path = coda_harness::validateCodingDirectory(stored).ok()?;
            if path != Path::new(stored)
                || path.starts_with(control.desktopHost.botsDir())
                || path.starts_with(&control.data)
            {
                return None;
            }
            Some(json!({"directory":path,"name":item["name"]}))
        })
        .collect())
}

pub(super) async fn handle(
    op: Op,
    routes: &ControlRoutes,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    let bot = matches!(op, Op::BotState | Op::BotManage | Op::BotPair | Op::BotTurn | Op::BotAnswer | Op::BotSnapshot | Op::BotKernelCatalog | Op::BotSync | Op::BotList | Op::BotKernel | Op::BotEvents);
    if bot && (!routes.control.nativeBot || caller.agentOperation) {
        return Err(denied());
    }
    let manage = matches!(op, Op::State | Op::Manage | Op::BotState | Op::BotManage);
    if manage {
        guard::strictLocalWith(caller, "请在电脑本机管理可信设备")?;
    } else if !matches!(caller.source, RequestSource::Relay(_)) || caller.agentOperation {
        return Err(denied());
    }
    let control = &routes.control;
    let link = control.mobileLink.as_ref().ok_or_else(denied)?;
    let manager = if bot { &control.botRelay } else { &control.harnessRelay };
    let active = link.relayEnabled() && (bot || super::workbench::relayHarnessAvailable(control));
    if !active {
        manager.reset();
        if !manage {
            return Err(TurnError::forbidden("请先在电脑上启用接力和对应功能").into());
        }
    }
    let authority = control.account.as_ref().ok_or_else(denied)?;
    let Some(snapshot) = authority
        .currentAccount()
        .await
        .map_err(|_| unavailable())?
        .snapshot
    else {
        manager.reset();
        return Err(TurnError::new(StatusCode::UNAUTHORIZED, "请在电脑上登录").into());
    };
    let host = link.localDeviceId();
    let vault = if bot {
        Grants::forBot(control.vaultProfile(), &snapshot, host)
    } else {
        Grants::open(control.vaultProfile(), &snapshot, host)
    }.map_err(|_| unavailable())?;
    if parts.uri.query().is_some() {
        return Err(bad());
    }
    let bytes = to_bytes(
        body,
        if matches!(op, Op::Command | Op::BotTurn | Op::BotAnswer | Op::BotSnapshot | Op::BotSync) {
            4 * 1024 * 1024
        } else {
            8192
        },
    )
    .await
    .map_err(|_| bad())?;
    authority
        .assertAccountSnapshot(&snapshot)
        .await
        .map_err(|_| denied())?;
    if manage {
        let decision: Option<Decision> = matches!(op, Op::Manage | Op::BotManage)
            .then(|| serde_json::from_slice(&bytes))
            .transpose()
            .map_err(|_| bad())?;
        if !active && matches!(decision, Some(Decision::Approve { .. })) {
            return Err(denied());
        }
        return manager.manage(&vault, &snapshot, decision).await;
    }
    if caller.source
        != RequestSource::Relay(format!("{}:{}", snapshot.tenant.asStr(), snapshot.userId))
    {
        return Err(denied());
    }
    let proof: Proof = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    let action = match op {
        Op::BotPair => "botPair",
        Op::BotTurn => "botTurn",
        Op::BotAnswer => "botAnswer",
        Op::BotSnapshot => "botSnapshot",
        Op::BotKernelCatalog => "botKernelCatalog",
        Op::BotSync => "botSync",
        Op::BotList => "botList",
        Op::BotKernel => "botKernel",
        Op::BotEvents => "botEvents",
        Op::Pair => "pair",
        Op::Command => "command",
        Op::Events => "events",
        _ => return Err(bad()),
    };
    proof
        .verify(&snapshot, host, action)
        .map_err(|_| denied())?;
    if matches!(op, Op::Pair | Op::BotPair) {
        let mut proof=proof;
        let mut explicit=true;
        if op==Op::BotPair {
            let mut request:Value=serde_json::from_str(&proof.body).map_err(|_|bad())?;
            explicit=request.as_object_mut().ok_or_else(bad)?.remove("bind")==Some(Value::Bool(true));
            proof.body=request.to_string();
        }
        return manager.pair(&vault, &snapshot, proof,explicit).await;
    }
    let client = manager.authorize(&snapshot, &proof)?;
    if bot {
        return bot::dispatch(routes, caller, &client, op, &snapshot, &proof.body).await;
    }
    let request: Command = serde_json::from_str(&proof.body).map_err(|_| bad())?;
    if (op == Op::Events) != (request.action == "events") {
        return Err(bad());
    }
    tokio::select! {
        biased;
        _ = client.cancel.cancelled() => Err(denied()),
        result = dispatch(routes, caller, &client, request) => result,
    }
}

/// 已进入通道但还没发送的帧也受设备撤销约束，保留原事件流的心跳和断开回收。
fn feed(
    stop: &tokio_util::sync::CancellationToken,
    close: impl FnOnce() + Send + 'static,
) -> (crate::events::EventWriter, axum::response::Response) {
    use futures_util::StreamExt;
    let (writer, response) =
        crate::events::channelUntil(crate::events::StreamKind::Persistent, stop.clone(), close);
    let (head, body) = response.into_parts();
    let frames = body
        .into_data_stream()
        .take_until(stop.clone().cancelled_owned());
    (
        writer,
        axum::response::Response::from_parts(head, Body::from_stream(frames)),
    )
}

/// 每条订阅独立编号。只发变化的消息尾部，前缀变化（例如换分支）从首个不同位置覆盖。
#[derive(Default)]
struct SessionFeed {
    seq: u64,
    last: Value,
}
impl SessionFeed {
    async fn update(&mut self, writer: &crate::events::EventWriter, next: Value) {
        if self.last == next {
            return;
        }
        self.seq += 1;
        let common = self.last["messages"]
            .as_array()
            .zip(next["messages"].as_array())
            .map_or(0, |(a, b)| {
                a.iter().zip(b).take_while(|(x, y)| x == y).count()
            });
        let mut frame = json!({"seq":self.seq});
        if common == 0 {
            frame["type"] = json!("snapshot");
            frame["session"] = next.clone();
        } else {
            frame["type"] = json!("sessionDelta");
            frame["preserve"] = json!(common);
            frame["session"] = Value::Object(
                next.as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(name, _)| name.as_str() != "messages")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            );
            frame["session"]["messages"] = Value::Array(
                next["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .skip(common)
                    .cloned()
                    .collect(),
            );
        }
        self.last = next;
        writer.send(&frame).await;
    }
}

async fn stillValid(control: &Control, client: &Client) -> bool {
    let Some(authority) = control.account.as_ref() else {
        return false;
    };
    if !control
        .mobileLink
        .as_ref()
        .is_some_and(|link| link.relayEnabled())
        || !super::workbench::relayHarnessAvailable(control)
    {
        control.harnessRelay.reset();
        return false;
    }
    let Ok(account) = authority.currentAccount().await else {
        return false;
    };
    account
        .snapshot
        .is_some_and(|snapshot| control.harnessRelay.valid(&snapshot, client))
}

/// 工程会话一览（HD-D3）：各内核并行读取，按最近活动排序。外部内核读不到时只是暂不列出，与桌面左栏一致。
async fn sessions(routes: &ControlRoutes, caller: &Caller, req: &Command) -> Result<Out, Fail> {
    use std::hash::{Hash, Hasher};
    let control = &routes.control;
    let dir = req.directory.as_str();
    let (coda, agy, dsh, codex, remote) = tokio::join!(
        coda::sessions(routes, caller, dir),
        kernels::sessions(control, AcpVendorId::Agy, dir),
        kernels::sessions(control, AcpVendorId::Dsh, dir),
        kernels::sessions(control, AcpVendorId::Codex, dir),
        tui::sessions(control, dir),
    );
    let mut all = coda?;
    all.extend(agy.into_iter().chain(dsh).chain(codex).chain(remote));
    // 外部会话的归档表与桌面共用（HD-D10）；Coda 会话自带归档标记。
    let table = super::settings::harnessArchive::read(control)?;
    let archived = super::settings::harnessArchive::listed(&table, dir);
    for row in &mut all {
        let id = row["sessionId"].as_str().unwrap_or_default();
        let key = match row["kernel"].as_str().unwrap_or_default() {
            "coda" => continue,
            kernel @ ("agy" | "dsh" | "codex") => format!("acp:{kernel}:{id}"),
            "claudeCode" => format!("tui:claudeCode:{id}"),
            "tuiCodex" => format!("tui:codex:{id}"),
            "tuiAgy" => format!("tui:agy:{id}"),
            _ => continue,
        };
        row["archived"] = json!(archived.contains(&key));
    }
    let stamp = |row: &Value| {
        row["modified"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map_or(0, |t| t.timestamp_millis())
    };
    all.sort_by_key(|row| std::cmp::Reverse(stamp(row)));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&all).unwrap_or_default().hash(&mut hasher);
    let revision = format!("{:016x}", hasher.finish());
    if req.input["since"].as_str() == Some(revision.as_str()) {
        return Ok(Out::Data(json!({"revision":revision,"unchanged":true})));
    }
    Ok(Out::Data(json!({"sessions":all,"revision":revision})))
}

/// 读取工程里的一个文件供手机预览：只读，解析软链接后仍须在工程目录内。
async fn readFile(req: &Command) -> Result<Out, Fail> {
    use base64::Engine;
    const limit: u64 = 8 * 1024 * 1024;
    let path = req.input["path"].as_str().filter(|p| !p.is_empty() && p.len() <= 4096).ok_or_else(bad)?;
    let missing = || -> Fail { TurnError::bad("工程里没有这个文件").into() };
    let root = coda_core::path::canonicalizePath(Path::new(&req.directory)).map_err(|_| bad())?;
    let file = coda_core::path::canonicalizePath(&root.join(path)).map_err(|_| missing())?;
    if !file.starts_with(&root) {
        return Err(missing());
    }
    let info = tokio::fs::metadata(&file).await.map_err(|_| missing())?;
    if !info.is_file() {
        return Err(missing());
    }
    if info.len() > limit {
        return Err(TurnError::bad("文件超过 8 MB，请在电脑上查看").into());
    }
    let bytes = tokio::fs::read(&file).await.map_err(|_| missing())?;
    Ok(Out::Data(json!({"data":base64::engine::general_purpose::STANDARD.encode(bytes)})))
}

async fn dispatch(
    routes: &ControlRoutes,
    caller: &Caller,
    client: &Client,
    mut req: Command,
) -> Result<Out, Fail> {
    let control = &routes.control;
    let manager = &control.harnessRelay;
    if req.action == "projects" {
        return Ok(Out::Data(json!({"projects":projects(control)?})));
    }
    if req.action == "kernels" {
        return kernels::available(control).await;
    }
    if req.action == "hosts" && req.vendor == "tui" {
        let dir = coda_harness::validateCodingDirectory(&req.directory).map_err(|_| bad())?;
        let dir = dir.to_str().ok_or_else(bad)?.to_owned();
        let known = projects(control)?
            .iter()
            .any(|p| p["directory"].as_str().is_some_and(|d| Path::new(d) == Path::new(&dir)));
        return Ok(Out::Data(json!({"hosts":tui::hosts(control, known.then_some(dir.as_str())).await})));
    }
    if req.vendor != "terminal" {
        let dir = coda_harness::validateCodingDirectory(&req.directory).map_err(|_| bad())?;
        if !projects(control)?
            .iter()
            .any(|p| p["directory"].as_str().is_some_and(|d| Path::new(d) == dir))
        {
            return Err(TurnError::forbidden("请先在电脑上打开这个工程").into());
        }
        req.directory = dir.to_str().ok_or_else(bad)?.to_owned();
        if req.action == "file" {
            return readFile(&req).await;
        }
        if req.action == "sessions" {
            return sessions(routes, caller, &req).await;
        }
    }
    let authority = coda_contracts::clientRoutes::authority(&req.action).ok_or_else(bad)?;
    let write = authority == coda_contracts::clientRoutes::Authority::Holder;
    // 远程 TUI 会话与它的原始终端共用控制资源。
    let resource = || {
        if req.vendor == "tui" {
            tui::resource(control, &req)
        } else {
            req.resource()
        }
    };
    if matches!(req.action.as_str(), "release" | "heartbeat") {
        manager.owner(client, &resource()?, req.epoch, req.action == "release")?;
        return Ok(Out::Data(json!({"ok":true})));
    }
    let permit = if write {
        Some(manager.owner(client, &resource()?, req.epoch, false)?)
    } else {
        None
    };
    let run = async {
        match req.vendor.as_str() {
            "terminal" => terminal::handle(routes, client, &req).await,
            "tui" => tui::handle(routes, client, &req).await,
            "coda" => coda::handle(routes, caller, client, &req).await,
            vendor => {
                kernels::handle(
                    routes,
                    client,
                    AcpVendorId::parse(vendor).ok_or_else(bad)?,
                    &req,
                )
                .await
            }
        }
    };
    if let Some(Holder { cancel, .. }) = permit {
        tokio::select! {biased; _ = cancel.cancelled() => Err(expired()), result = run => result}
    } else {
        run.await
    }
}

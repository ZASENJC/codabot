//! 远程 TUI 会话的接力（HD2，docs/harnessRelayDirectDesign.md）：会话以电脑索引里的归属工程为准，
//! 内容取自会话记录与实时层，写操作经 `compose` 按真人输入写入终端。控制权与原始终端共用 `terminal:<id>`，
//! 电脑中栏发送或敲键时照常收回。
use super::*;
use crate::routes::harnessRemote::remoteFail;
use coda_harness::remote::{
    RemoteHub,
    api::{
        Adapter, AgentState, CloseMode, ConnectRequest, ConnectResult, Subscribe, TerminalStatus,
    },
    convApi::{CcCreate, CcSession, ComposeRequest, ConvBody, ConvEntry, ConvMeta, ModelSwitch},
};
use std::sync::Arc;

/// 一页会话记录的条数；事件流里最多保留的条数。
const pageSize: usize = 150;
const keepMax: usize = 300;

/// 与桌面 `slashCommand` 相同：单行、`/` 后跟字母开头的名称。
fn slashCommand(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let name = trimmed.strip_prefix('/')?;
    let head = name.split(char::is_whitespace).next().unwrap_or_default();
    let valid = head.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && head
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-'));
    (valid && !trimmed.contains('\n')).then(|| trimmed.to_owned())
}

fn kernel(adapter: Adapter) -> Option<&'static str> {
    match adapter {
        Adapter::ClaudeCode => Some("claudeCode"),
        Adapter::Codex => Some("tuiCodex"),
        Adapter::Agy => Some("tuiAgy"),
        Adapter::Generic => None,
    }
}

fn sameDir(a: &str, b: &str) -> bool {
    Path::new(a) == Path::new(b)
}

fn stamp(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_default()
}

/// 本工程的这个会话；不属于已打开工程的会话一律拒绝。
fn owned(hub: &RemoteHub, directory: &str, id: &str) -> Result<CcSession, Fail> {
    hub.ccSessions()
        .map_err(remoteFail)?
        .sessions
        .into_iter()
        .find(|s| {
            s.sessionId == id
                && kernel(s.adapter).is_some()
                && s.project.as_deref().is_some_and(|p| sameDir(p, directory))
        })
        .ok_or_else(denied)
}

/// 会话当前接入、还在运行的终端：编号与代理状态。
async fn terminal(hub: &RemoteHub, session: &CcSession) -> Option<(String, AgentState)> {
    let id = session.terminalId.as_ref()?;
    hub.listTerminals()
        .await
        .terminals
        .into_iter()
        .find(|t| &t.terminalId == id && t.status != TerminalStatus::Ended)
        .map(|t| (t.terminalId, t.agent.state))
}

/// 写操作的控制资源：有终端时与原始终端共用，没有终端时只用于读。
pub(super) fn resource(control: &Control, req: &Command) -> Result<String, Fail> {
    let session = owned(&control.harnessHub(), &req.directory, &req.sessionId)?;
    Ok(match session.terminalId {
        Some(id) => super::terminal::key(&id),
        None => format!("tui:{}", session.sessionId),
    })
}

/// 工程会话一览里的远程 TUI 会话（只读电脑已有的索引，不触发 SSH 扫描）。
pub(super) async fn sessions(control: &Control, directory: &str) -> Vec<Value> {
    let hub = control.harnessHub();
    let Ok(list) = hub.ccSessions() else {
        return vec![];
    };
    let terminals = hub.listTerminals().await.terminals;
    list.sessions
        .into_iter()
        .filter(|s| s.project.as_deref().is_some_and(|p| sameDir(p, directory)))
        .filter_map(|s| {
            let name = kernel(s.adapter)?;
            let state = s.terminalId.as_ref().and_then(|id| {
                terminals
                    .iter()
                    .find(|t| &t.terminalId == id && t.status != TerminalStatus::Ended)
                    .map(|t| t.agent.state)
            });
            if state.is_none() && s.hasHistory == Some(false) {
                return None;
            }
            Some(json!({
                "kernel":name,"sessionId":s.sessionId,"title":s.title,"modified":stamp(s.updatedAt),
                "running":matches!(state, Some(AgentState::Working | AgentState::Starting)),
                "attention":state == Some(AgentState::AwaitingHuman),
                // 终端还开着：删除时会一并结束远端 CLI，手机据此给出与桌面相同的确认文案。
                "open":state.is_some(),
            }))
        })
        .collect()
}

/// 新建窗口用的远程位置：已配置的主机、连接状态与本工程在该主机上的默认目录（同步绑定优先，其次主机的默认目录）。
pub(super) async fn hosts(control: &Control, directory: Option<&str>) -> Vec<Value> {
    let hub = control.harnessHub();
    let Ok(list) = hub.listHosts().await else {
        return vec![];
    };
    let bindings = match directory {
        Some(_) => hub.listBindings().await.unwrap_or_default(),
        None => vec![],
    };
    list.hosts
        .iter()
        .map(|host| {
            let cwd = directory
                .and_then(|dir| {
                    bindings
                        .iter()
                        .filter(|b| b.binding.hostId == host.hostId)
                        .filter_map(|b| {
                            let rest = Path::new(dir)
                                .strip_prefix(&b.binding.localDirectory)
                                .ok()?;
                            let base = b.binding.remotePath.trim_end_matches('/');
                            // 远端是 POSIX 路径：Windows 电脑上的子目录也用正斜线拼接。
                            let rest = rest
                                .components()
                                .map(|c| c.as_os_str().to_str())
                                .collect::<Option<Vec<_>>>()?
                                .join("/");
                            Some((
                                b.binding.localDirectory.len(),
                                if rest.is_empty() {
                                    base.to_owned()
                                } else {
                                    format!("{base}/{rest}")
                                },
                            ))
                        })
                        .max_by_key(|(len, _)| *len)
                        .map(|(_, cwd)| cwd)
                })
                .or_else(|| host.defaultRemoteDir.clone());
            json!({
                "hostId":host.hostId,"alias":host.alias,"cwd":cwd,
                "status":list.states.iter().find(|s| s.hostId == host.hostId).map(|s| s.status),
            })
        })
        .collect()
}

/// 主机未连接时按电脑已信任的指纹连接；需要确认指纹或登录验证时只能在电脑上完成。
async fn connect(hub: &Arc<RemoteHub>, hostId: &str) -> Result<(), Fail> {
    let list = hub.listHosts().await.map_err(remoteFail)?;
    if !list.hosts.iter().any(|h| h.hostId == hostId) {
        return Err(denied());
    }
    if list.states.iter().any(|s| {
        s.hostId == hostId && s.status == coda_harness::remote::api::ConnectionStatus::Connected
    }) {
        return Ok(());
    }
    match hub
        .connect(
            hostId,
            ConnectRequest {
                verify: true,
                ..Default::default()
            },
        )
        .await
        .map_err(remoteFail)?
    {
        ConnectResult::Connected { .. } => Ok(()),
        _ => Err(TurnError::forbidden("请在电脑上确认主机指纹或完成登录验证").into()),
    }
}

/// 会话记录条目 → 与外部内核相同的消息形状（用户、正文、工具行、提示）。工具状态按配对的结果判断。
fn messages(entries: &[ConvEntry]) -> Vec<Value> {
    let results: std::collections::HashMap<&str, bool> = entries
        .iter()
        .filter_map(|e| match &e.body {
            ConvBody::ToolResult {
                toolUseId, isError, ..
            } => Some((toolUseId.as_str(), *isError)),
            _ => None,
        })
        .collect();
    let tool = |id: &str, title: &str, name: &str, status: &str| json!({"id":id,"role":"assistant","text":"","parts":[{"type":"tool","tool":{"title":title,"name":name,"status":status}}]});
    entries
        .iter()
        .filter_map(|e| match &e.body {
            ConvBody::User { text, .. } => Some(json!({"id":e.id,"role":"user","text":text})),
            ConvBody::Command { name, args } => {
                Some(json!({"id":e.id,"role":"user","text":format!("{name} {args}").trim()}))
            }
            ConvBody::Text { text, .. } if !text.is_empty() => {
                Some(json!({"id":e.id,"role":"assistant","text":text}))
            }
            ConvBody::ToolUse {
                toolUseId,
                name,
                input,
                ..
            } => {
                let summary = [
                    "command",
                    "file_path",
                    "path",
                    "pattern",
                    "url",
                    "query",
                    "description",
                ]
                .iter()
                .find_map(|k| input.get(k).and_then(Value::as_str))
                .map(|s| s.chars().take(160).collect::<String>());
                let title = summary.map_or_else(|| name.clone(), |s| format!("{name} · {s}"));
                let status = match results.get(toolUseId.as_str()) {
                    Some(true) => "出错",
                    Some(false) => "完成",
                    None => "进行中",
                };
                Some(tool(&e.id, &title, name, status))
            }
            ConvBody::Notice { text, level } if level != "info" => {
                Some(json!({"id":e.id,"role":"error","text":text}))
            }
            ConvBody::Divider { reason } => Some(tool(
                &e.id,
                if reason == "compact" {
                    "上下文已压缩"
                } else {
                    "已清空上下文"
                },
                "divider",
                "完成",
            )),
            ConvBody::Interrupted {} => Some(tool(&e.id, "已打断", "interrupted", "完成")),
            _ => None,
        })
        .collect()
}

/// 会话的当前内容：记录条目、元数据、实时层与终端状态。
struct Conv {
    session: CcSession,
    terminal: Option<(String, AgentState)>,
    entries: Vec<ConvEntry>,
    meta: ConvMeta,
    live: Value,
}

impl Conv {
    async fn load(hub: &Arc<RemoteHub>, session: CcSession) -> Self {
        let terminal = terminal(hub, &session).await;
        let page = match &terminal {
            Some((id, _)) => hub.conversationPage(id, None, Some(pageSize)).await,
            None => {
                hub.ccConversationPage(&session.sessionId, None, Some(pageSize))
                    .await
            }
        };
        let (entries, meta) = page.map(|p| (p.entries, p.meta)).unwrap_or_default();
        let live = terminal
            .as_ref()
            .and_then(|(id, _)| hub.liveNow(id))
            .and_then(|l| serde_json::to_value(l).ok())
            .unwrap_or(Value::Null);
        Self {
            session,
            terminal,
            entries,
            meta,
            live,
        }
    }

    fn view(&self) -> Value {
        let s = &self.session;
        let state = self.terminal.as_ref().map(|(_, state)| *state);
        let live = &self.live;
        let text = |key: &str| {
            live[key]
                .as_str()
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let mut messages = messages(&self.entries);
        if let Some(title) = live["tool"]["title"].as_str() {
            messages.push(json!({"id":"live:tool","role":"assistant","text":"",
                "parts":[{"type":"tool","tool":{"title":title,"name":"live","status":"进行中"}}]}));
        }
        if let Some(body) = text("text") {
            messages.push(json!({"id":"live:text","role":"assistant","text":body}));
        }
        for (index, queued) in live["queued"].as_array().into_iter().flatten().enumerate() {
            messages.push(json!({"id":format!("live:queued:{index}"),"role":"user","text":queued,"queued":true}));
        }
        let spinner = live["spinner"]["verb"]
            .as_str()
            .map(|verb| match live["spinner"]["detail"].as_str() {
                Some(detail) => format!("{verb} {detail}"),
                None => verb.to_owned(),
            });
        json!({
            "sessionId":s.sessionId,"title":if s.title.is_empty() { self.meta.title.clone().unwrap_or_default() } else { s.title.clone() },
            "kernel":kernel(s.adapter),"hostId":s.hostId,"cwd":s.cwd,
            "terminalId":self.terminal.as_ref().map(|(id, _)| id),"ended":self.terminal.is_none(),
            "state":state,"running":matches!(state, Some(AgentState::Working | AgentState::Starting)),
            "spinner":spinner,"dialog":live["dialog"],"tasks":live["tasks"],"background":live["background"],
            "model":text("model").or_else(|| self.meta.model.clone()).or_else(|| s.model.clone()),
            "effort":text("effort").or_else(|| self.meta.effort.clone()).or_else(|| s.effort.clone()),
            "mode":text("mode").or_else(|| self.meta.permissionMode.clone()),
            "messages":messages,"readOnly":false,
        })
    }

    /// 会话记录增量：`reset` 表示换了会话文件，从新文件读起。
    fn append(&mut self, frame: &Value) {
        let Ok(entries) = serde_json::from_value::<Vec<ConvEntry>>(frame["entries"].clone()) else {
            return;
        };
        if frame["reset"].as_bool() == Some(true) {
            self.entries.clear();
        }
        for entry in entries {
            if !self.entries.iter().any(|e| e.id == entry.id) {
                self.entries.push(entry);
            }
        }
        if self.entries.len() > keepMax {
            self.entries.drain(..self.entries.len() - keepMax);
        }
        if let Ok(newer) = serde_json::from_value::<ConvMeta>(frame["meta"].clone()) {
            let old = std::mem::take(&mut self.meta);
            self.meta = ConvMeta {
                model: newer.model.or(old.model),
                permissionMode: newer.permissionMode.or(old.permissionMode),
                effort: newer.effort.or(old.effort),
                title: newer.title.or(old.title),
                contextTokens: newer.contextTokens.or(old.contextTokens),
                cwd: newer.cwd.or(old.cwd),
                gitBranch: newer.gitBranch.or(old.gitBranch),
            };
        }
    }
}

pub(super) async fn handle(
    routes: &ControlRoutes,
    client: &Client,
    req: &Command,
) -> Result<Out, Fail> {
    let control = &routes.control;
    let hub = control.harnessHub();
    if req.action == "create" {
        return create(&hub, req).await;
    }
    let session = owned(&hub, &req.directory, &req.sessionId)?;
    if matches!(req.action.as_str(), "archive" | "remove") {
        return manage(control, &hub, req, session).await;
    }
    if req.action == "open" && req.input["resume"].as_bool() == Some(true) {
        return resume(&hub, &req.directory, session).await;
    }
    let conv = Conv::load(&hub, session).await;
    let write = || {
        conv.terminal
            .as_ref()
            .map(|(id, _)| id.clone())
            .ok_or_else(|| -> Fail {
                TurnError::busy("会话已结束，请先继续会话").into()
            })
    };
    let mut compose = ComposeRequest {
        expectedSessionId: (conv.session.adapter == Adapter::Codex)
            .then(|| conv.session.sessionId.clone()),
        ..Default::default()
    };
    match req.action.as_str() {
        "open" | "snapshot" => return Ok(Out::Data(conv.view())),
        "events" => return stream(routes, client, hub, conv),
        "take" => {
            write()?;
            let resource = resource(control, req)?;
            return Ok(Out::Data(control.harnessRelay.take(
                client,
                resource,
                conv.session.title.clone(),
                None,
            )?));
        }
        "prompt" => {
            // 附件由 hub 经 SFTP 传到远端并把路径写进输入框；单行 `/命令` 按桌面规则作为命令原样发送。
            let files: Vec<String> = super::attach::parse(&req.directory, &req.input)?
                .into_iter()
                .map(|item| item.path.to_string_lossy().into_owned())
                .collect();
            let text = req.input["text"].as_str().unwrap_or_default();
            if text.trim().is_empty() && files.is_empty() {
                return Err(bad());
            }
            match slashCommand(text) {
                Some(command) if files.is_empty() => compose.command = Some(command),
                _ => {
                    compose.message = Some(text.to_owned());
                    compose.files = files;
                    compose.queue = req.input["queue"].as_bool().unwrap_or(false);
                }
            }
        }
        "cancel" => compose.key = Some("Escape".into()),
        "answer" => {
            let fingerprint = req.input["fingerprint"].as_str().ok_or_else(bad)?;
            let dialog = &conv.live["dialog"];
            if dialog["fingerprint"].as_str() != Some(fingerprint) {
                return Err(TurnError::busy("终端画面已变化，请重新选择").into());
            }
            compose.dialogFingerprint = Some(fingerprint.to_owned());
            if let Some(key) = req.input["key"].as_str() {
                let listed = dialog["actions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|a| a["key"].as_str() == Some(key));
                if !listed {
                    return Err(bad());
                }
                compose.key = Some(key.to_owned());
            } else {
                let index = req.input["option"].as_u64().ok_or_else(bad)? as usize;
                if index >= dialog["options"].as_array().map_or(0, Vec::len) {
                    return Err(bad());
                }
                if dialog["picker"].as_str() == Some("model") {
                    compose.modelPick = Some(index);
                } else if index < 9 {
                    compose.key = Some((index + 1).to_string());
                } else {
                    return Err(TurnError::forbidden("这一项请在终端里选择").into());
                }
            }
        }
        "config" => {
            if let Some(mode) = req.input["mode"].as_str() {
                compose.mode = Some(mode.to_owned());
            } else {
                let pick = |key: &str| req.input[key].as_str().map(str::to_owned);
                compose.switchModel = Some(ModelSwitch {
                    model: pick("model"),
                    effort: pick("effort"),
                });
            }
        }
        _ => return Err(bad()),
    }
    let id = write()?;
    let outcome = hub.compose(&id, compose).await.map_err(remoteFail)?;
    let session = owned(&hub, &req.directory, &req.sessionId)?;
    let mut view = Conv::load(&hub, session).await.view();
    view["outcome"] = json!(outcome);
    Ok(Out::Data(view))
}

/// 新建（HD-D5）：在所选主机与目录开受管终端，模型和强度作为启动参数；第一条消息在对话页里发。
/// 桌面左栏的会话键（`tui:<adapter>:<id>`），与归档表一致。
pub(super) fn archiveKey(session: &CcSession) -> Option<String> {
    let adapter = match session.adapter {
        Adapter::ClaudeCode => "claudeCode",
        Adapter::Codex => "codex",
        Adapter::Agy => "agy",
        Adapter::Generic => return None,
    };
    Some(format!("tui:{adapter}:{}", session.sessionId))
}

/// 归档与删除（HD-D10），与桌面左栏一致：删除时终端还开着就一并结束远端会话，远端的会话记录保留。
async fn manage(
    control: &Control,
    hub: &Arc<RemoteHub>,
    req: &Command,
    session: CcSession,
) -> Result<Out, Fail> {
    let key = archiveKey(&session).ok_or_else(bad)?;
    let open = terminal(hub, &session).await;
    if req.action == "archive" {
        let archived = req.input["archived"].as_bool().ok_or_else(bad)?;
        let working = open
            .as_ref()
            .is_some_and(|(_, state)| matches!(state, AgentState::Working | AgentState::Starting));
        if archived && working {
            return Err(TurnError::busy("对话正在进行中，请等待结束后再归档").into());
        }
        super::super::settings::harnessArchive::set(control, &req.directory, vec![key], archived)
            .await?;
    } else {
        let mode = open.is_some().then_some(CloseMode::Kill);
        hub.ccDelete(&session.sessionId, mode)
            .await
            .map_err(remoteFail)?;
        super::super::settings::harnessArchive::set(control, &req.directory, vec![key], false)
            .await?;
    }
    Ok(Out::Data(json!({"ok":true})))
}

async fn create(hub: &Arc<RemoteHub>, req: &Command) -> Result<Out, Fail> {
    let input = &req.input;
    let hostId = input["hostId"].as_str().ok_or_else(bad)?;
    let cwd = input["cwd"]
        .as_str()
        .filter(|c| c.starts_with('/') && c.len() <= 4096 && !c.contains('\0'))
        .ok_or_else(bad)?;
    let adapter: Adapter = serde_json::from_value(input["adapter"].clone()).map_err(|_| bad())?;
    kernel(adapter).ok_or_else(bad)?;
    let text = |key: &str| {
        input[key]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let model = text("model");
    if model
        .as_deref()
        .is_some_and(|m| m.chars().count() > 80 || m.chars().any(char::is_control))
    {
        return Err(bad());
    }
    connect(hub, hostId).await?;
    let session = hub
        .ccCreate(CcCreate {
            hostId: hostId.to_owned(),
            cwd: cwd.to_owned(),
            adapter,
            project: Some(req.directory.clone()),
            cols: None,
            rows: None,
            resume: None,
            model,
            effort: text("effort"),
        })
        .await
        .map_err(remoteFail)?;
    Ok(Out::Data(Conv::load(hub, session).await.view()))
}

/// 继续已结束的会话：先连主机（电脑会按 tmux 会话名接回还在跑的终端），仍没有终端时按原会话续接。
async fn resume(hub: &Arc<RemoteHub>, directory: &str, session: CcSession) -> Result<Out, Fail> {
    if terminal(hub, &session).await.is_none() {
        connect(hub, &session.hostId).await?;
        let current = owned(hub, directory, &session.sessionId)?;
        if terminal(hub, &current).await.is_none() {
            if let Some(name) = current.tmuxSession.as_ref()
                && hub
                    .probe(&current.hostId)
                    .await
                    .map_err(remoteFail)?
                    .sessions
                    .iter()
                    .any(|s| &s.name == name)
            {
                return Err(TurnError::busy("远程终端仍在运行，请在电脑上接回").into());
            }
            let resumed = hub
                .ccCreate(CcCreate {
                    hostId: current.hostId.clone(),
                    adapter: current.adapter,
                    cwd: current.cwd.clone(),
                    project: current.project.clone(),
                    cols: None,
                    rows: None,
                    model: None,
                    effort: None,
                    resume: Some(
                        current
                            .lastSessionId
                            .clone()
                            .unwrap_or_else(|| current.sessionId.clone()),
                    ),
                })
                .await
                .map_err(remoteFail)?;
            return Ok(Out::Data(Conv::load(hub, resumed).await.view()));
        }
    }
    let current = owned(hub, directory, &session.sessionId)?;
    Ok(Out::Data(Conv::load(hub, current).await.view()))
}

/// 只订阅这一个终端的中栏会话（会话记录增量与实时层），合并短时间内的变化后按快照 / 增量推送。
fn stream(
    routes: &ControlRoutes,
    client: &Client,
    hub: Arc<RemoteHub>,
    mut conv: Conv,
) -> Result<Out, Fail> {
    let mut opened = hub.openStream();
    let streamId = opened.streamId.clone();
    let stop = client.cancel.child_token();
    let onDrop = stop.clone();
    let closer = hub.clone();
    let closeId = streamId.clone();
    let (writer, response) = feed(&stop, move || {
        onDrop.cancel();
        closer.closeStream(&closeId);
    });
    let terminalId = conv.terminal.as_ref().map(|(id, _)| id.clone());
    if let Some(id) = &terminalId {
        hub.subscribe(
            &streamId,
            Subscribe {
                terminals: vec![],
                sync: false,
                conversation: vec![id.clone()],
                resync: vec![],
                seq: Some(1),
            },
        )
        .map_err(remoteFail)?;
    }
    let source = Arc::downgrade(&routes.control);
    let client = client.clone();
    tokio::spawn(async move {
        let mut sessionFeed = SessionFeed::default();
        let mut dirty = true;
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
        let mut verify = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            tokio::select! {
                biased;
                _=stop.cancelled()=>break,
                _=verify.tick()=>{
                    let Some(control) = source.upgrade() else { break };
                    if !stillValid(&control,&client).await { break; }
                }
                _=tick.tick(),if dirty=>{
                    sessionFeed.update(&writer,conv.view()).await;
                    dirty=false;
                }
                line=opened.lines.recv()=>{
                    let Some(line) = line else { break };
                    let Ok(frame) = serde_json::from_slice::<Value>(&line) else { continue };
                    let Some(id) = terminalId.as_deref() else { continue };
                    match frame["type"].as_str() {
                        Some("term.transcript") if frame["terminalId"] == id => { conv.append(&frame); dirty=true; }
                        Some("term.live") if frame["terminalId"] == id => { conv.live = frame["live"].clone(); dirty=true; }
                        Some("term.state") if frame["terminal"]["terminalId"] == id => {
                            let terminal = &frame["terminal"];
                            if terminal["status"] == "ended" {
                                conv.terminal = None;
                                conv.live = Value::Null;
                            } else if let (Some(slot), Ok(state)) = (conv.terminal.as_mut(), serde_json::from_value::<AgentState>(terminal["agent"]["state"].clone())) {
                                slot.1 = state;
                            }
                            dirty=true;
                        }
                        Some("term.removed") if frame["terminalId"] == id => {
                            conv.terminal = None;
                            conv.live = Value::Null;
                            dirty=true;
                        }
                        _=>{}
                    }
                }
            }
        }
    });
    Ok(Out::Raw(response))
}

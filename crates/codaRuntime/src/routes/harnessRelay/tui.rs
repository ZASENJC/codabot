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
    convApi::{CcCreate, CcPatch, CcSession, ComposeRequest, ConvBody, ConvEntry, ConvMeta, ConvPage, ModelSwitch},
};
use std::sync::Arc;

/// 一页会话记录的条数；事件流里最多保留的条数。
const pageSize: usize = 150;
const keepMax: usize = 300;
/// 读一条较早内容的全文时最多往前找几页。
const searchPages: usize = 12;

/// 面板里固定可按的键；页脚另外写明的键随 `hints` 下发。
const panelKeys: [&str; 10] = ["Up", "Down", "Left", "Right", "Enter", "Tab", "Space", "Backspace", "PageUp", "PageDown"];

/// 与桌面 `slashCommand` 相同：单行、`/`（中文输入法打出的全角也算）后跟字母开头的名称。
fn slashCommand(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let name = trimmed.strip_prefix(['/', '／'])?;
    let head = name.split(char::is_whitespace).next().unwrap_or_default();
    let valid = head.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && head
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-'));
    (valid && !trimmed.contains('\n')).then(|| format!("/{name}"))
}

fn kernel(adapter: Adapter) -> Option<&'static str> {
    match adapter {
        Adapter::ClaudeCode => Some("claudeCode"),
        Adapter::Codex => Some("tuiCodex"),
        Adapter::Agy => Some("tuiAgy"),
        Adapter::Generic => None,
    }
}

fn badModel(model: &str) -> bool {
    model.chars().count() > 80 || model.chars().any(char::is_control)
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
            let agent = s.terminalId.as_ref().and_then(|id| {
                terminals
                    .iter()
                    .find(|t| &t.terminalId == id && t.status != TerminalStatus::Ended)
                    .map(|t| t.agent)
            });
            if agent.is_none() && s.hasHistory == Some(false) {
                return None;
            }
            Some(json!({
                "kernel":name,"sessionId":s.sessionId,"title":s.title,"modified":stamp(s.updatedAt),
                "running":agent.is_some_and(|a| a.inTurn() || a.state == AgentState::Starting),
                "attention":agent.is_some_and(|a| a.state == AgentState::AwaitingHuman),
                // 终端还开着：删除时会一并结束远端 CLI，手机据此给出与桌面相同的确认文案。
                "open":agent.is_some(),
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
/// 只改设置的命令（切模型、思考强度等）连同它的输出不进会话，与桌面 `ccMessages.ts` 一致：新的值直接显示在标题下。
const settingCommands: [&str; 9] = ["/model", "/effort", "/fast", "/output-style", "/theme", "/config", "/statusline", "/vim", "/color"];
const settingOutputs: [&str; 7] =
    ["Set model to ", "Kept model as ", "Set effort level to ", "Effort level ", "Fast mode ", "Set output style to ", "Theme set to "];

/// 去掉被 `/rewind` 回退的一段：后一条消息与它同一上级，从它到后一条之间都已不在对话里。
fn kept(entries: &[ConvEntry]) -> Vec<&ConvEntry> {
    let mut seen: std::collections::HashMap<&str, usize> = Default::default();
    let mut out: Vec<&ConvEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(parent) = entry.parent.as_deref() {
            match seen.get(parent).copied() {
                Some(at) if out[at].offset < entry.offset => {
                    out.truncate(at);
                    seen.retain(|_, index| *index < at);
                    seen.insert(parent, at);
                }
                Some(_) => {}
                None => {
                    seen.insert(parent, out.len());
                }
            }
        }
        out.push(entry);
    }
    out
}

/// 要显示的条目：去掉设置命令与它紧跟的输出。
fn shown(entries: &[ConvEntry]) -> Vec<&ConvEntry> {
    let mut hiding = false;
    kept(entries)
        .into_iter()
        .filter(|e| {
            let after = std::mem::replace(&mut hiding, matches!(&e.body, ConvBody::Command { name, .. } if settingCommands.contains(&name.as_str())));
            let output = matches!(&e.body, ConvBody::CommandOutput { text } if after || settingOutputs.iter().any(|head| text.trim().starts_with(head)));
            !hiding && !output
        })
        .collect()
}

/// 用户消息的文字；附带的图片在正文里没有占位时注明张数，只有图片的消息也不至于消失。
fn userText(text: &str, images: u32) -> String {
    if images == 0 || text.contains("[Image #") {
        return text.to_owned();
    }
    let mark = if images == 1 { "[图片]".to_owned() } else { format!("[图片 ×{images}]") };
    if text.trim().is_empty() { mark } else { format!("{mark} {text}") }
}

/// 后台任务与子代理的完成通知。
fn taskTitle(kind: &str, status: Option<&str>) -> (String, &'static str) {
    let name = if kind.to_lowercase().contains("agent") { "子代理" } else { "后台任务" };
    match status {
        Some("failed" | "error") => (format!("{name}失败"), "error"),
        Some("killed" | "stopped" | "cancelled" | "canceled") => (format!("{name}已停止"), "interrupted"),
        _ => (format!("{name}已完成"), "success"),
    }
}

/// `live`：最近一段且终端还在忙，回合里没有结果的调用算运行中；更早的一页（结果可能落在后一页）与已收口的回合一律按已完成显示。
fn messages(entries: &[ConvEntry], live: bool) -> Vec<Value> {
    // 回合结束、打断或下一条消息之前的调用不会再有结果
    let open = entries
        .iter()
        .rposition(|e| matches!(e.body, ConvBody::User { .. } | ConvBody::TurnEnd { .. } | ConvBody::Interrupted {} | ConvBody::Divider { .. }))
        .map(|at| entries[at].offset);
    let settled = |e: &ConvEntry| !live || open.is_some_and(|offset| e.offset < offset);
    let results: std::collections::HashMap<&str, bool> = entries
        .iter()
        .filter_map(|e| match &e.body {
            ConvBody::ToolResult {
                toolUseId, isError, ..
            } => Some((toolUseId.as_str(), *isError)),
            _ => None,
        })
        .collect();
    let agents: std::collections::HashMap<&str, &str> = entries
        .iter()
        .filter_map(|e| match &e.body {
            ConvBody::ToolResult { toolUseId, extra: Some(extra), .. } => {
                Some((toolUseId.as_str(), extra["agentId"].as_str()?))
            }
            _ => None,
        })
        .collect();
    let mark = |id: &str, title: &str| json!({"id":id,"role":"assistant","text":"","parts":[{"type":"tool","tool":{"title":title,"name":"divider","status":"success"}}]});
    shown(entries)
        .into_iter()
        .filter_map(|e| match &e.body {
            ConvBody::User { text, images, .. } => Some(json!({"id":e.id,"role":"user","text":userText(text, *images)})),
            ConvBody::Command { name, args } => {
                Some(json!({"id":e.id,"role":"user","text":format!("{name} {args}").trim()}))
            }
            ConvBody::Text { text, truncated, .. } if !text.trim().is_empty() => {
                let more = if *truncated { "\n\n…（已截断）" } else { "" };
                Some(json!({"id":e.id,"role":"assistant","text":format!("{text}{more}")}))
            }
            ConvBody::ToolUse {
                toolUseId,
                name,
                input,
                ..
            } => {
                let status = match results.get(toolUseId.as_str()) {
                    Some(true) => "error",
                    Some(false) => "success",
                    None if settled(e) => "success",
                    None => "running",
                };
                let mut row = super::message::step(e.id.clone(), toolUseId, name, name, status, input);
                if let Some(agent) = agents.get(toolUseId.as_str()) {
                    row["parts"][0]["tool"]["agentId"] = json!(agent);
                }
                Some(row)
            }
            ConvBody::Thinking { text } if !text.trim().is_empty() => Some(super::message::step(
                e.id.clone(), &format!("thinking:{}", e.id), "thinking", "思考", "success", &Value::Null,
            )),
            ConvBody::CommandOutput { text } if !text.trim().is_empty() => Some(super::message::step(
                e.id.clone(), &format!("output:{}", e.id), "bash", "命令输出", "success", &Value::Null,
            )),
            ConvBody::TaskNotification { taskKind, status, summary, .. } => {
                let (title, state) = taskTitle(taskKind, status.as_deref());
                Some(super::message::step(e.id.clone(), &format!("task:{}", e.id), "task", &title, state, &json!({"description":summary})))
            }
            ConvBody::Notice { text, level } if level != "info" => {
                Some(json!({"id":e.id,"role":"error","text":text}))
            }
            ConvBody::Divider { reason } => Some(mark(
                &e.id,
                if reason == "compact" {
                    "上下文已压缩"
                } else {
                    "已清空上下文"
                },
            )),
            ConvBody::Interrupted {} => Some(mark(&e.id, "已打断")),
            _ => None,
        })
        .collect()
}

/// 思考、命令输出与任务通知按条目编号取，其余是工具调用编号。
fn entryOf(id: &str) -> Option<&str> {
    ["thinking:", "output:", "task:"].iter().find_map(|head| id.strip_prefix(head))
}

/// 工具、思考或命令输出的全文，编号同 `messages` 下发的。
fn detail(entries: &[ConvEntry], id: &str) -> Value {
    if let Some(entry) = entryOf(id) {
        return match entries.iter().find(|e| e.id == entry).map(|e| &e.body) {
            Some(ConvBody::Thinking { text }) => json!({"thinking":text}),
            Some(ConvBody::CommandOutput { text }) => super::message::detail(&Value::Null, Some(text), None),
            Some(ConvBody::TaskNotification { summary, result, .. }) => {
                super::message::detail(&Value::Null, Some(result.as_deref().filter(|r| !r.trim().is_empty()).unwrap_or(summary)), None)
            }
            _ => json!({}),
        };
    }
    let input = entries.iter().find_map(|e| match &e.body {
        ConvBody::ToolUse { toolUseId, input, .. } if toolUseId == id => Some(input),
        _ => None,
    });
    let output = entries.iter().find_map(|e| match &e.body {
        ConvBody::ToolResult { toolUseId, text, .. } if toolUseId == id => Some(text.as_str()),
        _ => None,
    });
    super::message::detail(input.unwrap_or(&Value::Null), output, None)
}

/// 这个编号的内容是否已经找全。`gap`：条目之间可能缺页，工具有调用还不够，要连结果一起找到。
fn complete(entries: &[ConvEntry], id: &str, gap: bool) -> bool {
    if let Some(entry) = entryOf(id) {
        return entries.iter().any(|e| e.id == entry);
    }
    let has = |result: bool| {
        entries.iter().any(|e| match &e.body {
            ConvBody::ToolUse { toolUseId, .. } => !result && toolUseId == id,
            ConvBody::ToolResult { toolUseId, .. } => result && toolUseId == id,
            _ => false,
        })
    };
    has(false) && (!gap || has(true))
}

/// 会话的当前内容：记录条目、元数据、实时层与终端状态。
struct Conv {
    session: CcSession,
    terminal: Option<(String, AgentState)>,
    entries: Vec<ConvEntry>,
    meta: ConvMeta,
    live: Value,
    /// `entries` 之前还有更早的记录。
    more: bool,
    /// `/clear`、`/resume` 之后终端已归到的另一个会话，手机据此跟过去。
    moved: Option<String>,
}

/// 只留字母与数字，用来比对屏幕上的文字（折行、去了标记）与会话记录里的原文。
fn squash(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// 屏幕上正在生成的正文是否已经写进会话记录。
fn committed(live: &str, done: &[String]) -> bool {
    let live = squash(live);
    if live.is_empty() {
        return true;
    }
    let head: String = live.chars().take(48).collect();
    let count = live.chars().count();
    let tail: String = live.chars().skip(count.saturating_sub(48)).collect();
    done.iter().any(|text| {
        let start: String = text.chars().take(48).collect();
        text.contains(&head) || (count > 48 && text.contains(&tail)) || (start.chars().count() >= 8 && head.starts_with(&start))
    })
}

/// 屏幕上的工具块是否不必另显：会话记录里已有同一个调用，或它只是已完成的摘要。
fn toolShown(title: &str, lines: &Value, turn: &[&ConvEntry]) -> bool {
    if ["Ran ", "Read ", "Listed ", "Searched ", "Explored ", "Edited ", "Wrote "].iter().any(|head| title.starts_with(head)) {
        return true;
    }
    let calls: Vec<String> = turn
        .iter()
        .filter_map(|e| match &e.body {
            ConvBody::ToolUse { input, .. } => Some(squash(&input.to_string())),
            _ => None,
        })
        .collect();
    // `Running 3 shell commands` 之类的合并说明没有具体内容，记录里有调用就以记录为准
    let line = lines.as_array().and_then(|l| l.first()).and_then(Value::as_str).unwrap_or_default();
    let subject = line.strip_prefix("$ ").or_else(|| title.split_once('(').map(|(_, rest)| rest.trim_end_matches(')'))).map(squash).unwrap_or_default();
    let subject: String = subject.chars().take(40).collect();
    if subject.is_empty() { !calls.is_empty() } else { calls.iter().any(|call| call.contains(&subject)) }
}

/// 从 `before` 往前的一页会话记录；没有终端时按会话索引读，主机未连接时取本机缓存。
async fn page(hub: &Arc<RemoteHub>, conv: &Conv, before: u64) -> Result<ConvPage, Fail> {
    match &conv.terminal {
        Some((id, _)) => hub.conversationPage(id, Some(before), Some(pageSize)).await,
        None => hub.ccConversationPage(&conv.session.sessionId, Some(before), Some(pageSize)).await,
    }
    .map_err(remoteFail)
}

/// 会话记录下发时截断了长参数与长输出：展开时按条目位置取回全文。会话结束或读不到时仍给截断的内容。
async fn fill(hub: &Arc<RemoteHub>, conv: &Conv, found: &mut [ConvEntry], id: &str) {
    let Some((terminal, _)) = &conv.terminal else { return };
    for entry in found.iter_mut() {
        let cut = matches!(&entry.body,
            ConvBody::ToolUse { toolUseId, truncated: true, .. } | ConvBody::ToolResult { toolUseId, truncated: true, .. } if toolUseId == id)
            || (matches!(entry.body, ConvBody::TaskNotification { truncated: true, .. }) && entryOf(id) == Some(entry.id.as_str()));
        let Some(index) = entry.id.rsplit_once(':').and_then(|(_, n)| n.parse().ok()).filter(|_| cut) else { continue };
        if let Ok(full) = hub.conversationItem(terminal, entry.offset, index).await {
            *entry = full;
        }
    }
}

impl Conv {
    /// 只认会话与终端，不读记录：每读一页都要等远端，用不到最近一页的动作不先读它。
    async fn bare(hub: &Arc<RemoteHub>, session: CcSession) -> Self {
        let terminal = terminal(hub, &session).await;
        Self { session, terminal, entries: vec![], meta: ConvMeta::default(), live: Value::Null, more: false, moved: None }
    }

    async fn load(hub: &Arc<RemoteHub>, session: CcSession) -> Self {
        let terminal = terminal(hub, &session).await;
        let page = match &terminal {
            Some((id, _)) => hub.conversationPage(id, None, Some(pageSize)).await,
            None => {
                hub.ccConversationPage(&session.sessionId, None, Some(pageSize))
                    .await
            }
        };
        let (entries, meta, more) = page.map(|p| (p.entries, p.meta, p.hasMore)).unwrap_or_default();
        let live = terminal
            .as_ref()
            .and_then(|(id, _)| hub.liveNow(id))
            .and_then(|l| serde_json::to_value(l).ok())
            .unwrap_or(Value::Null);
        let mut conv = Self {
            session,
            terminal,
            entries,
            meta,
            live,
            more,
            moved: None,
        };
        conv.markHistory(hub);
        conv
    }

    /// 终端换到了另一个会话（`/clear`、`/new`、`/resume`）。
    fn follow(&mut self, hub: &RemoteHub) {
        let Some((id, _)) = &self.terminal else { return };
        self.moved = hub
            .ccSessionOfTerminal(id)
            .filter(|s| s.sessionId != self.session.sessionId && s.project == self.session.project)
            .map(|s| s.sessionId);
    }

    /// 已读到对话就在索引里记下。这个标记平时由桌面中栏回写，只在手机上用过的会话没有它，终端结束后会从两端列表里消失。
    fn markHistory(&mut self, hub: &RemoteHub) {
        if self.session.hasHistory == Some(true) || messages(&self.entries, false).is_empty() {
            return;
        }
        let patch = CcPatch { hasHistory: Some(true), ..Default::default() };
        match hub.ccPatch(&self.session.sessionId, patch) {
            Ok(_) => self.session.hasHistory = Some(true),
            Err(error) => tracing::warn!(error = %error, "记录远程会话已有对话失败"),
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
        let busy = matches!(state, Some(AgentState::Working | AgentState::AwaitingHuman | AgentState::Unknown));
        let mut messages = messages(&self.entries, busy);
        let start = self.entries.iter().rposition(|e| matches!(e.body, ConvBody::User { .. } | ConvBody::Command { .. })).map_or(0, |at| at + 1);
        let turn: Vec<&ConvEntry> = self.entries[start..].iter().collect();
        let done: Vec<String> = turn
            .iter()
            .filter_map(|e| match &e.body {
                ConvBody::Text { text, .. } => Some(squash(text)),
                _ => None,
            })
            .collect();
        if let Some(title) = live["tool"]["title"].as_str().filter(|t| !t.is_empty() && !toolShown(t, &live["tool"]["lines"], &turn)) {
            messages.push(json!({"id":"live:tool","role":"assistant","text":"",
                "parts":[{"type":"tool","tool":{"title":title,"name":"live","status":"running"}}]}));
        }
        if let Some(body) = text("text").filter(|body| !committed(body, &done)) {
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
            "messages":messages,"readOnly":false,"movedTo":self.moved,
            "suggestion":text("suggestion"),"canBackground":live["canBackground"],"contextTokens":self.meta.contextTokens,
            "before":self.entries.first().filter(|_| self.more).map(|e| e.offset),
        })
    }

    /// 会话记录增量：`reset` 表示换了会话文件，从新文件读起。
    fn append(&mut self, frame: &Value) {
        let Ok(entries) = serde_json::from_value::<Vec<ConvEntry>>(frame["entries"].clone()) else {
            return;
        };
        if frame["reset"].as_bool() == Some(true) {
            self.entries.clear();
            self.more = false;
        }
        for entry in entries {
            if !self.entries.iter().any(|e| e.id == entry.id) {
                self.entries.push(entry);
            }
        }
        if self.entries.len() > keepMax {
            // 同一行记录的条目一起舍弃，剩下的开头才能当作往前翻页的位置。
            let mut cut = self.entries.len() - keepMax;
            let last = self.entries[cut - 1].offset;
            while self.entries.get(cut).is_some_and(|e| e.offset == last) {
                cut += 1;
            }
            self.entries.drain(..cut);
            self.more = true;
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
    if req.action == "rename" {
        let name = req.input["name"].as_str().map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= 200).ok_or_else(bad)?;
        hub.ccPatch(&session.sessionId, CcPatch { title: Some(name.to_owned()), ..Default::default() }).map_err(remoteFail)?;
        return Ok(Out::Data(json!({"ok":true})));
    }
    if req.action == "open" && req.input["resume"].as_bool() == Some(true) {
        return resume(&hub, req, session).await;
    }
    let conv = match req.action.as_str() {
        "history" | "quota" | "subagent" | "take" => Conv::bare(&hub, session).await,
        "detail" if req.input["agentId"].is_string() => Conv::bare(&hub, session).await,
        // 已知所在页就先只读那一页，调用与结果都在就不必再读最近一页。
        "detail" if req.input["before"].is_u64() => {
            let bare = Conv::bare(&hub, session.clone()).await;
            let (id, before) = (req.input["id"].as_str().ok_or_else(bad)?, req.input["before"].as_u64().ok_or_else(bad)?);
            let mut found = page(&hub, &bare, before).await?.entries;
            if complete(&found, id, true) {
                fill(&hub, &bare, &mut found, id).await;
                return Ok(Out::Data(detail(&found, id)));
            }
            Conv::load(&hub, session).await
        }
        _ => Conv::load(&hub, session).await,
    };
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
        "detail" => {
            let id = req.input["id"].as_str().ok_or_else(bad)?;
            // 更早一页里的工具：结果可能落在后一页，两边一起找。
            if let Some(agent) = req.input["agentId"].as_str() {
                let (terminal, _) = conv.terminal.as_ref().ok_or_else(bad)?;
                let sub = hub.conversationSubagent(terminal, agent).await.map_err(remoteFail)?;
                return Ok(Out::Data(detail(&sub.entries, id)));
            }
            // 手机上的条目可能早于最近一页：带了所在页就先读那一页，其余从最近一页逐页往前找，调用与结果都找到为止。
            let hint = req.input["before"].as_u64();
            let mut found = match hint {
                Some(before) => page(&hub, &conv, before).await?.entries,
                None => vec![],
            };
            let mut cursor = conv.entries.first().filter(|_| conv.more).map(|e| e.offset);
            found.extend(conv.entries.iter().cloned());
            for _ in 0..searchPages {
                let Some(before) = cursor.filter(|at| hint.is_none_or(|h| *at > h) && !complete(&found, id, hint.is_some())) else {
                    break;
                };
                let next = page(&hub, &conv, before).await?;
                cursor = next.hasMore.then_some(next.startOffset);
                found.extend(next.entries);
            }
            fill(&hub, &conv, &mut found, id).await;
            return Ok(Out::Data(detail(&found, id)));
        }
        "history" => {
            let before = req.input["before"].as_u64().ok_or_else(bad)?;
            let found = page(&hub, &conv, before).await?;
            return Ok(Out::Data(json!({"messages":messages(&found.entries, false),
                "before":found.hasMore.then_some(found.startOffset)})));
        }
        "subagent" => {
            let agent = req.input["agentId"].as_str().ok_or_else(bad)?;
            let (terminal, _) = conv.terminal.as_ref().ok_or_else(|| -> Fail {
                TurnError::busy("会话已结束，继续会话后才能查看子代理").into()
            })?;
            let sub = hub.conversationSubagent(terminal, agent).await.map_err(remoteFail)?;
            return Ok(Out::Data(json!({"messages":messages(&sub.entries, false),"truncated":sub.truncated})));
        }
        "quota" => {
            let terminal = conv.terminal.as_ref().map(|(id, _)| id.as_str());
            let force = req.input["force"].as_bool() == Some(true);
            let quota = hub
                .hostUsage(&conv.session.hostId, conv.session.adapter, terminal, force)
                .await
                .map_err(remoteFail)?;
            return Ok(Out::Data(json!(quota)));
        }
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
            compose.clearPrompt = req.input["clearPrompt"].as_bool().unwrap_or(false);
            match slashCommand(text) {
                Some(command) if files.is_empty() => compose.command = Some(command),
                _ => {
                    compose.message = Some(text.to_owned());
                    compose.files = files;
                    compose.queue = req.input["queue"].as_bool().unwrap_or(false);
                }
            }
        }
        "cancel" if req.input["recall"].as_bool() == Some(true) => compose.recall = true,
        "cancel" if req.input["background"].as_bool() == Some(true) => compose.key = Some("Ctrl+B".into()),
        "cancel" => compose.key = Some("Escape".into()),
        "answer" => {
            let fingerprint = req.input["fingerprint"].as_str().ok_or_else(bad)?;
            let dialog = &conv.live["dialog"];
            let keypad = dialog["keypad"].as_bool() == Some(true);
            // 面板内容会自己刷新，是否还是同一个由 `compose` 按屏幕核对
            if dialog["fingerprint"].as_str() != Some(fingerprint) && !(keypad && req.input["key"].is_string()) {
                return Err(TurnError::busy("终端画面已变化，请重新选择").into());
            }
            compose.dialogFingerprint = Some(fingerprint.to_owned());
            if let Some(text) = req.input["text"].as_str() {
                if !keypad {
                    return Err(bad());
                }
                compose.input = Some(text.to_owned());
            } else if let Some(key) = req.input["key"].as_str() {
                let listed = key == "Escape"
                    || (keypad && panelKeys.contains(&key))
                    || ["actions", "hints"].iter().any(|list| dialog[*list].as_array().into_iter().flatten().any(|a| a["key"].as_str() == Some(key)));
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
                } else if let Some(number) = dialog["numbers"].get(index).map_or(Some(index as u64 + 1), Value::as_u64).filter(|n| (1..=9).contains(n)) {
                    compose.key = Some(number.to_string());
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
    let mut after = Conv::load(&hub, session).await;
    if after.terminal.is_none() {
        // 命令让终端换了会话：这个会话并没有结束，先按原样显示并告诉手机跟过去
        after.moved = hub.ccSessionOfTerminal(&id).filter(|s| s.project == after.session.project).map(|s| s.sessionId);
    }
    let mut view = after.view();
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
    if model.as_deref().is_some_and(badModel) {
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
/// 手机另选了模型就按新选择启动（空字符串为 CLI 默认），没选沿用这条会话上次启动的；Codex 续接不带这两项，与桌面相同。
async fn resume(hub: &Arc<RemoteHub>, req: &Command, session: CcSession) -> Result<Out, Fail> {
    let directory = req.directory.as_str();
    let codex = session.adapter == Adapter::Codex;
    let pick = |key: &str, saved: Option<String>| match req.input[key].as_str() {
        _ if codex => None,
        Some(value) => Some(value.trim().to_owned()).filter(|v| !v.is_empty()),
        None => saved,
    };
    let (model, effort) = (pick("model", session.model.clone()), pick("effort", session.effort.clone()));
    if model.as_deref().is_some_and(badModel) {
        return Err(bad());
    }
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
                    model,
                    effort,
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
                follow: false,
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
                    if let Some(control) = source.upgrade() {
                        let hub = control.harnessHub();
                        conv.follow(&hub);
                        if conv.moved.is_none() { conv.markHistory(&hub); }
                    }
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

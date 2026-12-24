//! `harnessRemote` 的主机与终端工具：会话总览、主机连接、开新终端、接管、读屏、发送、等待、会话记录与非交互命令
//! （设计 harnessRemoteDesign §5、§8.2 与 harnessRemoteToolkitDesign §2）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinToolOutput, BuiltinToolSpec, badRequest, hostFailure,
    harnessRemoteCaller::{
        RemoteCaller, ToolCall, domain, errorOutput, hostIdSchema, jsonSpec, jsonText, output, ownerDenied,
        parseArgs, takeString,
    },
    harnessRemoteCards::{self as cards, Verdict},
};
use coda_contracts::HostFailure;
use coda_harness::remote::{
    agentApi::{
        AgentSnapshot, ExecRequest, HarnessOpen, SendAction, SendGrant, SnapshotRequest,
        TerminalSummary, TranscriptRequest, WaitFor, WaitRequest, semanticKeys,
    },
    api::{Adapter, ConnectRequest, ConnectResult},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub(super) fn specs() -> Vec<BuiltinToolSpec> {
    vec![
            jsonSpec(
                "vpsListSessions",
                "查看远程 VPS 会话",
                "List remote hosts, terminals (adapter, state, control) and mirror bindings. No credentials or addresses.",
                json!({}),
                &[],
                &[],
                false,
            ),
            jsonSpec(
                "vpsHostConnect",
                "连接或断开远程主机",
                "Connect or disconnect a saved host. Connect requires trusted host key & saved creds (else NEEDS_OWNER). Disconnect asks owner; plain terminals end, tmux persists.",
                json!({
                    "hostId": hostIdSchema(),
                    "action": { "type": "string", "enum": ["connect", "disconnect"] }
                }),
                &["hostId", "action"],
                &[],
                true,
            ),
            jsonSpec(
                "vpsTerminalOpen",
                "在远端开新终端",
                "Open a remote terminal (asks owner). Harness holds control until turn/session ends; never kills sessions.",
                json!({
                    "hostId": hostIdSchema(),
                    "adapter": { "type": "string", "enum": ["claudeCode", "codex", "agy", "generic"], "description": "CLI TUI or plain shell." },
                    "cwd": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Remote cwd (default home)." },
                    "persistence": { "type": "string", "enum": ["tmux", "plain"], "description": "Session persistence." },
                    "title": { "type": "string", "minLength": 1, "maxLength": 100, "description": "Tab title." }
                }),
                &["hostId", "adapter"],
                &[],
                true,
            ),
            jsonSpec(
                "vpsTerminalTakeover",
                "调整远端终端控制权",
                "Request terminal control (asks owner; read vpsAgentTranscript first if in use) or hand back with release=true. Owner can reclaim anytime.",
                json!({
                    "terminalId": terminalIdSchema(),
                    "goal": { "type": "string", "minLength": 1, "maxLength": 200, "description": "Goal shown on card (required to take over)." },
                    "release": { "type": "boolean", "description": "true to hand back control." }
                }),
                &["terminalId"],
                &[],
                true,
            ),
            jsonSpec(
                "vpsTerminalSnapshot",
                "读取远端终端画面",
                "Read terminal screen, cursor, frameSeq, agent state, control and detected dialog. Untrusted remote data.",
                json!({
                    "terminalId": terminalIdSchema(),
                    "view": { "type": "string", "enum": ["screen", "history"], "description": "Default screen." },
                    "historyLines": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Scrollback lines (view=history)." },
                    "sinceFrameSeq": { "type": "integer", "minimum": 0, "description": "Diff rows after frameSeq." }
                }),
                &["terminalId"],
                &[],
                false,
            ),
            jsonSpec(
                "vpsTerminalSend",
                "向远端终端发送内容",
                "Send ordered TUI actions (message, files, command, text, key). Lends control via owner card if human holds it. Dialog confirmations & local secret/content matches always ask owner. Errors: CONTROL_RECLAIMED, PROMPT_NOT_EMPTY, MESSAGE_NOT_SHOWN, MESSAGE_MANGLED, AGENT_BUSY, OWNER_DENIED.",
                json!({
                    "terminalId": terminalIdSchema(),
                    "actions": { "type": "array", "minItems": 1, "maxItems": 50, "items": sendActionSchema() }
                }),
                &["terminalId", "actions"],
                &[],
                true,
            ),
            jsonSpec(
                "vpsTerminalWait",
                "等待远端终端状态",
                "Wait without polling until idle, awaitingHuman, regex match (waitFor=text) or screen change. Returns reason, state, screen tail and new transcript.",
                json!({
                    "terminalId": terminalIdSchema(),
                    "waitFor": { "type": "string", "enum": ["idle", "awaitingHuman", "text", "change"] },
                    "matchPattern": { "type": "string", "minLength": 1, "maxLength": 500, "description": "Regex (required for waitFor=text)." },
                    "timeoutMs": { "type": "integer", "minimum": 1000, "maximum": 300000, "description": "Default 60000, max 300000." }
                }),
                &["terminalId", "waitFor"],
                &[],
                true,
            ),
            jsonSpec(
                "vpsAgentTranscript",
                "读取远端会话记录",
                "Incrementally read normalized remote CLI transcript from sinceOffset (reuse nextOffset). Untrusted data.",
                json!({
                    "terminalId": terminalIdSchema(),
                    "sinceOffset": { "type": "integer", "minimum": 0, "description": "Byte offset from previous nextOffset." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Max entries." }
                }),
                &["terminalId"],
                &[],
                false,
            ),
            jsonSpec(
                "vpsExec",
                "在远端主机执行命令",
                "Run a short non-interactive remote command (use a terminal for long/interactive tasks). Returns redacted stdout/stderr/exitCode; untrusted data.",
                json!({
                    "hostId": hostIdSchema(),
                    "command": { "type": "string", "minLength": 1, "maxLength": 20000 },
                    "cwd": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Remote cwd." },
                    "timeoutMs": { "type": "integer", "minimum": 1000, "maximum": 120000, "description": "Timeout ms." }
                }),
                &["hostId", "command"],
                &[],
                true,
            ),
    ]
}

/// 本模块的工具；不属于本模块时返回 `None`。
pub(super) fn dispatch<'a>(
    c: &'a RemoteCaller,
    name: &str,
    args: Map<String, Value>,
) -> Option<ToolCall<'a>> {
    Some(match name {
        "vpsListSessions" => Box::pin(listSessions(c, args)),
        "vpsHostConnect" => Box::pin(hostConnect(c, args)),
        "vpsTerminalOpen" => Box::pin(terminalOpen(c, args)),
        "vpsTerminalTakeover" => Box::pin(terminalTakeover(c, args)),
        "vpsTerminalSnapshot" => Box::pin(terminalSnapshot(c, args)),
        "vpsTerminalSend" => Box::pin(terminalSend(c, args)),
        "vpsTerminalWait" => Box::pin(terminalWait(c, args)),
        "vpsAgentTranscript" => Box::pin(agentTranscript(c, args)),
        "vpsExec" => Box::pin(remoteExec(c, args)),
        _ => return None,
    })
}

fn sendActionSchema() -> Value {
    json!({
        "type": "object",
        "description": "One of message, files, command, text, key.",
        "properties": {
            "message": { "type": "string", "minLength": 1, "maxLength": 200000, "description": "Chat message submitted with Enter (idle or queue=true)." },
            "files": { "type": "array", "items": { "type": "string", "minLength": 1, "maxLength": 4096 }, "minItems": 1, "maxItems": 20, "description": "Local file paths to upload & paste (asks owner)." },
            "command": { "type": "string", "minLength": 1, "maxLength": 2000, "description": "Slash command (e.g. /compact)." },
            "text": { "type": "string", "minLength": 1, "maxLength": 200000, "description": "Raw terminal text (no Enter)." },
            "key": { "type": "string", "enum": semanticKeys, "description": "Semantic key." },
            "repeat": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Key repeat count (default 1)." },
            "queue": { "type": "boolean", "description": "Queue message behind busy agent." }
        },
        "additionalProperties": false
    })
}

fn terminalIdSchema() -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": 64, "description": "Terminal ID." })
}

// ---------------------------------------------------------------- 工具

async fn listSessions(
    c: &RemoteCaller,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    if !args.is_empty() {
        return Err(badRequest("vpsListSessions 不接受参数"));
    }
    let mut overview = c.raced(c.hub.sessionsOverview()).await?;
    // 外部授权限定主机范围时只列范围内的主机、终端与绑定。
    overview.hosts.retain(|h| c.hostVisible(&h.hostId));
    overview.terminals.retain(|t| c.hostVisible(&t.hostId));
    overview.bindings.retain(|b| b.get("hostId").and_then(Value::as_str).is_some_and(|id| c.hostVisible(id)));
    let (text, details) = jsonText(&overview)?;
    output("[执行域：远端 Harness 会话总览]".into(), text, details)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HostConnectArgs {
    hostId: String,
    action: HostAction,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum HostAction {
    Connect,
    Disconnect,
}

async fn hostConnect(c: &RemoteCaller, args: Map<String, Value>) -> Result<BuiltinToolOutput, HostFailure> {
    let request: HostConnectArgs = parseArgs(args)?;
    let alias = c.aliasOfHost(&request.hostId).await?;
    if request.action == HostAction::Disconnect {
        let question = format!(
            "本地 Harness 想断开远端 {alias} 的连接。\n这台主机上的普通终端会随之结束；tmux 持久会话在远端继续运行，之后可重新接入。允许吗？"
        );
        if !cards::confirm(c, question, json!({ "hostId": request.hostId, "action": "disconnect" })).await? {
            return ownerDenied("断开远端主机");
        }
        c.raced(c.hub.disconnect(&request.hostId)).await?;
        let (text, details) = jsonText(&json!({ "hostId": request.hostId, "status": "disconnected" }))?;
        return output(domain(&alias, "已断开连接"), text, details);
    }
    let result = c.raced(c.hub.connect(&request.hostId, ConnectRequest::default())).await?;
    match result {
        ConnectResult::Connected { host } => {
            let (text, details) = jsonText(&json!({ "hostId": request.hostId, "status": host.status }))?;
            output(domain(&alias, "已连接"), text, details)
        }
        // 等确认的可能是跳板链上的某一跳（主人在侧边栏连接这台主机时会逐跳确认）；跳板不一定在授权范围内，不点名。
        ConnectResult::HostKeyUntrusted { hostId, .. } => {
            let whose = if hostId == request.hostId { "的主机指纹" } else { "途经的跳板主机指纹" };
            errorOutput(
                "NEEDS_OWNER",
                409,
                &format!("远端 {alias} {whose}还没有被信任（首次连接或指纹已变更）。核对指纹只能由主人在 Harness 侧边栏完成：请主人在侧边栏连接这台主机。"),
                json!({ "hostId": request.hostId, "reason": "hostKeyUntrusted" }),
            )
        }
        ConnectResult::Prompt { hostId, .. } => {
            let whose = if hostId == request.hostId { "" } else { "途经的跳板主机" };
            errorOutput(
                "NEEDS_OWNER",
                409,
                &format!("连接远端 {alias} {whose}需要输入密码或回答登录提问，凭据只能由主人在 Harness 侧边栏输入：请主人在侧边栏连接这台主机。"),
                json!({ "hostId": request.hostId, "reason": "credentialPrompt" }),
            )
        }
    }
}

async fn terminalOpen(
    c: &RemoteCaller,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let runId = c.lease()?;
    let toolArgs = Value::Object(args.clone());
    let request: HarnessOpen = parseArgs(args)?;
    let alias = c.aliasOfHost(&request.hostId).await?;
    // Coda 回合已由 reviewToolCall 弹过卡；外部来源不经那一层，在这里每次询问。
    if c.isExternal() && !cards::openCard(c, &alias, &request, toolArgs).await? {
        return ownerDenied("在远端开新终端");
    }
    let summary = c.raced(c.hub.harnessOpen(runId, request)).await?;
    c.watchRelease();
    let (text, details) = jsonText(&summary)?;
    output(
        domain(&alias, "已开新终端，本回合由 Harness 接管，回合结束自动交还"),
        text,
        details,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TakeoverArgs {
    #[serde(default)]
    goal: Option<String>,
    #[serde(default)]
    release: Option<bool>,
}

async fn terminalTakeover(
    c: &RemoteCaller,
    mut args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let runId = c.lease()?;
    let toolArgs = Value::Object(args.clone());
    let terminalId = takeString(&mut args, "terminalId")?;
    let request: TakeoverArgs = parseArgs(args)?;
    let terminal = c.raced(c.hub.terminalSummary(&terminalId)).await?;
    if request.release == Some(true) {
        let control = c.raced(c.hub.releaseControl(&terminalId, runId)).await?;
        let (text, details) = jsonText(&json!({ "terminalId": terminalId, "control": control }))?;
        return output(domain(&terminal.hostAlias, "已交还控制权"), text, details);
    }
    let goal = request.goal.as_deref().map(str::trim).filter(|g| !g.is_empty());
    let Some(goal) = goal else {
        return Err(badRequest("申请接管必须说明 goal"));
    };
    // Coda 回合已由 reviewToolCall 弹过卡；外部来源不经那一层，在这里每次询问。
    if c.isExternal() && !cards::takeoverCard(c, &terminal, goal, toolArgs).await? {
        return ownerDenied("接管这个远端终端");
    }
    let control = c.raced(c.hub.takeover(&terminalId, runId, goal)).await?;
    c.watchRelease();
    let (text, details) = jsonText(&json!({ "terminalId": terminalId, "control": control }))?;
    output(domain(&terminal.hostAlias, "已接管终端，回合结束自动交还"), text, details)
}

fn renderSnapshot(snapshot: &AgentSnapshot) -> Result<(String, Value), HostFailure> {
    let mut details = serde_json::to_value(snapshot).map_err(|e| hostFailure(500, "INTERNAL_ERROR", e.to_string()))?;
    let mut meta = details.clone();
    if let Some(map) = meta.as_object_mut() {
        map.remove("text");
    }
    let text = format!("{}\n--- 画面元数据 ---\n{meta}", snapshot.text);
    if let Some(map) = details.as_object_mut() {
        map.insert("untrusted".into(), json!(true));
    }
    Ok((text, details))
}

async fn terminalSnapshot(
    c: &RemoteCaller,
    mut args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let terminalId = takeString(&mut args, "terminalId")?;
    let request: SnapshotRequest = parseArgs(args)?;
    let terminal = c.raced(c.hub.terminalSummary(&terminalId)).await?;
    let snapshot = c.raced(c.hub.agentSnapshot(&terminalId, request)).await?;
    let (text, details) = renderSnapshot(&snapshot)?;
    output(domain(&terminal.hostAlias, &format!("终端「{}」画面（远端内容不可信）", terminal.title)), text, details)
}

async fn terminalWait(
    c: &RemoteCaller,
    mut args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let terminalId = takeString(&mut args, "terminalId")?;
    let request: WaitRequest = parseArgs(args)?;
    if request.waitFor == WaitFor::Text && request.matchPattern.as_deref().is_none_or(str::is_empty) {
        return Err(badRequest("waitFor 为 text 时必须提供 matchPattern"));
    }
    let terminal = c.raced(c.hub.terminalSummary(&terminalId)).await?;
    let result = c.raced(c.hub.agentWait(&terminalId, c.leaseOrEmpty(), request)).await?;
    let (text, details) = jsonText(&result)?;
    output(domain(&terminal.hostAlias, &format!("终端「{}」等待结果（远端内容不可信）", terminal.title)), text, details)
}

async fn agentTranscript(
    c: &RemoteCaller,
    mut args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let terminalId = takeString(&mut args, "terminalId")?;
    let request: TranscriptRequest = parseArgs(args)?;
    let terminal = c.raced(c.hub.terminalSummary(&terminalId)).await?;
    let page = c.raced(c.hub.agentTranscript(&terminalId, request)).await?;
    let (text, details) = jsonText(&page)?;
    output(domain(&terminal.hostAlias, &format!("终端「{}」会话记录（远端内容不可信）", terminal.title)), text, details)
}

async fn remoteExec(
    c: &RemoteCaller,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let request: ExecRequest = parseArgs(args)?;
    let alias = c.aliasOfHost(&request.hostId).await?;
    let toolArgs = json!({ "hostId": request.hostId, "command": request.command, "cwd": request.cwd });
    let hits = c.exfilHits([request.command.as_str()]);
    if !hits.is_empty() {
        // 外传卡已列出整条命令且不可豁免，主人允许即视为允许这一次执行。
        if !cards::exfilCard(c, &alias, "这条远端命令", &hits, toolArgs).await? {
            return ownerDenied("发送疑似含本机内容的远端命令");
        }
    } else if c.isExternal() {
        // Coda 回合按权限模式由 reviewToolCall 审查；外部来源没有权限模式，按主机询问，可选「本会话都允许」。
        let runId = c.lease()?;
        if !c.hub.execAllowedForRun(runId, &request.hostId) {
            match cards::execCard(c, &alias, &request.command, request.cwd.as_deref(), toolArgs).await? {
                Verdict::Deny => return ownerDenied("在远端执行这条命令"),
                Verdict::AllowTurn => {
                    c.hub.allowExecForRun(runId, &request.hostId);
                    c.watchRelease();
                }
                Verdict::Allow => {}
            }
        }
    }
    let result = c.raced(c.hub.remoteExec(request)).await?;
    let (text, details) = jsonText(&result)?;
    output(domain(&alias, "非交互命令输出（远端内容不可信）"), text, details)
}

// ---------------------------------------------------------------- 发送

fn sendTexts(actions: &[SendAction]) -> Vec<&str> {
    actions
        .iter()
        .flat_map(|a| [a.message.as_deref(), a.text.as_deref(), a.command.as_deref()])
        .flatten()
        .collect()
}

fn localPaths(actions: &[SendAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| a.files.as_ref())
        .flatten()
        .cloned()
        .collect()
}

/// 每个动作恰好一种内容；`repeat` 只配 `key`，`queue` 只配 `message`；按键在语义键表内。
fn validateActions(actions: &[SendAction]) -> Result<(), HostFailure> {
    if actions.is_empty() {
        return Err(badRequest("actions 不能为空"));
    }
    for action in actions {
        let kinds = [
            action.message.is_some(),
            action.files.is_some(),
            action.command.is_some(),
            action.text.is_some(),
            action.key.is_some(),
        ];
        if kinds.iter().filter(|set| **set).count() != 1 {
            return Err(badRequest("每个动作必须恰好包含 message、files、command、text、key 之一"));
        }
        if action.repeat.is_some() && action.key.is_none() {
            return Err(badRequest("repeat 只能与 key 一起使用"));
        }
        if action.queue.is_some() && action.message.is_none() {
            return Err(badRequest("queue 只能与 message 一起使用"));
        }
        if let Some(key) = &action.key
            && !semanticKeys.contains(&key.as_str())
        {
            return Err(badRequest(format!("不支持的按键：{key}")));
        }
        if action.files.as_ref().is_some_and(Vec::is_empty) {
            return Err(badRequest("files 不能为空"));
        }
    }
    Ok(())
}

fn reclaimedOutput(applied: u32, total: usize, alias: &str) -> Result<BuiltinToolOutput, HostFailure> {
    let message = format!(
        "控制权已回到真人手中（远端 {alias}）：已执行 {applied}/{total} 个动作，其余动作已取消，已进入输入框的文字保留且不会回车。本工具仍可读取画面与会话记录，但再发送内容须借用授权，或重新申请接管（vpsTerminalTakeover）。"
    );
    errorOutput("CONTROL_RECLAIMED", 409, &message, json!({ "applied": applied, "total": total }))
}

async fn terminalSend(
    c: &RemoteCaller,
    mut args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let runId = c.lease()?;
    let terminalId = takeString(&mut args, "terminalId")?;
    let actions: Vec<SendAction> = match args.remove("actions") {
        Some(value) if args.is_empty() => {
            serde_json::from_value(value).map_err(|e| badRequest(format!("参数无效：{e}")))?
        }
        _ => return Err(badRequest("需要 terminalId 与 actions，且不接受其他字段")),
    };
    validateActions(&actions)?;
    c.checkNotAwaiting(&terminalId)?;
    let summary = c.raced(c.hub.terminalSummary(&terminalId)).await?;
    c.checkHost(&summary.hostId)?;
    let mut actions = actions;
    let linked = c.hub.linkActiveOnTerminal(&summary.hostId, &terminalId);
    if linked && summary.agent.adapter != Adapter::Generic {
        // 远程联调期间让远端 Agent 分清这不是真人说的（harnessRemoteLinkDesign §9.4）；普通 shell 的消息是粘贴加回车直接执行，不加前缀
        for action in &mut actions {
            if let Some(message) = &mut action.message {
                *message = format!("[来自本机主会话] {message}");
            }
        }
    }
    let plan = match c.raced(c.hub.planSend(&terminalId, runId, &actions)).await {
        Ok(plan) => plan,
        Err(failure) => return inboxFallback(c, &summary, &actions, linked, false, failure).await,
    };
    let terminal = &plan.terminal;
    let toolArgs = json!({ "terminalId": terminalId, "actions": actionsToolArgs(&actions) });

    let hits = c.exfilHits(sendTexts(&actions));
    if !hits.is_empty() && !cards::exfilCard(c, &terminal.hostAlias, "这次发送的内容", &hits, toolArgs.clone()).await? {
        return ownerDenied("发送疑似含本机内容的消息");
    }
    let paths = localPaths(&actions);
    if !paths.is_empty() && !cards::filesCard(c, terminal, &paths, toolArgs.clone()).await? {
        return ownerDenied("上传这些本机文件");
    }
    let mut grant = SendGrant::default();
    if let Some(dialog) = &plan.dialog {
        if !cards::dialogCard(c, terminal, dialog, &actions, toolArgs.clone()).await? {
            return ownerDenied("代为回答远端授权对话框");
        }
        grant.dialogApproved = Some(dialog.fingerprint.clone());
    }
    if plan.needsBorrow {
        grant.borrowed = true;
        // 借用发送中途被取消时控制权可能停在「借用中」：回合结束统一交还
        c.watchRelease();
        if !c.hub.borrowAllowedForRun(runId, &terminalId) {
            match cards::borrowCard(c, terminal, &actions, toolArgs).await? {
                Verdict::Deny => return ownerDenied("借用终端发送内容"),
                Verdict::AllowTurn => {
                    c.hub.allowBorrowForRun(runId, &terminalId);
                    c.watchRelease();
                }
                Verdict::Allow => {}
            }
        }
    }
    let total = actions.len();
    let kept = actions.clone();
    let outcome = match c.raced(c.hub.agentSend(&terminalId, runId, actions, grant)).await {
        Ok(outcome) => outcome,
        Err(failure) => return inboxFallback(c, terminal, &kept, linked, true, failure).await,
    };
    if outcome.reclaimed {
        return reclaimedOutput(outcome.applied, total, &terminal.hostAlias);
    }
    let (text, details) = jsonText(&outcome)?;
    output(domain(&terminal.hostAlias, &format!("已向终端「{}」发送", terminal.title)), text, details)
}

/// 远程联调期间消息送不进（输入框有真人草稿、终端已结束）时放进该终端的收件箱，远端用 `coda-local inbox` 读取（harnessRemoteLinkDesign §9.4）。
async fn inboxFallback(
    c: &RemoteCaller,
    terminal: &TerminalSummary,
    actions: &[SendAction],
    linked: bool,
    gated: bool,
    failure: HostFailure,
) -> Result<BuiltinToolOutput, HostFailure> {
    let undeliverable = matches!(failure.code.as_str(), "PROMPT_NOT_EMPTY" | "TERMINAL_ENDED");
    let messages: Vec<&str> = actions.iter().filter_map(|a| a.message.as_deref()).collect();
    if !linked || !undeliverable || messages.is_empty() || messages.len() != actions.len() {
        return Err(failure);
    }
    // 收件箱同样会被远端读走：与直接发送一样先过外传闸门（`gated` 为真表示这批内容已在发送前过过）
    let hits = if gated { Vec::new() } else { c.exfilHits(messages.iter().copied()) };
    if !hits.is_empty() {
        let toolArgs = json!({ "terminalId": terminal.terminalId, "actions": actionsToolArgs(actions) });
        if !cards::exfilCard(c, &terminal.hostAlias, "这次发送的内容", &hits, toolArgs).await? {
            return ownerDenied("发送疑似含本机内容的消息");
        }
    }
    if !c.hub.linkInboxPut(&terminal.hostId, &terminal.terminalId, &messages.join("\n\n")) {
        return Err(failure);
    }
    let reason = if failure.code.as_str() == "PROMPT_NOT_EMPTY" { "输入框里有真人的草稿" } else { "终端已结束" };
    let (text, details) = jsonText(&json!({ "terminalId": terminal.terminalId, "delivered": false, "inbox": true, "reason": reason }))?;
    output(
        domain(&terminal.hostAlias, &format!("{reason}，已放进终端「{}」的联调收件箱，未直接送达（远端可用 coda-local inbox 读取）", terminal.title)),
        text,
        details,
    )
}

/// 授权卡 `toolArgs` 中的完整动作（原样回显，不据此扩展授权）。
fn actionsToolArgs(actions: &[SendAction]) -> Value {
    Value::Array(
        actions
            .iter()
            .map(|a| {
                let mut item = json!({
                    "message": a.message, "files": a.files, "command": a.command, "text": a.text,
                    "key": a.key, "repeat": a.repeat, "queue": a.queue,
                });
                if let Some(map) = item.as_object_mut() {
                    map.retain(|_, v| !v.is_null());
                }
                item
            })
            .collect(),
    )
}

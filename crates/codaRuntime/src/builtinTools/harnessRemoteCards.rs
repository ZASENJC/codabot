//! `harnessRemote` 工具的主人授权卡（设计 §5.5、§5.6、§9 第 9、10 项）：借用、对话框代批、外传闸门、文件上传、推回与工作树工程；
//! 外部来源另有开新终端、申请接管与远端命令卡（Coda 回合的这三类由 `reviewToolCall` 先审，外部来源不经那一层）。
//! 全部经调用方的授权通道弹出（Coda 回合为本回合页面提问通道，外部来源为 Coda 桌面的外部授权收件箱），
//! 不受权限模式、接管或「本轮 / 本会话都允许」豁免；没有通道时一律拒绝。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{cancelledFailure, harnessRemoteCaller::RemoteCaller};
use coda_harness::remote::{
    agentApi::{DialogInfo, HarnessOpen, SendAction, TerminalSummary},
    api::{Adapter, AgentState, Persistence},
};
use coda_contracts::HostFailure;
use coda_harness::remote::syncTools::PushPreview;
use serde_json::Value;

const allowChoice: &str = "允许";
const denyChoice: &str = "拒绝";
const cardTitle: &str = "需要你授权";
/// 卡片展示用的单段文字上限（完整内容放在 `toolArgs`）。
const showChars: usize = 400;
const maxListed: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    Allow,
    AllowTurn,
    Deny,
}

pub(super) fn truncateText(text: &str, limit: usize) -> String {
    let total = text.chars().count();
    if total <= limit {
        return text.to_owned();
    }
    let head: String = text.chars().take(limit).collect();
    format!("{head}…（共 {total} 字，已截断显示）")
}

fn stateLabel(state: AgentState) -> &'static str {
    match state {
        AgentState::Starting => "启动中",
        AgentState::Idle => "空闲",
        AgentState::Working => "忙碌",
        AgentState::AwaitingHuman => "等待真人作答",
        AgentState::Unknown => "未知",
        AgentState::Ended => "已结束",
    }
}

/// 把动作列表写成人能核对的清单（长文字截断，完整动作在 `toolArgs`）。
pub(super) fn describeActions(actions: &[SendAction]) -> String {
    actions
        .iter()
        .map(describeAction)
        .collect::<Vec<_>>()
        .join("\n")
}

fn describeAction(action: &SendAction) -> String {
    if let Some(text) = &action.message {
        return format!("发送消息：{}", truncateText(text, showChars));
    }
    if let Some(files) = &action.files {
        return format!("附加 {} 个本机文件", files.len());
    }
    if let Some(command) = &action.command {
        return format!("发送斜杠命令：{}", truncateText(command, showChars));
    }
    if let Some(text) = &action.text {
        return format!("输入原始文字：{}", truncateText(text, showChars));
    }
    if let Some(key) = &action.key {
        let times = action.repeat.unwrap_or(1);
        return if times > 1 {
            format!("按键：{key} ×{times}")
        } else {
            format!("按键：{key}")
        };
    }
    "（空动作）".to_owned()
}

fn targetLine(terminal: &TerminalSummary) -> String {
    format!(
        "远端 {} · 终端「{}」（Agent 状态：{}）",
        terminal.hostAlias,
        terminal.title,
        stateLabel(terminal.agent.state)
    )
}

/// 询问主人。无授权通道返回 403；主人跳过或拒绝为 [`Verdict::Deny`]。`allowAll` 时多一个「本轮都允许」类选项。
async fn ask(
    caller: &RemoteCaller,
    question: String,
    allowAll: bool,
    toolArgs: Value,
) -> Result<Verdict, HostFailure> {
    if caller.cancel.is_cancelled() {
        return Err(cancelledFailure());
    }
    let allowAllChoice = caller.allowAllLabel();
    let options: Vec<&str> = if allowAll {
        vec![allowChoice, allowAllChoice, denyChoice]
    } else {
        vec![allowChoice, denyChoice]
    };
    let answer = caller.askOwner(cardTitle, question, &options, toolArgs).await?;
    if caller.cancel.is_cancelled() {
        return Err(cancelledFailure());
    }
    let skipped = answer.get("skipped") == Some(&Value::Bool(true));
    Ok(match answer.get("answer").and_then(Value::as_str) {
        _ if skipped => Verdict::Deny,
        Some(choice) if choice == allowChoice => Verdict::Allow,
        Some(choice) if allowAll && choice == allowAllChoice => Verdict::AllowTurn,
        _ => Verdict::Deny,
    })
}

/// 只允许本次的授权卡（删除、外传、推回等不缓存的操作）。
pub(super) async fn confirm(caller: &RemoteCaller, question: String, toolArgs: Value) -> Result<bool, HostFailure> {
    Ok(ask(caller, question, false, toolArgs).await? == Verdict::Allow)
}

/// 借用授权卡（「我控制」时 `vpsTerminalSend`）：允许本次 / 本轮都允许 / 拒绝。
pub(super) async fn borrowCard(
    caller: &RemoteCaller,
    terminal: &TerminalSummary,
    actions: &[SendAction],
    toolArgs: Value,
) -> Result<Verdict, HostFailure> {
    let question = format!(
        "本地 Harness 想借用你正在操作的终端发送内容（发完即交还）。\n目标：{}\n将发送：\n{}\n允许吗？",
        targetLine(terminal),
        describeActions(actions)
    );
    ask(caller, question, true, toolArgs).await
}

/// 对话框代批卡：展示远端对话框原文、选项与将按下的键；只能允许本次，不缓存。
pub(super) async fn dialogCard(
    caller: &RemoteCaller,
    terminal: &TerminalSummary,
    dialog: &DialogInfo,
    actions: &[SendAction],
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    let options = if !dialog.options.is_empty() {
        dialog
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| format!("{}. {o}", i + 1))
            .collect::<Vec<_>>()
            .join("\n")
    } else if !dialog.actions.is_empty() {
        dialog
            .actions
            .iter()
            .map(|a| format!("{} · {}", a.key, a.label))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        "（未识别出选项）".to_owned()
    };
    let question = format!(
        "远端正在等待真人在授权类对话框中作答，本地 Harness 想代为按键。\n目标：{}\n对话框原文：\n{}\n选项：\n{}\n将按下：\n{}\n允许吗？",
        targetLine(terminal),
        truncateText(&dialog.text, 1200),
        options,
        describeActions(actions)
    );
    confirm(caller, question, toolArgs).await
}

/// 外传闸门卡：待发往远端的内容疑似包含本回合读到的本机内容（外部来源：命中密钥特征）。接管与「本轮 / 本会话都允许」均不豁免。
pub(super) async fn exfilCard(
    caller: &RemoteCaller,
    alias: &str,
    what: &str,
    hits: &[String],
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    let question = super::exfilCard::formatExfilQuestion(
        &format!("远端 {alias}"),
        what,
        caller.exfilReason(),
        hits,
    );
    confirm(caller, question, toolArgs).await
}

/// 文件上传卡：`files` 动作总是列出本机路径让主人过目。
pub(super) async fn filesCard(
    caller: &RemoteCaller,
    terminal: &TerminalSummary,
    paths: &[String],
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    let listed = paths
        .iter()
        .take(maxListed)
        .map(|p| format!("· {p}"))
        .collect::<Vec<_>>()
        .join("\n");
    let more = if paths.len() > maxListed {
        format!("\n…另有 {} 个", paths.len() - maxListed)
    } else {
        String::new()
    };
    let question = format!(
        "将把以下本机文件上传到远端 {} 并把远端路径粘贴进终端「{}」：\n{listed}{more}\n允许吗？",
        terminal.hostAlias, terminal.title
    );
    confirm(caller, question, toolArgs).await
}

/// 推回授权卡：交接把本机待推回改动发往远端前总是弹出，列出路径、数量与总字节数。
pub(super) async fn pushCard(
    caller: &RemoteCaller,
    preview: &PushPreview,
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    confirm(caller, preview.cardText(), toolArgs).await
}

/// 外部来源开新终端卡（`vpsTerminalOpen`）：每次弹出，只能允许本次。
pub(super) async fn openCard(caller: &RemoteCaller, alias: &str, request: &HarnessOpen, toolArgs: Value) -> Result<bool, HostFailure> {
    let adapter = match request.adapter {
        Adapter::ClaudeCode => "Claude Code",
        Adapter::Codex => "Codex",
        Adapter::Agy => "Antigravity",
        Adapter::Generic => "普通 shell",
    };
    let persistence = match request.persistence {
        Some(Persistence::Tmux) => "tmux 持久会话",
        Some(Persistence::Plain) => "普通终端（断线即结束）",
        None => "持久化按主机偏好",
    };
    let cwd = request.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()).unwrap_or("默认目录");
    let question = format!(
        "外部 Agent 想在远端 {alias} 新开一个 {adapter} 终端（目录 {}，{persistence}），并在本会话内接管它。允许吗？",
        truncateText(cwd, showChars)
    );
    confirm(caller, question, toolArgs).await
}

/// 外部来源申请接管卡（`vpsTerminalTakeover`）：每次弹出，只能允许本次；接管随外部会话结束交还，真人按键即收回。
pub(super) async fn takeoverCard(
    caller: &RemoteCaller,
    terminal: &TerminalSummary,
    goal: &str,
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    let question = format!(
        "外部 Agent 想接管终端，本会话内可连续发送消息与按键（你随时按任意键即可收回）。\n目标：{}\n用途：{}\n允许吗？",
        targetLine(terminal),
        truncateText(goal, showChars)
    );
    confirm(caller, question, toolArgs).await
}

/// 外部来源远端命令卡（`vpsExec`）：外部来源没有 Coda 的权限模式，每次询问；可选「本会话都允许」（按主机记）。
pub(super) async fn execCard(
    caller: &RemoteCaller,
    alias: &str,
    command: &str,
    cwd: Option<&str>,
    toolArgs: Value,
) -> Result<Verdict, HostFailure> {
    let cwd = cwd.map(str::trim).filter(|c| !c.is_empty()).unwrap_or("默认目录");
    let question = format!(
        "外部 Agent 想在远端 {alias} 执行非交互命令（目录 {}）：\n{}\n允许吗？",
        truncateText(cwd, showChars),
        truncateText(command, 1200)
    );
    ask(caller, question, true, toolArgs).await
}

/// 工作树工程授权卡（`vpsWorktreeOpen`）：总是弹出，说明将在远端与本机建立什么、对话仍留在原工程。
pub(super) async fn worktreeCard(caller: &RemoteCaller, question: String, toolArgs: Value) -> Result<bool, HostFailure> {
    confirm(caller, question, toolArgs).await
}

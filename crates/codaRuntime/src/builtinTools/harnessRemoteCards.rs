//! `harnessRemote` 工具的主人授权卡（设计 §5.5、§5.6、§9 第 9、10 项）：借用、对话框代批、外传闸门、文件上传、推回与工作树工程。
//! 全部经本回合的页面提问通道弹出，不受权限模式、接管或「本轮都允许」豁免；没有提问通道时一律拒绝。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{BuiltinCallContext, cancelledFailure, forbidden, hostFailure};
use crate::approval::Asker;
use coda_harness::remote::{
    agentApi::{DialogInfo, SendAction, TerminalSummary},
    api::AgentState,
};
use coda_contracts::HostFailure;
use coda_harness::remote::syncTools::PushPreview;
use serde_json::{Value, json};

const allowChoice: &str = "允许";
const allowTurnChoice: &str = "本轮都允许";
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

/// 询问主人。无提问通道返回 403；主人跳过或拒绝为 [`Verdict::Deny`]。
async fn ask(
    ctx: &BuiltinCallContext<'_>,
    question: String,
    options: &[&str],
    toolArgs: Value,
) -> Result<Verdict, HostFailure> {
    if ctx.cancel.is_cancelled() {
        return Err(cancelledFailure());
    }
    let request = json!({
        "title": cardTitle,
        "question": question,
        "options": options,
        "toolArgs": toolArgs,
        "permission": true,
    });
    let noChannel = || forbidden("当前宿主回合未开放提问服务，无法取得主人授权");
    let Some(pages) = ctx.pages else {
        return Err(noChannel());
    };
    let outcome = if let Some(single) = &pages.singleQuestion {
        single.ask(ctx.toolCallId, request, &ctx.cancel).await
    } else if let Some(channel) = &pages.question {
        channel.ask(ctx.toolCallId, request, &ctx.cancel).await
    } else {
        return Err(noChannel());
    };
    let answer = outcome.map_err(|msg| {
        if ctx.cancel.is_cancelled() {
            cancelledFailure()
        } else {
            hostFailure(502, "UPSTREAM_ERROR", msg)
        }
    })?;
    if ctx.cancel.is_cancelled() {
        return Err(cancelledFailure());
    }
    let skipped = answer.get("skipped") == Some(&Value::Bool(true));
    Ok(match answer.get("answer").and_then(Value::as_str) {
        _ if skipped => Verdict::Deny,
        Some(choice) if choice == allowChoice => Verdict::Allow,
        Some(choice) if choice == allowTurnChoice => Verdict::AllowTurn,
        _ => Verdict::Deny,
    })
}

/// 借用授权卡（「我控制」时 `vpsTerminalSend`）：允许本次 / 本轮都允许 / 拒绝。
pub(super) async fn borrowCard(
    ctx: &BuiltinCallContext<'_>,
    terminal: &TerminalSummary,
    actions: &[SendAction],
    toolArgs: Value,
) -> Result<Verdict, HostFailure> {
    let question = format!(
        "本地 Harness 想借用你正在操作的终端发送内容（发完即交还）。\n目标：{}\n将发送：\n{}\n允许吗？",
        targetLine(terminal),
        describeActions(actions)
    );
    ask(ctx, question, &[allowChoice, allowTurnChoice, denyChoice], toolArgs).await
}

/// 对话框代批卡：展示远端对话框原文、选项与将按下的键；只能允许本次，不缓存。
pub(super) async fn dialogCard(
    ctx: &BuiltinCallContext<'_>,
    terminal: &TerminalSummary,
    dialog: &DialogInfo,
    actions: &[SendAction],
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    let options = if dialog.options.is_empty() {
        "（未识别出选项）".to_owned()
    } else {
        dialog
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| format!("{}. {o}", i + 1))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let question = format!(
        "远端正在等待真人在授权类对话框中作答，本地 Harness 想代为按键。\n目标：{}\n对话框原文：\n{}\n选项：\n{}\n将按下：\n{}\n允许吗？",
        targetLine(terminal),
        truncateText(&dialog.text, 1200),
        options,
        describeActions(actions)
    );
    Ok(ask(ctx, question, &[allowChoice, denyChoice], toolArgs).await? == Verdict::Allow)
}

/// 外传闸门卡：待发往远端的内容疑似包含本回合读到的本机内容。接管与「本轮都允许」均不豁免。
pub(super) async fn exfilCard(
    ctx: &BuiltinCallContext<'_>,
    alias: &str,
    what: &str,
    hits: &[String],
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    let listed = hits
        .iter()
        .take(maxListed)
        .map(|h| format!("· {h}"))
        .collect::<Vec<_>>()
        .join("\n");
    let more = if hits.len() > maxListed {
        format!("\n…另有 {} 项", hits.len() - maxListed)
    } else {
        String::new()
    };
    let question = format!(
        "{what}即将发往远端 {alias}，其中疑似包含本回合从本机读取的内容（可能被远端输出诱导外传）。\n疑似来源：\n{listed}{more}\n仍要发送吗？"
    );
    Ok(ask(ctx, question, &[allowChoice, denyChoice], toolArgs).await? == Verdict::Allow)
}

/// 文件上传卡：`files` 动作总是列出本机路径让主人过目。
pub(super) async fn filesCard(
    ctx: &BuiltinCallContext<'_>,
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
    Ok(ask(ctx, question, &[allowChoice, denyChoice], toolArgs).await? == Verdict::Allow)
}

/// 推回授权卡：交接把本机待推回改动发往远端前总是弹出，列出路径、数量与总字节数。
pub(super) async fn pushCard(
    ctx: &BuiltinCallContext<'_>,
    preview: &PushPreview,
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    Ok(ask(ctx, preview.cardText(), &[allowChoice, denyChoice], toolArgs).await? == Verdict::Allow)
}

/// 工作树工程授权卡（`vpsWorktreeOpen`）：总是弹出，说明将在远端与本机建立什么、对话仍留在原工程。
pub(super) async fn worktreeCard(ctx: &BuiltinCallContext<'_>, question: String, toolArgs: Value) -> Result<bool, HostFailure> {
    Ok(ask(ctx, question, &[allowChoice, denyChoice], toolArgs).await? == Verdict::Allow)
}

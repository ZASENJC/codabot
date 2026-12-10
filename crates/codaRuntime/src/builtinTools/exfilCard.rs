//! 回合级外传闸门授权卡公共辅助（无 feature 门控，供受控浏览器、远程 VPS 等工具共用）：
//! - `formatExfilQuestion` 统一拼装外传确认文案，只列出疑似来源标签或特征类别，绝不回显命中的敏感原文；
//! - `confirmTurnExfil` 经本回合的主人提问通道弹出主人授权卡（Coda 页面回合由 `pageAsker` 取页面通道并兼容
//!   SingleAgent 临时对话，Science 研讨会话传入其内联授权卡通道），不受权限模式豁免；无可用提问通道时一律返回 403 拒绝。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{BuiltinCallContext, cancelledFailure, forbidden, hostFailure};
use crate::approval::Asker;
use coda_contracts::HostFailure;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Value, json};
use std::sync::Arc;

const allowChoice: &str = "允许";
const denyChoice: &str = "拒绝";
const cardTitle: &str = "需要你授权";
const maxListed: usize = 10;
const turnExfilReason: &str =
    "其中疑似包含本回合从本机读取的内容（可能被外部不可信内容诱导外传）。\n疑似来源：";

/// 格式化外传闸门授权卡文案：最多列 10 项来源标签，超出以「…另有 N 项」收尾，绝不回显命中原文。
pub(super) fn formatExfilQuestion(
    target: &str,
    what: &str,
    reason: &str,
    hits: &[String],
) -> String {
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
    format!("{what}即将发往{target}，{reason}\n{listed}{more}\n仍要发送吗？")
}

/// 本回合页面的主人提问通道（兼容 SingleAgent 临时对话）；后台与管理调用没有。
pub(super) fn pageAsker(ctx: &BuiltinCallContext<'_>) -> Option<Arc<dyn Asker>> {
    ctx.pages.and_then(|pages| {
        pages
            .singleQuestion
            .clone()
            .or_else(|| pages.question.clone().map(|channel| channel as Arc<dyn Asker>))
    })
}

/// 在本回合的主人提问通道弹出只允许本次的外传确认卡；无通道返回 403，跳过或非「允许」返回 `Ok(false)`。
pub(super) async fn confirmTurnExfil(
    asker: Option<&Arc<dyn Asker>>,
    toolCallId: &str,
    cancel: &CancellationToken,
    target: &str,
    what: &str,
    hits: &[String],
    toolArgs: Value,
) -> Result<bool, HostFailure> {
    if cancel.is_cancelled() {
        return Err(cancelledFailure());
    }
    let Some(asker) = asker else {
        return Err(forbidden(
            "当前调用没有可用的主人授权通道，无法确认疑似包含本机内容的外传操作",
        ));
    };
    let question = formatExfilQuestion(target, what, turnExfilReason, hits);
    let request = json!({
        "title": cardTitle,
        "question": question,
        "options": [allowChoice, denyChoice],
        "toolArgs": toolArgs,
        "permission": true,
    });
    let answer = asker
        .ask(toolCallId, request, cancel)
        .await
        .map_err(|msg| {
            if cancel.is_cancelled() {
                cancelledFailure()
            } else {
                hostFailure(502, "UPSTREAM_ERROR", msg)
            }
        })?;
    if cancel.is_cancelled() {
        return Err(cancelledFailure());
    }
    let skipped = answer.get("skipped").is_some_and(crate::approval::truthy);
    Ok(!skipped && answer.get("answer").and_then(Value::as_str) == Some(allowChoice))
}

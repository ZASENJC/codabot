//! 分叉子代理的父分支快照（设计 `docs/subagentForkDesign.md` F-D2、F-D3、F-D11）。
//! 输入输出都是 C3 原始行：只截取模型可见区间，剔除会话级与计费行，并按旧→新 ID 映射改写引用。
use anyhow::{Context, Result};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

/// 以子会话头部为准的会话级行、计费行，以及只对父会话有意义的自定义行。
const droppedKinds: &[&str] = &["usage", "sessionInfo", "model", "thinkingLevel"];
const droppedCustom: &[&str] = &[
    "codaReasoning",
    "codaSubAgent",
    "codaSubAgentInfo",
    "codaRequestReceipt",
    "codaArchive",
    "codaTiming",
];
/// 以 `messageId` / `sourceMessageId` 关联用户消息条目的自定义行：目标不在区间内时整行剔除。
const messageLinked: &[&str] = &[
    "codaUserMessage",
    "codaAttachments",
    "codaRelay",
    "codaDirectTalk",
];
const sourceLinked: &[&str] = &["codaStatusReplySource"];

/// 父分支中要复制的区间：最近一次 `compaction` 的 `firstKeptEntryId`（找不到时为该 `compaction`）起，
/// 到发起本次调用的 assistant 消息之前（不含该消息，避免未配对的工具调用）。与 `driver/projection.rs` 的投影一致。
pub(super) fn range<'a>(branch: &'a [Value], toolCallId: &str) -> Result<&'a [Value]> {
    let end = branch
        .iter()
        .rposition(|row| {
            row["type"] == "message"
                && row["role"] == "assistant"
                && row["content"].as_array().is_some_and(|blocks| {
                    blocks
                        .iter()
                        .any(|b| b["type"] == "toolCall" && b["callId"] == toolCallId)
                })
        })
        .context("未找到发起分叉的消息")?;
    let rows = &branch[..end];
    let start = match rows.iter().rposition(|row| row["type"] == "compaction") {
        Some(last) => rows[..last]
            .iter()
            .position(|row| row["id"] == rows[last]["firstKeptEntryId"])
            .unwrap_or(last),
        None => 0,
    };
    Ok(&rows[start..])
}

/// 把区间挂到子会话当前叶子 `leaf` 之下：按 F-D11 剔除与改写，逐行重新分配 `id`、`parentId`、`timestamp`。
pub(super) fn copy(rows: &[Value], leaf: Option<&str>) -> Vec<Value> {
    let lastCompaction = rows.iter().rposition(|row| row["type"] == "compaction");
    let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut ids: HashMap<&str, String> = HashMap::new();
    let mut parent = leaf.map(str::to_owned);
    let mut first: Option<String> = None;
    let mut out = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let kind = row["type"].as_str().unwrap_or_default();
        let custom = if kind == "custom" {
            row["name"].as_str().unwrap_or_default()
        } else {
            ""
        };
        if droppedKinds.contains(&kind)
            || (kind == "compaction" && Some(index) != lastCompaction)
            || droppedCustom.contains(&custom)
        {
            continue;
        }
        let id = Uuid::new_v4().to_string();
        let mapped = |value: &Value| value.as_str().and_then(|old| ids.get(old)).cloned();
        let mut next = row.clone();
        match kind {
            "compaction" => {
                next["firstKeptEntryId"] = json!(
                    mapped(&row["firstKeptEntryId"])
                        .or_else(|| first.clone())
                        .unwrap_or_else(|| id.clone())
                );
            }
            "contextEdit" | "label" => match mapped(&row["targetId"]) {
                Some(target) => next["targetId"] = json!(target),
                None => continue,
            },
            "branchSummary" if row["fromId"] != "root" => {
                next["fromId"] = json!(mapped(&row["fromId"]).unwrap_or_else(|| "root".into()));
            }
            "custom" => {
                let key = if messageLinked.contains(&custom) {
                    Some("messageId")
                } else if sourceLinked.contains(&custom) {
                    Some("sourceMessageId")
                } else {
                    None
                };
                if let Some(key) = key {
                    match mapped(&row["data"]["value"][key]) {
                        Some(target) => next["data"]["value"][key] = json!(target),
                        None => continue,
                    }
                }
            }
            _ => (),
        }
        next["id"] = json!(id);
        next["parentId"] = json!(parent);
        next["timestamp"] = json!(timestamp);
        if let Some(old) = row["id"].as_str() {
            ids.insert(old, id.clone());
        }
        first.get_or_insert_with(|| id.clone());
        parent = Some(id);
        out.push(next);
    }
    out
}

/// 分叉子回合的首条 user 消息：说明上文是父对话副本，只做本任务并直接给出结论。
pub(super) fn prompt(name: &str, task: &str) -> String {
    format!(
        "You are a forked sub-agent named \"{name}\". The conversation above is a copy of the parent conversation up to the moment it delegated this task; the parent continues on its own and will not see your intermediate steps. Do only the task below, do not delegate further, and finish by replying with your conclusion directly.\n\nTask:\n{task}"
    )
}

use super::{ProjectionHost, ProjectionOptions, checkCancellation};
use anyhow::{Result, anyhow};
use coda_kernel::{
    embedded::{CancellationToken, Content, Message},
    transport::{plainToolText, toolOutputPrefix},
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

const minLength: usize = 1200;
const keepLength: usize = 200;
const protectRecent: usize = 48_000;
const compactionNoticeMarker: &str = "\n[Earlier tool output: ";
const omittedToolPlaceholder: &str = "[Earlier tool output omitted to fit context window]";

fn utf16Len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn pruneText(text: &str, length: usize, workspace: &str) -> String {
    let prefix = toolOutputPrefix(text, keepLength, workspace);
    let omitted = length - utf16Len(prefix);
    format!("{prefix}{compactionNoticeMarker}{omitted} UTF-16 units omitted to save context.]")
}

fn selectPruneIndex(
    lengths: &[Option<usize>],
    savedIndex: Option<usize>,
    end: usize,
    minSaving: usize,
) -> Option<usize> {
    let mut kept = 0;
    let mut saving = 0;
    let mut next = None;
    for index in (savedIndex.map_or(0, |i| i + 1)..end).rev() {
        let Some(len) = lengths[index] else {
            continue;
        };
        if kept < protectRecent {
            kept += len;
        } else if len > minLength {
            saving += len - keepLength;
            next = next.or(Some(index));
        }
    }
    (saving >= minSaving).then_some(next).flatten()
}

fn findBoundary(messages: &[Cow<'_, Value>], id: &str) -> Option<usize> {
    let mut matches = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| !id.is_empty() && m["role"] == "toolResult" && m["toolCallId"] == id);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

fn pruneMessage(message: &mut Cow<'_, Value>, length: usize, workspace: &str) {
    let Some(text) = message["content"][0]["text"].as_str() else {
        return;
    };
    let note = pruneText(text, length, workspace);
    message.to_mut()["content"] = json!([{"type":"text", "text":note}]);
}

pub(super) fn prune(
    messages: &mut [Cow<'_, Value>],
    lengths: &[Option<usize>],
    branch: &[Value],
    nowMs: i64,
    host: &mut (impl ProjectionHost + ?Sized),
    cancel: &CancellationToken,
    workspace: &str,
) -> Result<()> {
    let saved = branch
        .iter()
        .rev()
        .find(|r| r["type"] == "custom" && r["customType"] == "codaPrune");
    let mut boundary = saved
        .and_then(|r| r["data"]["toolCallId"].as_str())
        .and_then(|id| findBoundary(messages, id));
    let end = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .unwrap_or(messages.len());
    let cold = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "assistant")
        .and_then(|m| m["timestamp"].as_f64())
        .is_some_and(|t| nowMs as f64 - t > 300_000.0);
    let minSaving = if cold { 8_000 } else { 80_000 };
    if let Some(index) = selectPruneIndex(lengths, boundary, end, minSaving) {
        checkCancellation(cancel)?;
        host.appendCustom(
            "codaPrune",
            json!({"toolCallId":messages[index]["toolCallId"]}),
        )?;
        boundary = Some(index);
    }
    if let Some(index) = boundary {
        for (message, length) in messages[..=index].iter_mut().zip(lengths) {
            if let Some(length) = length.filter(|len| *len > minLength) {
                pruneMessage(message, length, workspace);
            }
        }
    }
    Ok(())
}

fn plainSummaryText(message: &Message) -> Option<&str> {
    if let Message::Tool { name, result, .. } = message
        && !result.is_error
        && let [Content::Text { text }] = result.content.as_slice()
        && plainToolText(name, &result.details, text)
    {
        return Some(text);
    }
    None
}

/// 只修改已核实配对的摘要副本，不写裁剪边界、进度或图片卸载记录。
pub(in crate::context) fn pruneCompactionMessages(
    messages: &mut [Message],
    savedBoundaryId: Option<&str>,
    workspace: &str,
) {
    let savedIndex = savedBoundaryId.filter(|id| !id.is_empty()).and_then(|id| {
        messages
            .iter()
            .position(|m| matches!(m, Message::Tool { call_id, .. } if call_id == id))
    });
    let end = messages
        .iter()
        .rposition(|m| matches!(m, Message::User { .. }))
        .unwrap_or(messages.len());
    let lengths: Vec<_> = messages
        .iter()
        .map(|m| plainSummaryText(m).map(utf16Len))
        .collect();
    if let Some(index) = selectPruneIndex(&lengths, savedIndex, end, 0).or(savedIndex) {
        for (message, length) in messages[..=index].iter_mut().zip(lengths) {
            if let Some(len) = length.filter(|size| *size > minLength)
                && let Message::Tool { result, .. } = message
                && let [Content::Text { text }] = result.content.as_mut_slice()
            {
                *text = pruneText(text, len, workspace);
            }
        }
    }
}

/// 仍超限时保留按年龄分批缩短的回退。无法再缩短纯文本就交还预检错误。
pub(in crate::context) fn shortenOldestTools(
    messages: &mut [Message],
    workspace: &str,
    collapse: bool,
) -> bool {
    let mut saved = 0;
    for message in messages {
        if plainSummaryText(message).is_none() {
            continue;
        }
        let Message::Tool { result, .. } = message else {
            continue;
        };
        let [Content::Text { text }] = result.content.as_mut_slice() else {
            continue;
        };
        let len = utf16Len(text);
        let replacement = if collapse {
            omittedToolPlaceholder.to_owned()
        } else if len > keepLength && !text.contains(compactionNoticeMarker) {
            pruneText(text, len, workspace)
        } else {
            continue;
        };
        let reduction = len.saturating_sub(utf16Len(&replacement));
        if reduction > 0 {
            *text = replacement;
            saved += reduction;
            if saved >= 8_000 {
                break;
            }
        }
    }
    saved > 0
}

fn progressKey(row: &Value) -> Option<(String, u64)> {
    let ts = row["timestamp"].as_f64()?;
    Some((
        row["toolCallId"].as_str()?.to_owned(),
        if ts == 0.0 { 0 } else { ts.to_bits() },
    ))
}

pub(super) fn progress(
    messages: &mut [Cow<'_, Value>],
    lengths: &[Option<usize>],
    branch: &[Value],
    host: &mut (impl ProjectionHost + ?Sized),
    options: &ProjectionOptions,
    cancel: &CancellationToken,
) -> Result<HashSet<String>> {
    let mut appended = HashSet::new();
    let mut notes: HashMap<_, _> = branch
        .iter()
        .filter(|r| r["type"] == "custom" && r["customType"] == "codaToolProgressNote")
        .filter_map(|r| {
            Some((
                progressKey(&r["data"])?,
                r["data"]["note"].as_str()?.to_owned(),
            ))
        })
        .collect();
    if let Some(last) = messages.last().filter(|m| m["role"] == "toolResult") {
        let key = progressKey(last).ok_or_else(|| anyhow!("无效的工具结果标识或时间"))?;
        if let std::collections::hash_map::Entry::Vacant(slot) = notes.entry(key) {
            let start = messages
                .iter()
                .rposition(|m| m["role"] == "user")
                .map_or(0, |i| i + 1);
            let steps = messages[start..]
                .iter()
                .filter(|m| m["role"] == "toolResult");
            let plan = steps
                .clone()
                .any(|m| m["toolName"] == "todoPlan" && m["isError"] != true);
            if let Some(note) = host
                .nextProgressNote(steps.count(), plan, options.nowMs)?
                .filter(|s| !s.is_empty())
            {
                checkCancellation(cancel)?;
                host.appendCustom("codaToolProgressNote", json!({"toolCallId":last["toolCallId"], "timestamp":last["timestamp"], "note":note}))?;
                slot.insert(note);
            }
        }
    }
    for (message, length) in messages
        .iter_mut()
        .zip(lengths)
        .filter(|(m, _)| m["role"] == "toolResult")
    {
        let Some(note) = progressKey(message)
            .and_then(|key| notes.get(&key))
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let block = json!({"type":"text", "text":format!("\n\n{note}")});
        if !message["content"]
            .as_array()
            .and_then(|v| v.last())
            .is_some_and(|p| p["type"] == "text" && p["text"] == block["text"])
        {
            message.to_mut()["content"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("工具结果正文无效"))?
                .push(block);
            // 只记录本次确实给可摘录的单段正文追加了独立进度块的调用。
            if length.is_some()
                && let Some(id) = message["toolCallId"].as_str()
            {
                appended.insert(id.to_owned());
            }
        }
    }
    Ok(appended)
}

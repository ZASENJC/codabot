use super::{ProjectionHost, ProjectionOptions, checkCancellation};
use anyhow::{Result, anyhow};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Value, json};
use std::{borrow::Cow, collections::HashMap};

const minLength: usize = 1200;
const keepLength: usize = 200;
const protectRecent: usize = 48_000;

fn textParts(message: &Value) -> impl Iterator<Item = &str> {
    message["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| {
            (part["type"] == "text")
                .then(|| part["text"].as_str())
                .flatten()
        })
}

fn textLength(message: &Value) -> usize {
    textParts(message).map(|s| s.encode_utf16().count()).sum()
}

fn findBoundary(messages: &[Cow<'_, Value>], id: &str) -> Option<usize> {
    messages
        .iter()
        .position(|m| !id.is_empty() && m["role"] == "toolResult" && m["toolCallId"] == id)
}

fn pruneMessage(message: &mut Cow<'_, Value>) {
    let text = textParts(message).collect::<Vec<_>>().join("\n");
    // JS slice 在第 200 个单元可能只留下高代理项。向前退到完整字符，避免已保存的边界阻塞重开。
    let mut kept = 0;
    let mut end = 0;
    for ch in text.chars() {
        if kept + ch.len_utf16() > keepLength {
            break;
        }
        kept += ch.len_utf16();
        end += ch.len_utf8();
    }
    let prefix = &text[..end];
    let omitted = text.encode_utf16().count() - kept;
    let note = format!(
        "{prefix}\n[Earlier tool output: about {omitted} characters omitted to save context; call the tool again if you need it]"
    );
    let mut blocks = vec![json!({"type":"text", "text": note})];
    blocks.extend(
        message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["type"] != "text")
            .cloned(),
    );
    message.to_mut()["content"] = Value::Array(blocks);
}

pub(super) fn prune(
    messages: &mut [Cow<'_, Value>],
    branch: &[Value],
    nowMs: i64,
    host: &mut (impl ProjectionHost + ?Sized),
    cancel: &CancellationToken,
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
    let mut kept = 0;
    let mut saving = 0;
    let mut next = None;
    for index in (boundary.map_or(0, |i| i + 1)..end).rev() {
        let message = &messages[index];
        if message["role"] != "toolResult" {
            continue;
        }
        let len = textLength(message);
        if kept < protectRecent {
            kept += len;
        } else if len > minLength {
            saving += len - keepLength;
            next = next.or_else(|| message["toolCallId"].as_str());
        }
    }
    let cold = messages
        .iter()
        .rev()
        .find(|m| m["role"] == "assistant")
        .and_then(|m| m["timestamp"].as_f64())
        .is_some_and(|t| nowMs as f64 - t > 300_000.0);
    if let Some(id) =
        next.filter(|id| !id.is_empty() && saving >= if cold { 8_000 } else { 80_000 })
    {
        checkCancellation(cancel)?;
        host.appendCustom("codaPrune", json!({"toolCallId":id}))?;
        boundary = findBoundary(messages, id);
    }
    if let Some(index) = boundary {
        for message in &mut messages[..=index] {
            if message["role"] == "toolResult" && textLength(message) > minLength {
                pruneMessage(message);
            }
        }
    }
    Ok(())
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
    branch: &[Value],
    host: &mut (impl ProjectionHost + ?Sized),
    options: &ProjectionOptions,
    cancel: &CancellationToken,
) -> Result<()> {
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
    for message in messages.iter_mut().filter(|m| m["role"] == "toolResult") {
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
        }
    }
    Ok(())
}

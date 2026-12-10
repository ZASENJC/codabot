//! 分叉子代理的快照切片、过滤与引用改写纯函数（见 `docs/subagentForkDesign.md` F-D2、F-D3、F-D11）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::Result;
use chrono::DateTime;
use coda_kernel::KernelError;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

const maxSafeInteger: u64 = 9_007_199_254_740_991;

/// 对话分支的定位目标：按回复条目 ID，或按所属用户消息 ID（包含该轮全部工具步骤）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForkTarget<'a> {
    EntryId(&'a str),
    ReplyTo(&'a str),
}

/// 父分支中供分叉子会话复制的切片范围。
#[derive(Debug, Clone)]
pub struct ForkRange<'a> {
    pub leafId: Option<String>,
    pub entries: Vec<&'a Value>,
    pub lastCompaction: Option<usize>,
    pub trailingCustom: Vec<&'a Value>,
}

/// 分叉快照写入结果：父分支截断叶子、实际写入行数与旧→新条目 ID 映射。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkSnapshot {
    pub leafId: Option<String>,
    pub writtenCount: usize,
    pub idMap: HashMap<String, String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditableKind {
    General,
    Assistant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ContentRole {
    User,
    Assistant,
    ToolResult,
    Custom,
    EditGeneral,
    EditAssistant,
}

struct PreparedRow {
    body: Value,
    editable: Option<EditableKind>,
    toolCallIds: Vec<String>,
}

fn validName(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 1024)
}

fn optionalField(value: &Value, key: &str, valid: impl FnOnce(&Value) -> bool) -> bool {
    value.get(key).is_none_or(valid)
}

fn validArray(value: &Value, valid: impl Fn(&Value) -> bool) -> bool {
    value
        .as_array()
        .is_some_and(|items| items.iter().all(valid))
}

fn isBase64(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return false;
    }
    let pad = if bytes.ends_with(b"==") {
        2
    } else if bytes.ends_with(b"=") {
        1
    } else {
        0
    };
    bytes[..bytes.len() - pad]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

fn normalizeTokensBefore(value: &Value) -> Option<Value> {
    if let Some(n) = value.as_u64() {
        return (n <= maxSafeInteger).then(|| json!(n));
    }
    let f = value.as_f64()?;
    if f.is_finite() && f >= 0.0 && f <= maxSafeInteger as f64 && f.fract() == 0.0 {
        return Some(json!(f as u64));
    }
    None
}

fn validSystemSnapshot(value: &Value) -> bool {
    let sections = |v: &Value| {
        v.as_object()
            .is_some_and(|s| s.values().all(|v| v.is_string() || v.is_null()))
    };
    let added = |v: &Value| {
        validArray(v, |tool| {
            validName(&tool["name"])
                && tool["description"].is_string()
                && tool["parameters"].is_object()
        })
    };
    let removed = |v: &Value| validArray(v, |tool| validName(&tool["name"]));
    let content = &value["content"];
    value.is_object()
        && value["role"] == "system"
        && value["timestamp"].is_number()
        && (content.is_string()
            || validArray(content, |b| b["type"] == "text" && b["text"].is_string()))
        && optionalField(value, "sections", sections)
        && optionalField(value, "toolsAdded", added)
        && optionalField(value, "toolsRemoved", removed)
}

fn validNestedCalls(value: &Value) -> bool {
    value["complete"].is_boolean()
        && validArray(&value["calls"], |call| {
            validName(&call["id"])
                && validName(&call["name"])
                && matches!(
                    call["status"].as_str(),
                    Some("ok" | "error" | "unfinished")
                )
                && optionalField(call, "arguments", Value::is_object)
                && optionalField(call, "argumentsBytes", Value::is_number)
                && optionalField(call, "durationMs", Value::is_number)
                && optionalField(call, "error", Value::is_string)
        })
}

fn zeroUsage() -> Value {
    json!({
        "input": 0,
        "output": 0,
        "cacheRead": 0,
        "cacheWrite": 0,
        "totalTokens": 0,
        "cost": {
            "input": 0,
            "output": 0,
            "cacheRead": 0,
            "cacheWrite": 0,
            "total": 0
        }
    })
}

fn fallbackTimestamp(row: &Value) -> i64 {
    row.get("timestamp")
        .and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0)
}

fn ensureTimestamp(msg: &mut Map<String, Value>, row: &Value) {
    if msg.get("timestamp").is_none_or(|v| !v.is_number()) {
        msg.insert("timestamp".into(), json!(fallbackTimestamp(row)));
    }
}

fn mediaFallback(kind: &str, block: &Map<String, Value>) -> String {
    let label = block
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            block
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        });
    match label {
        Some(label) => format!("[{kind}: {label}]"),
        None => format!("[{kind}]"),
    }
}

fn sanitizeContent(content: Value, role: ContentRole) -> Value {
    match content {
        Value::String(text) => match role {
            ContentRole::User
            | ContentRole::Custom
            | ContentRole::EditGeneral
            | ContentRole::EditAssistant => Value::String(text),
            ContentRole::Assistant | ContentRole::ToolResult => {
                json!([{"type": "text", "text": text}])
            }
        },
        Value::Array(items) => {
            let allowImage = !matches!(role, ContentRole::Assistant);
            let allowAssistantBlocks =
                matches!(role, ContentRole::Assistant | ContentRole::EditAssistant);
            let mut cleaned = Vec::with_capacity(items.len());
            for item in items {
                let Value::Object(mut block) = item else {
                    continue;
                };
                block.remove("codaImage");
                let Some(Value::String(kind)) = block.remove("type") else {
                    continue;
                };
                match kind.as_str() {
                    "text" => {
                        if let Some(text) = block.remove("text").filter(Value::is_string) {
                            cleaned.push(json!({
                                "type": "text",
                                "text": text
                            }));
                        }
                    }
                    "image" => {
                        if allowImage
                            && block
                                .get("data")
                                .and_then(Value::as_str)
                                .is_some_and(isBase64)
                            && block.get("mimeType").is_some_and(Value::is_string)
                            && let (Some(data), Some(mimeType)) =
                                (block.remove("data"), block.remove("mimeType"))
                        {
                            cleaned.push(json!({
                                "type": "image",
                                "data": data,
                                "mimeType": mimeType
                            }));
                        } else {
                            cleaned.push(json!({
                                "type": "text",
                                "text": mediaFallback("image", &block)
                            }));
                        }
                    }
                    "thinking" => {
                        if allowAssistantBlocks
                            && let Some(thinking) =
                                block.remove("thinking").filter(Value::is_string)
                        {
                            cleaned.push(json!({
                                "type": "thinking",
                                "thinking": thinking
                            }));
                        }
                    }
                    "toolCall" => {
                        if allowAssistantBlocks
                            && block.get("id").is_some_and(validName)
                            && block.get("name").is_some_and(validName)
                            && block.get("arguments").is_some_and(Value::is_object)
                            && let (Some(id), Some(name), Some(arguments)) = (
                                block.remove("id"),
                                block.remove("name"),
                                block.remove("arguments"),
                            )
                        {
                            cleaned.push(json!({
                                "type": "toolCall",
                                "id": id,
                                "name": name,
                                "arguments": arguments
                            }));
                        }
                    }
                    other => {
                        cleaned.push(json!({
                            "type": "text",
                            "text": mediaFallback(other, &block)
                        }));
                    }
                }
            }
            Value::Array(cleaned)
        }
        _ => Value::Array(Vec::new()),
    }
}

/// 在父分支中按 `toolCallId` 定位发起 `subAgent` 的 assistant 消息，并切出最近一次
/// `compaction.firstKeptEntryId`（无压缩时从分支首行）至其父节点的保留区间。
pub fn locateForkRange<'a>(branch: &[&'a Value], toolCallId: &str) -> Result<ForkRange<'a>> {
    if toolCallId.is_empty() {
        return Err(KernelError("FORK_TRIGGER_NOT_FOUND"));
    }
    let triggerIdx = branch
        .iter()
        .rposition(|row| {
            row["type"] == "message"
                && row["message"]["role"] == "assistant"
                && row["message"]["content"].as_array().is_some_and(|blocks| {
                    blocks.iter().any(|block| {
                        block["type"] == "toolCall" && block["id"].as_str() == Some(toolCallId)
                    })
                })
        })
        .ok_or(KernelError("FORK_TRIGGER_NOT_FOUND"))?;

    let trailingCustom: Vec<&'a Value> = branch[triggerIdx + 1..]
        .iter()
        .copied()
        .filter(|row| row["type"] == "custom")
        .collect();

    if triggerIdx == 0 {
        return Ok(ForkRange {
            leafId: None,
            entries: Vec::new(),
            lastCompaction: None,
            trailingCustom,
        });
    }

    let prefix = &branch[..triggerIdx];
    let expectedParent = prefix
        .last()
        .and_then(|r| r["id"].as_str())
        .filter(|s| !s.is_empty());
    if expectedParent.is_none() || branch[triggerIdx]["parentId"].as_str() != expectedParent {
        return Err(KernelError("INVALID_FORK_BRANCH"));
    }
    let leafId = expectedParent.map(str::to_owned);

    let lastCompact = prefix.iter().rposition(|r| r["type"] == "compaction");
    let startIdx = match lastCompact {
        Some(ci) => {
            let keptId = prefix[ci]["firstKeptEntryId"].as_str();
            let selfId = prefix[ci]["id"].as_str();
            if keptId.is_some() && keptId == selfId {
                ci
            } else {
                keptId
                    .and_then(|id| {
                        prefix[..ci]
                            .iter()
                            .position(|r| r["id"].as_str() == Some(id))
                    })
                    .unwrap_or(ci)
            }
        }
        None => 0,
    };

    Ok(ForkRange {
        leafId,
        entries: prefix[startIdx..].to_vec(),
        lastCompaction: lastCompact.map(|ci| ci - startIdx),
        trailingCustom,
    })
}

fn isUserBoundary(row: &Value) -> bool {
    (row["type"] == "message" && row["message"]["role"] == "user")
        || (row["type"] == "custom" && row["customType"] == "codaDeletedUser")
}

fn isConversationReply(row: &Value) -> bool {
    (row["type"] == "message" && row["message"]["role"] == "assistant")
        || (row["type"] == "custom" && row["customType"] == "codaStatusReply")
}

/// 在当前分支中定位某条模型回复（含同轮全部工具调用步骤），切出从分支开头到该轮结束的完整区间，
/// 供顶层对话创建独立分支使用。
pub fn locateConversationForkRange<'a>(
    branch: &[&'a Value],
    target: ForkTarget<'_>,
) -> Result<ForkRange<'a>> {
    let bad = KernelError("INVALID_FORK_TARGET");
    let endIdx = match target {
        ForkTarget::ReplyTo(replyTo) => {
            if replyTo.is_empty() {
                return Err(bad);
            }
            let userIdx = branch
                .iter()
                .position(|row| row["id"].as_str() == Some(replyTo) && isUserBoundary(row))
                .ok_or(bad)?;
            let nextUser = branch[userIdx + 1..]
                .iter()
                .position(|row| isUserBoundary(row))
                .map_or(branch.len(), |offset| userIdx + 1 + offset);
            if !branch[userIdx + 1..nextUser]
                .iter()
                .any(|row| isConversationReply(row))
            {
                return Err(bad);
            }
            nextUser
        }
        ForkTarget::EntryId(entryId) => {
            if entryId.is_empty() {
                return Err(bad);
            }
            let targetIdx = branch
                .iter()
                .position(|row| row["id"].as_str() == Some(entryId) && isConversationReply(row))
                .ok_or(bad)?;
            if branch[targetIdx]["type"] == "custom"
                && branch[targetIdx]["customType"] == "codaStatusReply"
            {
                targetIdx + 1
            } else {
                branch[targetIdx + 1..]
                    .iter()
                    .position(|row| isUserBoundary(row))
                    .map_or(branch.len(), |offset| targetIdx + 1 + offset)
            }
        }
    };

    let slice = &branch[..endIdx];
    let leafId = slice
        .last()
        .and_then(|r| r["id"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let lastCompaction = slice.iter().rposition(|r| r["type"] == "compaction");

    Ok(ForkRange {
        leafId,
        entries: slice.to_vec(),
        lastCompaction,
        trailingCustom: Vec::new(),
    })
}

#[derive(Default)]
struct SnapshotState {
    idMap: HashMap<String, String>,
    editableOldIds: HashMap<String, EditableKind>,
    retainedToolCallIds: HashSet<String>,
    writtenAt: Vec<(usize, String)>,
    firstWrittenId: Option<String>,
    writtenCount: usize,
}

impl SnapshotState {
    fn prepareRow(
        &self,
        idx: usize,
        row: &Value,
        entries: &[&Value],
        lastCompaction: Option<usize>,
        trailing: bool,
    ) -> Option<PreparedRow> {
        let mut body = row.clone();
        let obj = body.as_object_mut()?;
        obj.remove("id");
        obj.remove("parentId");
        obj.remove("timestamp");

        let kind = obj.get("type").and_then(Value::as_str)?.to_owned();
        match kind.as_str() {
            "usage" | "session_info" | "model_change" | "thinking_level_change" => None,
            "compaction" => {
                if Some(idx) != lastCompaction {
                    return None;
                }
                if !obj.get("summary").is_some_and(Value::is_string) {
                    return None;
                }
                let tokensBefore = obj.get("tokensBefore").and_then(normalizeTokensBefore)?;
                obj.insert("tokensBefore".into(), tokensBefore);
                obj.remove("usage");
                if obj.get("fromHook").is_some_and(|v| !v.is_boolean()) {
                    obj.remove("fromHook");
                }
                if obj
                    .get("systemMessage")
                    .is_some_and(|v| !validSystemSnapshot(v))
                {
                    obj.remove("systemMessage");
                }
                let oldSelf = row["id"].as_str();
                let oldKept = row.get("firstKeptEntryId").and_then(Value::as_str);
                let firstKept = if oldKept.is_some() && oldKept == oldSelf {
                    Value::Null
                } else if let Some(mapped) = oldKept.and_then(|old| self.idMap.get(old)) {
                    json!(mapped)
                } else if let Some(keptIdx) = oldKept.and_then(|old| {
                    entries[..idx]
                        .iter()
                        .position(|entry| entry["id"].as_str() == Some(old))
                }) {
                    match self
                        .writtenAt
                        .iter()
                        .find(|(writtenIdx, _)| *writtenIdx >= keptIdx)
                    {
                        Some((_, mapped)) => json!(mapped),
                        None => Value::Null,
                    }
                } else {
                    match self.firstWrittenId.as_deref() {
                        Some(first) => json!(first),
                        None => Value::Null,
                    }
                };
                obj.insert("firstKeptEntryId".into(), firstKept);
                Some(PreparedRow {
                    body,
                    editable: None,
                    toolCallIds: Vec::new(),
                })
            }
            "branch_summary" => {
                if !obj.get("summary").is_some_and(Value::is_string) {
                    return None;
                }
                obj.remove("usage");
                if obj.get("fromHook").is_some_and(|v| !v.is_boolean()) {
                    obj.remove("fromHook");
                }
                let fromId = obj
                    .get("fromId")
                    .and_then(Value::as_str)
                    .and_then(|old| self.idMap.get(old))
                    .map(String::as_str)
                    .unwrap_or("root");
                obj.insert("fromId".into(), json!(fromId));
                Some(PreparedRow {
                    body,
                    editable: None,
                    toolCallIds: Vec::new(),
                })
            }
            "context_edit" => {
                let oldTarget = obj.get("targetId").and_then(Value::as_str)?;
                let newTarget = self.idMap.get(oldTarget)?.clone();
                let targetKind = *self.editableOldIds.get(oldTarget)?;
                let editRole = match targetKind {
                    EditableKind::Assistant => ContentRole::EditAssistant,
                    EditableKind::General => ContentRole::EditGeneral,
                };
                match obj.get_mut("replacement") {
                    Some(Value::Null) => {}
                    Some(Value::Object(replacement)) => {
                        let content = replacement.remove("content")?;
                        if !content.is_string() && !content.is_array() {
                            return None;
                        }
                        replacement.insert("content".into(), sanitizeContent(content, editRole));
                    }
                    _ => return None,
                }
                obj.insert("targetId".into(), json!(newTarget));
                Some(PreparedRow {
                    body,
                    editable: None,
                    toolCallIds: Vec::new(),
                })
            }
            "label" => {
                let oldTarget = obj.get("targetId").and_then(Value::as_str)?;
                let newTarget = self.idMap.get(oldTarget)?.clone();
                obj.insert("targetId".into(), json!(newTarget));
                if obj.get("label").is_some_and(|v| !v.is_string()) {
                    obj.remove("label");
                }
                Some(PreparedRow {
                    body,
                    editable: None,
                    toolCallIds: Vec::new(),
                })
            }
            "message" => {
                let msg = obj.get_mut("message").and_then(Value::as_object_mut)?;
                let role = msg.get("role").and_then(Value::as_str)?.to_owned();
                match role.as_str() {
                    "system" => None,
                    "user" => {
                        ensureTimestamp(msg, row);
                        let content = msg.remove("content").unwrap_or(Value::Null);
                        msg.insert("content".into(), sanitizeContent(content, ContentRole::User));
                        Some(PreparedRow {
                            body,
                            editable: Some(EditableKind::General),
                            toolCallIds: Vec::new(),
                        })
                    }
                    "assistant" => {
                        ensureTimestamp(msg, row);
                        for (key, default) in [
                            ("provider", "newApi"),
                            ("model", "codacli"),
                            ("api", "openai-completions"),
                        ] {
                            if !msg.get(key).is_some_and(validName) {
                                msg.insert(key.into(), json!(default));
                            }
                        }
                        for key in ["responseModel", "responseId"] {
                            if msg.get(key).is_some_and(|v| !validName(v)) {
                                msg.remove(key);
                            }
                        }
                        msg.insert("usage".into(), zeroUsage());
                        let stopValid = matches!(
                            msg.get("stopReason").and_then(Value::as_str),
                            Some("stop" | "length" | "toolUse" | "aborted" | "error")
                        );
                        if !stopValid {
                            msg.insert("stopReason".into(), json!("stop"));
                        }
                        let content = msg.remove("content").unwrap_or(Value::Null);
                        let cleaned = sanitizeContent(content, ContentRole::Assistant);
                        let toolCallIds = cleaned
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|b| b["type"] == "toolCall")
                            .filter_map(|b| b["id"].as_str().map(str::to_owned))
                            .collect();
                        msg.insert("content".into(), cleaned);
                        Some(PreparedRow {
                            body,
                            editable: Some(EditableKind::Assistant),
                            toolCallIds,
                        })
                    }
                    "toolResult" => {
                        if !msg.get("toolCallId").is_some_and(validName)
                            || !msg.get("toolName").is_some_and(validName)
                        {
                            return None;
                        }
                        if msg.get("isError").is_none_or(|v| !v.is_boolean()) {
                            msg.insert("isError".into(), json!(false));
                        }
                        ensureTimestamp(msg, row);
                        msg.remove("usage");
                        if msg
                            .get("nestedCalls")
                            .is_some_and(|v| !validNestedCalls(v))
                        {
                            msg.remove("nestedCalls");
                        }
                        let content = msg.remove("content").unwrap_or(Value::Null);
                        msg.insert(
                            "content".into(),
                            sanitizeContent(content, ContentRole::ToolResult),
                        );
                        Some(PreparedRow {
                            body,
                            editable: Some(EditableKind::General),
                            toolCallIds: Vec::new(),
                        })
                    }
                    "custom" | "hookMessage" => {
                        if !msg.get("customType").is_some_and(validName)
                            || !msg.get("display").is_some_and(Value::is_boolean)
                        {
                            return None;
                        }
                        ensureTimestamp(msg, row);
                        let content = msg.remove("content").unwrap_or(Value::Null);
                        msg.insert(
                            "content".into(),
                            sanitizeContent(content, ContentRole::Custom),
                        );
                        Some(PreparedRow {
                            body,
                            editable: Some(EditableKind::General),
                            toolCallIds: Vec::new(),
                        })
                    }
                    _ => None,
                }
            }
            "custom_message" => {
                if !obj.get("customType").is_some_and(validName)
                    || !obj.get("display").is_some_and(Value::is_boolean)
                {
                    return None;
                }
                let content = obj.remove("content").unwrap_or(Value::Null);
                obj.insert(
                    "content".into(),
                    sanitizeContent(content, ContentRole::Custom),
                );
                Some(PreparedRow {
                    body,
                    editable: Some(EditableKind::General),
                    toolCallIds: Vec::new(),
                })
            }
            "custom" => {
                if !obj.get("customType").is_some_and(validName) {
                    return None;
                }
                let customType = obj.get("customType").and_then(Value::as_str)?.to_owned();
                match customType.as_str() {
                    "codaReasoning"
                    | "codaSubAgent"
                    | "codaSubAgentInfo"
                    | "codaRequestReceipt"
                    | "codaArchive"
                    | "codaTiming" => None,
                    "codaUserMessage" | "codaAttachments" | "codaRelay" | "codaDirectTalk"
                    | "codaLinkMessage" => {
                        let data = obj.get_mut("data").and_then(Value::as_object_mut)?;
                        let oldMsgId = data.get("messageId").and_then(Value::as_str)?;
                        let newMsgId = self.idMap.get(oldMsgId)?.clone();
                        data.insert("messageId".into(), json!(newMsgId));
                        Some(PreparedRow {
                            body,
                            editable: None,
                            toolCallIds: Vec::new(),
                        })
                    }
                    "codaStatusReply" | "codaStatusReplySource" => {
                        let data = obj.get_mut("data").and_then(Value::as_object_mut)?;
                        let oldSource = data.get("sourceMessageId").and_then(Value::as_str)?;
                        let newSource = self.idMap.get(oldSource)?.clone();
                        data.insert("sourceMessageId".into(), json!(newSource));
                        if customType == "codaStatusReply"
                            && let Some(oldReplyTo) = data
                                .get("replyTo")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                        {
                            if let Some(newReplyTo) = self.idMap.get(&oldReplyTo) {
                                data.insert("replyTo".into(), json!(newReplyTo));
                            } else {
                                data.remove("replyTo");
                            }
                        }
                        Some(PreparedRow {
                            body,
                            editable: None,
                            toolCallIds: Vec::new(),
                        })
                    }
                    "codaPermissionAnswer" => {
                        let callId = obj
                            .get("data")
                            .and_then(|d| d.get("toolCallId"))
                            .and_then(Value::as_str)?;
                        if !self.retainedToolCallIds.contains(callId) {
                            return None;
                        }
                        Some(PreparedRow {
                            body,
                            editable: None,
                            toolCallIds: Vec::new(),
                        })
                    }
                    "codaToolGroups" | "codaNotice" => Some(PreparedRow {
                        body,
                        editable: None,
                        toolCallIds: Vec::new(),
                    }),
                    "codaDeletedUser" | "codaDeletedEntry" if !trailing => Some(PreparedRow {
                        body,
                        editable: None,
                        toolCallIds: Vec::new(),
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn writePrepared(
        &mut self,
        entryIdx: Option<usize>,
        oldId: &str,
        prepared: PreparedRow,
        writeRow: &mut impl FnMut(Value) -> Result<String>,
    ) -> Result<()> {
        let newId = writeRow(prepared.body)?;
        if self.firstWrittenId.is_none() {
            self.firstWrittenId = Some(newId.clone());
        }
        if let Some(idx) = entryIdx {
            self.writtenAt.push((idx, newId.clone()));
        }
        self.idMap.insert(oldId.to_owned(), newId);
        if let Some(editableKind) = prepared.editable {
            self.editableOldIds.insert(oldId.to_owned(), editableKind);
        }
        self.retainedToolCallIds.extend(prepared.toolCallIds);
        self.writtenCount += 1;
        Ok(())
    }
}

/// 基于已定位的 `ForkRange` 按 F-D3 / F-D11 过滤、清洗并改写引用，经 `writeRow` 逐行写入分叉子会话。
/// `writeRow` 返回的任何错误（含 `EFBIG`）直接透传，不做截断。
pub fn buildForkSnapshotFromRange(
    range: &ForkRange<'_>,
    mut writeRow: impl FnMut(Value) -> Result<String>,
) -> Result<ForkSnapshot> {
    let mut state = SnapshotState::default();

    for (idx, row) in range.entries.iter().enumerate() {
        let Some(oldId) = row["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(prepared) = state.prepareRow(idx, row, &range.entries, range.lastCompaction, false) else {
            continue;
        };
        state.writePrepared(Some(idx), oldId, prepared, &mut writeRow)?;
    }

    for row in &range.trailingCustom {
        if row["type"] != "custom" {
            continue;
        }
        let Some(oldId) = row["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(prepared) = state.prepareRow(0, row, &range.entries, None, true) else {
            continue;
        };
        state.writePrepared(None, oldId, prepared, &mut writeRow)?;
    }

    Ok(ForkSnapshot {
        leafId: range.leafId.clone(),
        writtenCount: state.writtenCount,
        idMap: state.idMap,
    })
}

/// 按 F-D2 / F-D3 / F-D11 切片、过滤、清洗并改写引用，经 `writeRow` 逐行写入分叉子会话。
/// `writeRow` 返回的任何错误（含 `EFBIG`）直接透传，不做截断。
pub fn buildForkSnapshot(
    branch: &[&Value],
    toolCallId: &str,
    writeRow: impl FnMut(Value) -> Result<String>,
) -> Result<ForkSnapshot> {
    let range = locateForkRange(branch, toolCallId)?;
    buildForkSnapshotFromRange(&range, writeRow)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn userRow(id: &str, parentId: Option<&str>, text: &str) -> Value {
        json!({
            "id": id,
            "parentId": parentId,
            "timestamp": "2026-01-01T00:00:00.000Z",
            "type": "message",
            "message": {
                "role": "user",
                "content": text,
                "timestamp": 1700000000000i64
            }
        })
    }

    fn assistantTextRow(id: &str, parentId: Option<&str>, text: &str) -> Value {
        json!({
            "id": id,
            "parentId": parentId,
            "timestamp": "2026-01-01T00:00:01.000Z",
            "type": "message",
            "message": {
                "role": "assistant",
                "provider": "newApi",
                "model": "demo-model",
                "api": "openai-completions",
                "stopReason": "stop",
                "usage": zeroUsage(),
                "content": [{ "type": "text", "text": text }],
                "timestamp": 1700000001000i64
            }
        })
    }

    fn assistantToolRow(id: &str, parentId: Option<&str>, callId: &str) -> Value {
        json!({
            "id": id,
            "parentId": parentId,
            "timestamp": "2026-01-01T00:00:01.000Z",
            "type": "message",
            "message": {
                "role": "assistant",
                "provider": "newApi",
                "model": "demo-model",
                "api": "openai-completions",
                "stopReason": "toolUse",
                "usage": zeroUsage(),
                "content": [{
                    "type": "toolCall",
                    "id": callId,
                    "name": "read",
                    "arguments": { "path": "README.md" }
                }],
                "timestamp": 1700000001000i64
            }
        })
    }

    fn toolResultRow(id: &str, parentId: Option<&str>, callId: &str) -> Value {
        json!({
            "id": id,
            "parentId": parentId,
            "timestamp": "2026-01-01T00:00:02.000Z",
            "type": "message",
            "message": {
                "role": "toolResult",
                "toolCallId": callId,
                "toolName": "read",
                "isError": false,
                "content": [{ "type": "text", "text": "ok" }],
                "timestamp": 1700000002000i64
            }
        })
    }

    #[test]
    fn conversationForkIncludesFullMultiStepTurnAndExcludesLaterTurns() {
        let rows = [
            userRow("u1", None, "first"),
            assistantToolRow("a1", Some("u1"), "tc1"),
            toolResultRow("t1", Some("a1"), "tc1"),
            assistantTextRow("a2", Some("t1"), "done 1"),
            userRow("u2", Some("a2"), "second"),
            assistantTextRow("a3", Some("u2"), "done 2"),
        ];
        let branch: Vec<&Value> = rows.iter().collect();

        let byReply = locateConversationForkRange(&branch, ForkTarget::ReplyTo("u1"))
            .expect("fork by replyTo");
        assert_eq!(byReply.entries.len(), 4);
        assert_eq!(byReply.leafId.as_deref(), Some("a2"));

        let byEntry = locateConversationForkRange(&branch, ForkTarget::EntryId("a1"))
            .expect("fork by first assistant entryId");
        assert_eq!(byEntry.entries.len(), 4);
        assert_eq!(byEntry.leafId.as_deref(), Some("a2"));

        assert_eq!(
            locateConversationForkRange(&branch, ForkTarget::EntryId("u1")).unwrap_err(),
            KernelError("INVALID_FORK_TARGET")
        );
        assert_eq!(
            locateConversationForkRange(&branch, ForkTarget::ReplyTo("missing")).unwrap_err(),
            KernelError("INVALID_FORK_TARGET")
        );
    }

    #[test]
    fn conversationForkPreservesCompactionFirstKeptMapping() {
        let rows = [
            userRow("u1", None, "old"),
            assistantTextRow("a1", Some("u1"), "old reply"),
            userRow("u2", Some("a1"), "kept"),
            assistantTextRow("a2", Some("u2"), "kept reply"),
            json!({
                "id": "c1",
                "parentId": "a2",
                "timestamp": "2026-01-01T00:00:05.000Z",
                "type": "compaction",
                "summary": "summary text",
                "firstKeptEntryId": "u2",
                "tokensBefore": 1200
            }),
            userRow("u3", Some("c1"), "latest"),
            assistantTextRow("a3", Some("u3"), "latest reply"),
        ];
        let branch: Vec<&Value> = rows.iter().collect();
        let range =
            locateConversationForkRange(&branch, ForkTarget::ReplyTo("u3")).expect("fork range");
        assert_eq!(range.lastCompaction, Some(4));

        let mut written = Vec::new();
        let mut seq = 0usize;
        let snap = buildForkSnapshotFromRange(&range, |body| {
            seq += 1;
            let id = format!("new-{seq}");
            written.push((id.clone(), body));
            Ok(id)
        })
        .expect("build snapshot");

        let mappedU2 = snap.idMap.get("u2").expect("u2 mapped");
        let compactionRow = written
            .iter()
            .find(|(_, body)| body["type"] == "compaction")
            .expect("compaction retained");
        assert_eq!(compactionRow.1["firstKeptEntryId"].as_str(), Some(mappedU2.as_str()));
    }
}

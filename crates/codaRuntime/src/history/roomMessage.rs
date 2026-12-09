//! 统一 `RoomMessage` C3 v2 读写与投影适配层。
//!
//! 将无主持群聊的 `codaGroupMsg`、`codaGroupUser` 与 `codaGroupSummary` 持久化结构收口到单一模块，
//! 供历史投影（`history/work/messages.rs`）、消息删除（`history/work/delete.rs`）、列表摘要
//! （`history/work/mod.rs`、`desktop/reads/bots.rs`）、单聊 `readBotChat`（`registry/collab/messaging.rs`）
//! 与记忆切片（`memory/slice.rs`）五个既有消费链路共用。
#![allow(non_snake_case, non_upper_case_globals)]

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const customGroupMsg: &str = "codaGroupMsg";
pub const customGroupUser: &str = "codaGroupUser";
pub const customGroupSummary: &str = "codaGroupSummary";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RoomMsgKind {
    MemberAck,
    MemberMidReply,
    MemberReply,
    MemberInterrupt,
    MemberError,
    MemberAborted,
}

impl RoomMsgKind {
    pub fn isTerminal(self) -> bool {
        matches!(
            self,
            Self::MemberReply | Self::MemberError | Self::MemberAborted
        )
    }

    pub fn isVisibleAssistantContent(self) -> bool {
        matches!(
            self,
            Self::MemberAck | Self::MemberMidReply | Self::MemberReply
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSpeaker {
    pub file: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storeId: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomReplyTo {
    pub id: String,
    pub seq: u64,
    pub speakerName: String,
    pub preview: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batchSeqs: Option<Vec<u64>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomModelFallback {
    pub configuredModelId: String,
    pub effectiveModelId: String,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMsgValue {
    pub seq: u64,
    pub kind: RoomMsgKind,
    pub runId: String,
    pub segmentId: String,
    pub speaker: RoomSpeaker,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<RoomSpeaker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruptedBy: Option<RoomSpeaker>,
    pub replyTo: RoomReplyTo,
    #[serde(default)]
    pub mentions: Vec<String>,
    pub content: String,
    #[serde(default)]
    pub tainted: bool,
    pub cascadeRootId: String,
    #[serde(default)]
    pub cascadeDepth: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modelFallback: Option<RoomModelFallback>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomUserMeta {
    pub messageId: String,
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clientRequestId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub senderName: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer: Option<RoomTimerMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentions: Option<Vec<Value>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomTimerMeta {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub monitor: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSummaryRecord {
    pub upToSeq: u64,
    pub summary: String,
    pub updatedAt: String,
}

/// 构造 `History::appendHost` / `appendHostFast` 所需的 `codaGroupMsg` 自定义行主体。
/// `legacy::convertPiEntry` 会自动将 `data` 包装为 C3 v2 磁盘格式 `{"value": ...}`。
pub fn encodeGroupMsgRow(value: &RoomMsgValue) -> Value {
    json!({
        "type": "custom",
        "customType": customGroupMsg,
        "data": value,
    })
}

/// 构造 `codaGroupUser` 自定义行主体。
pub fn encodeGroupUserRow(meta: &RoomUserMeta) -> Value {
    json!({
        "type": "custom",
        "customType": customGroupUser,
        "data": meta,
    })
}

/// 构造 `codaGroupSummary` 滚动群纪要自定义行主体。
pub fn encodeGroupSummaryRow(record: &RoomSummaryRecord) -> Value {
    json!({
        "type": "custom",
        "customType": customGroupSummary,
        "data": record,
    })
}

/// 构造标准 `user` 消息行主体（由 `History::appendHostFast` 写入 C3 v2 `message` 行）。
pub fn encodeUserMessageRow(content: &str) -> Value {
    json!({
        "type": "message",
        "message": {
            "role": "user",
            "content": [{ "type": "text", "text": content }],
            "timestamp": chrono::Utc::now().timestamp_millis(),
        }
    })
}

fn customNameAndData(row: &Value) -> Option<(&str, &Value)> {
    if row.get("type").and_then(Value::as_str) != Some("custom") {
        return None;
    }
    let name = row
        .get("customType")
        .or_else(|| row.get("name"))
        .and_then(Value::as_str)?;
    let rawData = row.get("data")?;
    let unwrapped = rawData.get("value").unwrap_or(rawData);
    Some((name, unwrapped))
}

/// 从 C3 v2 或已还原的 Pi 行解析 `codaGroupMsg`。
pub fn parseGroupMsg(row: &Value) -> Option<(String, RoomMsgValue)> {
    let (name, data) = customNameAndData(row)?;
    if name != customGroupMsg {
        return None;
    }
    let id = row
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut parsed: RoomMsgValue = serde_json::from_value(data.clone()).ok()?;
    if parsed.at.is_none() {
        parsed.at = row
            .get("timestamp")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    Some((id, parsed))
}

/// 解析 `codaGroupUser` 行。
pub fn parseGroupUserMeta(row: &Value) -> Option<RoomUserMeta> {
    let (name, data) = customNameAndData(row)?;
    if name != customGroupUser {
        return None;
    }
    serde_json::from_value(data.clone()).ok()
}

/// 解析 `codaGroupSummary` 行。
pub fn parseGroupSummary(row: &Value) -> Option<RoomSummaryRecord> {
    let (name, data) = customNameAndData(row)?;
    if name != customGroupSummary {
        return None;
    }
    serde_json::from_value(data.clone()).ok()
}

/// 生成统一截断的消息预览文本（用于 `replyTo.preview` 与列表摘要）。
pub fn truncatePreview(text: &str, maxChars: usize) -> String {
    let normalized = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = normalized.chars();
    let head: String = chars.by_ref().take(maxChars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// 扫描一批群聊历史行，找出没有后续终态（`memberReply`/`memberError`/`memberAborted`）的遗留 `memberAck` 的 `runId` 集合（用于重启后标「已中断」）。
pub fn danglingAckRunIds(rows: &[Value]) -> HashSet<String> {
    let mut ackRuns = HashSet::new();
    let mut terminalRuns = HashSet::new();
    for row in rows {
        if let Some((_, msg)) = parseGroupMsg(row) {
            match msg.kind {
                RoomMsgKind::MemberAck => {
                    ackRuns.insert(msg.runId);
                }
                k if k.isTerminal() => {
                    terminalRuns.insert(msg.runId);
                }
                _ => {}
            }
        }
    }
    ackRuns.difference(&terminalRuns).cloned().collect()
}

/// 扫描一批群聊历史行，收集全部 `codaGroupUser` 元信息（按 `messageId` 索引）以及仍存活的消息 ID 集合。
pub fn collectRoomIndex(rows: &[Value]) -> (HashMap<String, RoomUserMeta>, HashSet<String>) {
    let mut userMetas = HashMap::new();
    let mut liveIds = HashSet::new();
    for row in rows {
        if let Some(id) = row.get("id").and_then(Value::as_str) {
            let kind = row.get("type").and_then(Value::as_str).unwrap_or("");
            let isUserRow = kind == "message"
                && row
                    .get("message")
                    .and_then(|m| m.get("role"))
                    .and_then(Value::as_str)
                    == Some("user");
            if isUserRow || parseGroupMsg(row).is_some() {
                liveIds.insert(id.to_owned());
            }
        }
        if let Some(meta) = parseGroupUserMeta(row) {
            userMetas.insert(meta.messageId.clone(), meta);
        }
    }
    (userMetas, liveIds)
}

/// 将 `codaGroupMsg` 投影为前端统一 `AgentMessage` 结构（供 `history/work/messages.rs` 与 `roomSync` 共用）。
pub fn projectGroupMsgForUi(
    entryId: &str,
    msg: &RoomMsgValue,
    liveIds: &HashSet<String>,
    danglingAckRuns: &HashSet<String>,
) -> Value {
    let mut replyTo = json!({
        "id": msg.replyTo.id,
        "seq": msg.replyTo.seq,
        "speakerName": msg.replyTo.speakerName,
        "preview": if liveIds.contains(&msg.replyTo.id) {
            msg.replyTo.preview.as_str()
        } else {
            ""
        },
    });
    if !liveIds.contains(&msg.replyTo.id) {
        replyTo["deleted"] = json!(true);
    }
    if let Some(batch) = &msg.replyTo.batchSeqs {
        replyTo["batchSeqs"] = json!(batch);
    }

    let mut out = json!({
        "id": entryId,
        "entryId": entryId,
        "role": "assistant",
        "content": msg.content,
        "replyTo": msg.replyTo.id,
        "groupMessage": {
            "seq": msg.seq,
            "kind": msg.kind,
            "runId": msg.runId,
            "segmentId": msg.segmentId,
            "replyTo": replyTo,
            "mentions": msg.mentions,
            "tainted": msg.tainted,
            "cascadeRootId": msg.cascadeRootId,
            "cascadeDepth": msg.cascadeDepth,
            "interrupted": msg.kind == RoomMsgKind::MemberAck && danglingAckRuns.contains(&msg.runId),
        },
        "memberSpeaker": {
            "file": msg.speaker.file,
            "name": msg.speaker.name,
        },
    });
    if let Some(at) = &msg.at {
        out["at"] = json!(at);
    }
    if let Some(target) = &msg.target {
        out["groupMessage"]["target"] = json!(target);
    }
    if let Some(by) = &msg.interruptedBy {
        out["groupMessage"]["interruptedBy"] = json!(by);
    }
    if let Some(fallback) = &msg.modelFallback {
        out["groupMessage"]["modelFallback"] = json!(fallback);
    }
    if let Some(tools) = &msg.tools
        && !tools.is_empty()
    {
        out["parts"] = json!(tools);
    }
    match msg.kind {
        RoomMsgKind::MemberError => {
            out["error"] = json!(msg.content);
        }
        RoomMsgKind::MemberAborted => {
            out["cancelled"] = json!(true);
        }
        _ => {}
    }
    out
}

/// 提取群聊最新一条可读预览文本（供 `desktop/reads/bots.rs` 与 `history/work/mod.rs` 共用）。
pub fn latestGroupPreview(rows: &[Value]) -> Option<String> {
    for row in rows.iter().rev() {
        if let Some((_, msg)) = parseGroupMsg(row)
            && msg.kind.isVisibleAssistantContent()
            && !msg.content.trim().is_empty()
        {
            return Some(format!(
                "{}：{}",
                msg.speaker.name,
                truncatePreview(&msg.content, 80)
            ));
        }
        if row.get("type").and_then(Value::as_str) == Some("message")
            && row
                .get("message")
                .and_then(|m| m.get("role"))
                .and_then(Value::as_str)
                == Some("user")
        {
            let text = extractUserRowText(row);
            if !text.trim().is_empty() {
                return Some(truncatePreview(&text, 80));
            }
        }
    }
    None
}

pub fn extractUserRowText(row: &Value) -> String {
    let Some(content) = row.get("message").and_then(|m| m.get("content")) else {
        return String::new();
    };
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    content
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| {
                    if b.get("type").and_then(Value::as_str) == Some("text") {
                        b.get("text").and_then(Value::as_str)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// 判断一组历史行是否包含新版 `codaGroupMsg` / `codaGroupUser` 记录。
pub fn hasRoomMessages(rows: &[Value]) -> bool {
    rows.iter()
        .any(|row| parseGroupMsg(row).is_some() || parseGroupUserMeta(row).is_some())
}

/// 提取群聊记录供 `memory/slice.rs` 旁路提取使用：过滤掉 `tainted == true` 与非正文错误项。
pub fn extractRoomMemoryLines(rows: &[Value], afterEntryId: Option<&str>) -> Vec<(String, String)> {
    let startIdx = match afterEntryId {
        Some(cursor) => rows
            .iter()
            .position(|r| r.get("id").and_then(Value::as_str) == Some(cursor))
            .map(|i| i + 1)
            .unwrap_or(0),
        None => 0,
    };
    let mut lines = Vec::new();
    for row in &rows[startIdx..] {
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if let Some((_, msg)) = parseGroupMsg(row) {
            if msg.tainted || !msg.kind.isVisibleAssistantContent() || msg.content.trim().is_empty()
            {
                continue;
            }
            lines.push((
                id,
                format!("[#{} {}]: {}", msg.seq, msg.speaker.name, msg.content.trim()),
            ));
        } else if row.get("type").and_then(Value::as_str) == Some("message")
            && row
                .get("message")
                .and_then(|m| m.get("role"))
                .and_then(Value::as_str)
                == Some("user")
        {
            let text = extractUserRowText(row);
            if !text.trim().is_empty() {
                lines.push((id, format!("[主人]: {}", text.trim())));
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampleMsg(seq: u64, kind: RoomMsgKind, content: &str, tainted: bool) -> RoomMsgValue {
        RoomMsgValue {
            seq,
            kind,
            runId: "run-1".into(),
            segmentId: format!("run-1:{seq}"),
            speaker: RoomSpeaker {
                file: "m1.jsonl".into(),
                name: "后端".into(),
                storeId: Some("cd-11111111-1111-1111-1111-111111111111".into()),
            },
            replyTo: RoomReplyTo {
                id: "u1".into(),
                seq: 1,
                speakerName: "主人".into(),
                preview: "看看接口".into(),
                batchSeqs: None,
            },
            content: content.into(),
            mentions: vec![],
            tainted,
            cascadeRootId: "u1".into(),
            cascadeDepth: 0,
            at: Some("2026-12-10T00:00:00.000Z".into()),
            tools: None,
            target: None,
            interruptedBy: None,
            modelFallback: None,
        }
    }

    #[test]
    fn roundTripAndMemoryTaintFilter() {
        let mut userRow = json!({
            "type": "message",
            "id": "u1",
            "message": { "role": "user", "content": [{ "type": "text", "text": "看看接口" }] }
        });
        let _ = &mut userRow;
        let mut cleanRow =
            encodeGroupMsgRow(&sampleMsg(2, RoomMsgKind::MemberReply, "接口正常", false));
        cleanRow["id"] = json!("m2");
        let mut taintedRow = encodeGroupMsgRow(&sampleMsg(
            3,
            RoomMsgKind::MemberReply,
            "含不可信外网内容",
            true,
        ));
        taintedRow["id"] = json!("m3");
        let mut ackRow = encodeGroupMsgRow(&sampleMsg(4, RoomMsgKind::MemberAck, "我去看下", false));
        ackRow["id"] = json!("m4");

        let rows = vec![userRow, cleanRow.clone(), taintedRow, ackRow];
        assert!(hasRoomMessages(&rows));

        let (entryId, parsed) = parseGroupMsg(&cleanRow).expect("parse group msg");
        assert_eq!(entryId, "m2");
        assert_eq!(parsed.seq, 2);
        assert_eq!(parsed.content, "接口正常");

        let liveIds: HashSet<String> = ["u1".to_owned(), "m2".to_owned()].into_iter().collect();
        let ui = projectGroupMsgForUi(&entryId, &parsed, &liveIds, &HashSet::new());
        assert_eq!(ui["groupMessage"]["replyTo"]["deleted"], Value::Null);
        assert_eq!(ui["groupMessage"]["seq"], json!(2));

        let deletedUi = projectGroupMsgForUi(&entryId, &parsed, &HashSet::new(), &HashSet::new());
        assert_eq!(deletedUi["groupMessage"]["replyTo"]["deleted"], json!(true));

        let mem = extractRoomMemoryLines(&rows, None);
        assert_eq!(mem.len(), 3);
        assert!(mem.iter().all(|(id, _)| id != "m3"));
        assert_eq!(latestGroupPreview(&rows).as_deref(), Some("后端：我去看下"));
    }
}

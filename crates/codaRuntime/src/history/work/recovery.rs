//! 只从已保存的原始意图、宿主开始行、原生回执和主人决议归约，不读模型投影或摘要。
use super::{Result, WorkHistory, array, isMessage, text};
use crate::history::{History, sha, uid};
use coda_kernel::KernelError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const conflict: KernelError = KernelError("TOOL_RECOVERY_CONFLICT");
const required: KernelError = KernelError("TOOL_RECOVERY_REQUIRED");
const start: &str = "codaToolStart";
const decision: &str = "codaToolDecision";
const moduleReceipt: &str = "codaModuleReceipt";

/// 只由驱动核对当前内核记录和实际许可后写入；参数保留在原始意图里。
pub(crate) fn toolStart(sessionId: &str, intentId: &str, callId: &str, name: &str) -> Value {
    json!({"type":"custom","customType":start,"data":{
        "sessionId":sessionId,"intentId":intentId,"callId":callId,"toolName":name
    }})
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Outcome {
    Applied,
    NotApplied,
    Unknown,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryDecision {
    sessionId: String,
    intentId: String,
    callId: String,
    revision: String,
    outcome: Outcome,
}

impl RecoveryDecision {
    fn row(&self) -> Value {
        json!({"type":"custom","customType":decision,"data":self})
    }
}

#[derive(Serialize)]
pub(crate) struct RecoveryItem {
    sessionId: String,
    intentId: String,
    callId: String,
    toolName: String,
    summary: String,
    revision: String,
}

/// 逆映射 pi 前单独保留原生来源。工具 details、模型内容和旧 pi 扩展均不能签发回执。
#[derive(Clone, Default)]
pub(super) struct Origins {
    intents: HashSet<String>,
    receipts: HashMap<String, String>,
    markers: HashSet<String>,
}

impl Origins {
    pub(super) fn fromCoda(entries: &[Value]) -> Self {
        let mut origins = Self::default();
        if !entries
            .iter()
            .any(|r| r["type"] == "custom" && r["name"] == start)
        {
            return origins;
        }
        for entry in entries {
            let id = text(entry, "id");
            let metadata = &entry["metadata"];
            if metadata.get("pi").is_some() {
                continue;
            }
            match text(entry, "type") {
                "message" if entry["role"] == "assistant" && metadata.is_null() => {
                    origins.intents.insert(id.to_owned());
                }
                "toolResult"
                    if matches!(
                        metadata["kernel"]["outcome"].as_str(),
                        Some("completed" | "notDispatched")
                    ) =>
                {
                    if let Some(intentId) = metadata["kernel"]["intentId"].as_str() {
                        origins.receipts.insert(id.to_owned(), intentId.to_owned());
                    }
                }
                "custom" if matches!(text(entry, "name"), start | decision | moduleReceipt) => {
                    origins.markers.insert(id.to_owned());
                }
                _ => {}
            }
        }
        origins
    }
}

/// 核实后仅比较原工具和完整参数，不依赖下一轮的调用 ID 或对象键顺序。
#[derive(Default)]
pub(crate) struct RecoveryGate(HashSet<[u8; 32]>);

fn fingerprint(name: &str, params: &Value) -> [u8; 32] {
    let mut value = json!([name, params]);
    value.sort_all_objects();
    sha(value.to_string().as_bytes())
}

impl RecoveryGate {
    pub(crate) fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    pub(crate) fn checkReplay(&self, name: &str, params: &Value) -> Result<()> {
        if !self.0.is_empty() && self.0.contains(&fingerprint(name, params)) {
            return Err(KernelError("TOOL_ALREADY_APPLIED"));
        }
        Ok(())
    }
}

struct Action<'a> {
    call: &'a Value,
    moduleDigest: Option<[u8; 32]>,
    receipt: Option<bool>,
    marker: Option<&'a Value>,
    outcome: Outcome,
}

impl WorkHistory {
    pub(in crate::history) fn appliedAfter(&self, rows: &[&Value]) -> bool {
        rows.iter().any(|row| {
            self.origins.markers.contains(text(row, "id"))
                && row["customType"] == decision
                && row["data"]["outcome"] == "applied"
        })
    }

    fn scan(&self, leaf: Option<&str>) -> Result<(Vec<RecoveryItem>, RecoveryGate)> {
        let mut pending = Vec::new();
        let mut gate = RecoveryGate::default();
        if self.origins.markers.is_empty() {
            return Ok((pending, gate));
        }
        let sessionId = text(&self.rows[0], "id");
        let mut calls: HashMap<(&str, &str), Action<'_>> = HashMap::new();
        let mut started = Vec::new();
        let mut batch = None;
        let mut user = None;
        for row in self.branch(leaf)? {
            let id = text(row, "id");
            let message = &row["message"];
            if isMessage(row, "toolResult") {
                // 原生行先于 pending 宿主行合并。只认同一批、同一意图下唯一的权威回执。
                if let Some(intent) = batch
                    && let Some(action) = calls.get_mut(&(intent, text(message, "toolCallId")))
                {
                    action.receipt = Some(
                        action.receipt.is_none()
                            && action.call["name"] == message["toolName"]
                            && self.origins.receipts.get(id).map(String::as_str) == Some(intent),
                    );
                }
            } else if row["type"] == "message" {
                if isMessage(row, "user") {
                    user = Some(id);
                }
                batch = self.origins.intents.contains(id).then_some(id);
                if batch.is_some() {
                    for call in array(&message["content"])
                        .iter()
                        .filter(|b| b["type"] == "toolCall")
                    {
                        let action = Action {
                            call,
                            moduleDigest: None,
                            receipt: None,
                            marker: None,
                            outcome: Outcome::Unknown,
                        };
                        calls
                            .entry((id, text(call, "id")))
                            .and_modify(|item| item.call = &Value::Null)
                            .or_insert(action);
                    }
                }
            } else if self.origins.markers.contains(id) {
                let data = &row["data"];
                let key = (text(data, "intentId"), text(data, "callId"));
                // 本机外核没有 codacli 的 assistant 工具意图。只认宿主在本次用户消息后写的
                // 开始记录，保留参数指纹，绝不将工具原文和外部结果回灌到模型历史。
                if row["customType"] == start
                    && let Some(digest) = data.get("moduleDigest")
                {
                    if data["sessionId"] != sessionId
                        || user != Some(key.0)
                        || key.1.is_empty()
                        || text(data, "toolName").is_empty()
                        || calls.contains_key(&key)
                    {
                        return Err(conflict);
                    }
                    calls.insert(
                        key,
                        Action {
                            call: data,
                            moduleDigest: Some(
                                serde_json::from_value(digest.clone()).map_err(|_| conflict)?,
                            ),
                            receipt: None,
                            marker: Some(row),
                            outcome: Outcome::Unknown,
                        },
                    );
                    started.push(key);
                    continue;
                }
                let action = calls.get_mut(&key).ok_or(conflict)?;
                if data["sessionId"] != sessionId || action.call.is_null() {
                    return Err(conflict);
                }
                if row["customType"] == moduleReceipt {
                    if action.moduleDigest.is_none()
                        || action.receipt.is_some()
                        || action.outcome != Outcome::Unknown
                    {
                        return Err(conflict);
                    }
                    action.receipt = Some(true);
                } else if row["customType"] == start {
                    if data["toolName"] != action.call["name"] || action.marker.is_some() {
                        return Err(conflict);
                    }
                    action.marker = Some(row);
                    started.push(key);
                } else {
                    let answer: RecoveryDecision =
                        serde_json::from_value(data.clone()).map_err(|_| conflict)?;
                    if action.marker.is_none()
                        || action.outcome != Outcome::Unknown
                        || action.receipt == Some(true)
                        || row["parentId"] != answer.revision
                    {
                        return Err(conflict);
                    }
                    action.outcome = answer.outcome;
                }
            }
        }
        for (intentId, callId) in started {
            let action = &calls[&(intentId, callId)];
            let name = text(
                action.call,
                if action.moduleDigest.is_some() {
                    "toolName"
                } else {
                    "name"
                },
            );
            let params = &action.call["arguments"];
            if action.outcome == Outcome::Applied {
                gate.0.insert(
                    action
                        .moduleDigest
                        .unwrap_or_else(|| fingerprint(name, params)),
                );
            } else if action.outcome == Outcome::Unknown && action.receipt != Some(true) {
                let marker = action.marker.ok_or(conflict)?;
                let time = text(marker, "timestamp");
                let count = params.as_object().map_or_else(
                    || action.call["parameterCount"].as_u64().unwrap_or_default() as usize,
                    |params| params.len(),
                );
                pending.push(RecoveryItem {
                    sessionId: sessionId.into(),
                    intentId: intentId.into(),
                    callId: callId.into(),
                    toolName: name.into(),
                    summary: format!("{time} 发起，共 {count} 项参数，内容已隐藏"),
                    revision: leaf.ok_or(conflict)?.into(),
                });
            }
        }
        Ok((pending, gate))
    }

    pub(crate) fn recovery(&self, leaf: Option<&str>) -> Result<Vec<RecoveryItem>> {
        Ok(self.scan(leaf)?.0)
    }

    pub(crate) fn recoveryGate(&self, leaf: Option<&str>) -> Result<RecoveryGate> {
        let (pending, gate) = self.scan(leaf)?;
        if !pending.is_empty() {
            return Err(required);
        }
        Ok(gate)
    }
}

impl History {
    #[cfg(feature = "harness")]
    pub(crate) fn beginModule(
        &mut self,
        user: &str,
        call: &str,
        name: &str,
        params: &Value,
    ) -> Result<()> {
        let mut row = toolStart(self.id(), user, call, name);
        row["data"]["moduleDigest"] = json!(fingerprint(name, params));
        row["data"]["parameterCount"] = json!(params.as_object().map_or(0, serde_json::Map::len));
        self.appendHost(row)?;
        Ok(())
    }
    #[cfg(feature = "harness")]
    pub(crate) fn finishModule(&mut self, user: &str, call: &str) -> Result<()> {
        self.appendHost(json!({"type":"custom","customType":moduleReceipt,"data":{
            "sessionId":self.id(),"intentId":user,"callId":call
        }}))?;
        Ok(())
    }

    /// 复用真实的 C3 编码。notApplied 最长，当前叶会同时写入 parentId 与 revision。
    pub(in crate::history) fn finalDecisionSize(
        &self,
        intentId: &str,
        callId: &str,
        parent: &str,
    ) -> Result<usize> {
        let answer = RecoveryDecision {
            sessionId: self.id().to_owned(),
            intentId: intentId.to_owned(),
            callId: callId.to_owned(),
            revision: parent.to_owned(),
            outcome: Outcome::NotApplied,
        };
        Ok(self
            .hostEntry(answer.row(), Some(parent))?
            .to_string()
            .len()
            + 1)
    }

    fn pendingDecisionSize(&self, items: &[RecoveryItem]) -> Result<usize> {
        // 宿主追加后的新叶及后续决议行均由 uid() 分配，旧会话和调用 ID 按实值转义。
        let parent = uid();
        items.iter().try_fold(0usize, |total, item| {
            Ok(total.saturating_add(self.finalDecisionSize(
                &item.intentId,
                &item.callId,
                &parent,
            )?))
        })
    }

    pub(in crate::history) fn fitsDecisions(
        &self,
        available: usize,
        remaining: Option<usize>,
    ) -> Result<bool> {
        if let Some(bytes) = remaining {
            return Ok(bytes <= available);
        }
        // 一次串行派发最多遗留一项。五处 ID 每 UTF-16 单元至多转义为六字节，
        // 其余固定字段、时间戳、新行 UUID 和换行不足 512 字节。只在临界处重扫已提交分支。
        const upperBound: usize = 5 * 1024 * 6 + 512;
        if available >= upperBound || self.disk.is_none() {
            return Ok(true);
        }
        let pending = self.work()?.recovery(self.leaf())?;
        Ok(self.pendingDecisionSize(&pending)? <= available)
    }

    pub(crate) fn requireResolved(&self) -> Result<()> {
        self.work()?.recoveryGate(self.leaf())?;
        Ok(())
    }

    /// 当前叶同时标识版本与分支。持 Owner 重扫后经原档 SHA-256 CAS 追加，重复确认不改写旧决议。
    pub(crate) fn resolveTool(&mut self, answer: &RecoveryDecision) -> Result<String> {
        let work = self.work()?;
        if work.parentSession().is_some() || self.leaf() != work.lastLeaf() {
            return Err(conflict);
        }
        let mut pending = work.recovery(self.leaf())?;
        let index = pending
            .iter()
            .position(|item| {
                item.sessionId == answer.sessionId
                    && item.intentId == answer.intentId
                    && item.callId == answer.callId
                    && item.revision == answer.revision
            })
            .ok_or(conflict)?;
        if answer.outcome != Outcome::Unknown {
            pending.swap_remove(index);
        }
        let remaining = self.pendingDecisionSize(&pending)?;
        let row = self.hostEntry(answer.row(), self.leaf())?;
        self.appendLineInner(&row.to_string(), self.reserved(), true, Some(remaining))
    }
}

use super::{Result, invalid};
use coda_kernel::{KernelError, SessionFile};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use std::collections::{HashMap, HashSet};

pub enum DeleteTarget<'a> {
    EntryIds(&'a [String]),
    ReplyTo(&'a str),
}

// 仅提取索引，其他分支及任意深度的审计字段不参与反序列化或重新编码。
#[derive(Deserialize)]
struct Entry<'a> {
    id: String,
    parentId: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    role: Option<String>,
    name: Option<String>,
    targetId: Option<String>,
    fromId: Option<String>,
    callId: Option<String>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(borrow)]
    data: Option<&'a RawValue>,
}
impl Entry<'_> {
    fn custom(&self, name: &str) -> bool {
        self.kind == "custom" && self.name.as_deref() == Some(name)
    }
    fn message(&self, role: &str) -> bool {
        self.kind == "message" && self.role.as_deref() == Some(role)
    }
    fn user(&self) -> bool {
        self.message("user") || self.custom("codaDeletedUser")
    }
    fn reply(&self) -> bool {
        self.message("assistant")
            || self.custom("codaStatusReply")
            || self.custom("codaGroupDirect")
            || self.custom("codaGroupMsg")
    }
    fn groupReplyToId(&self) -> Option<String> {
        if !self.custom("codaGroupMsg") {
            return None;
        }
        let dataVal: serde_json::Value = serde_json::from_str(self.data?.get()).ok()?;
        let inner = dataVal.get("value").unwrap_or(&dataVal);
        inner
            .pointer("/replyTo/id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }
    fn link(&self, key: &str) -> Option<String> {
        let wrapper: HashMap<String, &RawValue> = serde_json::from_str(self.data?.get()).ok()?;
        let fields: HashMap<String, &RawValue> =
            serde_json::from_str(wrapper.get("value")?.get()).ok()?;
        serde_json::from_str(fields.get(key)?.get()).ok()
    }
}

// callId 只在所属祖先链标识调用。沿树深度优先遍历，离开子树就恢复父链的调用状态。
fn linkedToolRows<'a>(entries: &'a [Entry], targets: &HashSet<&str>) -> Result<HashSet<&'a str>> {
    let mut linked = HashSet::new();
    if !entries
        .iter()
        .any(|r| r.message("assistant") && targets.contains(r.id.as_str()))
    {
        return Ok(linked);
    }
    let root = entries.len();
    let mut children = vec![Vec::new(); root + 1];
    let mut positions = HashMap::new();
    for (i, r) in entries.iter().enumerate() {
        let parent = match r.parentId.as_deref() {
            Some(id) => *positions.get(id).ok_or(invalid)?,
            None => root,
        };
        children[parent].push(i);
        positions.insert(r.id.as_str(), i);
    }

    #[derive(Deserialize)]
    struct Block {
        #[serde(rename = "type")]
        kind: String,
        callId: Option<String>,
    }
    enum Visit {
        Enter(usize),
        Restore(Vec<(String, bool)>),
    }
    let mut deletedCalls = HashSet::new();
    let mut stack: Vec<_> = children[root].iter().copied().map(Visit::Enter).collect();
    while let Some(visit) = stack.pop() {
        let i = match visit {
            Visit::Enter(i) => i,
            Visit::Restore(changes) => {
                for (id, wasDeleted) in changes {
                    if wasDeleted {
                        deletedCalls.insert(id);
                    } else {
                        deletedCalls.remove(&id);
                    }
                }
                continue;
            }
        };
        let row = &entries[i];
        if row.message("assistant") {
            let deleted = targets.contains(row.id.as_str());
            let mut changes = Vec::new();
            let blocks: Vec<Block> =
                serde_json::from_str(row.content.ok_or(invalid)?.get()).map_err(|_| invalid)?;
            for call in blocks
                .into_iter()
                .filter(|b| b.kind == "toolCall")
                .filter_map(|b| b.callId)
            {
                let changed = if deleted {
                    deletedCalls.insert(call.clone())
                } else {
                    deletedCalls.remove(&call)
                };
                if changed {
                    changes.push((call, !deleted));
                }
            }
            if !changes.is_empty() {
                stack.push(Visit::Restore(changes));
            }
        } else if row.kind == "toolResult"
            && row
                .callId
                .as_ref()
                .is_some_and(|id| deletedCalls.contains(id))
            || row.custom("codaPermissionAnswer")
                && row
                    .link("toolCallId")
                    .is_some_and(|id| deletedCalls.contains(&id))
        {
            linked.insert(row.id.as_str());
        }
        stack.extend(children[i].iter().copied().map(Visit::Enter));
    }
    Ok(linked)
}

/// 传入持锁读取的可写树；返回完整新快照，调用方在同一锁内比较原始 SHA 并原子替换。
/// 只在选定分支定位目标，跨分支关联按全文件顺序清除。无回复可删时返回 None。
pub fn deleteMessages(
    tree: &SessionFile,
    leaf: Option<&str>,
    target: DeleteTarget<'_>,
    timestamp: &str,
) -> Result<Option<Vec<u8>>> {
    if tree.version() != 2 {
        return Err(KernelError("HISTORY_READONLY"));
    }
    let entries = tree
        .entries()
        .map(|line| serde_json::from_str::<Entry>(line).map_err(|_| invalid))
        .collect::<Result<Vec<_>>>()?;
    // C3 已保证父节点排在子节点之前。按父 ID 倒序追溯，空叶自然得到空分支。
    let mut branch = Vec::new();
    let mut next = leaf;
    for row in entries.iter().rev() {
        let Some(id) = next else { break };
        if row.id == id {
            branch.push(row);
            next = row.parentId.as_deref();
        }
    }
    if next.is_some() {
        return Err(KernelError("UNKNOWN_LEAF"));
    }
    branch.reverse();
    let bad = KernelError("INVALID_DELETE_TARGET");
    let targets = match target {
        DeleteTarget::EntryIds(ids) => {
            if ids.is_empty() || ids.len() > 1000 {
                return Err(bad);
            }
            let ids: HashSet<_> = ids.iter().map(String::as_str).collect();
            let targets: Vec<_> = branch
                .iter()
                .copied()
                .filter(|r| ids.contains(r.id.as_str()))
                .collect();
            if targets.len() != ids.len()
                || targets
                    .iter()
                    .any(|r| !r.message("user") && !r.reply() && !r.custom("codaSyncDisplay"))
            {
                return Err(bad);
            }
            targets
        }
        DeleteTarget::ReplyTo(id) => {
            // 新版群聊消息按 `replyTo.id` 跨并发顺序匹配全部对应回复；兼容旧线性单聊按相邻区间删除。
            let groupMatches: Vec<_> = branch
                .iter()
                .copied()
                .filter(|r| r.groupReplyToId().as_deref() == Some(id))
                .collect();
            if !groupMatches.is_empty() {
                groupMatches
            } else {
                let i = branch
                    .iter()
                    .position(|r| r.id == id && r.user())
                    .ok_or(bad)?;
                branch[i + 1..]
                    .iter()
                    .copied()
                    .take_while(|r| !r.user())
                    .filter(|r| r.reply())
                    .collect()
            }
        }
    };
    if targets.is_empty() {
        return Ok(None);
    }
    let mut removed: HashSet<&str> = targets.iter().map(|r| r.id.as_str()).collect();
    let toolRows = linkedToolRows(&entries, &removed)?;
    let mut affected = removed.clone();
    let mut timed = HashSet::new();
    for r in &entries {
        let id = r.id.as_str();
        let parent = r.parentId.as_deref();
        if parent.is_some_and(|p| affected.contains(p))
            || r.kind == "branchSummary"
                && r.fromId.as_deref().is_some_and(|v| affected.contains(v))
        {
            affected.insert(id);
        }
        let timingChanged =
            !r.user() && (removed.contains(id) || parent.is_some_and(|p| timed.contains(p)));
        if timingChanged {
            timed.insert(id);
        }
        let linked = match r.kind.as_str() {
            "toolResult" => toolRows.contains(id),
            "compaction" | "branchSummary" => affected.contains(id),
            "label" | "contextEdit" => r.targetId.as_deref().is_some_and(|v| removed.contains(v)),
            "custom" => match r.name.as_deref() {
                Some(
                    "codaAttachments" | "codaUserMessage" | "codaRelay" | "codaDirectTalk"
                    | "codaLinkMessage" | "codaRequestReceipt" | "codaGoalRound" | "codaGroupUser"
                    | "codaSyncOrigin",
                ) => r
                    .link("messageId")
                    .is_some_and(|v| removed.contains(v.as_str())),
                Some("codaPermissionAnswer") => toolRows.contains(id),
                Some("codaToolStart" | "codaToolDecision" | "codaModuleReceipt") => r
                    .link("intentId")
                    .is_some_and(|intent| removed.contains(intent.as_str())),
                Some("codaTiming") => timingChanged,
                _ => false,
            },
            _ => false,
        };
        if linked {
            removed.insert(id);
        }
    }
    let mut result = Vec::new();
    result.extend_from_slice(tree.header().as_bytes());
    result.push(b'\n');
    for (r, line) in entries.iter().zip(tree.entries()) {
        if removed.contains(r.id.as_str()) {
            let name = if r.user() {
                "codaDeletedUser"
            } else {
                "codaDeletedEntry"
            };
            serde_json::to_writer(&mut result,&json!({"id":r.id,"type":"custom","name":name,"parentId":r.parentId,"timestamp":timestamp})).map_err(|_| invalid)?;
        } else {
            result.extend_from_slice(line.as_bytes());
        }
        result.push(b'\n');
    }
    SessionFile::read(result.as_slice()).map_err(|_| invalid)?;
    Ok(Some(result))
}

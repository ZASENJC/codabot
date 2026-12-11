//! 会话权威操作日志、来源标记、事务合并与撤销/重做栈。
//!
//! 撤销/重做以 Rust 宿主持有的操作日志为准：
//! - 同一非空 `transaction` 且同一来源的连续提交合并为一个撤销步；
//! - Agent 每次工具调用作为一个独立事务，主人可一键撤销；
//! - 挂起恢复或子进程崩溃恢复时，基于会话快照按 `activeOps()` 重放，保证状态完全一致。

use crate::{ooxml::DocPropsPatch, session::events::EventOrigin};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::Value;

/// 外部请求提交的单条文档操作（与 `POST /api/docs/patch` 同构）。
///
/// 保持扁平 JSON 形态：
/// - `{"op":"setDocProps", ...}`
/// - `{"op":"undo"}` / `{"op":"redo"}`
/// - `{"op":"word.*", ...}` / `{"op":"excel.*", ...}` / `{"op":"pdf.*", ...}`
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocOp {
    SetDocProps(DocPropsPatch),
    Undo,
    Redo,
    Custom(Value),
}

impl Serialize for DocOp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::SetDocProps(patch) => {
                let mut val = serde_json::to_value(patch).map_err(serde::ser::Error::custom)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("op".to_owned(), Value::String("setDocProps".to_owned()));
                }
                val.serialize(serializer)
            }
            Self::Undo => serde_json::json!({ "op": "undo" }).serialize(serializer),
            Self::Redo => serde_json::json!({ "op": "redo" }).serialize(serializer),
            Self::Custom(v) => v.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for DocOp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let val = Value::deserialize(deserializer)?;
        let opName = val
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| de::Error::missing_field("op"))?;
        match opName {
            "setDocProps" => {
                let patch: DocPropsPatch =
                    serde_json::from_value(val).map_err(de::Error::custom)?;
                Ok(Self::SetDocProps(patch))
            }
            "undo" => Ok(Self::Undo),
            "redo" => Ok(Self::Redo),
            name if name.starts_with("word.")
                || name.starts_with("excel.")
                || name.starts_with("pdf.")
                || name.starts_with("ppt.") =>
            {
                Ok(Self::Custom(val))
            }
            other => Err(de::Error::custom(format!("未知文档编辑操作：{other}"))),
        }
    }
}

/// 已提交并可重放的数据变更操作（不含控制性的 `Undo`/`Redo`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommittedOp {
    SetDocProps(DocPropsPatch),
    Custom(Value),
}

impl Serialize for CommittedOp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::SetDocProps(patch) => {
                let mut val = serde_json::to_value(patch).map_err(serde::ser::Error::custom)?;
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("op".to_owned(), Value::String("setDocProps".to_owned()));
                }
                val.serialize(serializer)
            }
            Self::Custom(v) => v.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for CommittedOp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let val = Value::deserialize(deserializer)?;
        let opName = val
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| de::Error::missing_field("op"))?;
        match opName {
            "setDocProps" => {
                let patch: DocPropsPatch =
                    serde_json::from_value(val).map_err(de::Error::custom)?;
                Ok(Self::SetDocProps(patch))
            }
            name if name.starts_with("word.")
                || name.starts_with("excel.")
                || name.starts_with("pdf.")
                || name.starts_with("ppt.") =>
            {
                Ok(Self::Custom(val))
            }
            other => Err(de::Error::custom(format!("未知可重放文档操作：{other}"))),
        }
    }
}

impl CommittedOp {
    /// 生成用于「同一操作连续两次崩溃丢弃」判定的稳定指纹。
    pub fn fingerprint(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// 操作来源详情（写入操作日志与 `changed` 事件）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OpOrigin {
    Human,
    Agent { toolCallId: String },
}

impl OpOrigin {
    pub fn eventOrigin(&self) -> EventOrigin {
        match self {
            Self::Human => EventOrigin::Human,
            Self::Agent { .. } => EventOrigin::Agent,
        }
    }

    pub fn toolCallId(&self) -> Option<String> {
        match self {
            Self::Human => None,
            Self::Agent { toolCallId } => Some(toolCallId.clone()),
        }
    }
}

/// 单个撤销/重做事务单元。
#[derive(Debug, Clone)]
pub struct OpLogEntry {
    pub transaction: Option<String>,
    pub origin: OpOrigin,
    pub ops: Vec<CommittedOp>,
}

/// 单个会话的内存操作日志与撤销/重做指针。
#[derive(Debug, Default, Clone)]
pub struct DocOpLog {
    entries: Vec<OpLogEntry>,
    /// 当前已生效的事务数（`0..=entries.len()`）。
    cursor: usize,
    /// 上一次保存时的指针位置；保存成功后会清空已保存段并重置为 `Some(0)`。
    savedCursor: Option<usize>,
}

impl DocOpLog {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            cursor: 0,
            savedCursor: Some(0),
        }
    }

    /// 记录一批已成功应用的编辑操作；若与前一条事务同 `transaction` 且同来源则合并为一步。
    pub fn pushBatch(
        &mut self,
        transaction: Option<&str>,
        origin: OpOrigin,
        ops: Vec<CommittedOp>,
    ) {
        if ops.is_empty() {
            return;
        }
        // 新编辑截断 redo 尾部
        if self.cursor < self.entries.len() {
            self.entries.truncate(self.cursor);
        }
        if let Some(saved) = self.savedCursor
            && saved > self.cursor
        {
            self.savedCursor = None;
        }

        let txKey = transaction.map(str::trim).filter(|s| !s.is_empty());
        if let Some(tx) = txKey
            && self.cursor > 0
            && let Some(prev) = self.entries.get_mut(self.cursor - 1)
            && prev.transaction.as_deref() == Some(tx)
            && prev.origin == origin
        {
            prev.ops.extend(ops);
            return;
        }

        self.entries.push(OpLogEntry {
            transaction: txKey.map(str::to_owned),
            origin,
            ops,
        });
        self.cursor = self.entries.len();
    }

    pub fn canUndo(&self) -> bool {
        self.cursor > 0
    }

    pub fn canRedo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    /// 是否有尚未落盘的改动。
    pub fn isDirty(&self) -> bool {
        self.savedCursor != Some(self.cursor)
    }

    /// 预览撤销后的生效操作列表（不修改指针，待子进程重放成功后提交）。
    pub fn previewUndoOps(&self) -> Option<Vec<CommittedOp>> {
        if self.cursor == 0 {
            return None;
        }
        Some(self.flattenRange(self.cursor - 1))
    }

    pub fn commitUndo(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.cursor -= 1;
        true
    }

    /// 预览重做后的生效操作列表（不修改指针，待子进程重放成功后提交）。
    pub fn previewRedoOps(&self) -> Option<Vec<CommittedOp>> {
        if self.cursor >= self.entries.len() {
            return None;
        }
        Some(self.flattenRange(self.cursor + 1))
    }

    pub fn commitRedo(&mut self) -> bool {
        if self.cursor >= self.entries.len() {
            return false;
        }
        self.cursor += 1;
        true
    }

    /// 返回当前生效区间 `[0..cursor]` 展平后的重放操作序列。
    pub fn activeOps(&self) -> Vec<CommittedOp> {
        self.flattenRange(self.cursor)
    }

    /// 保存成功后清空已保存的日志段（此时会话快照已更新为新保存版本）。
    pub fn clearAfterSave(&mut self) {
        self.entries.clear();
        self.cursor = 0;
        self.savedCursor = Some(0);
    }

    fn flattenRange(&self, count: usize) -> Vec<CommittedOp> {
        let mut out = Vec::new();
        for entry in self.entries.iter().take(count) {
            out.extend(entry.ops.iter().cloned());
        }
        out
    }
}

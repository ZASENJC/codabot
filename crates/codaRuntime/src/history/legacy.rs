//! 旧 pi 的升级、无损映射与回放预检。文件锁、原件备份和 CAS 由持久化调用方负责。
#![allow(non_snake_case, non_upper_case_globals)]

mod mapping;
mod raw;
mod replay;
mod restore;

use super::work::WorkHistory;
use coda_kernel::{KernelError, SessionFile};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use std::collections::{HashMap, HashSet};

type Result<T> = std::result::Result<T, KernelError>;
const invalid: KernelError = KernelError("invalid_format");
const denied: KernelError = KernelError("WORKSPACE_DENIED");

pub(super) struct LegacyView {
    pub(super) tree: Option<SessionFile>,
    pub(super) rows: Vec<Value>,
    pub(super) reason: Option<String>,
    /// 转换真正落盘时，以该后缀独占保存传给 inspect 的原始字节。
    pub(super) backupSuffix: Option<&'static str>,
}

pub(super) fn strictValue(line: &str) -> Result<Value> {
    let value = raw::parse(line, true)?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(invalid)
    }
}
/// 宿主展示用的任意 JSON 值，包括字符串、数组和显式 null。
pub(super) fn viewValue(s: &str) -> Result<Value> {
    raw::parse(s, false)
}

pub(super) use raw::auditValue as indexedValue;

pub(super) fn auditEntry(entry: &Value) -> Result<()> {
    replay::entry(entry)
}

pub(super) fn entryIds(entry: &Value) -> Result<()> {
    replay::entryIds(entry)
}

pub(super) fn convertPiEntry(entry: &Value) -> Result<Value> {
    let mapped = mapping::entry(entry.clone())?;
    replay::entryIds(&mapped)?;
    Ok(mapped)
}
pub(super) fn restorePiEntry(entry: &Value) -> Result<Value> {
    restore::entry(entry)
}
pub(super) fn restorePiHeader(header: &Value) -> Value {
    restore::header(header)
}

// 身份字段单独解码，serde 遇到重复字段会拒绝。先验证归属，再允许返回任何只读正文。
#[derive(Deserialize)]
struct Identity<'a> {
    #[serde(rename = "type")]
    kind: String,
    #[serde(borrow)]
    format: Option<&'a RawValue>,
    workspace: Option<String>,
    cwd: Option<String>,
}
fn identity(line: &str, workspace: &str) -> Result<bool> {
    let id: Identity =
        serde_json::from_str(line).map_err(|_| KernelError("INVALID_SESSION_FILE"))?;
    if id.kind != "session" {
        return Err(KernelError("INVALID_SESSION_FILE"));
    }
    let coda = id.format.is_some_and(|value| {
        serde_json::from_str::<String>(value.get()).is_ok_and(|s| s == "codaSession")
    });
    let owner = if coda {
        id.workspace.as_deref()
    } else {
        id.cwd.as_deref()
    };
    if owner != Some(workspace) {
        return Err(denied);
    }
    Ok(coda)
}

struct Failure {
    error: KernelError,
    line: Option<usize>,
}
impl Failure {
    fn at(line: usize, error: KernelError) -> Self {
        Self {
            line: Some(line),
            error,
        }
    }
    fn reason(&self) -> String {
        let message = match self.error.0 {
            "UNSUPPORTED_SYSTEM_HISTORY" => "旧会话的系统提示分段或工具声明格式无法完整回放",
            "UNSUPPORTED_HOST_PROJECTION" => "旧会话含有无法回放的用户图片附件记录",
            "UNSUPPORTED_IMAGE_REFERENCE" => "旧会话含有当前内核无法回放的图片引用",
            "unsupported_assistant_state" => "旧助手消息的结束状态无法回放",
            "unsupported_session_version" => "当前内核不支持写入此版本的会话",
            "unsupported_pi_header" => "旧会话的版本或文件头无法无损转换",
            "unsupported_pi_entry" => "旧会话含有无法转换的条目类型",
            "unsupported_pi_role" => "旧会话含有无法回放的消息角色",
            "unsupported_pi_block" => "旧消息含有无法回放的内容块类型",
            "conflicting_v1_ids" => "旧会话的条目标识与线性格式冲突",
            "invalid_v1_compaction" => "旧会话的压缩保留位置无效",
            "invalid_compaction_ancestor" => "压缩记录引用的保留位置不在祖先分支上",
            "invalid_context_edit_target" => "上下文编辑引用的目标无效",
            "unknown_reference" => "条目引用了不存在的历史记录",
            "duplicate_id" => "会话中的条目标识重复",
            "duplicate_key" => "会话数据含有重复的 JSON 字段",
            "lossy_number" => "会话中的数值无法精确转换",
            "lossy_projection" => "转换结果无法还原为原始记录",
            "missing_final_newline" => "会话末行缺少结束换行符",
            "missing_header" => "会话缺少文件头",
            "resource_limit" => "会话结构超出可处理范围",
            "invalid_utf8" => "会话含有无效的 UTF-8 编码",
            "C3_INVALID_JSON" => "会话含有无效的 JSON 数据",
            "C3_INVALID_CONTENT" => "会话正文含有无效的 Unicode 字符",
            "C3_INVALID_IDENTIFIER" => "会话标识含有无效的 Unicode 字符",
            _ => "会话记录的结构不符合可无损转换的格式",
        };
        match self.line {
            Some(line) => format!("第 {line} 行，{message}"),
            None => message.into(),
        }
    }
}
impl From<KernelError> for Failure {
    fn from(error: KernelError) -> Self {
        Self { error, line: None }
    }
}
impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        let message = error.to_string();
        let (line, code) = message
            .strip_prefix("line ")
            .and_then(|s| s.split_once(": "))
            .unwrap_or(("", ""));
        let code = match code {
            "duplicate id" => "duplicate_id",
            "unknown entry reference" => "unknown_reference",
            "kept entry is not an ancestor" => "invalid_compaction_ancestor",
            "missing final newline" => "missing_final_newline",
            "missing header" => "missing_header",
            "invalid UTF-8" => "invalid_utf8",
            "C3_INVALID_JSON" => "C3_INVALID_JSON",
            "C3_INVALID_IDENTIFIER" => "C3_INVALID_IDENTIFIER",
            "C3_INVALID_CONTENT" => "C3_INVALID_CONTENT",
            _ => "invalid_format",
        };
        Self {
            line: line.parse().ok(),
            error: KernelError(code),
        }
    }
}

fn piVersion(header: &Value) -> Option<f64> {
    if header["type"] != "session" || header.get("format").is_some() {
        return None;
    }
    header.get("version").map(Value::as_f64).unwrap_or(Some(1.))
}

fn upgrade(
    mut row: Value,
    version: Option<f64>,
    headerId: &Value,
    index: usize,
    strict: bool,
) -> Result<Value> {
    if !matches!(version, Some(1. | 2.)) {
        return Ok(row);
    }
    if index == 0 {
        row["version"] = json!(3);
        return Ok(row);
    }
    if !row.is_object() || row["type"] == "session" {
        return if strict { Err(invalid) } else { Ok(json!({})) };
    }
    if !strict && row["type"] == "message" && row["message"]["role"] == "hookMessage" {
        row["message"]["role"] = json!("custom");
    }
    if version == Some(2.) {
        return Ok(row);
    }
    if strict && (row.get("id").is_some() || row.get("parentId").is_some()) {
        return Err(KernelError("conflicting_v1_ids"));
    }
    let id = |i| {
        let uid = format!("v1-{i}");
        if headerId.as_str() == Some(&uid) {
            format!("{uid}-entry")
        } else {
            uid
        }
    };
    row["id"] = json!(id(index));
    row["parentId"] = if index == 1 {
        Value::Null
    } else {
        json!(id(index - 1))
    };
    if row["type"] == "compaction" {
        let kept = row["firstKeptEntryIndex"]
            .as_f64()
            .filter(|n| n.fract() == 0. && *n >= 1. && *n <= index as f64);
        match kept {
            Some(i) if row.get("firstKeptEntryId").is_none() => {
                row["firstKeptEntryId"] = json!(id(i as usize));
                row.as_object_mut()
                    .ok_or(invalid)?
                    .remove("firstKeptEntryIndex");
            }
            _ if strict => return Err(KernelError("invalid_v1_compaction")),
            _ => (),
        }
    }
    Ok(row)
}

// 只读 pi 容忍坏行，仅向宿主交付父节点先出现、ID 唯一的分支。
fn visiblePi(source: &[u8]) -> Vec<Value> {
    let text = String::from_utf8_lossy(source);
    let mut lines = text.trim_start_matches('\u{feff}').split('\n');
    // 只用已核验归属的物理首行；残缺或拼接的文件不能借用后续会话头。
    let Some(header) = lines
        .next()
        .and_then(|line| raw::parse(line, false).ok())
        .filter(|h| h["type"] == "session")
    else {
        return vec![];
    };
    let version = piVersion(&header);
    let id = header["id"].clone();
    let Ok(header) = upgrade(header, version, &id, 0, false) else {
        return vec![];
    };
    let mut result = vec![header];
    let mut seen = HashSet::new();
    // 和旧读者一样，只对语法正确的 JSON 行编号。先检测边界，再尝试物化可见行。
    #[derive(Deserialize)]
    struct Kind<'a> {
        #[serde(borrow, rename = "type")]
        value: Option<&'a RawValue>,
    }
    for (index, line) in lines
        .filter_map(|s| serde_json::from_str::<&RawValue>(s).ok())
        .enumerate()
    {
        let line = line.get();
        if !line.starts_with('{') {
            continue;
        }
        let Ok(kind) = serde_json::from_str::<Kind>(line) else {
            break;
        };
        if kind
            .value
            .is_some_and(|k| serde_json::from_str::<String>(k.get()).is_ok_and(|s| s == "session"))
        {
            break;
        }
        let row = match raw::parse(line, false) {
            Err(KernelError("resource_limit")) => raw::boundedView(line),
            value => value,
        };
        let Ok(row) = row.and_then(|r| upgrade(r, version, &id, index + 1, false)) else {
            continue;
        };
        let Some(entryId) = row["id"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if (row.get("parentId") == Some(&Value::Null)
            || row["parentId"].as_str().is_some_and(|p| seen.contains(p)))
            && seen.insert(entryId.to_owned())
        {
            result.push(row);
        }
    }
    result
}

// 反向映射后比较 JSON 值。JS 的同一个 Number 可以来自整数或小数写法。
fn equalJson(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| equalJson(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|other| equalJson(v, other)))
        }
        _ => a == b,
    }
}

fn strictLine(line: &[u8]) -> Result<Value> {
    let bytes = line
        .strip_suffix(b"\n")
        .ok_or(KernelError("missing_final_newline"))?;
    strictValue(std::str::from_utf8(bytes).map_err(|_| KernelError("invalid_utf8"))?)
}

fn convert(source: &[u8], workspace: &str) -> std::result::Result<SessionFile, Failure> {
    let mut lines = source.split_inclusive(|&b| b == b'\n');
    let header = strictLine(
        lines
            .next()
            .ok_or(Failure::at(1, KernelError("missing_header")))?,
    )
    .map_err(|e| Failure::at(1, e))?;
    let version = piVersion(&header);
    let headerId = header["id"].clone();
    let original = upgrade(header, version, &headerId, 0, true).map_err(|e| Failure::at(1, e))?;
    let mapped = mapping::header(original.clone()).map_err(|e| Failure::at(1, e))?;
    if !equalJson(&restore::header(&mapped), &original) {
        return Err(KernelError("lossy_projection").into());
    }
    let mut tree = SessionFile::new(&mapped.to_string())?;
    for (offset, line) in lines.enumerate() {
        let number = offset + 2;
        let original = strictLine(line)
            .and_then(|r| upgrade(r, version, &headerId, offset + 1, true))
            .map_err(|e| Failure::at(number, e))?;
        let mapped = convertPiEntry(&original).map_err(|e| Failure::at(number, e))?;
        tree.append(&mapped.to_string())?;
        if !equalJson(&restore::entry(&mapped)?, &original) {
            return Err(KernelError("lossy_projection").into());
        }
    }
    auditTree(&tree, workspace)?;
    Ok(tree)
}

fn auditTree(tree: &SessionFile, workspace: &str) -> std::result::Result<(), Failure> {
    identity(tree.header(), workspace)?;
    let header = strictValue(tree.header()).map_err(|e| Failure::at(1, e))?;
    if !replay::name(&header["id"]) {
        return Err(Failure::at(1, invalid));
    }
    if tree.version() != 2 {
        return Err(KernelError("unsupported_session_version").into());
    }
    // 建父节点索引，编辑必须位于可编辑目标的后代。标签与分支摘要允许跨分支。
    let mut nodes: Vec<(Option<usize>, bool)> = Vec::with_capacity(tree.entries().len());
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(tree.entries().len());
    for (i, line) in tree.entries().enumerate() {
        let entry = raw::auditValue(line).map_err(|e| Failure::at(i + 2, e))?;
        replay::entryIds(&entry).map_err(|e| Failure::at(i + 2, e))?;
        replay::entry(&entry)?;
        let parent = entry["parentId"]
            .as_str()
            .and_then(|p| positions.get(p).copied());
        if entry["type"] == "contextEdit" {
            let target = entry["targetId"]
                .as_str()
                .and_then(|id| positions.get(id).copied())
                .ok_or(KernelError("invalid_context_edit_target"))?;
            if !nodes[target].1
                || !std::iter::successors(parent, |&n| nodes[n].0).any(|n| n == target)
            {
                return Err(KernelError("invalid_context_edit_target").into());
            }
        }
        let editable = entry["type"] == "customMessage"
            || entry["type"] == "toolResult"
            || (entry["type"] == "message" && entry["role"] != "system");
        nodes.push((parent, editable));
        positions.insert(entry["id"].as_str().ok_or(invalid)?.to_owned(), i);
    }
    Ok(())
}

pub(super) fn audit(tree: &SessionFile, workspace: &str) -> Result<()> {
    auditTree(tree, workspace).map_err(|e| e.error)
}

fn readonly(error: Failure, rows: Vec<Value>) -> LegacyView {
    LegacyView {
        tree: None,
        rows,
        reason: Some(error.reason()),
        backupSuffix: None,
    }
}

pub(super) fn inspect(source: &[u8], workspace: &str) -> Result<LegacyView> {
    let first = source.split(|&b| b == b'\n').next().unwrap_or_default();
    let first = std::str::from_utf8(first).map_err(|_| KernelError("INVALID_SESSION_FILE"))?;
    let isCoda = identity(first.strip_prefix('\u{feff}').unwrap_or(first), workspace)?;
    if isCoda {
        let tree = match SessionFile::read(source) {
            Ok(tree) => tree,
            Err(e) => return Ok(readonly(e.into(), vec![])),
        };
        match auditTree(&tree, workspace) {
            Ok(()) => Ok(LegacyView {
                tree: Some(tree),
                rows: vec![],
                reason: None,
                backupSuffix: None,
            }),
            Err(e) if e.error == denied => Err(denied),
            Err(e) => {
                // 严格 JSON 不合法的 C3 不投影；其余仅因版本或回放政策只读的档案可展示。
                for line in std::iter::once(tree.header()).chain(tree.entries()) {
                    if raw::auditValue(line).is_err() {
                        return Ok(readonly(e, vec![]));
                    }
                }
                let rows = WorkHistory::fromCoda(&tree)?.rows().to_vec();
                Ok(readonly(e, rows))
            }
        }
    } else {
        match convert(source, workspace) {
            Ok(tree) => Ok(LegacyView {
                tree: Some(tree),
                rows: vec![],
                reason: None,
                backupSuffix: Some(".piOriginal"),
            }),
            Err(e) if e.error == denied => Err(denied),
            Err(e) => Ok(readonly(e, visiblePi(source))),
        }
    }
}

//! 原生回合的宿主行日志。所有磁盘变更由调用方持有会话主文件锁。

use super::legacy::{audit, strictValue};
use super::{Result, conflict, invalid, limit, readonly, sha};
use coda_core::storage::{ScopedFiles, WriteMode};
use coda_kernel::{KernelError, SessionFile};
use serde::Serialize;
use serde_json::Value;
use std::{collections::HashSet, io};

const badJournal: KernelError = KernelError("INVALID_PENDING_HISTORY");
const tooLarge: KernelError = KernelError("EFBIG");

fn path(file: &str) -> String {
    format!("{file}.pending")
}

pub(super) fn load(files: &ScopedFiles, file: &str) -> Result<Option<Vec<u8>>> {
    match files.read(&path(file), limit) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn checkRevision(files: &ScopedFiles, name: &str, expected: [u8; 32]) -> Result<()> {
    if sha(&files.read(name, limit)?) != expected {
        return Err(conflict);
    }
    Ok(())
}

// 日志允许 UTF-8 BOM（与 TS 的 TextDecoder 一致）。历史 JSONL 的每一行都严格解码。
fn decode(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > limit {
        return Err(tooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| badJournal)?;
    strictValue(text.strip_prefix('\u{feff}').unwrap_or(text))
}

fn readSha(value: &Value) -> Result<[u8; 32]> {
    let text = value.as_str().ok_or(badJournal)?;
    if text.len() != 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(badJournal);
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|_| badJournal)?;
    }
    Ok(bytes)
}

fn hex(digest: [u8; 32]) -> String {
    use std::fmt::Write;
    digest
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            write!(text, "{byte:02x}").expect("写入 String 不会失败");
            text
        })
}

struct Journal<'a> {
    sessionId: &'a str,
    offset: usize,
    revision: [u8; 32],
    finalRevision: Option<[u8; 32]>,
    leaf: Option<&'a str>,
    rows: &'a [Value],
    ids: HashSet<&'a str>,
}

impl<'a> Journal<'a> {
    fn parse(value: &'a Value) -> Result<Self> {
        let fields = value.as_object().ok_or(badJournal)?;
        if fields.keys().any(|k| {
            !matches!(
                k.as_str(),
                "version" | "sessionId" | "offset" | "sha256" | "finalSha256" | "leaf" | "rows"
            )
        }) || value["version"].as_f64() != Some(1.)
        {
            return Err(badJournal);
        }
        let offset = value["offset"]
            .as_f64()
            .filter(|n| n.fract() == 0. && *n > 0.)
            .ok_or(badJournal)?;
        if offset > limit as f64 {
            return Err(tooLarge);
        }
        let sessionId = value["sessionId"].as_str().ok_or(badJournal)?;
        let leaf = match fields.get("leaf") {
            Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            _ => return Err(badJournal),
        };
        let rows = value["rows"]
            .as_array()
            .filter(|r| !r.is_empty())
            .ok_or(badJournal)?;
        let mut ids = HashSet::new();
        for row in rows {
            // 必须先检查原 parentId；重新挂到原生叶后，损坏的旧值已经不可见。
            if !SessionFile::isEntry(row) {
                return Err(badJournal);
            }
            super::legacy::entryIds(row)?;
            let id = row["id"].as_str().ok_or(badJournal)?;
            if id == sessionId || Some(id) == leaf || !ids.insert(id) {
                return Err(conflict);
            }
        }
        Ok(Self {
            sessionId,
            offset: offset as usize,
            revision: readSha(&value["sha256"])?,
            finalRevision: fields.get("finalSha256").map(readSha).transpose()?,
            leaf,
            rows,
            ids,
        })
    }
}

// JS 会按数值顺序枚举数组索引键，其他键沿用插入顺序。固定 C3 对象由 schema 定序，
// 自由 JSON 字段保留用户的键顺序。两种数值写法经严格无损检查后，按 JS Number 比较。
fn indexKey(key: &str) -> bool {
    !key.starts_with('+')
        && !(key.len() > 1 && key.starts_with('0'))
        && key.parse::<u32>().is_ok_and(|n| n != u32::MAX)
}

fn sameValue(a: &Value, b: &Value, free: bool) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| sameValue(x, y, free))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && (!free
                    || x.keys()
                        .filter(|k| !indexKey(k))
                        .eq(y.keys().filter(|k| !indexKey(k))))
                && x.iter().all(|(k, v)| {
                    y.get(k).is_some_and(|other| {
                        sameValue(
                            v,
                            other,
                            free || matches!(k.as_str(), "metadata" | "usage" | "args" | "value"),
                        )
                    })
                })
        }
        _ => a == b,
    }
}

fn matchesRow(actual: &Value, pending: &Value, parent: Option<&str>) -> bool {
    let (Some(actualFields), Some(expected)) = (actual.as_object(), pending.as_object()) else {
        return false;
    };
    actualFields.len() == expected.len()
        && actual["parentId"].as_str() == parent
        && expected.iter().all(|(key, value)| {
            key == "parentId"
                || actualFields.get(key).is_some_and(|v| {
                    sameValue(v, value, matches!(key.as_str(), "metadata" | "usage"))
                })
        })
}

struct Tail {
    leaf: Option<String>,
    nativeEnd: usize,
    matched: usize,
}

fn checkTail(tree: &SessionFile, source: &[u8], record: &Journal<'_>) -> Result<Tail> {
    let mut tail = Tail {
        leaf: record.leaf.map(str::to_owned),
        nativeEnd: record.offset,
        matched: 0,
    };
    let mut foundLeaf = record.leaf.is_none();
    let mut end = tree.header().len() + 1;
    for line in tree.entries() {
        end += line.len() + 1;
        let row = super::legacy::indexedValue(line)?;
        super::legacy::entryIds(&row)?;
        let id = row["id"].as_str().ok_or(invalid)?;
        if end <= record.offset {
            if record.ids.contains(id) {
                return Err(conflict);
            }
            foundLeaf |= Some(id) == record.leaf;
        } else if tail.matched == 0 && !record.ids.contains(id) {
            if row["parentId"].as_str() != tail.leaf.as_deref() {
                return Err(conflict);
            }
            tail.nativeEnd = end;
            tail.leaf = Some(id.into());
        } else if let Some(pending) = record.rows.get(tail.matched) {
            // 只有已经写入的宿主行要比较完整内容，历史前缀和内核追加只核对身份与父链。
            if !matchesRow(&strictValue(line)?, pending, tail.leaf.as_deref()) {
                return Err(conflict);
            }
            tail.leaf = Some(id.into());
            tail.matched += 1;
        }
        // 整批宿主行已匹配后，后续合法行也属于源文件，恢复时逐字节保留。
    }
    if !foundLeaf || (tail.matched != 0 && tail.matched != record.rows.len()) {
        return Err(conflict);
    }
    if record
        .finalRevision
        .is_some_and(|expected| sha(&source[..tail.nativeEnd]) != expected)
    {
        return Err(conflict);
    }
    Ok(tail)
}

// 在序列化期间限制输出，避免重新挂接一个长 parentId 后超出上限才拒绝。
struct Output {
    bytes: Vec<u8>,
    maximum: usize,
}
impl io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.maximum - self.bytes.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode(value: &impl Serialize, maximum: usize) -> Result<Vec<u8>> {
    let mut out = Output {
        bytes: Vec::new(),
        maximum,
    };
    serde_json::to_writer(&mut out, value).map_err(|e| {
        if e.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
            tooLarge
        } else {
            badJournal
        }
    })?;
    Ok(out.bytes)
}

fn mergedTree(
    workspace: Option<&str>,
    source: &[u8],
    record: &Journal<'_>,
    writable: bool,
) -> Result<SessionFile> {
    if source.len() > limit {
        return Err(tooLarge);
    }
    let prefix = source.get(..record.offset).ok_or(conflict)?;
    if !prefix.ends_with(b"\n") || sha(prefix) != record.revision {
        return Err(conflict);
    }
    let mut tree = SessionFile::read(source).map_err(|_| invalid)?;
    let header = strictValue(tree.header())?;
    if tree.version() != 2 {
        return Err(invalid);
    }
    let owner = header["workspace"].as_str().ok_or(invalid)?;
    if workspace.is_some_and(|w| w != owner) || header["id"].as_str() != Some(record.sessionId) {
        return Err(conflict);
    }
    if record.sessionId.encode_utf16().count() > 1024 {
        return Err(invalid);
    }
    let tail = checkTail(&tree, source, record)?;
    if tail.matched == 0 {
        let mut parent = tail.leaf.as_deref();
        let mut size = source.len();
        for pending in record.rows {
            let mut row = pending.clone();
            row["parentId"] = parent.into();
            let available = (limit - size).checked_sub(1).ok_or(tooLarge)?;
            let line = encode(&row, available)?;
            tree.append(std::str::from_utf8(&line).map_err(|_| badJournal)?)
                .map_err(|_| badJournal)?;
            size += line.len() + 1;
            parent = pending["id"].as_str();
        }
    }
    if writable {
        audit(&tree, owner).map_err(|_| readonly)?;
    }
    Ok(tree)
}

pub(super) fn view(workspace: &str, source: &[u8], journal: &[u8]) -> Result<Vec<u8>> {
    let value = decode(journal)?;
    let tree = mergedTree(Some(workspace), source, &Journal::parse(&value)?, false)?;
    super::snapshot(&tree)
}

pub(super) fn recover(
    files: &ScopedFiles,
    file: &str,
    workspace: &str,
    source: &[u8],
    journal: &[u8],
) -> Result<Vec<u8>> {
    let value = decode(journal)?;
    let tree = mergedTree(Some(workspace), source, &Journal::parse(&value)?, true)?;
    let merged = super::snapshot(&tree)?;
    let name = path(file);
    let revision = sha(journal);
    if merged.len() != source.len() {
        checkRevision(files, &name, revision)?;
        files.write(file, &merged, WriteMode::Atomic, Some(&sha(source)))?;
    } else {
        checkRevision(files, file, sha(source))?;
    }
    checkRevision(files, &name, revision)?;
    files.remove(&name, false)?;
    Ok(merged)
}

#[derive(Serialize)]
struct NewJournal<'a> {
    version: u8,
    sessionId: &'a str,
    offset: usize,
    sha256: String,
    leaf: Option<&'a str>,
    rows: &'a [Value],
}

// 调用方也可直接传入内存 Value。限制序列化的栈深与 strictValue 读出的日志一致。
fn fitsDepth(v: &Value, remaining: usize) -> bool {
    match v {
        Value::Array(a) => remaining > 0 && a.iter().all(|v| fitsDepth(v, remaining - 1)),
        Value::Object(o) => remaining > 0 && o.values().all(|v| fitsDepth(v, remaining - 1)),
        _ => true,
    }
}

// refresh 可把已提交的原生行纳入新基线；只有从旧叶连续增长到新叶才可移动 offset。
fn previousRevision(bytes: &[u8], source: &[u8], record: &Journal<'_>) -> Result<[u8; 32]> {
    let value = decode(bytes)?;
    let old = Journal::parse(&value)?;
    let prefix = source.get(..old.offset).ok_or(conflict)?;
    if old.finalRevision.is_some()
        || old.sessionId != record.sessionId
        || !prefix.ends_with(b"\n")
        || sha(prefix) != old.revision
        || old.rows.len() > record.rows.len()
        || !old
            .rows
            .iter()
            .zip(record.rows)
            .all(|(a, b)| sameValue(a, b, false))
    {
        return Err(conflict);
    }
    let mut leaf = old.leaf.map(str::to_owned);
    for line in source[old.offset..].split_inclusive(|&b| b == b'\n') {
        let row = strictValue(std::str::from_utf8(line).map_err(|_| invalid)?)?;
        if row["parentId"].as_str() != leaf.as_deref() {
            return Err(conflict);
        }
        leaf = Some(row["id"].as_str().ok_or(invalid)?.to_owned());
    }
    if leaf.as_deref() != record.leaf {
        return Err(conflict);
    }
    Ok(sha(bytes))
}

pub(super) fn save(
    disk: &super::storage::Disk,
    id: &str,
    leaf: Option<&str>,
    source: &[u8],
    rows: &[Value],
    previous: Option<&[u8]>,
    nativeRevision: Option<&str>,
) -> Result<Vec<u8>> {
    let (files, file) = (&disk.files, disk.file.as_str());
    if source.len() > limit || !rows.iter().all(|v| fitsDepth(v, 254)) {
        return Err(tooLarge);
    }
    let record = NewJournal {
        version: 1,
        sessionId: id,
        offset: source.len(),
        sha256: hex(sha(source)),
        leaf,
        rows,
    };
    let bytes = encode(&record, limit)?;
    let value = decode(&bytes)?;
    let record = Journal::parse(&value)?;
    let expected = previous
        .map(|old| previousRevision(old, source, &record))
        .transpose()?;
    // 原生内核可能已在 source 快照后追加合法行；同一锁内据实际字节校验前缀、分支和可回放性。
    let fresh = files.read(file, limit)?;
    if nativeRevision.is_some_and(|expected| hex(sha(&fresh)) != expected) {
        return Err(conflict);
    }
    mergedTree(None, &fresh, &record, true)?;
    let mode = if expected.is_some() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    files.write(&path(file), &bytes, mode, expected.as_ref())?;
    Ok(bytes)
}

pub(super) fn seal(
    files: &ScopedFiles,
    file: &str,
    journal: &[u8],
    finalRevision: [u8; 32],
) -> Result<Vec<u8>> {
    let value = decode(journal)?;
    let record = Journal::parse(&value)?;
    let name = path(file);
    let expected = sha(journal);
    let bytes = if let Some(existing) = record.finalRevision {
        if existing != finalRevision {
            return Err(conflict);
        }
        checkRevision(files, &name, expected)?;
        journal.to_vec()
    } else {
        // 只插入最终摘要，保留旧 TS 日志的行、自由 JSON 字段顺序及数值原文。
        let end = journal.iter().rposition(|b| *b == b'}').ok_or(badJournal)?;
        let field = format!(",\"finalSha256\":\"{}\"", hex(finalRevision));
        let size = journal
            .len()
            .checked_add(field.len())
            .filter(|n| *n <= limit)
            .ok_or(tooLarge)?;
        let mut sealed = Vec::with_capacity(size);
        sealed.extend_from_slice(&journal[..end]);
        sealed.extend_from_slice(field.as_bytes());
        sealed.extend_from_slice(&journal[end..]);
        files.write(&name, &sealed, WriteMode::Atomic, Some(&expected))?;
        sealed
    };
    // 最终摘要必须先落盘。源文件缺失、读取失败或摘要不符时，留着已封口的日志供接管方核验。
    checkRevision(files, file, finalRevision)?;
    Ok(bytes)
}

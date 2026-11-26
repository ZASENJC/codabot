//! 调用方持有主文件锁。pending 先合并，重发日志再决定保留新分支或恢复旧叶。
use super::{Result, conflict, invalid, legacy, limit, now, sha, snapshot, uid};
use coda_core::storage::{ScopedFiles, WriteMode};
use coda_kernel::{KernelError, SessionFile};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// 三个历史 ID 各至多 1024 个 UTF-16 单元，包括 JSON 转义仍可容纳。
const markerLimit: usize = 32 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    sessionId: String,
    offset: usize,
    prefixSha256: [u8; 32],
    oldLeaf: String,
    parent: Option<String>,
    anchorId: String,
    timestamp: String,
}

pub(super) struct Marker {
    record: Record,
    revision: [u8; 32],
}

fn path(file: &str) -> String {
    format!("{file}.resend")
}

fn isUser(row: &Value) -> bool {
    row["type"] == "message" && row["role"] == "user"
}

fn checkFile(files: &ScopedFiles, name: &str, maximum: usize, expected: [u8; 32]) -> Result<()> {
    match files.read(name, maximum) {
        Ok(bytes) if sha(&bytes) == expected => Ok(()),
        Ok(_) => Err(conflict),
        Err(e) if matches!(e.code(), "ENOENT" | "EFBIG") => Err(conflict),
        Err(e) => Err(e.into()),
    }
}

impl Record {
    // 固定编码同时保护所有字段，包括可空的 fork 父节点。
    fn encode(&self) -> Result<Vec<u8>> {
        let body = serde_json::to_vec(self).map_err(|_| invalid)?;
        serde_json::to_vec(&(self, sha(&body))).map_err(|_| invalid)
    }

    fn anchor(&self) -> Value {
        json!({"type":"custom","name":"codaResendRollback","id":self.anchorId,
            "parentId":self.oldLeaf,"timestamp":self.timestamp})
    }

    fn base(&self, source: &[u8]) -> Result<(SessionFile, String)> {
        if source.len() > limit {
            return Err(KernelError("EFBIG"));
        }
        let prefix = source.get(..self.offset).ok_or(conflict)?;
        if sha(prefix) != self.prefixSha256 {
            return Err(conflict);
        }
        let tree = SessionFile::read(prefix).map_err(|_| conflict)?;
        let header = legacy::strictValue(tree.header()).map_err(|_| conflict)?;
        if header["id"] != self.sessionId
            || tree.version() != 2
            || self.anchorId == self.sessionId
            || tree.selectedLeaf(Some(&self.anchorId)).is_ok()
            || !SessionFile::isEntry(&self.anchor())
        {
            return Err(conflict);
        }
        let owner = header["workspace"].as_str().ok_or(conflict)?.to_owned();
        // fork 必须指向原选中分支内真实 user 的父节点，空父节点也按同一规则核对。
        for line in tree.branch(Some(&self.oldLeaf)).map_err(|_| conflict)? {
            let row = legacy::indexedValue(line).map_err(|_| conflict)?;
            if isUser(&row) && row["parentId"].as_str() == self.parent.as_deref() {
                return Ok((tree, owner));
            }
        }
        Err(conflict)
    }
}

impl Marker {
    /// 只在内存中核对。主档须同时容下回滚锚点，放不下时直接拒绝，不写日志也不转换旧档。
    pub(super) fn new(source: &[u8], id: &str, old: &str, parent: Option<&str>) -> Result<Self> {
        let record = Record {
            version: 1,
            sessionId: id.into(),
            offset: source.len(),
            prefixSha256: sha(source),
            oldLeaf: old.into(),
            parent: parent.map(str::to_owned),
            anchorId: uid(),
            timestamp: now(),
        };
        let (tree, owner) = record.base(source)?;
        legacy::audit(&tree, &owner).map_err(|_| conflict)?;
        let marker = Self {
            revision: sha(&record.encode()?),
            record,
        };
        if source.len().saturating_add(marker.reserve()) > limit {
            return Err(KernelError("EFBIG"));
        }
        Ok(marker)
    }

    pub(super) fn publish(&self, files: &ScopedFiles, file: &str) -> Result<()> {
        checkFile(files, file, limit, self.record.prefixSha256)?;
        files.write(
            &path(file),
            &self.record.encode()?,
            WriteMode::Exclusive,
            None,
        )?;
        Ok(())
    }

    /// 日志未清时，主档的每次写入都要给这一行留位，恢复因此不会遇到满档。
    pub(super) fn reserve(&self) -> usize {
        self.anchorLine().len() + 1
    }

    pub(super) fn anchorLine(&self) -> String {
        self.record.anchor().to_string()
    }

    pub(super) fn load(files: &ScopedFiles, file: &str) -> Result<Option<Self>> {
        let bytes = match files.read(&path(file), markerLimit) {
            Ok(bytes) => bytes,
            Err(e) if e.code() == "ENOENT" => return Ok(None),
            Err(e) if e.code() == "EFBIG" => return Err(conflict),
            Err(e) => return Err(e.into()),
        };
        let (record, _): (Record, [u8; 32]) =
            serde_json::from_slice(&bytes).map_err(|_| conflict)?;
        if record.version != 1 || record.encode()? != bytes {
            return Err(conflict);
        }
        Ok(Some(Self {
            record,
            revision: sha(&bytes),
        }))
    }

    pub(super) fn anchorId(&self) -> &str {
        &self.record.anchorId
    }

    pub(super) fn discard(&self, files: &ScopedFiles, file: &str) -> Result<()> {
        let name = path(file);
        checkFile(files, &name, markerLimit, self.revision)?;
        Ok(files.remove(&name, false)?)
    }

    pub(super) fn view(&self, source: &[u8], workspace: &str) -> Result<Vec<u8>> {
        let record = &self.record;
        let (mut tree, owner) = record.base(source)?;
        if owner != workspace {
            return Err(conflict);
        }
        let mut parent = record.parent.clone();
        let mut accepted = false;
        let mut restored = false;
        for bytes in source[record.offset..].split_inclusive(|&b| b == b'\n') {
            // 回滚锚点只可能是清日志前的最后一次提交。
            if restored {
                return Err(conflict);
            }
            let line = std::str::from_utf8(bytes.strip_suffix(b"\n").ok_or(conflict)?)
                .map_err(|_| conflict)?;
            tree.append(line).map_err(|_| conflict)?;
            let row = legacy::indexedValue(line).map_err(|_| conflict)?;
            if row["id"] == record.anchorId {
                if accepted
                    || row["parentId"] != record.oldLeaf
                    || (row["type"] != "model" && row != record.anchor())
                {
                    return Err(conflict);
                }
                restored = true;
            } else if row["parentId"].as_str() != parent.as_deref() {
                return Err(conflict);
            }
            accepted |= isUser(&row);
            parent = Some(row["id"].as_str().ok_or(conflict)?.into());
        }
        if !accepted
            && !restored
            && tree.selectedLeaf(None).map_err(|_| conflict)?.as_deref() != Some(&record.oldLeaf)
        {
            let line = self.anchorLine();
            // 经本模块的写入都已为锚点留位；只有绕过它的写入（如旧版本）会走到这里，原件保持不动。
            if source.len() + line.len() + 1 > limit {
                return Err(KernelError("EFBIG"));
            }
            tree.append(&line).map_err(|_| conflict)?;
        }
        legacy::audit(&tree, workspace).map_err(|_| conflict)?;
        snapshot(&tree)
    }

    pub(super) fn recover(
        &self,
        files: &ScopedFiles,
        file: &str,
        source: &[u8],
        workspace: &str,
    ) -> Result<Vec<u8>> {
        let merged = self.view(source, workspace)?;
        let expected = sha(source);
        checkFile(files, &path(file), markerLimit, self.revision)?;
        if merged.len() != source.len() {
            files.write(file, &merged, WriteMode::Atomic, Some(&expected))?;
        } else {
            checkFile(files, file, limit, expected)?;
        }
        self.discard(files, file)?;
        Ok(merged)
    }
}

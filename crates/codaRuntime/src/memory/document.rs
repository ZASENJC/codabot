use super::*;
use coda_core::storage::WriteMode;
use ring::digest::{SHA256, digest};
use serde_json::{Value, json};

const memoryPath: &str = "memories/memory.md";
const documentLimit: usize = 20000;
struct Document {
    content: String,
    revision: String,
    bytesHash: Option<[u8; 32]>,
}
impl Document {
    fn view(&self) -> Value {
        json!({ "content": self.content, "revision": self.revision })
    }
}
fn hash(bytes: &[u8]) -> [u8; 32] {
    let mut hash = [0; 32];
    hash.copy_from_slice(digest(&SHA256, bytes).as_ref());
    hash
}
fn revision(content: &str) -> String {
    hash(content.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn stale() -> MemoryError {
    MemoryError::new(
        409,
        "文档已被其他操作更新，请重新加载后再保存，避免覆盖最新内容",
    )
}
fn lengthError() -> MemoryError {
    MemoryError::new(413, "个性化文档不能超过 20000 个字符")
}

fn read(files: &ScopedFiles) -> MemoryResult<Document> {
    let (bytes, bytesHash) = match files.read(memoryPath, documentLimit * 3 + 3) {
        Ok(bytes) => {
            let bytesHash = Some(hash(&bytes));
            (bytes, bytesHash)
        }
        Err(e) if e.code() == "ENOENT" => (Vec::new(), None),
        Err(e) if e.code() == "EFBIG" => return Err(lengthError()),
        Err(e) => return Err(e.into()),
    };
    let decoded = String::from_utf8_lossy(&bytes);
    let content = decoded
        .strip_prefix('\u{feff}')
        .unwrap_or(&decoded)
        .to_owned();
    if jsLength(&content) > documentLimit {
        return Err(lengthError());
    }
    Ok(Document {
        revision: revision(&content),
        content,
        bytesHash,
    })
}

impl MemoryStore {
    pub(super) fn readDocument(&self, admin: bool) -> MemoryResult<Value> {
        let state = self.lock()?;
        state.db()?;
        if !admin {
            state.settings.requireEnabled()?;
        }
        Ok(read(&self.documents)?.view())
    }

    pub(super) fn saveDocument(
        &self,
        next: &str,
        expected: &str,
        checkPinned: bool,
        admin: bool,
    ) -> MemoryResult<Value> {
        let state = self.lock()?;
        state.db()?;
        if !admin {
            state.settings.requireEnabled()?;
        }
        let old = read(&self.documents)?;
        if checkPinned && jsLength(next) > 1500 && jsLength(next) > jsLength(&old.content) {
            return Err(MemoryError::new(
                413,
                "置顶记忆最多 1500 字，请合并精简，或把不常用的条目用 add 改存进记忆库",
            ));
        }
        if old.revision != expected {
            return Err(stale());
        }
        let next = next.strip_prefix('\u{feff}').unwrap_or(next);
        if jsLength(next) > documentLimit {
            return Err(lengthError());
        }
        // 对外 revision 是去 BOM 文本哈希；实际 CAS 在共享队列锁内比较原始字节，缺失时独占创建。
        let mode = if old.bytesHash.is_some() {
            WriteMode::Atomic
        } else {
            WriteMode::Exclusive
        };
        self.documents
            .write(memoryPath, next.as_bytes(), mode, old.bytesHash.as_ref())
            .map_err(|e| {
                if matches!(e.code(), "ESTALE" | "EEXIST") {
                    stale()
                } else {
                    e.into()
                }
            })?;
        Ok(json!({ "content": next, "revision": revision(next) }))
    }

    pub(super) fn saveNickname(&self, nickname: &str) -> MemoryResult<Value> {
        let old = self.readDocument(false)?;
        let content = old["content"].as_str().unwrap_or_default();
        let lines: Vec<_> = content
            .split('\n')
            .filter(|line| {
                !line
                    .trim_start_matches(jsWhitespace)
                    .strip_prefix("称呼")
                    .is_some_and(|s| s.trim_start_matches(jsWhitespace).starts_with([':', '：']))
            })
            .collect();
        let rest = lines.join("\n");
        let mut rest = rest.as_str();
        while let Some((line, tail)) = rest.split_once('\n') {
            if !line
                .strip_suffix('\r')
                .unwrap_or(line)
                .chars()
                .all(|c| matches!(c, ' ' | '\t'))
            {
                break;
            }
            rest = tail;
        }
        let next = [
            (!nickname.is_empty()).then(|| format!("称呼：{nickname}")),
            (!rest.is_empty()).then(|| rest.to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
        self.saveDocument(
            &next,
            old["revision"].as_str().unwrap_or_default(),
            false,
            false,
        )
    }
}

//! 接力附件（HD-D9）：手机先用工作区文件写入把附件放进工程的 `assets/chat/`，发送时只带相对路径。
//! 这里核对路径仍在工程内且是普通文件，再按内核交给 Work 回合、ACP 提示或远程终端上传。
use super::{super::Fail, bad};
use crate::turn::TurnError;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

/// 与 iOS 附件和桌面一致：最多 8 个，单个不超过 60 MiB。
const countLimit: usize = 8;
const byteLimit: u64 = 60 * 1024 * 1024;

pub(super) struct Attached {
    pub name: String,
    /// 相对工程目录的路径（`assets/chat/…`）。
    pub rel: String,
    pub mime: String,
    /// 电脑上的绝对路径（已规范化）。
    pub path: PathBuf,
    pub size: u64,
}

impl Attached {
    /// Work 回合的 `attachments` 项。
    pub fn work(&self) -> Value {
        json!({"name":self.name,"path":self.rel,"mimeType":self.mime})
    }
}

/// 读出 `input.attachments`；缺省为空。
pub(super) fn parse(directory: &str, input: &Value) -> Result<Vec<Attached>, Fail> {
    let list = match &input["attachments"] {
        Value::Null => return Ok(vec![]),
        Value::Array(list) if list.len() <= countLimit => list,
        _ => return Err(TurnError::bad(&format!("最多 {countLimit} 个附件")).into()),
    };
    if list.is_empty() {
        return Ok(vec![]);
    }
    let root = coda_core::path::canonicalizePath(Path::new(directory)).map_err(|_| bad())?;
    list.iter()
        .map(|item| {
            let text = |key: &str, max: usize| {
                item[key]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && s.chars().count() <= max)
                    .map(str::to_owned)
                    .ok_or_else(bad)
            };
            let name = text("name", 180)?;
            let rel = text("path", 512)?;
            let mime = text("mimeType", 128)?;
            let plain = Path::new(&rel)
                .components()
                .all(|c| matches!(c, Component::Normal(_)));
            if !rel.starts_with("assets/chat/") || rel.contains('\\') || !plain {
                return Err(bad());
            }
            let path = coda_core::path::canonicalizePath(&root.join(&rel))
                .map_err(|_| TurnError::bad(&format!("找不到附件：{name}")))?;
            let meta = std::fs::metadata(&path).map_err(|_| bad())?;
            if !path.starts_with(&root) || !meta.is_file() {
                return Err(bad());
            }
            if meta.len() > byteLimit {
                return Err(TurnError::bad(&format!("附件“{name}”超过 60 MB")).into());
            }
            Ok(Attached {
                name,
                rel,
                mime,
                path,
                size: meta.len(),
            })
        })
        .collect()
}

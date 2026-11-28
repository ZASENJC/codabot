//! 产品里插件安装状态的唯一事实源：`<data>/tools/<id>.tool.js` 与 `<id>.disabled`。
//! 界面的停用、卸载、覆盖与内置初始化只写这里；Bun 桥目录和原生宿主都按它判定。
use anyhow::{Result, ensure};
use coda_core::storage::{ScopedFiles, StorageError};
use sha2::{Digest, Sha256};
use std::path::Path;

fn optional<T>(value: Result<T, StorageError>) -> Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// 已安装且启用时返回（安装文件的 SHA-256，是否与 `bundle` 里的发行副本字节一致）。
/// 安装文件必须是普通文件；`bundled.json` 只增加保护，不能授予身份。
pub(crate) fn installedTool(
    data: &Path,
    bundle: Option<&Path>,
    id: &str,
) -> Result<Option<(String, bool)>> {
    ensure!(
        id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "插件标识无效"
    );
    let files = ScopedFiles::openUnleased(data)?;
    if optional(files.stat(&format!("tools/{id}.disabled")))?.is_some() {
        return Ok(None);
    }
    let name = format!("{id}.tool.js");
    let Some(bytes) = optional(files.read(&format!("tools/{name}"), 20 * 1024 * 1024))? else {
        return Ok(None);
    };
    let builtin = match bundle {
        Some(root) => {
            let root = dunce::canonicalize(root)?;
            ensure!(
                !root.starts_with(dunce::canonicalize(data)?),
                "发行目录与用户数据重叠"
            );
            let source = ScopedFiles::openUnleased(&root)?;
            optional(source.read(&name, 20 * 1024 * 1024))?
                .is_some_and(|original| original == bytes)
        }
        None => false,
    };
    Ok(Some((format!("{:x}", Sha256::digest(bytes)), builtin)))
}

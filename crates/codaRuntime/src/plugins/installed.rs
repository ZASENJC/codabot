//! 产品里插件安装状态的事实源：桌面端以 `<data>/toolsV2/<id>.tool.js` 为主，
//! 兼容 `<data>/toolsV2/<id>.disabled` 与历史 `<data>/tools/<id>.disabled` 停用标记。
//! 桌面已停用 v1，仅存在 `<data>/tools/<id>.tool.js` 而无 v2 产物时按未启用处理。
use super::builtin::{BuiltinCatalog, isDisabled, isRemoved};
use anyhow::{Result, ensure};
use coda_core::storage::{ScopedFiles, StorageError};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn optional<T>(value: Result<T, StorageError>) -> Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn resolveV2BundleDir(bundle: &Path) -> Option<PathBuf> {
    if bundle.file_name().and_then(|n| n.to_str()) == Some("toolsV2") {
        Some(bundle.to_path_buf())
    } else {
        bundle.parent().map(|p| p.join("toolsV2"))
    }
}

/// 已安装且启用时返回（v2 安装文件的 SHA-256，是否与随包 `toolsV2` 发行副本字节一致）。
/// 安装文件必须是普通文件；`bundled.json` 只增加保护，不能授予身份。
pub(crate) fn installedTool(
    builtins: BuiltinCatalog,
    data: &Path,
    bundle: Option<&Path>,
    id: &str,
) -> Result<Option<(String, bool)>> {
    if let Some(plugin) = builtins.get(id) {
        let removed = isRemoved(data, id).map_err(anyhow::Error::msg)?;
        let disabled = isDisabled(data, id).map_err(anyhow::Error::msg)?;
        if removed || disabled {
            return Ok(None);
        }
        return Ok(Some((
            format!("builtin:{}:{}", plugin.id(), plugin.version()),
            true,
        )));
    }
    ensure!(
        id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "插件标识无效"
    );
    let files = ScopedFiles::openUnleased(data)?;
    if optional(files.stat(&format!("toolsV2/{id}.disabled")))?.is_some()
        || optional(files.stat(&format!("tools/{id}.disabled")))?.is_some()
    {
        return Ok(None);
    }
    let name = format!("{id}.tool.js");
    let Some(bytes) = optional(files.read(&format!("toolsV2/{name}"), 20 * 1024 * 1024))? else {
        return Ok(None);
    };
    let builtin = match bundle.and_then(resolveV2BundleDir) {
        Some(root) if root.is_dir() => {
            let root = dunce::canonicalize(&root)?;
            ensure!(
                !root.starts_with(dunce::canonicalize(data)?),
                "发行目录与用户数据重叠"
            );
            let source = ScopedFiles::openUnleased(&root)?;
            optional(source.read(&name, 20 * 1024 * 1024))?
                .is_some_and(|original| original == bytes)
        }
        _ => false,
    };
    Ok(Some((format!("{:x}", Sha256::digest(bytes)), builtin)))
}

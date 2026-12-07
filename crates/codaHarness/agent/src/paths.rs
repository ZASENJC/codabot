//! 路径校验：所有来自本地的相对路径都先经此处，再拼到绑定根目录之下。

use crate::Fail;
use std::fs::Metadata;
use std::path::{Path, PathBuf};

const pathMax: usize = 4096;
const componentMax: usize = 255;

/// 相对路径的结构校验：非空、不绝对、无 `..` / `.` / 空段 / NUL / 控制字符（与本地 `validRelPath` 一致）。
pub fn validRel(rel: &str) -> bool {
    if rel.is_empty() || rel.len() > pathMax || rel.starts_with('/') {
        return false;
    }
    rel.split('/').all(|part| !part.is_empty() && part != "." && part != ".." && part.len() <= componentMax && !part.chars().any(|c| c.is_control()))
}

/// 绑定根目录：必须是绝对路径下的真实目录（只对根本身解析符号链接，一次）。
pub fn openRoot(root: &str) -> Result<PathBuf, Fail> {
    if !root.starts_with('/') || root.contains('\0') {
        return Err(Fail::new("badPath", "根目录必须是绝对路径"));
    }
    let real = std::fs::canonicalize(root).map_err(|_| Fail::new("notFound", "根目录不存在"))?;
    if !real.is_dir() {
        return Err(Fail::new("notFound", "根目录不是目录"));
    }
    Ok(real)
}

/// 逐级检查父目录：每一级都必须是真实目录而不是符号链接；返回完整路径（最后一级不检查）。
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, Fail> {
    if !validRel(rel) {
        return Err(Fail::new("badPath", format!("非法相对路径：{}", printable(rel))));
    }
    let mut cur = root.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for part in &parts[..parts.len() - 1] {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(Fail::new("badPath", "路径的上级不是普通目录（含符号链接）")),
            Err(_) => return Err(Fail::new("notFound", "路径的上级不存在")),
        }
    }
    cur.push(parts[parts.len() - 1]);
    Ok(cur)
}

fn printable(text: &str) -> String {
    text.chars().take(80).map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// 以不跟随符号链接的方式打开普通文件读取。
pub fn openRegular(path: &Path) -> Result<(std::fs::File, Metadata), Fail> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Fail::new("notFound", "文件不存在"),
        _ => Fail::new("notFile", "不是可读取的普通文件"),
    })?;
    let meta = file.metadata().map_err(Fail::io)?;
    if !meta.is_file() {
        return Err(Fail::new("notFile", "不是普通文件"));
    }
    Ok((file, meta))
}

/// 符号链接目标须为同步根内的相对路径（与本地 `linkTargetInside` 一致）。
pub fn linkInside(rel: &str, target: &str) -> bool {
    if target.is_empty() || target.starts_with('/') || target.contains('\\') || target.contains('\0') {
        return false;
    }
    let mut depth = rel.split('/').count() as i64 - 1;
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => depth -= 1,
            _ => depth += 1,
        }
        if depth < 0 {
            return false;
        }
    }
    true
}

/// 助手唯一允许写入的缓存根：`${XDG_CACHE_HOME:-$HOME/.cache}/coda-harness`。
pub fn cacheRoot() -> Result<PathBuf, Fail> {
    let base = match std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").filter(|v| !v.is_empty()).ok_or_else(|| Fail::new("noHome", "无法确定缓存目录"))?).join(".cache"),
    };
    if !base.is_absolute() {
        return Err(Fail::new("noHome", "缓存目录不是绝对路径"));
    }
    Ok(base.join("coda-harness"))
}

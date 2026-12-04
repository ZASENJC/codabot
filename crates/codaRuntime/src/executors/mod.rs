//! N2-C：浏览器、ffmpeg、ASR 的原生执行器，分别实现 `coda_host` 的同名桥 trait。
//!
//! 能力授权与参数预检在 `Invocation` 内完成；执行器只接收受信上下文，并自行复核最终的
//! 路径、argv 与网络目标。目录、程序位置与插件设置都由宿主注入，插件参数不能覆盖。
//! 丢弃调用的 future（超时、取消、实例撤销）即终止子进程并清理临时文件。
#![allow(non_snake_case, non_upper_case_globals)]
pub mod asr;
pub mod browser;
pub mod ffmpeg;
pub(crate) mod process;

use coda_contracts::{FileRoot, HostFailure, HostId};
use std::{
    fs::Metadata,
    path::{Path, PathBuf},
};

/// 受信调用方标识，取自宿主构造的桥上下文。
#[derive(Clone, Copy, Debug)]
pub struct Caller<'a> {
    pub instanceId: &'a str,
    pub pluginId: &'a str,
    pub callId: &'a str,
    pub workspaceId: Option<&'a str>,
}

/// 宿主注入：该调用已挂载的文件根。返回 `None` 即该根未授权。
/// 必须与同一调用挂给 `Invocation` 的 `FsMounts` 指向相同目录。
pub trait RootResolver: Send + Sync {
    fn root(&self, caller: &Caller<'_>, root: FileRoot) -> Option<PathBuf>;

    /// 检查即将写入或创建的绝对路径是否命中宿主受保护路径清单；默认放行。
    fn checkWritable(&self, _path: &Path) -> Result<(), HostFailure> {
        Ok(())
    }
}

pub(crate) fn failure(status: i64, code: &'static str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> HostFailure {
    failure(400, "INVALID_INPUT", message)
}

pub(crate) fn forbidden(message: impl Into<String>) -> HostFailure {
    failure(403, "FORBIDDEN", message)
}

pub(crate) fn internal(message: impl Into<String>) -> HostFailure {
    failure(500, "INTERNAL_ERROR", message)
}

/// 与 `codaHost` 预检一致的相对路径归一化：丢弃空段与 `.`，拒绝越界与协议写法。
pub(crate) fn normalize(raw: &str, allowEmpty: bool) -> Result<String, HostFailure> {
    if raw.chars().count() > 4096
        || raw.chars().any(char::is_control)
        || raw.starts_with('/')
        || raw.contains(['\\', ':'])
    {
        return Err(invalid("路径必须是安全的相对路径"));
    }
    let mut parts = Vec::new();
    for segment in raw.split('/') {
        match segment {
            "" | "." => {}
            ".." => return Err(invalid("路径不能访问上级目录")),
            _ => {
                if cfg!(windows) && reservedOnWindows(segment) {
                    return Err(invalid("路径包含系统保留名称"));
                }
                parts.push(segment);
            }
        }
    }
    let joined = parts.join("/");
    if joined.is_empty() && !allowEmpty {
        return Err(invalid("路径不能为空"));
    }
    Ok(joined)
}

fn reservedOnWindows(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or("").to_ascii_lowercase();
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit());
    device || segment.ends_with(['.', ' ']) || segment.contains(['<', '>', '"', '|', '?', '*'])
}

/// 规范化后的授权根目录。
#[derive(Clone)]
pub(crate) struct Root(PathBuf);

impl Root {
    pub fn open(directory: &Path) -> Result<Self, HostFailure> {
        let real = coda_core::path::canonicalizePath(directory)
            .map_err(|_| forbidden("授权根目录不存在或不可访问"))?;
        if !real.is_dir() {
            return Err(forbidden("授权根目录必须是目录"));
        }
        Ok(Self(real))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// 逐段检查归一化路径，任何符号链接都拒绝。缺失的目标返回 `None`。
    pub fn walk(&self, relative: &str) -> Result<(PathBuf, Option<Metadata>), HostFailure> {
        let mut current = self.0.clone();
        let mut found = std::fs::symlink_metadata(&current).ok();
        for segment in relative.split('/').filter(|part| !part.is_empty()) {
            if found.as_ref().is_some_and(|meta| !meta.is_dir()) {
                return Err(invalid("路径中间段必须是目录"));
            }
            current.push(segment);
            found = match std::fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(forbidden("不能通过符号链接访问文件"));
                }
                Ok(meta) => Some(meta),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return Err(forbidden("无法访问目标路径")),
            };
        }
        Ok((current, found))
    }

    pub fn file(&self, relative: &str) -> Result<(PathBuf, Metadata), HostFailure> {
        match self.walk(relative)? {
            (path, Some(meta)) if meta.is_file() => Ok((path, meta)),
            (_, Some(_)) => Err(invalid("目标必须是普通文件")),
            (_, None) => Err(failure(404, "ENOENT", "目标文件不存在")),
        }
    }

    /// 绝对路径换回根内相对路径；不在根内时拒绝。
    pub fn relative(&self, path: &Path) -> Result<String, HostFailure> {
        let rest = path
            .strip_prefix(&self.0)
            .map_err(|_| forbidden("目标超出授权根目录"))?;
        let parts: Vec<_> = rest
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        Ok(parts.join("/"))
    }
}

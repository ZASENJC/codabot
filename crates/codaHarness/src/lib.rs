//! Coda Harness 专属后端定义与逻辑：Harness 模块包规格、编程工作区目录校验、路由判定辅助、远程 VPS 中枢（`remote`）与外部 ACP 内核中枢（`acp`）。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod acp;
pub mod codex;
pub mod kernels;
pub mod quota;
pub mod remote;

use coda_core::update::ModuleSpec;
use std::path::{Path, PathBuf};

/// Coda Harness 前端模块包规格（与 `@coda/contracts/desktop` 的 `harnessHostVersion = 6` 同步）。
pub const harnessSpec: ModuleSpec<'static> = ModuleSpec {
    kind: "harness",
    expectedHostVersion: 7,
    jsName: "harness.js",
    cssName: "harness.css",
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceDirError {
    NotAbsolute,
    WindowsPosixPath,
    NotFound,
    NotDirectory,
}

/// 校验编程工作区路径为存在的绝对目录，并返回规范化路径。
pub fn validateCodingDirectory(path: &str) -> Result<PathBuf, WorkspaceDirError> {
    let cleaned = coda_core::path::normalizeDirectoryInput(path);
    if coda_core::path::isWindowsPosixPath(&cleaned) {
        return Err(WorkspaceDirError::WindowsPosixPath);
    }
    let raw = Path::new(&cleaned);
    if !raw.is_absolute() {
        return Err(WorkspaceDirError::NotAbsolute);
    }
    let dir = coda_core::path::canonicalizePath(raw).map_err(|_| WorkspaceDirError::NotFound)?;
    if !dir.is_dir() {
        return Err(WorkspaceDirError::NotDirectory);
    }
    Ok(dir)
}

/// 判定请求路径是否属于 Coda Harness 专属模块包路由。
pub fn isHarnessRoutePath(path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
    normalized == "/api/harness" || normalized.starts_with("/api/harness/")
}

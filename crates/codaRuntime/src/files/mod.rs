//! 宿主已审查本次调用后，使用同一个插件状态、根目录和文件权威执行。
#![allow(non_snake_case, non_upper_case_globals)]
mod edit;
mod image;
mod output;
mod paths;
mod search;

use coda_core::storage::{FileKind, WriteMode};
pub use image::ImageOptions;
pub use paths::{FileGrant, WorkspaceFiles};
use paths::{Target, error};
use ring::digest::{SHA256, digest};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::LazyLock};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

pub type FileResult<T> = Result<T, String>;

pub(crate) fn readImageSnapshot(bytes: &[u8], options: ImageOptions) -> FileResult<Option<Value>> {
    image::read(bytes, &options)
}

pub(crate) fn pageTextSnapshot(
    bytes: &[u8],
    path: &str,
    offset: usize,
    limit: usize,
) -> FileResult<Value> {
    output::page(bytes, path, offset, limit)
}

/// 未安装、未启用、加载失败或已交给 v2 的实例均传 Unavailable。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceMode {
    Unavailable,
    ReadOnly,
    ReadWrite,
}

/// 由宿主在每次执行时重新提供，含所有已打开页面和运行时内置资源。
pub struct FilePolicy<'a> {
    pub mode: WorkspaceMode,
    pub protectedPaths: &'a [PathBuf],
    pub openDocuments: &'a [PathBuf],
    pub builtinSkills: &'a [String],
}

impl WorkspaceMode {
    fn permits(self, name: &str) -> bool {
        match name {
            "read" | "ls" | "glob" | "grep" => self != Self::Unavailable,
            "write" | "edit" => self == Self::ReadWrite,
            _ => false,
        }
    }
    pub fn descriptors(self) -> Vec<Value> {
        static catalog: LazyLock<Vec<Value>> = LazyLock::new(|| {
            serde_json::from_str(include_str!("catalog.json")).expect("内置文件工具声明无效")
        });
        catalog.iter().filter(|d|self.permits(d["name"].as_str().unwrap_or(""))).cloned().map(|mut d| {
            if self==Self::ReadOnly { d["promptGuidelines"].as_array_mut().expect("内置工具缺少指引数组").push(json!("The file tools are read-only in this session; they cannot write or edit files. Other tools keep their own capabilities.")); }
            d
        }).collect()
    }
}
fn text(body: &str) -> Value {
    json!({"content":[{"type":"text","text":body}]})
}
fn active(signal: &CancellationToken) -> FileResult<()> {
    if signal.is_cancelled() {
        return Err("Operation aborted".into());
    }
    Ok(())
}
fn number(args: &Value, key: &str, default: usize) -> FileResult<usize> {
    match args.get(key) {
        None => Ok(default),
        Some(n) => n
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| format!("{key} 须为非负整数")),
    }
}

impl WorkspaceFiles {
    /// 在宿主阻塞任务中调用。返回旧工具的 content、details 和可选 structuredContent，
    /// 图片历史引用及面向模型的路径脱敏由调用者沿用统一投影。
    pub fn execute(
        &self,
        name: &str,
        args: &Value,
        policy: &FilePolicy,
        imageOptions: &ImageOptions,
        signal: &CancellationToken,
    ) -> FileResult<Value> {
        active(signal)?;
        if !policy.mode.permits(name) {
            return Err("工作区文件工具未启用，或当前配置不允许此操作".into());
        }
        if !args.is_object() {
            return Err("工具参数须为对象".into());
        }
        if matches!(name, "glob" | "grep") {
            return search::search(self, name, args, signal);
        }
        let path = match args.get("path") {
            Some(Value::String(s)) => s.as_str(),
            None if name == "ls" => ".",
            _ => return Err("path 须为字符串".into()),
        };
        let target = self.resolve(path, matches!(name, "write" | "edit"), true)?;
        match name {
            "read" => {
                let bytes = self.readBytes(target)?;
                active(signal)?;
                if let Some(result) = image::read(&bytes, imageOptions)? {
                    return Ok(result);
                }
                output::page(
                    &bytes,
                    path,
                    number(args, "offset", 1)?,
                    number(args, "limit", usize::MAX)?,
                )
            }
            "ls" => {
                let meta = target.scope.stat(&target.relative).map_err(|e| {
                    if e.code() == "ENOENT" {
                        format!("Path not found: {}", target.absolute.display())
                    } else {
                        error(e)
                    }
                })?;
                if meta.kind != FileKind::Directory {
                    return Err(format!("Not a directory: {}", target.absolute.display()));
                }
                let mut entries = target
                    .scope
                    .list(&target.relative)
                    .map_err(|e| format!("Cannot read directory: {e}"))?;
                entries.sort_by_cached_key(|e| e.name.to_lowercase());
                let names = entries
                    .into_iter()
                    .map(|e| {
                        if e.kind == FileKind::Directory {
                            format!("{}/", e.name)
                        } else {
                            e.name
                        }
                    })
                    .collect::<Vec<_>>();
                Ok(output::listing(&names, number(args, "limit", 500)?))
            }
            "write" => {
                let content = args["content"].as_str().ok_or("content 须为字符串")?;
                self.save(
                    &target,
                    content.as_bytes(),
                    policy,
                    WriteMode::Atomic,
                    None,
                    signal,
                )?;
                Ok(text(&format!("Successfully wrote to {path}")))
            }
            "edit" => {
                self.writable(&target, policy, None)?;
                let original = target
                    .scope
                    .read(&target.relative, usize::MAX)
                    .map_err(|e| {
                        format!("Could not edit file: {path}. Error code: {}.", e.code())
                    })?;
                let (bytes, result) = edit::apply(path, args, &original)?;
                let sha = digest(&SHA256, &original);
                self.save(
                    &target,
                    &bytes,
                    policy,
                    WriteMode::Atomic,
                    Some(sha.as_ref().try_into().expect("SHA-256 定长")),
                    signal,
                )?;
                Ok(result)
            }
            _ => Err("未知文件工具".into()),
        }
    }

    /// 供 `assets` 服务的 `sourcePath` 读取当前授予工作区内的普通文件。
    pub(crate) fn readWorkspaceFile(&self, path: &str, maxBytes: usize) -> FileResult<Vec<u8>> {
        let target = self.resolveStrictWorkspace(path)?;
        let meta = target.scope.stat(&target.relative).map_err(error)?;
        if meta.kind != FileKind::File {
            return Err("来源必须是当前工作区内的普通文件".into());
        }
        if meta.size > maxBytes as u64 {
            return Err("素材文件不能超过 100 MB".into());
        }
        let bytes = target
            .scope
            .read(&target.relative, maxBytes)
            .map_err(error)?;
        if bytes.len() > maxBytes {
            return Err("素材文件不能超过 100 MB".into());
        }
        Ok(bytes)
    }

    /// 供 `assets` 服务的 `import` 独占写入当前授予工作区，复用同一份受保护路径与打开文档校验。
    pub(crate) fn writeWorkspaceExclusive(
        &self,
        path: &str,
        bytes: &[u8],
        allowCreateParents: bool,
        policy: &FilePolicy,
        signal: &CancellationToken,
    ) -> FileResult<String> {
        let target = self.resolveStrictWorkspace(path)?;
        self.writable(&target, policy, Some(bytes))?;
        active(signal)?;
        if let Some((parent, _)) = target.relative.rsplit_once('/') {
            match target.scope.directoryExists(parent).map_err(error)? {
                true => (),
                false if allowCreateParents => target.scope.mkdir(parent, true).map_err(error)?,
                false => return Err("目标父目录不存在".into()),
            }
        }
        active(signal)?;
        target
            .scope
            .write(&target.relative, bytes, WriteMode::Exclusive, None)
            .map_err(error)?;
        Ok(target.relative)
    }

    /// 单独授权只新建的宿主操作时，目标一旦存在就由 OS 原子返回 EEXIST。
    pub fn createExclusive(
        &self,
        path: &str,
        content: &[u8],
        policy: &FilePolicy,
        signal: &CancellationToken,
    ) -> FileResult<()> {
        if !policy.mode.permits("write") {
            return Err("当前配置不允许写文件".into());
        }
        self.save(
            &self.resolve(path, true, true)?,
            content,
            policy,
            WriteMode::Exclusive,
            None,
            signal,
        )
    }

    fn save(
        &self,
        target: &Target,
        bytes: &[u8],
        policy: &FilePolicy,
        mode: WriteMode,
        expected: Option<&[u8; 32]>,
        signal: &CancellationToken,
    ) -> FileResult<()> {
        self.writable(target, policy, Some(bytes))?;
        active(signal)?;
        if let Some((parent, _)) = target.relative.rsplit_once('/') {
            // 已有目录不请求写锁，避免同目录中自己的会话锁挡住普通文件新建。
            match target.scope.directoryExists(parent).map_err(error)? {
                true => (),
                false => target.scope.mkdir(parent, true).map_err(error)?,
            }
        }
        active(signal)?;
        target
            .scope
            .write(&target.relative, bytes, mode, expected)
            .map_err(error)
    }

    fn readBytes(&self, target: Target) -> FileResult<Vec<u8>> {
        match target.scope.read(&target.relative, usize::MAX) {
            Ok(bytes) => return Ok(bytes),
            Err(e) if e.code() != "ENOENT" => return Err(error(e)),
            _ => (),
        }
        let path = target.absolute.to_str().ok_or("文件路径不是有效的 UTF-8")?;
        let nfd = path.nfd().collect::<String>();
        static clock: LazyLock<regex::Regex> =
            LazyLock::new(|| regex::Regex::new(r"(?i) (AM|PM)\.").expect("固定路径模式"));
        let adjusted = clock.replace_all(path, "\u{202f}$1.");
        for alias in [
            adjusted.into_owned(),
            nfd.clone(),
            path.replace('\'', "’"),
            nfd.replace('\'', "’"),
        ] {
            if alias == path {
                continue;
            }
            // 变体须重新走目录授权。尤其不能借文件名归一化读取受限的全局技能目录。
            let candidate = self.resolve(&alias, false, false)?;
            match candidate.scope.read(&candidate.relative, usize::MAX) {
                Ok(data) => return Ok(data),
                Err(e) if e.code() == "ENOENT" => (),
                Err(e) => return Err(error(e)),
            }
        }
        Err("ENOENT".into())
    }
}

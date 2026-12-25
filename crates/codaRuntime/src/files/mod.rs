//! 宿主已审查本次调用后，使用同一个插件状态、根目录和文件权威执行。
#![allow(non_snake_case, non_upper_case_globals)]
mod edit;
mod image;
mod output;
mod paths;
mod search;

use coda_core::storage::{FileKind, FileMeta, WriteMode};
use coda_docs::{
    extract::{
        ExtractCacheKey, extractDocumentText, getCachedExtraction, maxInputBytes,
        putCachedExtraction,
    },
    format::{DocFormat, detectBinaryDocument, documentFormatByName},
};
pub use image::ImageOptions;
pub use paths::{FileGrant, WorkspaceFiles, checkProtectedPathKey, checkProtectedPaths};
use paths::{Target, error};
use ring::digest::{SHA256, digest};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

pub type FileResult<T> = Result<T, String>;

/// 未安装、未启用、加载失败或已交给 v2 的实例均传 Unavailable。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceMode {
    Unavailable,
    ReadOnly,
    ReadWrite,
}

/// 宿主在每次执行前获取新快照。跨线程传递快照，执行文件操作时只借用其中的列表。
pub type FilePolicyProvider = Arc<dyn Fn() -> anyhow::Result<FilePolicySnapshot> + Send + Sync>;

pub struct FilePolicySnapshot {
    pub mode: WorkspaceMode,
    pub protectedPaths: Vec<PathBuf>,
    pub openDocuments: Vec<PathBuf>,
    pub builtinSkills: Vec<String>,
}

impl FilePolicySnapshot {
    pub fn asPolicy(&self) -> FilePolicy<'_> {
        FilePolicy {
            mode: self.mode,
            protectedPaths: &self.protectedPaths,
            openDocuments: &self.openDocuments,
            builtinSkills: &self.builtinSkills,
        }
    }
}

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

/// `read` 工具的预检结果：图片/纯文本/缓存命中直接完成，二进制/富格式文档交给异步隔离抽取子进程。
enum ReadPrepared {
    Done(Value),
    NeedsExtract {
        path: String,
        bytes: Vec<u8>,
        format: DocFormat,
        cacheKey: Option<ExtractCacheKey>,
        offset: usize,
        limit: usize,
    },
}

impl WorkspaceFiles {
    /// 统一异步执行入口（供内置 `files` 工具、`FileExecutor`、插件执行器与对外 `/mcp` 共用）：
    /// - `read` 先在阻塞线程池校验边界并查 32 MiB 进程内抽取缓存；命中二进制/富格式文档时切回异步层走隔离抽取子进程，再复用 `output::page` 分页；
    /// - 其余工具沿用 `spawn_blocking` 调用同步 `execute`。
    pub async fn executeAsync(
        self: Arc<Self>,
        name: String,
        args: Value,
        policy: FilePolicySnapshot,
        imageOptions: ImageOptions,
        signal: CancellationToken,
    ) -> FileResult<Value> {
        active(&signal)?;
        if name != "read" {
            return tokio::task::spawn_blocking(move || {
                self.execute(&name, &args, &policy.asPolicy(), &imageOptions, &signal)
            })
            .await
            .map_err(|err| err.to_string())?;
        }
        let prepCancel = signal.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            self.prepareRead(&args, &policy.asPolicy(), &imageOptions, &prepCancel)
        })
        .await
        .map_err(|err| err.to_string())??;

        match prepared {
            ReadPrepared::Done(value) => Ok(value),
            ReadPrepared::NeedsExtract {
                path,
                bytes,
                format,
                cacheKey,
                offset,
                limit,
            } => {
                let extracted = extractDocumentText(&path, bytes, format, Some(&signal))
                    .await
                    .map_err(|err| {
                        if err.code == "CANCELLED" {
                            "Operation aborted".to_owned()
                        } else {
                            err.message
                        }
                    })?;
                if let Some(key) = cacheKey {
                    putCachedExtraction(key, Arc::from(extracted.as_str()));
                }
                output::page(extracted.as_bytes(), &path, offset, limit)
            }
        }
    }

    fn prepareRead(
        &self,
        args: &Value,
        policy: &FilePolicy,
        imageOptions: &ImageOptions,
        signal: &CancellationToken,
    ) -> FileResult<ReadPrepared> {
        active(signal)?;
        if !policy.mode.permits("read") {
            return Err("工作区文件工具未启用，或当前配置不允许此操作".into());
        }
        if !args.is_object() {
            return Err("工具参数须为对象".into());
        }
        let path = match args.get("path") {
            Some(Value::String(s)) => s.as_str(),
            _ => return Err("path 须为字符串".into()),
        };
        let offset = number(args, "offset", 1)?;
        let limit = number(args, "limit", usize::MAX)?;
        let target = self.resolve(path, false, true)?;
        let (resolved, meta) = self.statExisting(target)?;
        if meta.kind != FileKind::File {
            // 让底层读接口返回与既有行为一致的错误。
            let _ = resolved.scope.read(&resolved.relative, 0).map_err(error)?;
        }
        let canonicalPath = coda_core::path::canonicalizePath(&resolved.absolute)
            .unwrap_or_else(|_| resolved.absolute.clone());
        let cacheKey = ExtractCacheKey {
            canonicalPath,
            sizeBytes: meta.size,
            mtimeNanos: i128::from(meta.modifiedMs).saturating_mul(1_000_000),
        };
        if let Some(cached) = getCachedExtraction(&cacheKey) {
            return Ok(ReadPrepared::Done(output::page(
                cached.as_bytes(),
                path,
                offset,
                limit,
            )?));
        }

        let extBinary = documentFormatByName(path).filter(|f| f.isBinaryDocument());
        if extBinary.is_some() && meta.size > maxInputBytes as u64 {
            return Err(format!(
                "读取文档 {path} 失败：文档超过 100 MB 解析上限，请缩小体积后重试"
            ));
        }

        let readLimit = if extBinary.is_some() {
            maxInputBytes.saturating_add(1)
        } else {
            usize::MAX
        };
        let bytes = resolved
            .scope
            .read(&resolved.relative, readLimit)
            .map_err(error)?;
        active(signal)?;
        if let Some(result) = image::read(&bytes, imageOptions)? {
            return Ok(ReadPrepared::Done(result));
        }
        if let Some(format) = detectBinaryDocument(path, "", &bytes) {
            if bytes.len() > maxInputBytes {
                return Err(format!(
                    "读取文档 {path} 失败：文档超过 100 MB 解析上限，请缩小体积后重试"
                ));
            }
            if bytes.is_empty() {
                return Err(format!("读取文档 {path} 失败：文档不能为空"));
            }
            let matchedCacheKey = (bytes.len() as u64 == meta.size).then_some(cacheKey);
            return Ok(ReadPrepared::NeedsExtract {
                path: path.to_owned(),
                bytes,
                format,
                cacheKey: matchedCacheKey,
                offset,
                limit,
            });
        }
        Ok(ReadPrepared::Done(output::page(
            &bytes, path, offset, limit,
        )?))
    }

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
                let mode = match args.get("overwrite") {
                    None | Some(Value::Bool(false)) => WriteMode::Exclusive,
                    Some(Value::Bool(true)) => WriteMode::Atomic,
                    _ => return Err("overwrite 须为布尔值".into()),
                };
                self.save(&target, content.as_bytes(), policy, mode, None, signal)?;
                let action = if mode == WriteMode::Exclusive { "created" } else { "wrote to" };
                Ok(text(&format!("Successfully {action} {path}")))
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

    /// 供 `assets` 服务的 `sourcePath` 读取当前授予工作区内的普通文件，继承既有读边界。
    pub(crate) fn readWorkspaceFile(&self, path: &str, maxBytes: usize) -> FileResult<Vec<u8>> {
        let target = self.resolve(path, false, true)?;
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

    /// 单独授权只新建的宿主操作时，目标一旦存在就由 OS 原子返回 EEXIST。
    pub fn createExclusive(
        &self,
        path: &str,
        content: &[u8],
        policy: &FilePolicy,
        signal: &CancellationToken,
    ) -> FileResult<String> {
        if !policy.mode.permits("write") {
            return Err("当前配置不允许写文件".into());
        }
        let target = self.resolve(path, true, true)?;
        self.save(
            &target,
            content,
            policy,
            WriteMode::Exclusive,
            None,
            signal,
        )?;
        Ok(target.relative)
    }

    /// 原生执行 `workspaceFiles`（列目录、新建目录、重命名、删除、读写 20 MB 以内二进制文件）。
    /// 与旧 TS `executeWorkspaceFiles` 保持相同的权限、打开文档保护与只读校验。
    pub fn executeWorkspaceFiles(
        &self,
        args: &Value,
        policy: &FilePolicy,
        signal: &CancellationToken,
    ) -> FileResult<Value> {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        active(signal)?;
        if policy.mode == WorkspaceMode::Unavailable {
            return Err("工作区文件工具未启用或加载失败".into());
        }
        let Some(obj) = args.as_object() else {
            return Err("工具参数须为对象".into());
        };
        for key in obj.keys() {
            if !matches!(
                key.as_str(),
                "action" | "path" | "target" | "recursive" | "base64" | "exclusive"
            ) {
                return Err(format!("未知参数：{key}"));
            }
        }
        let action = obj
            .get("action")
            .and_then(Value::as_str)
            .ok_or("action 无效")?;
        if !matches!(
            action,
            "list" | "mkdir" | "rename" | "remove" | "readBinary" | "writeBinary"
        ) {
            return Err("action 无效".into());
        }
        let readOnly = matches!(action, "list" | "readBinary");
        if !readOnly && policy.mode == WorkspaceMode::ReadOnly {
            return Err("当前工作区文件工具为只读模式".into());
        }
        let path = match obj.get("path") {
            None => "",
            Some(Value::String(s)) if s.encode_utf16().count() <= 4096 => s.as_str(),
            _ => return Err("path 无效".into()),
        };
        let recursive = match obj.get("recursive") {
            None => false,
            Some(Value::Bool(b)) => *b,
            _ => return Err("recursive 须为布尔值".into()),
        };
        let exclusive = match obj.get("exclusive") {
            None => true,
            Some(Value::Bool(b)) => *b,
            _ => return Err("exclusive 须为布尔值".into()),
        };
        active(signal)?;
        let source = self.resolve(path, !readOnly, false)?;
        match action {
            "list" => {
                let entries = source.scope.list(&source.relative).map_err(error)?;
                let list: Vec<Value> = entries
                    .into_iter()
                    .map(|item| {
                        json!({
                            "name": item.name,
                            "type": if item.kind == FileKind::Directory { "directory" } else { "file" }
                        })
                    })
                    .collect();
                Ok(Value::Array(list))
            }
            "readBinary" => {
                let meta = source.scope.stat(&source.relative).map_err(error)?;
                if meta.kind != FileKind::File || meta.size > 20 * 1024 * 1024 {
                    return Err("文件必须是不超过20MB的普通文件".into());
                }
                let bytes = source
                    .scope
                    .read(&source.relative, 20 * 1024 * 1024)
                    .map_err(error)?;
                Ok(json!({ "path": path, "base64": STANDARD.encode(&bytes) }))
            }
            "writeBinary" => {
                let encoded = match obj.get("base64") {
                    Some(Value::String(s)) if s.len() <= 28_000_000 => s.as_str(),
                    None => return Err("写入二进制文件需要 base64".into()),
                    _ => return Err("base64 无效或超出上限".into()),
                };
                let bytes = STANDARD
                    .decode(encoded)
                    .map_err(|_| "base64 编码无效".to_owned())?;
                if bytes.len() > 20 * 1024 * 1024 {
                    return Err("文件不能超过20MB".into());
                }
                let mode = if exclusive {
                    WriteMode::Exclusive
                } else {
                    WriteMode::Atomic
                };
                self.save(&source, &bytes, policy, mode, None, signal)?;
                Ok(json!({ "success": true }))
            }
            "mkdir" => {
                self.writable(&source, policy, None)?;
                active(signal)?;
                if recursive && source.scope.directoryExists(&source.relative).map_err(error)? {
                    return Ok(json!({ "success": true }));
                }
                source
                    .scope
                    .mkdir(&source.relative, recursive)
                    .map_err(error)?;
                Ok(json!({ "success": true }))
            }
            "rename" => {
                let targetPath = match obj.get("target") {
                    Some(Value::String(s)) if !s.is_empty() && s.encode_utf16().count() <= 4096 => {
                        s.as_str()
                    }
                    None => return Err("重命名需要提供 args.target".into()),
                    _ => return Err("target 无效".into()),
                };
                self.writable(&source, policy, None)?;
                let destination = self.resolve(targetPath, true, false)?;
                self.writable(&destination, policy, None)?;
                if !std::ptr::eq(source.scope, destination.scope) {
                    return Err("不能跨工作区根重命名文件".into());
                }
                active(signal)?;
                source
                    .scope
                    .moveEntry(&source.relative, &destination.relative, true)
                    .map_err(error)?;
                Ok(json!({ "success": true }))
            }
            "remove" => {
                self.writable(&source, policy, None)?;
                active(signal)?;
                source
                    .scope
                    .remove(&source.relative, recursive)
                    .map_err(error)?;
                Ok(json!({ "success": true }))
            }
            _ => unreachable!(),
        }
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
            .map_err(|e| {
                if mode == WriteMode::Exclusive && e.code() == "EEXIST" {
                    "EEXIST：目标已存在，已停止写入，未覆盖原文件".into()
                } else {
                    error(e)
                }
            })
    }

    fn statExisting<'a>(&'a self, target: Target<'a>) -> FileResult<(Target<'a>, FileMeta)> {
        match target.scope.stat(&target.relative) {
            Ok(meta) => return Ok((target, meta)),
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
            match candidate.scope.stat(&candidate.relative) {
                Ok(meta) => return Ok((candidate, meta)),
                Err(e) if e.code() == "ENOENT" => (),
                Err(e) => return Err(error(e)),
            }
        }
        Err("ENOENT".into())
    }

    fn readBytes(&self, target: Target) -> FileResult<Vec<u8>> {
        let (resolved, _) = self.statExisting(target)?;
        resolved
            .scope
            .read(&resolved.relative, usize::MAX)
            .map_err(error)
    }
}

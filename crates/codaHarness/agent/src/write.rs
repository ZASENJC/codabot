//! 写入：在目标旁建临时文件，内容由「复制现有文件第 i 块」与「字面字节」两种步骤拼成，fsync 后原子改名就位。
//! 只允许写绑定根之内，父级路径不得穿过符号链接；被覆盖的旧版本先硬链接（跨设备时复制）进远端回收目录
//! `<缓存根>/trash/<绑定>/<日期>/<批次>/<相对路径>`（与同步引擎既有回收语义一致）。
//! 一个文件可分多次请求写入（`final=false` 续写），期间助手只保留一个进行中的写入。

use crate::paths::{cacheRoot, openRegular, openRoot, resolve, validRel};
use crate::rules::tempPrefix;
use crate::{Fail, Reply, Request, Session};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static counter: AtomicU64 = AtomicU64::new(0);

/// 写入步骤：`{"c": 块序号}` 复制现有文件的一块；`{"l": 长度}` 取载荷里接下来的字面字节。
#[derive(Deserialize)]
pub struct Step {
    pub c: Option<u64>,
    pub l: Option<u64>,
}

/// 远端回收目录参数（与同步引擎的 `<缓存根>/trash/<绑定>/<日期>/<批次>/` 对应）。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashSpec {
    pub bindingId: String,
    pub date: String,
    pub batch: String,
    pub reason: String,
}

pub struct Pending {
    rel: String,
    abs: PathBuf,
    temp: PathBuf,
    file: File,
    src: Option<File>,
    srcSize: u64,
    srcMtimeNs: i128,
    blockSize: u64,
    hasher: Sha256,
    written: u64,
}

impl Pending {
    pub fn abort(self) {
        let _ = std::fs::remove_file(&self.temp);
    }
}

fn mtimeNs(meta: &std::fs::Metadata) -> i128 {
    i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec())
}

/// 逐级确认父目录是真实目录（不穿过符号链接），缺失则创建。
fn ensureParents(root: &Path, rel: &str) -> Result<(), Fail> {
    let mut cur = root.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for part in &parts[..parts.len() - 1] {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(Fail::new("badPath", "路径的上级不是普通目录（含符号链接）")),
            Err(_) => std::fs::create_dir(&cur).map_err(Fail::io)?,
        }
    }
    Ok(())
}

fn begin(root: &Path, request: &Request) -> Result<Pending, Fail> {
    ensureParents(root, &request.path)?;
    let abs = resolve(root, &request.path)?;
    let (src, srcSize, srcMtimeNs) = match std::fs::symlink_metadata(&abs) {
        Ok(meta) if meta.is_file() => {
            let (file, meta) = openRegular(&abs)?;
            (Some(file), meta.len(), mtimeNs(&meta))
        }
        Ok(_) => return Err(Fail::new("notFile", "目标不是普通文件")),
        Err(_) => (None, 0, 0),
    };
    if let Some(expected) = request.baseSize
        && (src.is_none() || srcSize != expected || request.baseMtimeNs.is_some_and(|m| m != srcMtimeNs))
    {
        return Err(Fail::new("baseChanged", "远端文件已变化"));
    }
    let name = format!("{tempPrefix}{}-{}", std::process::id(), counter.fetch_add(1, Ordering::Relaxed));
    let temp = abs.with_file_name(name);
    let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp).map_err(Fail::io)?;
    Ok(Pending { rel: request.path.clone(), abs, temp, file, src, srcSize, srcMtimeNs, blockSize: request.blockSize, hasher: Sha256::new(), written: 0 })
}

fn copyBlock(p: &mut Pending, index: u64) -> Result<(), Fail> {
    let src = p.src.as_mut().ok_or_else(|| Fail::new("badArg", "没有可复制的现有文件"))?;
    let start = index.checked_mul(p.blockSize).filter(|s| *s < p.srcSize).ok_or_else(|| Fail::new("badArg", "复制块超出文件范围"))?;
    let len = p.blockSize.min(p.srcSize - start);
    src.seek(SeekFrom::Start(start)).map_err(Fail::io)?;
    let mut buf = vec![0u8; len as usize];
    src.read_exact(&mut buf).map_err(Fail::io)?;
    put(p, &buf)
}

fn put(p: &mut Pending, bytes: &[u8]) -> Result<(), Fail> {
    p.file.write_all(bytes).map_err(Fail::io)?;
    p.hasher.update(bytes);
    p.written += bytes.len() as u64;
    Ok(())
}

fn applySteps(p: &mut Pending, steps: &[crate::write::Step], payload: &[u8]) -> Result<(), Fail> {
    let mut cursor = 0usize;
    for step in steps {
        match (step.c, step.l) {
            (Some(index), None) => copyBlock(p, index)?,
            (None, Some(len)) => {
                let end = cursor.checked_add(len as usize).filter(|e| *e <= payload.len()).ok_or_else(|| Fail::new("badArg", "字面载荷不足"))?;
                put(p, &payload[cursor..end])?;
                cursor = end;
            }
            _ => return Err(Fail::new("badArg", "步骤必须恰有 c 或 l 之一")),
        }
    }
    if cursor != payload.len() {
        return Err(Fail::new("badArg", "字面载荷与步骤不符"));
    }
    Ok(())
}

fn safeName(text: &str) -> bool {
    (1..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn dirMode(path: &Path) -> Result<(), Fail> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(Fail::io)
}

/// 旧版本入回收目录：先硬链接，跨设备时复制。
fn keepOld(spec: &TrashSpec, rel: &str, abs: &Path) -> Result<(), Fail> {
    let dateOk = spec.date.len() == 10 && spec.date.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    if !safeName(&spec.bindingId) || !safeName(&spec.batch) || !dateOk || spec.reason.len() > 16 || !spec.reason.bytes().all(|b| b.is_ascii_lowercase()) {
        return Err(Fail::new("badArg", "回收目录参数无效"));
    }
    let batchDir = cacheRoot()?.join("trash").join(&spec.bindingId).join(&spec.date).join(&spec.batch);
    let target = batchDir.join(rel);
    dirMode(target.parent().unwrap_or(&batchDir))?;
    let reason = batchDir.join(".reason");
    if !reason.exists() {
        std::fs::write(&reason, &spec.reason).map_err(Fail::io)?;
    }
    if std::fs::hard_link(abs, &target).is_err() {
        std::fs::copy(abs, &target).map_err(Fail::io)?;
    }
    Ok(())
}

fn finish(root: &Path, p: Pending, request: &Request) -> Result<Reply, Fail> {
    let _ = root;
    p.file.sync_all().map_err(Fail::io)?;
    let sha = crate::digest::hex(&p.hasher.clone().finalize());
    if request.expectSha.as_deref().is_some_and(|expected| expected != sha) {
        return Err(Fail::new("shaMismatch", "写入内容与期望摘要不符"));
    }
    let current = std::fs::symlink_metadata(&p.abs);
    if p.src.is_some() && !current.as_ref().is_ok_and(|m| m.is_file() && m.len() == p.srcSize && mtimeNs(m) == p.srcMtimeNs) {
        return Err(Fail::new("baseChanged", "写入期间远端文件已变化"));
    }
    if p.src.is_none() && current.is_ok() {
        return Err(Fail::new("baseChanged", "写入期间目标已出现"));
    }
    let trashed = match (&request.trash, p.src.is_some()) {
        (Some(spec), true) => {
            keepOld(spec, &p.rel, &p.abs)?;
            true
        }
        _ => false,
    };
    let mode = if request.mode == 0 { 0o644 } else { request.mode & 0o777 };
    std::fs::set_permissions(&p.temp, std::fs::Permissions::from_mode(mode)).map_err(Fail::io)?;
    std::fs::rename(&p.temp, &p.abs).map_err(Fail::io)?;
    if let Some(parent) = p.abs.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(Reply::json(json!({"done": true, "sha256": sha, "size": p.written, "trashed": trashed})))
}

/// `write`：见模块说明。任何失败都会丢弃进行中的写入与临时文件。
pub fn write(session: &mut Session, request: &Request, payload: &[u8]) -> Result<Reply, Fail> {
    if !validRel(&request.path) {
        return Err(Fail::new("badPath", "非法相对路径"));
    }
    if session.write.as_ref().is_some_and(|p| p.rel != request.path)
        && let Some(old) = session.write.take()
    {
        old.abort();
    }
    let root = openRoot(&request.root)?;
    let mut pending = match session.write.take() {
        Some(p) => p,
        None => begin(&root, request)?,
    };
    if let Err(fail) = applySteps(&mut pending, &request.ops, payload) {
        pending.abort();
        return Err(fail);
    }
    if !request.finish {
        let written = pending.written;
        session.write = Some(pending);
        return Ok(Reply::json(json!({"done": false, "written": written})));
    }
    let temp = pending.temp.clone();
    let result = finish(&root, pending, request);
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

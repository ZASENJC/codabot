//! `/api/workspaces/files/{list,read,write,mkdir,remove,rename,copy}`。
use super::{
    super::{Control, Fail, text},
    Op, Out, Scope,
    assets::compareNames,
    audio, blocking, choice, flag,
    fsPath::{self, badRequest, coded, forbidden, ioFail},
    optional, rawBody, sendFile, textSnapshot,
};
use axum::{
    Json,
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::IntoResponse,
};
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use serde_json::{Map, Value, json};
use std::{fs, io, path::Path};

const maxSnapshotBytes: u64 = 20 * 1024 * 1024;
const maxRawBytes: usize = 100 * 1024 * 1024;
const maxAudioBytes: usize = 128 * 1024 * 1024;
const maxCopyDepth: usize = 128;

pub(super) fn handle(op: Op, scope: &Scope, input: &Map<String, Value>) -> Result<Out, Fail> {
    let directory = text(input, "directory", 1, 4096)?;
    match op {
        Op::FileList => list(scope, directory, optional(input, "path", 0, 4096)?),
        Op::FileMkdir => {
            let path = text(input, "path", 0, 4096)?;
            mkdir(scope, directory, path, flag(input, "recursive")?)
        }
        Op::FileRemove => {
            let path = text(input, "path", 0, 4096)?;
            remove(scope, directory, path, flag(input, "recursive")?)
        }
        Op::FileRename | Op::FileCopy => {
            let path = text(input, "path", u8::from(op == Op::FileCopy).into(), 4096)?;
            let target = text(input, "target", 1, 4096)?;
            transfer(op, scope, directory, path, target)
        }
        _ => Err(super::super::unavailable()),
    }
}

fn list(scope: &Scope, directory: &str, path: Option<&str>) -> Result<Out, Fail> {
    let (root, path) = scope.file(directory, path.unwrap_or_default(), false)?;
    let _guard = fsPath::readLock(&path)?;
    let mut total = 0;
    let mut entries = Vec::new();
    for entry in fs::read_dir(&path).map_err(ioFail)? {
        let entry = entry.map_err(ioFail)?;
        total += 1;
        let kind = entry.file_type().map_err(ioFail)?;
        if kind.is_file() || kind.is_dir() {
            entries.push((
                entry.file_name().to_string_lossy().into_owned(),
                fsPath::relative(&root, &entry.path()),
                if kind.is_dir() { "directory" } else { "file" },
            ));
        }
    }
    entries.sort_by(|a, b| compareNames(&a.0, &b.0));
    let entries: Vec<Value> = entries
        .into_iter()
        .map(|(name, path, kind)| json!({"name": name, "path": path, "type": kind}))
        .collect();
    Ok(Out::Data(json!({
        "directory": root.to_string_lossy(),
        "empty": total == 0,
        "entries": entries,
    })))
}

/// 逐段创建；目录已存在时不申请写锁，避免与其中正在进行的会话占有冲突。
fn mkdirRecursive(root: &Path, requested: &str) -> Result<(), Fail> {
    let segments = fsPath::normalize(requested)?;
    if segments.is_empty() {
        return Err(badRequest("不能修改工作区根目录"));
    }
    let mut current = root.to_path_buf();
    for (index, segment) in segments.iter().enumerate() {
        let next = current.join(segment);
        let check = |info: fs::Metadata| {
            if info.is_symlink() {
                return Err(forbidden("不能通过符号链接操作文件"));
            }
            if !info.is_dir() {
                let kind = if index + 1 < segments.len() {
                    io::ErrorKind::NotADirectory
                } else {
                    io::ErrorKind::AlreadyExists
                };
                return Err(ioFail(kind.into()));
            }
            Ok(())
        };
        match fsPath::lstat(&next)? {
            Some(info) => check(info)?,
            None => {
                let key = PathKey::resolve(&next).map_err(|_| super::super::unavailable())?;
                let _guard = WriteQueue::global()
                    .acquireLocal(&[key], LockKind::Write, false, None, None)
                    .map_err(|_| {
                        coded(
                            StatusCode::CONFLICT,
                            "文件正在使用，请等待操作完成",
                            "EBUSY",
                        )
                    })?;
                if let Err(error) = fs::create_dir(&next) {
                    if error.kind() != io::ErrorKind::AlreadyExists {
                        return Err(ioFail(error));
                    }
                    check(fs::symlink_metadata(&next).map_err(ioFail)?)?;
                }
            }
        }
        current = fsPath::canonical(&next)?;
        if !fsPath::isWithin(root, &current) {
            return Err(forbidden("只能操作当前工作区内的文件"));
        }
    }
    Ok(())
}

fn mkdir(scope: &Scope, directory: &str, requested: &str, recursive: bool) -> Result<Out, Fail> {
    let (root, path) = scope.file(directory, requested, recursive)?;
    fsPath::protectRoot(&root, &path)?;
    if recursive {
        fsPath::assertAncestorsIdle(&path)?;
        fsPath::assertLease(&root, scope.lease.as_deref())?;
        mkdirRecursive(&root, requested)?;
    } else {
        let _guard = fsPath::writeLock(&[&path])?;
        fsPath::assertLease(&root, scope.lease.as_deref())?;
        let path = fsPath::resolve(&root, requested, false)?;
        fsPath::protectRoot(&root, &path)?;
        fs::create_dir(&path).map_err(ioFail)?;
    }
    Ok(Out::Data(Value::Null))
}

fn remove(scope: &Scope, directory: &str, requested: &str, recursive: bool) -> Result<Out, Fail> {
    let (root, path) = scope.file(directory, requested, false)?;
    fsPath::protectRoot(&root, &path)?;
    let _guard = fsPath::writeLock(&[&path])?;
    fsPath::assertLease(&root, scope.lease.as_deref())?;
    let info = fs::symlink_metadata(&path).map_err(ioFail)?;
    let removed = match (info.is_dir(), recursive) {
        (true, true) => fs::remove_dir_all(&path),
        (true, false) => fs::remove_dir(&path),
        (false, _) => fs::remove_file(&path),
    };
    removed.map_err(ioFail)?;
    Ok(Out::Data(Value::Null))
}

fn transfer(
    op: Op,
    scope: &Scope,
    directory: &str,
    path: &str,
    requested: &str,
) -> Result<Out, Fail> {
    let (root, source) = scope.file(directory, path, false)?;
    let mut target = fsPath::resolve(&root, requested, false)?;
    fsPath::protectRoot(&root, &source)?;
    fsPath::protectRoot(&root, &target)?;
    if op == Op::FileRename {
        // 保留请求里的大小写：解析结果取父目录，文件名取请求值。
        if let (Some(parent), Some(name)) = (
            target.parent(),
            fsPath::lexical(&root, requested).file_name(),
        ) {
            target = parent.join(name);
        }
    }
    let _guard = fsPath::writeLock(&[&source, &target])?;
    fsPath::assertLease(&root, scope.lease.as_deref())?;
    if op == Op::FileRename {
        fsPath::rename(&source, &target)?;
        return Ok(Out::Data(Value::Null));
    }
    let info = fs::symlink_metadata(&source).map_err(ioFail)?;
    if !info.is_file() && !info.is_dir() {
        return Err(forbidden("只能复制普通文件或文件夹"));
    }
    if info.is_file() {
        fsPath::copyExclusive(&source, &target)?;
        return Ok(Out::Data(Value::Null));
    }
    if fsPath::isWithin(&source, &target) {
        return Err(badRequest("不能把文件夹复制到自身或子目录"));
    }
    fs::create_dir(&target).map_err(ioFail)?;
    if let Err(cause) = copyTree(&source, &source, &target, 0) {
        // ACT: 失败保留已复制内容，不递归回滚删除可能被外部加入文件的目标目录。
        let message = format!(
            "复制未完成，已复制的内容保留在 {}。{}",
            target.to_string_lossy(),
            cause.error.message
        );
        let body = json!({
            "code": 500,
            "data": {"code": "ECOPYINCOMPLETE", "partial": true, "target": requested},
            "message": message,
        });
        return Ok(Out::Raw(
            (StatusCode::INTERNAL_SERVER_ERROR, Json(body)).into_response(),
        ));
    }
    Ok(Out::Data(Value::Null))
}

fn copyTree(root: &Path, source: &Path, target: &Path, depth: usize) -> Result<(), Fail> {
    for entry in fs::read_dir(source).map_err(ioFail)? {
        let entry = entry.map_err(ioFail)?;
        let kind = entry.file_type().map_err(ioFail)?;
        let path = entry.path();
        if depth >= maxCopyDepth
            || (!kind.is_file() && !kind.is_dir())
            || !fsPath::isWithin(root, &fsPath::canonical(&path)?)
        {
            return Err(forbidden("不能复制包含符号链接或特殊文件的文件夹"));
        }
        let next = target.join(entry.file_name());
        if kind.is_dir() {
            fs::create_dir(&next).map_err(ioFail)?;
            copyTree(root, &path, &next, depth + 1)?;
        } else {
            fsPath::copyExclusive(&path, &next)?;
        }
    }
    Ok(())
}

/// `z.coerce.number().int().positive().max(20 MiB)`。
fn snapshotLimit(input: &Map<String, Value>) -> Result<Option<u64>, Fail> {
    let Some(value) = input.get("maxBytes") else {
        return Ok(None);
    };
    value
        .as_str()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|n| n.fract() == 0.0 && *n > 0.0 && *n <= maxSnapshotBytes as f64)
        .map(|n| Some(n as u64))
        .ok_or_else(|| super::super::invalidField("maxBytes"))
}

pub(super) async fn read(
    scope: Scope,
    parts: &Parts,
    input: Map<String, Value>,
) -> Result<Out, Fail> {
    let directory = text(&input, "directory", 1, 4096)?.to_owned();
    let requested = text(&input, "path", 0, 4096)?.to_owned();
    let snapshot = choice(&input, "snapshot", &["true"])?.is_some();
    let limit = snapshotLimit(&input)?;
    let (path, content) = blocking(move || {
        let (_, path) = scope.file(&directory, &requested, false)?;
        let info = fs::symlink_metadata(&path).map_err(ioFail)?;
        if !info.is_file() {
            return Err(coded(StatusCode::BAD_REQUEST, "只能读取文件", "ENOTFILE"));
        }
        if !snapshot {
            return Ok((path, None));
        }
        let tooLarge = || {
            fsPath::fail(
                StatusCode::PAYLOAD_TOO_LARGE,
                "文件超过本次文本读取的大小限制",
            )
        };
        if limit.is_some_and(|max| info.len() > max) {
            return Err(tooLarge());
        }
        let _guard = fsPath::readLock(&path)?;
        let bytes = fs::read(&path).map_err(ioFail)?;
        if limit.is_some_and(|max| bytes.len() as u64 > max) {
            return Err(tooLarge());
        }
        let content = textSnapshot::decode(&bytes)?;
        Ok((path, Some(content)))
    })
    .await?;
    if let Some(content) = content {
        return Ok(Out::Data(content));
    }
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    sendFile::send(path, &parts.method, &parts.headers, headers)
        .await
        .map(Out::Raw)
}

/// 专用音频结果写入：只接受 `assets/<36 位>/audio.<ext>`。
fn audioExtension(path: &str) -> Option<&str> {
    let (id, file) = path.strip_prefix("assets/")?.split_once('/')?;
    let extension = file.strip_prefix("audio.")?;
    (id.len() == 36
        && id
            .bytes()
            .all(|b| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && ["mp3", "wav", "flac", "aac", "m4a", "ogg", "opus"].contains(&extension))
    .then_some(extension)
}

pub(super) async fn write(
    control: &Control,
    scope: Scope,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let query = super::super::queryMap(parts);
    let directory = text(&query, "directory", 1, 4096)?.to_owned();
    let requested = text(&query, "path", 0, 4096)?.to_owned();
    let exclusive = choice(&query, "exclusive", &["true", "false"])?;
    let expected = match query.get("expectedRevision") {
        None => None,
        Some(Value::String(v))
            if v.len() == 64 && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            Some(v.clone())
        }
        Some(_) => return Err(super::super::invalidField("expectedRevision")),
    };
    let encoding = choice(&query, "encoding", textSnapshot::encodings)?.map(str::to_owned);
    let audio = choice(&query, "purpose", &["audioResult"])?.is_some();
    let extension = audioExtension(&requested).map(str::to_owned);
    let exclusive = exclusive == Some("true");
    if audio && (!exclusive || expected.is_some() || encoding.is_some() || extension.is_none()) {
        return Err(badRequest("音频结果路径或写入方式无效"));
    }
    let limit = if audio { maxAudioBytes } else { maxRawBytes };
    let bytes = rawBody(parts, body, limit).await?;
    let language = scope.caller.language.clone();
    let result = blocking(move || {
        let (root, path) = scope.file(&directory, &requested, false)?;
        fsPath::protectRoot(&root, &path)?;
        let _guard = fsPath::writeLock(&[&path])?;
        fsPath::assertLease(&root, scope.lease.as_deref())?;
        if let Some(extension) = extension.filter(|_| audio) {
            audio::validate(&scope.data, &bytes, &extension)?;
        }
        if let Some(expected) = &expected {
            let previous = match fs::read(&path) {
                Ok(previous) => previous,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(coded(
                        StatusCode::CONFLICT,
                        "文件已被删除或移动，未覆盖磁盘内容",
                        "ESTALE",
                    ));
                }
                Err(error) => return Err(ioFail(error)),
            };
            if &textSnapshot::revision(&previous) != expected {
                return Err(coded(
                    StatusCode::CONFLICT,
                    "文件已被其他编辑器修改，当前修改已保留，请重新载入磁盘版本或另存副本",
                    "ESTALE",
                ));
            }
        }
        let bytes = textSnapshot::encode(bytes, encoding.as_deref())?;
        fsPath::writeAtomic(&path, &bytes, exclusive)?;
        Ok(Out::Data(expected.map_or(
            Value::Null,
            |_| json!({"revision": textSnapshot::revision(&bytes)}),
        )))
    })
    .await;
    // 缺少 FFmpeg 时直接经原生事件流通知页面弹出安装提示；非桌面目标回退旧通道。
    if let Err(failure) = &result
        && failure.error.code.as_deref() == Some(audio::ffmpegRequired)
    {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            let _ = &language;
            control.ffmpeg.notifyRequired();
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = control
                .relay
                .call("ffmpegRequired", Value::Object(Map::new()), &language)
                .await;
        }
    }
    result
}

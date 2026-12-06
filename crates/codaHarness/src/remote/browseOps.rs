//! 远端文件栏的单步操作（设计 §6.9）：路径解析、列目录、预览、新建目录与删除，全部走该主机的 SFTP 会话。

use super::RemoteError;
use super::sftp::{self, Governor, SftpLink};
use super::syncApi::{FilePreview, FileStatItem, PreviewKind, RemoteFileEntry, RemoteFileKind, RemoteFileList, fileListMax, imagePreviewMax, textPreviewMax};
use base64::Engine;
use bytes::Bytes;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{File, FileAttributes, FileType, StatusCode};
use tokio::sync::mpsc;

pub(super) fn pathInvalid(message: impl Into<String>) -> RemoteError {
    RemoteError::new(400, Some("PATH_INVALID"), message)
}

pub(super) fn notFound() -> RemoteError {
    RemoteError::notFound("FILE_NOT_FOUND", "远端路径不存在")
}

/// SFTP 错误归为不含路径与凭据的中文说明；`fallback` 为其余错误使用的契约错误码。
pub(super) fn mapError(error: SftpError, fallback: Option<&'static str>) -> RemoteError {
    match &error {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => notFound(),
            StatusCode::PermissionDenied => RemoteError::new(403, None, "远端拒绝访问（权限不足）"),
            StatusCode::ConnectionLost | StatusCode::NoConnection => RemoteError::conflict("NOT_CONNECTED", "与远端的连接已中断"),
            _ => RemoteError::new(502, fallback, "远端文件操作失败"),
        },
        SftpError::Timeout => RemoteError::new(504, None, "远端响应超时"),
        _ => RemoteError::new(502, fallback, "SFTP 传输出错"),
    }
}

/// 传输类错误已是中文说明的 [`RemoteError`]，查询类错误经这里映射。
fn op<T>(result: Result<T, SftpError>) -> Result<T, RemoteError> {
    result.map_err(|error| mapError(error, None))
}

// ---- 路径 ----

/// 把用户输入归一为远端绝对路径：`~` 与相对路径以家目录为基准，折叠 `.` 与 `..`（不访问远端）。
pub(super) fn normalize(home: &str, input: &str) -> Result<String, RemoteError> {
    let text = input.trim();
    if text.is_empty() || text.contains('\0') || text.len() > 4096 {
        return Err(pathInvalid("路径为空或含有非法字符"));
    }
    let joined = match text {
        "~" => home.to_owned(),
        _ if text.starts_with("~/") => format!("{home}/{}", &text[2..]),
        _ if text.starts_with('~') => return Err(pathInvalid("不支持 ~用户名 写法，请使用绝对路径")),
        _ if text.starts_with('/') => text.to_owned(),
        _ => format!("{home}/{text}"),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}

pub(super) fn joinPath(dir: &str, name: &str) -> String {
    if dir == "/" { format!("/{name}") } else { format!("{dir}/{name}") }
}

pub(super) fn parentOf(path: &str) -> Option<String> {
    if path == "/" {
        return None;
    }
    let cut = path.rfind('/').unwrap_or(0);
    Some(if cut == 0 { "/".to_owned() } else { path[..cut].to_owned() })
}

pub(super) fn baseName(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

/// 家目录（SFTP 会话的起始目录）。
pub(super) async fn homeDir(link: &SftpLink) -> Result<String, RemoteError> {
    realPath(link, ".").await
}

pub(super) async fn realPath(link: &SftpLink, path: &str) -> Result<String, RemoteError> {
    let name = op(link.raw.realpath(path.to_owned()).await)?;
    let file = name.files.into_iter().next().ok_or_else(notFound)?;
    Ok(file.filename)
}

// ---- 条目 ----

pub(super) fn kindOf(attrs: &FileAttributes) -> RemoteFileKind {
    match attrs.permissions.map(FileType::from) {
        Some(FileType::Dir) => RemoteFileKind::Dir,
        Some(FileType::File) => RemoteFileKind::File,
        Some(FileType::Symlink) => RemoteFileKind::Symlink,
        _ => RemoteFileKind::Other,
    }
}

fn entryOf(name: String, attrs: &FileAttributes) -> RemoteFileEntry {
    RemoteFileEntry {
        name,
        kind: kindOf(attrs),
        size: attrs.size.unwrap_or(0),
        mtime: attrs.mtime.map_or(0, i64::from),
        mode: attrs.permissions.unwrap_or(0) & 0o7777,
        target: None,
    }
}

pub(super) async fn lstat(link: &SftpLink, path: &str) -> Result<FileAttributes, RemoteError> {
    Ok(op(link.raw.lstat(path.to_owned()).await)?.attrs)
}

pub(super) async fn stat(link: &SftpLink, path: &str) -> Result<FileAttributes, RemoteError> {
    Ok(op(link.raw.stat(path.to_owned()).await)?.attrs)
}

/// 路径不存在时返回 `None`，其余错误照常上抛。
pub(super) async fn lstatOpt(link: &SftpLink, path: &str) -> Result<Option<FileAttributes>, RemoteError> {
    match lstat(link, path).await {
        Ok(attrs) => Ok(Some(attrs)),
        Err(error) if error.code == Some("FILE_NOT_FOUND") => Ok(None),
        Err(error) => Err(error),
    }
}

/// 读完一个目录的全部条目（含 `.` 与 `..` 之外的所有项，文件名按 UTF-8 宽松解码）。
pub(super) async fn readDirAll(link: &SftpLink, path: &str) -> Result<Vec<(String, FileAttributes)>, RemoteError> {
    let handle = op(link.raw.opendir(path.to_owned()).await)?.handle;
    let mut entries = Vec::new();
    let outcome = loop {
        match link.raw.readdir(handle.clone()).await {
            Ok(batch) => entries.extend(batch.files.into_iter().filter_map(namedEntry)),
            Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => break Ok(()),
            Err(error) => break Err(mapError(error, None)),
        }
    };
    let _ = link.raw.close(handle).await;
    outcome.map(|()| entries)
}

fn namedEntry(file: File) -> Option<(String, FileAttributes)> {
    let name = file.filename;
    (name != "." && name != "..").then_some((name, file.attrs))
}

/// 解析并校验一个已存在的远端目录（上传目标）。
pub(super) async fn existingDir(link: &SftpLink, input: &str) -> Result<String, RemoteError> {
    let path = normalize(&homeDir(link).await?, input)?;
    if kindOf(&stat(link, &path).await?) != RemoteFileKind::Dir {
        return Err(pathInvalid("上传目标不是目录"));
    }
    Ok(path)
}

// ---- 列目录 ----

/// 解析要列的目录：显式路径按输入解析；缺省取主机默认目录，失败时退回家目录。
async fn listTarget(link: &SftpLink, home: &str, input: Option<&str>, fallbackDir: Option<&str>) -> Result<String, RemoteError> {
    if let Some(text) = input.filter(|text| !text.trim().is_empty()) {
        return realPath(link, &normalize(home, text)?).await;
    }
    if let Some(Ok(path)) = fallbackDir.map(|dir| normalize(home, dir))
        && let Ok(real) = realPath(link, &path).await
    {
        return Ok(real);
    }
    Ok(home.to_owned())
}

pub(super) async fn listDir(link: &SftpLink, hostId: &str, input: Option<&str>, defaultDir: Option<&str>, showHidden: bool) -> Result<RemoteFileList, RemoteError> {
    let home = homeDir(link).await?;
    let path = listTarget(link, &home, input, defaultDir).await?;
    if kindOf(&stat(link, &path).await?) != RemoteFileKind::Dir {
        return Err(pathInvalid("该路径不是目录"));
    }
    let mut entries: Vec<RemoteFileEntry> = readDirAll(link, &path).await?.into_iter().filter(|(name, _)| showHidden || !name.starts_with('.')).map(|(name, attrs)| entryOf(name, &attrs)).collect();
    entries.sort_by(|a, b| (a.kind != RemoteFileKind::Dir).cmp(&(b.kind != RemoteFileKind::Dir)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name)));
    let truncated = entries.len() > fileListMax;
    entries.truncate(fileListMax);
    fillTargets(link, &path, &mut entries).await;
    Ok(RemoteFileList { hostId: hostId.to_owned(), parent: parentOf(&path), path, entries, truncated })
}

/// 并发读取符号链接的指向（失败的略过，指向留空）。
async fn fillTargets(link: &SftpLink, dir: &str, entries: &mut [RemoteFileEntry]) {
    let jobs: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.kind == RemoteFileKind::Symlink)
        .map(|(index, entry)| {
            let (raw, path) = (link.raw.clone(), joinPath(dir, &entry.name));
            (index, tokio::spawn(async move { raw.readlink(path).await }))
        })
        .collect();
    for (index, job) in jobs {
        let target = job.await.ok().and_then(Result::ok).and_then(|name| name.files.into_iter().next()).map(|file| file.filename);
        entries[index].target = target;
    }
}

// ---- 预览 ----

/// 图片魔数 → mime。
fn imageMime(head: &[u8]) -> Option<&'static str> {
    match head {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => Some("image/bmp"),
        [0, 0, 1, 0, n, 0, ..] if *n > 0 => Some("image/x-icon"),
        _ => None,
    }
}

/// 读取文件前 `size` 字节到内存（走与传输相同的流水线与前台让路）。
pub(super) async fn readHead<F: Fn() -> bool>(link: &SftpLink, path: &str, size: u64, governor: &mut Governor<F>) -> Result<Vec<u8>, RemoteError> {
    let (tx, mut rx) = mpsc::channel::<Bytes>(8);
    let reader = async {
        let result = sftp::readFile(link, path, size, governor, &tx, |_| {}).await;
        drop(tx);
        result
    };
    let drain = async {
        let mut all = Vec::new();
        while let Some(chunk) = rx.recv().await {
            all.extend_from_slice(&chunk);
        }
        all
    };
    let (result, bytes) = tokio::join!(reader, drain);
    result.map(|_| bytes)
}

/// 文本判定：不含 NUL，且按 UTF-8 解码的替换字符不超过 1%。被截断时先去掉末尾不完整的字符。
fn decodeText(mut bytes: &[u8], truncated: bool) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    if truncated
        && let Err(error) = std::str::from_utf8(bytes)
        && error.error_len().is_none()
    {
        bytes = &bytes[..error.valid_up_to()];
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let bad = text.chars().filter(|c| *c == '\u{fffd}').count();
    (bad * 100 <= text.chars().count()).then_some(text)
}

pub(super) async fn previewFile<F: Fn() -> bool>(link: &SftpLink, home: &str, input: &str, governor: &mut Governor<F>) -> Result<FilePreview, RemoteError> {
    let path = normalize(home, input)?;
    let attrs = stat(link, &path).await?;
    let size = attrs.size.unwrap_or(0);
    let result = |kind, text, data: Option<(String, &'static str)>, truncated| FilePreview {
        path: path.clone(),
        kind,
        size,
        text,
        dataBase64: data.as_ref().map(|(b64, _)| b64.clone()),
        mime: data.map(|(_, mime)| mime.to_owned()),
        truncated,
    };
    match kindOf(&attrs) {
        RemoteFileKind::Dir => return Err(pathInvalid("目录不能预览")),
        RemoteFileKind::File => {}
        _ => return Ok(result(PreviewKind::Binary, None, None, false)),
    }
    let head = readHead(link, &path, size.min(textPreviewMax), governor).await?;
    if let Some(mime) = imageMime(&head) {
        if size > imagePreviewMax {
            return Ok(result(PreviewKind::TooLarge, None, None, false));
        }
        let all = if size as usize == head.len() { head } else { readHead(link, &path, size, governor).await? };
        let encoded = base64::engine::general_purpose::STANDARD.encode(&all);
        return Ok(result(PreviewKind::Image, None, Some((encoded, mime)), false));
    }
    let truncated = size > textPreviewMax;
    Ok(match decodeText(&head, truncated) {
        Some(text) => result(PreviewKind::Text, Some(text), None, truncated),
        None => result(PreviewKind::Binary, None, None, false),
    })
}

// ---- 批量查询类型 ----

/// 批量查询路径类型（跟随符号链接），各项并发发出：不存在、无权访问与不合法的输入记为缺省，连接中断与超时照常上抛。
pub(super) async fn statPaths(link: &SftpLink, inputs: &[String]) -> Result<Vec<FileStatItem>, RemoteError> {
    let needsHome = inputs.iter().any(|input| !input.trim().starts_with('/'));
    let home = if needsHome { homeDir(link).await? } else { String::new() };
    let tasks: Vec<_> = inputs
        .iter()
        .map(|input| {
            let path = normalize(&home, input).ok();
            let raw = link.raw.clone();
            let task = path.clone().map(|path| tokio::spawn(async move { raw.stat(path).await }));
            (input, path, task)
        })
        .collect();
    let mut items = Vec::with_capacity(tasks.len());
    for (input, path, task) in tasks {
        let (Some(path), Some(task)) = (path, task) else {
            items.push(FileStatItem { path: input.clone(), kind: None });
            continue;
        };
        let reply = task.await.map_err(|_| RemoteError::new(504, None, "远端响应超时"))?;
        let kind = match reply {
            Ok(found) => Some(kindOf(&found.attrs)),
            Err(error) => {
                let mapped = mapError(error, None);
                if mapped.status == 504 || mapped.code == Some("NOT_CONNECTED") {
                    return Err(mapped);
                }
                None
            }
        };
        items.push(FileStatItem { path, kind });
    }
    Ok(items)
}

// ---- 新建目录 ----

pub(super) async fn makeDir(link: &SftpLink, input: &str) -> Result<RemoteFileEntry, RemoteError> {
    let home = homeDir(link).await?;
    let path = normalize(&home, input)?;
    if lstatOpt(link, &path).await?.is_some() {
        return Err(RemoteError::conflict("FILE_EXISTS", "同名文件或目录已存在"));
    }
    op(link.raw.mkdir(path.clone(), FileAttributes::empty()).await)?;
    Ok(entryOf(baseName(&path).to_owned(), &lstat(link, &path).await?))
}

// ---- 删除 ----

/// 归一并校验待删路径：去重，去掉已被其祖先覆盖的项，拒绝根目录、家目录及其祖先（含符号链接解析后）。
async fn deletePlan(link: &SftpLink, home: &str, inputs: &[String]) -> Result<Vec<String>, RemoteError> {
    let mut paths: Vec<String> = Vec::new();
    for input in inputs {
        let path = normalize(home, input)?;
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    let all = paths.clone();
    paths.retain(|path| !all.iter().any(|other| other != path && path.starts_with(&format!("{}/", other.trim_end_matches('/')))));
    for path in &paths {
        ensureDeletable(link, home, path).await?;
    }
    Ok(paths)
}

async fn ensureDeletable(link: &SftpLink, home: &str, path: &str) -> Result<(), RemoteError> {
    let Some(parent) = parentOf(path) else { return Err(pathInvalid("不能删除根目录")) };
    let resolved = joinPath(&realPath(link, &parent).await?, baseName(path));
    let covers = |candidate: &str| candidate == "/" || candidate == home || home.starts_with(&format!("{}/", candidate.trim_end_matches('/')));
    if covers(path) || covers(&resolved) {
        return Err(pathInvalid("不能删除根目录、家目录或它们的上级目录"));
    }
    Ok(())
}

pub(super) async fn deleteAll(link: &SftpLink, inputs: &[String]) -> Result<Vec<String>, RemoteError> {
    let home = homeDir(link).await?;
    let paths = deletePlan(link, &home, inputs).await?;
    for path in &paths {
        lstat(link, path).await?;
    }
    for path in &paths {
        removeTree(link, path).await?;
    }
    Ok(paths)
}

/// 删除文件、符号链接本身或整个目录树（不跟随符号链接）。
async fn removeTree(link: &SftpLink, path: &str) -> Result<(), RemoteError> {
    if kindOf(&lstat(link, path).await?) != RemoteFileKind::Dir {
        return op(link.raw.remove(path.to_owned()).await.map(|_| ()));
    }
    let mut dirs = vec![path.to_owned()];
    let mut scan = vec![path.to_owned()];
    while let Some(dir) = scan.pop() {
        let mut files = Vec::new();
        for (name, attrs) in readDirAll(link, &dir).await? {
            let child = joinPath(&dir, &name);
            if kindOf(&attrs) == RemoteFileKind::Dir {
                dirs.push(child.clone());
                scan.push(child);
            } else {
                files.push(child);
            }
        }
        removeFiles(link, files).await?;
    }
    for dir in dirs.into_iter().rev() {
        op(link.raw.rmdir(dir).await)?;
    }
    Ok(())
}

/// 同时在途的删除请求上限（同一连接上的终端输入不被成批请求挤占）。
const removeBatch: usize = 64;

/// 分批并发删除文件（SFTP 请求流水线，免得大目录逐个等往返）。
async fn removeFiles(link: &SftpLink, files: Vec<String>) -> Result<(), RemoteError> {
    for batch in files.chunks(removeBatch) {
        removeBatchOf(link, batch).await?;
    }
    Ok(())
}

async fn removeBatchOf(link: &SftpLink, files: &[String]) -> Result<(), RemoteError> {
    let jobs: Vec<_> = files
        .iter()
        .cloned()
        .map(|file| {
            let raw = link.raw.clone();
            tokio::spawn(async move { raw.remove(file).await })
        })
        .collect();
    let mut failure = None;
    for job in jobs {
        match job.await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => failure = failure.or(Some(mapError(error, None))),
            Err(_) => failure = failure.or(Some(RemoteError::new(500, None, "删除任务被中断"))),
        }
    }
    failure.map_or(Ok(()), Err)
}

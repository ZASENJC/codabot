//! 远端文件栏的批量传输（设计 §6.9）：上传本机文件与目录、下载远端文件与目录。
//! 文件一律先写临时名再改名；写远端复用 `sftp::writeFile`，读远端用 `sftp::readFile`，同一连接上前台输入优先。

use super::api::{Event, UploadStatus};
use super::browseOps::{baseName, joinPath, kindOf, lstatOpt, mapError, pathInvalid, readDirAll, stat};
use super::opCancel::{CancelSignal, cancelledAfter, isCancelled};
use super::sftp::{self, Governor, SftpLink};
use super::syncApi::{FileProgress, FileSkip, FileSkipReason, FileTransferItem, FileTransferResult, RemoteFileKind};
use super::uploads::spawnDiskReader;
use super::{RemoteError, RemoteHub};
use bytes::Bytes;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// `files.progress` 运行中状态的最短间隔。
const progressInterval: Duration = Duration::from_millis(100);

fn skip(path: impl Into<String>, reason: FileSkipReason) -> FileSkip {
    FileSkip { path: path.into(), reason }
}

fn transferFailed(message: impl Into<String>) -> RemoteError {
    RemoteError::new(502, Some("UPLOAD_FAILED"), message)
}

// ---- 进度 ----

/// 一次批量操作的进度广播：只在前端给了 `opId` 时发送。
pub(super) struct OpProgress<'a> {
    hub: &'a RemoteHub,
    hostId: &'a str,
    opId: Option<&'a str>,
    total: u64,
    base: u64,
    last: Instant,
    /// 最近一个文件名，随结束事件一起回报。
    name: String,
}

impl<'a> OpProgress<'a> {
    pub(super) fn new(hub: &'a RemoteHub, hostId: &'a str, opId: Option<&'a str>, total: u64) -> Self {
        Self { hub, hostId, opId, total, base: 0, last: Instant::now() - progressInterval, name: String::new() }
    }

    pub(super) fn emit(&mut self, name: &str, done: u64, status: UploadStatus, error: Option<String>) {
        let Some(opId) = self.opId else { return };
        if status == UploadStatus::Running && self.last.elapsed() < progressInterval {
            return;
        }
        self.last = Instant::now();
        let progress = FileProgress { hostId: self.hostId.to_owned(), opId: opId.to_owned(), name: name.to_owned(), done, total: self.total, status, error };
        self.hub.streams.broadcast(Event::FilesProgress { progress });
    }

    fn running(&mut self, name: &str, inFile: u64) {
        if self.name != name {
            self.name = name.to_owned();
        }
        self.emit(name, self.base + inFile, UploadStatus::Running, None);
    }

    fn fileDone(&mut self, size: u64) {
        self.base += size;
    }

    pub(super) fn finish(&mut self, result: &Result<(), RemoteError>) {
        let name = self.name.clone();
        match result {
            Ok(()) => self.emit(&name, self.total, UploadStatus::Done, None),
            Err(error) => {
                let status = if isCancelled(error) { UploadStatus::Cancelled } else { UploadStatus::Failed };
                self.emit(&name, self.base, status, Some(error.message.clone()));
            }
        }
    }
}

// ---- 上传：本机遍历 ----

pub(super) enum LocalKind {
    Dir,
    File { size: u64, mode: u32 },
}

pub(super) struct LocalNode {
    local: PathBuf,
    /// 相对于远端目标目录的路径（`/` 分隔）。
    rel: String,
    kind: LocalKind,
}

#[derive(Default)]
pub(super) struct LocalPlan {
    pub(super) nodes: Vec<LocalNode>,
    pub(super) skipped: Vec<FileSkip>,
    pub(super) total: u64,
}

#[cfg(unix)]
fn localMode(meta: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt;
    (meta.mode() & 0o777) | 0o600
}

#[cfg(not(unix))]
fn localMode(_meta: &std::fs::Metadata) -> u32 {
    0o644
}

/// 遍历要上传的本机路径（阻塞）：目录递归，符号链接与特殊文件记为 `unsupported`，不存在记为 `notFound`。
pub(super) fn walkLocal(paths: &[String]) -> Result<LocalPlan, RemoteError> {
    let mut plan = LocalPlan::default();
    for text in paths {
        let path = Path::new(text);
        if !path.is_absolute() {
            return Err(pathInvalid("本机路径必须是绝对路径"));
        }
        match path.file_name().and_then(|name| name.to_str()) {
            Some(name) => walkNode(path, name.to_owned(), &mut plan),
            None => plan.skipped.push(skip(text, FileSkipReason::Unsupported)),
        }
    }
    Ok(plan)
}

fn walkNode(path: &Path, rel: String, plan: &mut LocalPlan) {
    let shown = path.to_string_lossy().into_owned();
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) => {
            let reason = if error.kind() == std::io::ErrorKind::NotFound { FileSkipReason::NotFound } else { FileSkipReason::Unsupported };
            return plan.skipped.push(skip(shown, reason));
        }
    };
    let kind = meta.file_type();
    if kind.is_dir() {
        plan.nodes.push(LocalNode { local: path.to_owned(), rel: rel.clone(), kind: LocalKind::Dir });
        walkChildren(path, &rel, plan);
    } else if kind.is_file() {
        plan.total += meta.len();
        plan.nodes.push(LocalNode { local: path.to_owned(), rel, kind: LocalKind::File { size: meta.len(), mode: localMode(&meta) } });
    } else {
        plan.skipped.push(skip(shown, FileSkipReason::Unsupported));
    }
}

fn walkChildren(dir: &Path, rel: &str, plan: &mut LocalPlan) {
    let Ok(read) = std::fs::read_dir(dir) else { return plan.skipped.push(skip(dir.to_string_lossy(), FileSkipReason::Unsupported)) };
    let mut children: Vec<PathBuf> = read.filter_map(|entry| entry.ok().map(|entry| entry.path())).collect();
    children.sort();
    for child in children {
        match child.file_name().and_then(|name| name.to_str()) {
            Some(name) => walkNode(&child, format!("{rel}/{name}"), plan),
            None => plan.skipped.push(skip(child.to_string_lossy(), FileSkipReason::Unsupported)),
        }
    }
}

// ---- 上传：执行 ----

impl RemoteHub {
    /// 按计划上传；取消时已传完的文件保留，本次新建而仍为空的远端目录删掉。
    pub(super) async fn runUpload<F: Fn() -> bool>(&self, link: &SftpLink, destDir: &str, mut plan: LocalPlan, overwrite: bool, governor: &mut Governor<F>, progress: &mut OpProgress<'_>) -> Result<FileTransferResult, RemoteError> {
        let mut result = FileTransferResult { done: Vec::new(), skipped: std::mem::take(&mut plan.skipped) };
        let mut made: Vec<String> = Vec::new();
        match self.putNodes(link, destDir, plan.nodes, overwrite, governor, progress, &mut result, &mut made).await {
            Ok(()) => Ok(result),
            Err(error) if isCancelled(&error) => {
                for dir in made.into_iter().rev() {
                    let _ = link.raw.rmdir(dir).await;
                }
                Err(cancelledAfter(result.done.len()))
            }
            Err(error) => Err(error),
        }
    }

    /// 逐个把本机节点写到远端目录（目录先建，同名按 `overwrite` 处理）；新建的目录记入 `made`。
    #[allow(clippy::too_many_arguments)]
    async fn putNodes<F: Fn() -> bool>(&self, link: &SftpLink, destDir: &str, nodes: Vec<LocalNode>, overwrite: bool, governor: &mut Governor<F>, progress: &mut OpProgress<'_>, result: &mut FileTransferResult, made: &mut Vec<String>) -> Result<(), RemoteError> {
        let FileTransferResult { done, skipped } = result;
        let mut blocked: Vec<String> = Vec::new();
        for node in nodes {
            governor.cancel().check()?;
            if blocked.iter().any(|rel| node.rel.starts_with(&format!("{rel}/"))) {
                continue;
            }
            let remote = joinPath(destDir, &node.rel);
            let existing = lstatOpt(link, &remote).await?;
            let shown = node.local.to_string_lossy().into_owned();
            match node.kind {
                LocalKind::Dir => match existing {
                    None => {
                        link.raw.mkdir(remote.clone(), FileAttributes::empty()).await.map_err(|e| mapError(e, Some("UPLOAD_FAILED")))?;
                        made.push(remote);
                    }
                    Some(attrs) if kindOf(&attrs) == RemoteFileKind::Dir => {}
                    Some(_) => {
                        blocked.push(node.rel);
                        skipped.push(skip(shown, FileSkipReason::Exists));
                    }
                },
                LocalKind::File { size, mode } => {
                    if existing.as_ref().is_some_and(|attrs| !overwrite || kindOf(attrs) == RemoteFileKind::Dir) {
                        skipped.push(skip(shown, FileSkipReason::Exists));
                        continue;
                    }
                    let name = baseName(&remote).to_owned();
                    self.putFile(link, &node.local, &remote, mode, !overwrite, governor, |sent| progress.running(&name, sent)).await?;
                    progress.fileDone(size);
                    done.push(FileTransferItem { localPath: shown, remotePath: remote, size });
                }
            }
        }
        Ok(())
    }

    /// 单个文件：写临时名、改名为最终名；失败时清掉临时文件，传输类错误丢弃 SFTP 会话以便下次重建。
    /// `keep`：未要求覆盖时，传输期间目标处新出现的同名文件也不覆盖。
    #[allow(clippy::too_many_arguments)]
    async fn putFile<F: Fn() -> bool>(&self, link: &SftpLink, local: &Path, remote: &str, mode: u32, keep: bool, governor: &mut Governor<F>, onSent: impl FnMut(u64)) -> Result<(), RemoteError> {
        let dir = super::browseOps::parentOf(remote).unwrap_or_else(|| "/".to_owned());
        let temp = joinPath(&dir, &format!(".{}.part", &uuid::Uuid::new_v4().simple().to_string()[..12]));
        let mut pieces = spawnDiskReader(local.to_owned(), u64::MAX);
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        let written = sftp::writeFile(link, &temp, flags, Some(mode), &mut pieces, governor, onSent).await;
        if let Err(error) = written {
            sftp::removeQuiet(link, &temp).await;
            return Err(error);
        }
        if let Err(error) = self.settle(link, &temp, remote, keep).await {
            sftp::removeQuiet(link, &temp).await;
            return Err(error);
        }
        Ok(())
    }
}

// ---- 下载：远端遍历 ----

#[derive(Clone)]
pub(super) struct DownFile {
    remote: String,
    local: PathBuf,
    size: u64,
    mode: u32,
    mtime: i64,
}

#[derive(Default)]
pub(super) struct DownPlan {
    dirs: Vec<PathBuf>,
    files: Vec<DownFile>,
    pub(super) skipped: Vec<FileSkip>,
    pub(super) total: u64,
    /// 顶层项落在本机的路径（拖出时交给系统拖拽）。
    pub(super) tops: Vec<PathBuf>,
}

/// 远端名字能否安全地作为本机路径的一段（拒绝任何会逃出目标目录的写法）。
fn safeName(name: &str) -> bool {
    let bad = |c: char| c == '/' || c == '\0' || (cfg!(windows) && matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'));
    !name.is_empty() && name != "." && name != ".." && !name.chars().any(bad)
}

enum Clash {
    Free,
    Merge,
    Blocked,
}

/// 本机目标是否可写入：符号链接一律不跟随（视为冲突），目录与目录合并，文件仅在 `overwrite` 时替换。
fn localClash(local: &Path, wantDir: bool, overwrite: bool) -> Clash {
    let Ok(meta) = std::fs::symlink_metadata(local) else { return Clash::Free };
    let kind = meta.file_type();
    match (kind.is_symlink(), kind.is_dir(), wantDir) {
        (true, _, _) => Clash::Blocked,
        (_, true, true) => Clash::Merge,
        (_, false, false) if overwrite && kind.is_file() => Clash::Free,
        _ => Clash::Blocked,
    }
}

/// 本机目标目录必须是已存在的绝对路径目录。
fn checkLocalDir(localDir: &str) -> Result<PathBuf, RemoteError> {
    let dir = PathBuf::from(localDir);
    if !dir.is_absolute() {
        return Err(pathInvalid("本机目录必须是绝对路径"));
    }
    match std::fs::metadata(&dir) {
        Ok(meta) if meta.is_dir() => Ok(dir),
        Ok(_) => Err(pathInvalid("本机目标不是目录")),
        Err(_) => Err(RemoteError::notFound("FILE_NOT_FOUND", "本机目标目录不存在")),
    }
}

/// 遍历要下载的远端路径（已是绝对路径），生成计划；不下载任何内容。
/// 累计大小一旦超过 `limit` 即停止遍历（拖出暂存据此尽早拒绝，不把整棵大目录走完）。
pub(super) async fn planDownload(link: &SftpLink, remotePaths: &[String], localDir: &str, overwrite: bool, limit: u64, cancel: &CancelSignal) -> Result<DownPlan, RemoteError> {
    let root = checkLocalDir(localDir)?;
    let mut plan = DownPlan::default();
    for remote in remotePaths {
        if plan.total > limit {
            break;
        }
        let name = baseName(remote);
        if !safeName(name) {
            return Err(pathInvalid("远端路径没有可用作本机文件名的末段"));
        }
        let attrs = match stat(link, remote).await {
            Ok(attrs) => attrs,
            Err(error) if error.code == Some("FILE_NOT_FOUND") => {
                plan.skipped.push(skip(remote, FileSkipReason::NotFound));
                continue;
            }
            Err(error) => return Err(error),
        };
        planNode(link, remote, root.join(name), &attrs, overwrite, &mut plan, true, limit, cancel).await?;
    }
    Ok(plan)
}

#[allow(clippy::too_many_arguments)]
async fn planNode(link: &SftpLink, remote: &str, local: PathBuf, attrs: &FileAttributes, overwrite: bool, plan: &mut DownPlan, top: bool, limit: u64, cancel: &CancelSignal) -> Result<(), RemoteError> {
    let kind = kindOf(attrs);
    match kind {
        RemoteFileKind::File | RemoteFileKind::Dir => {}
        _ => {
            plan.skipped.push(skip(remote, FileSkipReason::Unsupported));
            return Ok(());
        }
    }
    let isDir = kind == RemoteFileKind::Dir;
    if matches!(localClash(&local, isDir, overwrite), Clash::Blocked) {
        plan.skipped.push(skip(remote, FileSkipReason::Exists));
        return Ok(());
    }
    if top {
        plan.tops.push(local.clone());
    }
    if !isDir {
        let size = attrs.size.unwrap_or(0);
        plan.total += size;
        plan.files.push(DownFile { remote: remote.to_owned(), local, size, mode: attrs.permissions.unwrap_or(0), mtime: attrs.mtime.map_or(0, i64::from) });
        return Ok(());
    }
    plan.dirs.push(local.clone());
    let mut stack = vec![(remote.to_owned(), local)];
    while let Some((dir, localDir)) = stack.pop() {
        if plan.total > limit {
            break;
        }
        cancel.check()?;
        for (name, child) in readDirAll(link, &dir).await? {
            let (childRemote, childLocal) = (joinPath(&dir, &name), localDir.join(&name));
            if !safeName(&name) {
                plan.skipped.push(skip(childRemote, FileSkipReason::Unsupported));
                continue;
            }
            planChild(&childRemote, childLocal, &child, overwrite, plan, &mut stack);
        }
    }
    Ok(())
}

/// 目录内的子项：只跟踪普通文件与子目录，符号链接与特殊文件跳过（避免环与越界）。
fn planChild(remote: &str, local: PathBuf, attrs: &FileAttributes, overwrite: bool, plan: &mut DownPlan, stack: &mut Vec<(String, PathBuf)>) {
    let kind = kindOf(attrs);
    if !matches!(kind, RemoteFileKind::File | RemoteFileKind::Dir) {
        return plan.skipped.push(skip(remote, FileSkipReason::Unsupported));
    }
    let isDir = kind == RemoteFileKind::Dir;
    if matches!(localClash(&local, isDir, overwrite), Clash::Blocked) {
        return plan.skipped.push(skip(remote, FileSkipReason::Exists));
    }
    if isDir {
        plan.dirs.push(local.clone());
        stack.push((remote.to_owned(), local));
    } else {
        let size = attrs.size.unwrap_or(0);
        plan.total += size;
        plan.files.push(DownFile { remote: remote.to_owned(), local, size, mode: attrs.permissions.unwrap_or(0), mtime: attrs.mtime.map_or(0, i64::from) });
    }
}

// ---- 下载：执行 ----

/// 写本机文件（阻塞）：先写同目录临时文件，写满且大小吻合后设权限与修改时间再改名；任何失败都清掉临时文件。
fn writeLocal(mut rx: mpsc::Receiver<Bytes>, file: &DownFile) -> std::io::Result<()> {
    let dir = file.local.parent().unwrap_or(Path::new("."));
    let temp = dir.join(format!(".{}.part", &uuid::Uuid::new_v4().simple().to_string()[..12]));
    let outcome = fillLocal(&mut rx, &temp, file);
    if outcome.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    outcome
}

fn fillLocal(rx: &mut mpsc::Receiver<Bytes>, temp: &Path, file: &DownFile) -> std::io::Result<()> {
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(temp)?;
    let mut written = 0u64;
    while let Some(chunk) = rx.blocking_recv() {
        out.write_all(&chunk)?;
        written += chunk.len() as u64;
    }
    out.flush()?;
    if written != file.size {
        return Err(std::io::Error::other("远端文件在下载过程中发生变化"));
    }
    let _ = out.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(file.mtime.max(0) as u64));
    drop(out);
    setLocalMode(temp, file.mode)?;
    std::fs::rename(temp, &file.local)
}

/// 保留可执行位：远端有任一执行位则本机为 0755，否则 0644（其余位不照搬，避免把别人的权限带到本机）。
#[cfg(unix)]
fn setLocalMode(path: &Path, remoteMode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if remoteMode & 0o111 != 0 { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn setLocalMode(_path: &Path, _remoteMode: u32) -> std::io::Result<()> {
    Ok(())
}

/// 建好计划里的本机目录（上级在前），返回其中原本不存在的。
fn makeLocalDirs(dirs: Vec<PathBuf>) -> std::io::Result<Vec<PathBuf>> {
    let mut made = Vec::new();
    for dir in dirs {
        let fresh = !dir.exists();
        std::fs::create_dir_all(&dir)?;
        if fresh {
            made.push(dir);
        }
    }
    Ok(made)
}

impl RemoteHub {
    /// 按计划下载：先建目录，再逐个文件边读边写。取消时已下完的文件保留，本次新建而仍为空的本机目录删掉。
    pub(super) async fn runDownload<F: Fn() -> bool>(&self, link: &SftpLink, plan: DownPlan, governor: &mut Governor<F>, progress: &mut OpProgress<'_>) -> Result<Vec<FileTransferItem>, RemoteError> {
        let dirs = plan.dirs;
        let made = tokio::task::spawn_blocking(move || makeLocalDirs(dirs)).await.map_err(|_| RemoteError::new(500, None, "创建本机目录被中断"))?.map_err(|_| RemoteError::new(500, None, "无法创建本机目录，请确认有写入权限"))?;
        let mut done = Vec::with_capacity(plan.files.len());
        for file in plan.files {
            let name = baseName(&file.remote).to_owned();
            let got = match governor.cancel().check() {
                Ok(()) => self.getFile(link, &file, governor, |got| progress.running(&name, got)).await,
                Err(error) => Err(error),
            };
            if let Err(error) = got {
                if !isCancelled(&error) {
                    return Err(error);
                }
                // 只删得掉空目录，已有下完文件的目录不受影响
                let _ = tokio::task::spawn_blocking(move || made.iter().rev().for_each(|dir| drop(std::fs::remove_dir(dir)))).await;
                return Err(cancelledAfter(done.len()));
            }
            progress.fileDone(file.size);
            done.push(FileTransferItem { localPath: file.local.to_string_lossy().into_owned(), remotePath: file.remote, size: file.size });
        }
        Ok(done)
    }

    async fn getFile<F: Fn() -> bool>(&self, link: &SftpLink, file: &DownFile, governor: &mut Governor<F>, onRead: impl FnMut(u64)) -> Result<(), RemoteError> {
        let (tx, rx) = mpsc::channel::<Bytes>(8);
        let target = file.clone();
        let writer = tokio::task::spawn_blocking(move || writeLocal(rx, &target));
        let read = sftp::readFile(link, &file.remote, file.size, governor, &tx, onRead).await;
        drop(tx);
        let wrote = writer.await.map_err(|_| RemoteError::new(500, None, "写本机文件被中断"))?;
        match (read, wrote) {
            (Ok(_), Ok(())) => Ok(()),
            (_, Err(error)) if error.kind() != std::io::ErrorKind::Other => Err(transferFailed(format!("写入本机文件失败：{}", localReason(&error)))),
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(transferFailed(format!("写入本机文件失败：{}", localReason(&error)))),
        }
    }
}

/// 本机 IO 错误的中文说明（不带路径）。
fn localReason(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => "没有写入权限",
        std::io::ErrorKind::StorageFull => "磁盘空间不足",
        std::io::ErrorKind::Other => "远端文件在下载过程中发生变化",
        _ => "本机写入出错",
    }
}

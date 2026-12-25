//! 文件与截图上传到远端（设计 §5.7、§6.12）：校验与命名、读取、流水线传输、配额淘汰与路径粘贴。
//! 远端写入只限 `<cacheRoot>/uploads/<key>/`（`keep` 模式例外：用户授权的 tmux 当前目录）。

use super::api::{Event, Persistence, TerminalStatus, TerminalView, UploadRequest, UploadResult, UploadStatus, UploadedFile};
use super::opCancel::{CancelSignal, isCancelled};
use super::remoteShell::{shellQuote, tmuxBase, validUploadKey};
use super::sftp::{self, Governor, Piece, SftpLink};
use sha2::{Digest, Sha256};
use super::sweep::{resolveRoot, runScript};
use super::{RemoteError, RemoteHub};
use base64::Engine;
use bytes::Bytes;
use parking_lot::Mutex;
use russh_sftp::protocol::OpenFlags;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// 单个文件上限。
const maxFileBytes: u64 = 200 * 1024 * 1024;
/// 单终端（上传目录键）配额。
const keyQuotaBytes: u64 = 1024 * 1024 * 1024;
/// 本机读取块大小。
const readBlock: usize = 256 * 1024;
/// 前台判定：最近这段时间内有真人输入。
const foregroundWindow: Duration = Duration::from_secs(3);
/// `upload.progress` 的最短间隔。
const progressInterval: Duration = Duration::from_millis(100);
/// 清洗后的文件名最大字符数。
const nameMaxChars: usize = 100;

/// 上传与清扫相关的中枢状态。
pub(crate) struct FilesState {
    links: tokio::sync::Mutex<HashMap<String, Arc<SftpLink>>>,
    roots: Mutex<HashMap<String, (u64, String)>>,
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub(super) tickers: Mutex<HashMap<String, JoinHandle<()>>>,
    /// 可取消的传输：（主机，`opId` 或 `uploadId`）→ 取消信号，见 `opCancel.rs`。
    pub(super) cancels: Mutex<HashMap<(String, String), CancelSignal>>,
}

impl FilesState {
    pub(crate) fn new() -> Self {
        Self {
            links: tokio::sync::Mutex::new(HashMap::new()),
            roots: Mutex::new(HashMap::new()),
            gates: Mutex::new(HashMap::new()),
            tickers: Mutex::new(HashMap::new()),
            cancels: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn cachedRoot(&self, hostId: &str, epoch: Option<u64>) -> Option<String> {
        let epoch = epoch?;
        self.roots.lock().get(hostId).filter(|(e, _)| *e == epoch).map(|(_, root)| root.clone())
    }

    pub(super) fn storeRoot(&self, hostId: &str, epoch: Option<u64>, root: &str) {
        if let Some(epoch) = epoch {
            self.roots.lock().insert(hostId.to_owned(), (epoch, root.to_owned()));
        }
    }

    /// 同一主机同一时刻只传一批，避免多批并行把在途量叠加。
    pub(super) fn gate(&self, hostId: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.gates.lock().entry(hostId.to_owned()).or_default().clone()
    }

    /// 连接断开后丢弃缓存的 SFTP 会话与缓存根目录。
    pub(super) async fn forgetHost(&self, hostId: &str) {
        self.links.lock().await.remove(hostId);
        self.roots.lock().remove(hostId);
        if let Some(ticker) = self.tickers.lock().remove(hostId) {
            ticker.abort();
        }
    }

    pub(super) async fn dropLink(&self, hostId: &str) {
        self.links.lock().await.remove(hostId);
    }
}

enum Source {
    Disk(PathBuf),
    Mem(Vec<u8>),
}

struct Item {
    uploadId: String,
    /// 原始文件名（回传给前端）。
    name: String,
    /// 清洗后的远端文件名。
    clean: String,
    source: Source,
    size: u64,
}

/// 一批上传的落点。
struct Target {
    hostId: String,
    terminalId: String,
    dir: String,
    keep: bool,
}

/// 文件名清洗：只保留字母数字与 `._-`，其余换成 `_`；不允许以 `.` 开头，限制长度并保留扩展名。
/// 流式 SHA-256 的十六进制摘要。
fn hexDigest(sha: Sha256) -> String {
    sha.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn sanitizeName(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut clean: String = base.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect();
    if clean.starts_with('.') {
        clean.replace_range(..1, "_");
    }
    if clean.chars().count() > nameMaxChars {
        let ext: String = clean.rsplit_once('.').map(|(_, e)| e.chars().take(12).collect()).unwrap_or_default();
        let stem: String = clean.chars().take(nameMaxChars - ext.chars().count() - 1).collect();
        clean = if ext.is_empty() { stem } else { format!("{stem}.{ext}") };
    }
    if clean.is_empty() { "file".to_owned() } else { clean }
}

fn tooLarge(name: &str) -> RemoteError {
    RemoteError::new(413, Some("UPLOAD_TOO_LARGE"), format!("文件“{name}”超过单个文件 200 MiB 的上限"))
}

fn newUploadId() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// 一次性校验并整理请求：本机路径须为普通文件，粘贴内容须为合法 base64。
fn planItems(request: &UploadRequest) -> Result<Vec<Item>, RemoteError> {
    let mut items = Vec::new();
    for path in &request.paths {
        let local = PathBuf::from(path);
        if !local.is_absolute() {
            return Err(RemoteError::bad("文件路径必须是本机绝对路径"));
        }
        let meta = std::fs::metadata(&local).map_err(|_| RemoteError::bad("无法读取本机文件，请确认路径存在且有读取权限"))?;
        if meta.is_dir() {
            return Err(RemoteError::bad("暂不支持上传文件夹，请选择普通文件"));
        }
        if !meta.is_file() {
            return Err(RemoteError::bad("只能上传普通文件"));
        }
        let name = local.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if meta.len() > maxFileBytes {
            return Err(tooLarge(&name));
        }
        items.push(Item { uploadId: newUploadId(), clean: sanitizeName(&name), name, size: meta.len(), source: Source::Disk(local) });
    }
    for blob in &request.blobs {
        let bytes = base64::engine::general_purpose::STANDARD.decode(blob.data.trim()).map_err(|_| RemoteError::bad("粘贴内容不是有效的 base64"))?;
        if bytes.len() as u64 > maxFileBytes {
            return Err(tooLarge(&blob.name));
        }
        let name = if blob.name.trim().is_empty() { "pasted".to_owned() } else { blob.name.clone() };
        items.push(Item { uploadId: newUploadId(), clean: sanitizeName(&name), name, size: bytes.len() as u64, source: Source::Mem(bytes) });
    }
    if items.is_empty() {
        return Err(RemoteError::bad("没有可上传的文件"));
    }
    Ok(items)
}

/// 启动读取方：边读边算 sha256，经有界通道交给传输方（本机不落临时副本）。
fn spawnReader(source: Source) -> mpsc::Receiver<Piece> {
    let (tx, rx) = mpsc::channel(4);
    match source {
        Source::Disk(path) => {
            tokio::task::spawn_blocking(move || readDisk(path, maxFileBytes, tx));
        }
        Source::Mem(bytes) => {
            tokio::spawn(readMem(bytes, tx));
        }
    }
    rx
}

/// 文件栏上传用：读本机文件，单文件不设 200 MiB 上限（`limit` 自行给定）。
pub(super) fn spawnDiskReader(path: PathBuf, limit: u64) -> mpsc::Receiver<Piece> {
    let (tx, rx) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || readDisk(path, limit, tx));
    rx
}

fn readDisk(path: PathBuf, limit: u64, tx: mpsc::Sender<Piece>) {
    let result = (|| -> Result<(String, u64), String> {
        let mut file = std::fs::File::open(&path).map_err(|_| "无法读取本机文件".to_owned())?;
        let (mut sha, mut size) = (Sha256::new(), 0u64);
        loop {
            let mut buf = vec![0u8; readBlock];
            let n = file.read(&mut buf).map_err(|_| "读取本机文件出错".to_owned())?;
            if n == 0 {
                return Ok((hexDigest(sha), size));
            }
            size += n as u64;
            if size > limit {
                return Err("文件在上传过程中变大并超过大小上限".to_owned());
            }
            buf.truncate(n);
            sha.update(&buf);
            if tx.blocking_send(Piece::Data(Bytes::from(buf))).is_err() {
                return Err("上传已取消".to_owned());
            }
        }
    })();
    let _ = tx.blocking_send(match result {
        Ok((sha, size)) => Piece::End { sha, size },
        Err(message) => Piece::Failed(message),
    });
}

async fn readMem(bytes: Vec<u8>, tx: mpsc::Sender<Piece>) {
    let mut sha = Sha256::new();
    sha.update(&bytes);
    let size = bytes.len() as u64;
    let bytes = Bytes::from(bytes);
    for start in (0..bytes.len()).step_by(readBlock) {
        let piece = bytes.slice(start..(start + readBlock).min(bytes.len()));
        if tx.send(Piece::Data(piece)).await.is_err() {
            return;
        }
    }
    let _ = tx.send(Piece::End { sha: hexDigest(sha), size }).await;
}

/// 单条路径的粘贴写法：只含安全字符时原样，否则加单引号。
pub(super) fn pasteWord(path: &str) -> String {
    if path.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'~' | b'+' | b'-')) { path.to_owned() } else { shellQuote(path) }
}

/// 上传目录的建立与配额淘汰脚本（`need` 为本批将写入的字节数）。
fn prepareScript(root: &str, key: &str, need: u64) -> String {
    format!(
        r#"umask 077
R={root}
D="$R/uploads/{key}"
mkdir -p -- "$D" || exit 2
chmod 700 -- "$R" "$R/uploads" "$D" || exit 2
cd "$D" || exit 2
set -f
list=$(ls -1tr)
total=0
for f in $list; do [ -f "$f" ] || continue; s=$(wc -c < "$f"); total=$((total+s)); done
for f in $list; do
  [ $((total+{need})) -le {quota} ] && break
  [ -f "$f" ] || continue
  s=$(wc -c < "$f"); rm -f -- "$f"; total=$((total-s))
done
exit 0
"#,
        root = shellQuote(root),
        quota = keyQuotaBytes,
    )
}

/// 进度广播：`running` 状态至多每 100 ms 一次，`done` / `failed` 立即发送。
struct Progress<'a> {
    hub: &'a RemoteHub,
    terminalId: &'a str,
    uploadId: String,
    name: &'a str,
    total: u64,
    last: Instant,
}

impl Progress<'_> {
    fn emit(&mut self, sent: u64, status: UploadStatus, error: Option<String>) {
        if status == UploadStatus::Running && self.last.elapsed() < progressInterval {
            return;
        }
        self.last = Instant::now();
        self.hub.streams.broadcast(Event::UploadProgress {
            terminalId: self.terminalId.to_owned(),
            uploadId: self.uploadId.clone(),
            name: self.name.to_owned(),
            sent,
            total: self.total,
            status,
            error,
        });
    }

    fn fail(&mut self, error: &RemoteError) {
        let status = if isCancelled(error) { UploadStatus::Cancelled } else { UploadStatus::Failed };
        self.emit(0, status, Some(error.message.clone()));
    }
}

impl RemoteHub {
    /// 该主机上任一终端最近 3 秒有真人输入（前台优先，设计 §6.12）。
    pub(super) fn humanActive(&self, hostId: &str) -> bool {
        self.terminals
            .list()
            .iter()
            .filter(|view| view.hostId == hostId)
            .filter_map(|view| self.terminals.find(&view.terminalId))
            .any(|term| term.lastHumanInput().is_some_and(|at| at.elapsed() < foregroundWindow))
    }

    /// 该主机上存活的本机终端对应的上传目录键（tmux 终端用会话名，普通终端用终端 id）。
    pub(super) fn liveUploadKeys(&self, hostId: &str) -> Vec<String> {
        self.terminals.list().into_iter().filter(|view| view.hostId == hostId && view.status != TerminalStatus::Ended).map(|view| uploadKey(&view)).collect()
    }

    /// 取（必要时重建）该主机当前连接代次的 SFTP 会话。
    pub(super) async fn sftpLink(&self, hostId: &str) -> Result<Arc<SftpLink>, RemoteError> {
        let epoch = self.connections.epoch(hostId).ok_or_else(|| RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"))?;
        let mut links = self.files.links.lock().await;
        if let Some(link) = links.get(hostId).filter(|link| link.epoch == epoch) {
            return Ok(link.clone());
        }
        let link = Arc::new(sftp::openLink(&self.connections, hostId).await?);
        links.insert(hostId.to_owned(), link.clone());
        Ok(link)
    }

    /// 上传文件到远端并把远端路径粘贴进终端（设计 §5.7）。取消其中任一文件即取消整次上传：其余不再传，路径不粘贴。
    pub async fn upload(&self, terminalId: &str, request: UploadRequest) -> Result<UploadResult, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let view = term.view();
        if view.status == TerminalStatus::Ended {
            return Err(RemoteError::conflict("TERMINAL_ENDED", "终端已结束"));
        }
        if view.status == TerminalStatus::Reconnecting {
            return Err(RemoteError::conflict("NOT_CONNECTED", "终端正在重连中，请稍后再试"));
        }
        let request_paste = request.paste != Some(false);
        let keep = request.keep;
        let items = tokio::task::spawn_blocking(move || planItems(&request)).await.map_err(|_| RemoteError::new(500, None, "整理上传请求失败"))??;
        let total: u64 = items.iter().map(|item| item.size).sum();
        if total > keyQuotaBytes {
            return Err(RemoteError::new(413, Some("UPLOAD_TOO_LARGE"), "单次上传总量超过 1 GiB 的单终端配额"));
        }
        if request_paste {
            // 真人粘贴图片或拖入文件前先收回控制权，防止 SFTP 传输期间 Harness 继续写入。
            let _ = term.reclaim();
        }
        let cancel = CancelSignal::default();
        let _entries: Vec<_> = items.iter().map(|item| self.files.enroll(&view.hostId, &item.uploadId, &cancel)).collect();
        let (_turn, target, link) = self.takeUploadTurn(&view, keep, total, &items[0], &cancel).await?;
        let files = self.sendAll(&link, &target, items, &cancel).await?;
        cancel.check()?;
        if request_paste {
            let words: Vec<String> = files.iter().map(|f| pasteWord(&f.remotePath)).collect();
            term.pasteText(&words.join(" ")).await?;
        }
        Ok(UploadResult { files })
    }

    /// 排队取得传输闸门并备好落点与 SFTP 会话；要等时用第一个文件代表整批显示「等待中」，没轮到就结束的也由它收尾。
    async fn takeUploadTurn(&self, view: &TerminalView, keep: bool, need: u64, first: &Item, cancel: &CancelSignal) -> Result<(tokio::sync::OwnedMutexGuard<()>, Target, Arc<SftpLink>), RemoteError> {
        let mut waiting = Progress { hub: self, terminalId: &view.terminalId, uploadId: first.uploadId.clone(), name: &first.name, total: first.size, last: Instant::now() - progressInterval };
        let mut queued = false;
        let ready = async {
            let turn = self.files.turn(&view.hostId, cancel, || {
                queued = true;
                waiting.emit(0, UploadStatus::Queued, None);
            });
            let turn = turn.await?;
            let target = self.prepareTarget(view, keep, need).await?;
            Ok((turn, target, self.sftpLink(&view.hostId).await?))
        }
        .await;
        if let Err(error) = &ready
            && queued
        {
            waiting.fail(error);
        }
        ready
    }

    /// 解析落点目录：普通上传建立 `uploads/<key>` 并按配额淘汰；`keep` 取 tmux 当前目录。
    async fn prepareTarget(&self, view: &TerminalView, keep: bool, need: u64) -> Result<Target, RemoteError> {
        let hostId = view.hostId.clone();
        let dir = if keep { self.keepDir(view).await? } else { self.prepareUploadDir(view, need).await? };
        Ok(Target { hostId, terminalId: view.terminalId.clone(), dir, keep })
    }

    async fn prepareUploadDir(&self, view: &TerminalView, need: u64) -> Result<String, RemoteError> {
        let key = uploadKey(view);
        if !validUploadKey(&key) {
            return Err(RemoteError::bad("终端标识不合法，无法确定上传目录"));
        }
        let root = resolveRoot(self, &view.hostId).await?;
        runScript(self, &view.hostId, &prepareScript(&root, &key, need), Duration::from_secs(30)).await.map_err(|e| sftp::uploadFailed(format!("无法准备远端上传目录：{}", e.message)))?;
        Ok(format!("{root}/uploads/{key}"))
    }

    /// `keep`（放进当前目录）只对 tmux 终端有意义：以 `#{pane_current_path}` 取得终端当前所在目录。
    async fn keepDir(&self, view: &TerminalView) -> Result<String, RemoteError> {
        let session = match (&view.sessionName, view.persistence) {
            (Some(name), Persistence::Tmux) if validUploadKey(name) => name,
            _ => return Err(RemoteError::bad("放进当前目录只支持 tmux 持久终端；普通终端请使用默认上传")),
        };
        let script = format!("{tmuxBase} display -p -t {} '#{{pane_current_path}}'\n", shellQuote(&format!("={session}:")));
        let out = runScript(self, &view.hostId, &script, Duration::from_secs(15)).await?;
        let dir = out.trim_end_matches(['\n', '\r']).to_owned();
        if !dir.starts_with('/') || dir.contains('\n') {
            return Err(RemoteError::new(502, Some("UPLOAD_FAILED"), "无法确定终端当前所在目录"));
        }
        Ok(dir.trim_end_matches('/').to_owned())
    }

    async fn sendAll(&self, link: &SftpLink, target: &Target, items: Vec<Item>, cancel: &CancelSignal) -> Result<Vec<UploadedFile>, RemoteError> {
        let mut governor = Governor::new(|| self.humanActive(&target.hostId)).cancellable(cancel);
        let mut files = Vec::with_capacity(items.len());
        for item in items {
            let uploaded = self.sendOne(link, target, item, &mut governor).await;
            match uploaded {
                Ok(file) => files.push(file),
                Err(error) => {
                    if !isCancelled(&error) {
                        self.files.dropLink(&target.hostId).await;
                    }
                    return Err(error);
                }
            }
        }
        Ok(files)
    }

    async fn sendOne<F: Fn() -> bool>(&self, link: &SftpLink, target: &Target, item: Item, governor: &mut Governor<F>) -> Result<UploadedFile, RemoteError> {
        let (name, size) = (item.name.clone(), item.size);
        let mut progress = Progress { hub: self, terminalId: &target.terminalId, uploadId: item.uploadId.clone(), name: &name, total: size, last: Instant::now() - progressInterval };
        progress.emit(0, UploadStatus::Running, None);
        let result = self.transfer(link, target, item, governor, &mut progress).await;
        match &result {
            Ok(_) => progress.emit(size, UploadStatus::Done, None),
            Err(error) => progress.fail(error),
        }
        result
    }

    async fn transfer<F: Fn() -> bool>(&self, link: &SftpLink, target: &Target, item: Item, governor: &mut Governor<F>, progress: &mut Progress<'_>) -> Result<UploadedFile, RemoteError> {
        governor.cancel().check()?;
        let temp = format!("{}/.{}.part", target.dir, &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let mut pieces = spawnReader(item.source);
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        let permissions = (!target.keep).then_some(0o600);
        let written = sftp::writeFile(link, &temp, flags, permissions, &mut pieces, governor, |sent| progress.emit(sent, UploadStatus::Running, None)).await;
        let (sha, size) = match written {
            Ok(end) => end,
            Err(error) => {
                sftp::removeQuiet(link, &temp).await;
                return Err(error);
            }
        };
        let finalPath = if target.keep { format!("{}/{}", target.dir, item.clean) } else { format!("{}/{}-{}", target.dir, &sha[..8], item.clean) };
        if let Err(error) = self.settle(link, &temp, &finalPath, target.keep).await {
            sftp::removeQuiet(link, &temp).await;
            return Err(error);
        }
        Ok(UploadedFile { name: item.name, remotePath: finalPath, size })
    }

    /// 临时文件改名为最终名：内容寻址的上传目录允许覆盖同名旧文件；`keep` 目录遇到同名文件则报冲突。
    pub(super) async fn settle(&self, link: &SftpLink, temp: &str, finalPath: &str, keep: bool) -> Result<(), RemoteError> {
        if sftp::rename(link, temp, finalPath).await.is_ok() {
            return Ok(());
        }
        if keep {
            return Err(RemoteError::new(409, None, "目标目录已有同名文件或无写入权限，未覆盖"));
        }
        sftp::removeQuiet(link, finalPath).await;
        sftp::rename(link, temp, finalPath).await.map_err(|e| sftp::uploadFailed(format!("上传失败：{}", sftp::describe(&e))))
    }
}

/// 上传目录键：tmux 终端用会话名，普通终端用终端 id。
fn uploadKey(view: &TerminalView) -> String {
    match (&view.sessionName, view.persistence) {
        (Some(name), Persistence::Tmux) => name.clone(),
        _ => view.terminalId.clone(),
    }
}

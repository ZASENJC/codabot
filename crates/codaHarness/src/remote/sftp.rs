//! 每主机一条常驻 SFTP 会话与流水线写入（设计 §4.1 第 3 项、§6.12）。
//!
//! 不用 `russh-sftp` 的 `File` 写入器：这里直接发送原始写请求并自己控制在途量，
//! 以便按前台输入情况在 2 MiB 与 256 KiB 之间升降档。限速只通过「在途请求量」实现，
//! 绝不靠放慢读取（慢读会堵住整条 SSH 连接的读循环，见设计 §6.12）。

use super::RemoteError;
use super::connection::{AuxChannel, ConnectionPool};
use super::opCancel::CancelSignal;
use bytes::Bytes;
use russh_sftp::client::Config;
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::rawsession::PendingWrite;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// 单个写请求的数据量（OpenSSH 服务端对单包有上限，32 KiB 是各实现都接受的值）。
const writeChunk: usize = 32 * 1024;
/// 单个读请求的数据量。
const readChunk: usize = 32 * 1024;
/// 满档在途量：用满 OpenSSH 每通道固定的 2 MiB 窗口。
pub(crate) const inflightFull: usize = 2 * 1024 * 1024;
/// 前台活跃时的在途量。
pub(crate) const inflightLow: usize = 256 * 1024;
/// 前台状态与升档的检查间隔。
const governTick: Duration = Duration::from_millis(100);
/// 单请求超时基数（秒）；在途量越大排队越久，按 [`timeoutFor`] 放宽。
const timeoutBaseSecs: u64 = 10;

/// 常驻 SFTP 会话。丢弃时关闭 SFTP 会话并归还辅助通道配额。
pub(crate) struct SftpLink {
    pub(crate) raw: Arc<RawSftpSession>,
    /// 建立时的连接代次；代次变化即视为失效。
    pub(crate) epoch: u64,
    _hold: oneshot::Sender<()>,
}

/// 读取方送来的片段。
pub(crate) enum Piece {
    Data(Bytes),
    /// 读完：内容 sha256（十六进制）与总字节数。
    End { sha: String, size: u64 },
    Failed(String),
}

pub(crate) fn uploadFailed(message: impl Into<String>) -> RemoteError {
    RemoteError::new(502, Some("UPLOAD_FAILED"), message)
}

/// 把 SFTP 错误归为不含路径与凭据的中文说明。
pub(crate) fn describe(error: &SftpError) -> &'static str {
    match error {
        SftpError::Status(status) => match status.status_code {
            StatusCode::PermissionDenied => "远端拒绝写入（权限不足）",
            StatusCode::NoSuchFile => "远端目录或文件不存在",
            StatusCode::Failure => "远端写入失败（可能磁盘空间不足或同名文件已存在）",
            StatusCode::ConnectionLost | StatusCode::NoConnection => "与远端的连接已中断",
            _ => "远端文件服务返回错误",
        },
        SftpError::Timeout => "远端响应超时",
        _ => "SFTP 传输出错",
    }
}

fn sftpFailed(error: SftpError) -> RemoteError {
    uploadFailed(format!("上传失败：{}", describe(&error)))
}

/// 经辅助通道打开 `sftp` 子系统。辅助通道守卫放进后台任务持有，随 [`SftpLink`] 一起释放。
pub(crate) async fn openLink(pool: &ConnectionPool, hostId: &str) -> Result<SftpLink, RemoteError> {
    let aux = pool.openAux(hostId).await?;
    let epoch = aux.epoch;
    let (holdTx, holdRx) = oneshot::channel::<()>();
    let (chanTx, chanRx) = oneshot::channel();
    tokio::spawn(holdAux(aux, chanTx, holdRx));
    let channel = chanRx.await.map_err(|_| uploadFailed("打开 SFTP 通道失败"))?;
    channel.request_subsystem(true, "sftp").await.map_err(|_| uploadFailed("远端未开启 SFTP 子系统"))?;
    let config = Config { max_concurrent_writes: 64, request_timeout_secs: timeoutBaseSecs, ..Config::default() };
    let raw = RawSftpSession::new_with_config(channel.into_stream(), config);
    tokio::time::timeout(Duration::from_secs(15), raw.init())
        .await
        .map_err(|_| uploadFailed("SFTP 初始化超时"))?
        .map_err(sftpFailed)?;
    Ok(SftpLink { raw: Arc::new(raw), epoch, _hold: holdTx })
}

/// 持有辅助通道守卫直到 [`SftpLink`] 被丢弃。
async fn holdAux(aux: AuxChannel, chanTx: oneshot::Sender<russh::Channel<russh::client::Msg>>, hold: oneshot::Receiver<()>) {
    let aux = aux;
    let channel = aux.channel;
    let _ = chanTx.send(channel);
    let _ = hold.await;
    // `aux` 的其余字段（配额守卫）在此处才释放
}

/// 在途量调度：前台有真人输入时降到低档，安静后逐步升回满档。
pub(crate) struct Governor<F: Fn() -> bool> {
    foreground: F,
    current: usize,
    lastTick: Instant,
    /// 读写期间据此中止。
    cancel: CancelSignal,
}

impl<F: Fn() -> bool> Governor<F> {
    pub(crate) fn new(foreground: F) -> Self {
        Self { foreground, current: inflightFull, lastTick: Instant::now() - governTick, cancel: CancelSignal::default() }
    }

    /// 传输期间响应该取消信号。
    pub(crate) fn cancellable(self, cancel: &CancelSignal) -> Self {
        Self { cancel: cancel.clone(), ..self }
    }

    pub(crate) fn cancel(&self) -> &CancelSignal {
        &self.cancel
    }

    /// 当前允许的在途字节数（内部按 100 ms 节拍更新）。
    pub(crate) fn limit(&mut self) -> usize {
        if self.lastTick.elapsed() >= governTick {
            self.lastTick = Instant::now();
            self.current = if (self.foreground)() { inflightLow } else { (self.current * 2).min(inflightFull) };
        }
        self.current
    }
}

/// 请求超时随在途量放宽：满档约 26 秒，低档约 12 秒。
fn timeoutFor(limit: usize) -> u64 {
    timeoutBaseSecs + (limit / (128 * 1024)) as u64
}

struct Window {
    pending: VecDeque<(PendingWrite, usize)>,
    inflight: usize,
    acked: u64,
}

impl Window {
    /// 等最早的一个写请求确认。
    async fn ackOne(&mut self) -> Result<(), RemoteError> {
        let Some((write, len)) = self.pending.pop_front() else { return Ok(()) };
        write.await.map_err(sftpFailed)?;
        self.inflight -= len;
        self.acked += len as u64;
        Ok(())
    }
}

/// 把读取方送来的数据流水线写入远端文件（须排在 `End` 之后收尾）；`onAcked` 收到累计已确认字节数。
pub(crate) async fn writeFile<F: Fn() -> bool>(
    link: &SftpLink,
    path: &str,
    flags: OpenFlags,
    permissions: Option<u32>,
    pieces: &mut mpsc::Receiver<Piece>,
    governor: &mut Governor<F>,
    mut onAcked: impl FnMut(u64),
) -> Result<(String, u64), RemoteError> {
    let attrs = FileAttributes { permissions, ..FileAttributes::empty() };
    let handle = link.raw.open(path.to_owned(), flags, attrs).await.map_err(sftpFailed)?.handle;
    let cancel = governor.cancel.clone();
    let outcome = cancel.race(pump(link, &handle, pieces, governor, &mut onAcked)).await;
    let closed = link.raw.close(handle).await.map_err(sftpFailed);
    let end = outcome?;
    closed?;
    Ok(end)
}

async fn pump<F: Fn() -> bool>(
    link: &SftpLink,
    handle: &russh_sftp::protocol::SftpHandle,
    pieces: &mut mpsc::Receiver<Piece>,
    governor: &mut Governor<F>,
    onAcked: &mut impl FnMut(u64),
) -> Result<(String, u64), RemoteError> {
    let mut window = Window { pending: VecDeque::new(), inflight: 0, acked: 0 };
    let mut offset = 0u64;
    let mut timeout = 0;
    while let Some(piece) = pieces.recv().await {
        match piece {
            Piece::Data(bytes) => {
                for part in bytes.chunks(writeChunk) {
                    loop {
                        let limit = governor.limit();
                        if timeoutFor(limit) != timeout {
                            timeout = timeoutFor(limit);
                            link.raw.set_timeout(timeout);
                        }
                        if window.pending.is_empty() || window.inflight + part.len() <= limit {
                            break;
                        }
                        window.ackOne().await?;
                        onAcked(window.acked);
                    }
                    let write = link.raw.write_nowait(handle, offset, part).map_err(sftpFailed)?;
                    window.pending.push_back((write, part.len()));
                    window.inflight += part.len();
                    offset += part.len() as u64;
                }
            }
            Piece::End { sha, size } => {
                while !window.pending.is_empty() {
                    window.ackOne().await?;
                    onAcked(window.acked);
                }
                return Ok((sha, size));
            }
            Piece::Failed(message) => return Err(uploadFailed(message)),
        }
    }
    Err(uploadFailed("读取本机文件被中断"))
}

/// 删除远端文件（尽力而为，用于清理临时文件）。
pub(crate) async fn removeQuiet(link: &SftpLink, path: &str) {
    let _ = link.raw.remove(path.to_owned()).await;
}

/// 重命名（SFTP v3 目标已存在时失败）。
pub(crate) async fn rename(link: &SftpLink, from: &str, to: &str) -> Result<(), SftpError> {
    link.raw.rename(from.to_owned(), to.to_owned()).await.map(|_| ())
}

/// 一个在途读请求：请求长度与结果。
struct ReadJob {
    len: usize,
    task: JoinHandle<Result<russh_sftp::protocol::Data, SftpError>>,
}

fn abortAll(pending: &mut VecDeque<ReadJob>) {
    for job in pending.drain(..) {
        job.task.abort();
    }
}

/// 流水线读取远端文件的前 `size` 字节，按序经 `out` 交给消费方（消费方慢时通道反压，在途量随之耗尽）。
/// 在途量与写入共用 [`Governor`]：前台有输入时降档，只靠减少在途请求限速，不放慢读循环。
/// 返回实际读到的字节数（文件被截短时小于 `size`）。
pub(crate) async fn readFile<F: Fn() -> bool>(link: &SftpLink, path: &str, size: u64, governor: &mut Governor<F>, out: &mpsc::Sender<Bytes>, mut onRead: impl FnMut(u64)) -> Result<u64, RemoteError> {
    let handle = link.raw.open(path.to_owned(), OpenFlags::READ, FileAttributes::empty()).await.map_err(readFailed)?.handle;
    let outcome = readLoop(link, &handle, size, governor, out, &mut onRead).await;
    let _ = link.raw.close(handle).await;
    outcome
}

fn readFailed(error: SftpError) -> RemoteError {
    RemoteError::new(502, Some("UPLOAD_FAILED"), format!("读取远端文件失败：{}", describe(&error).replace("写入", "读取")))
}

async fn readLoop<F: Fn() -> bool>(link: &SftpLink, handle: &russh_sftp::protocol::SftpHandle, size: u64, governor: &mut Governor<F>, out: &mpsc::Sender<Bytes>, onRead: &mut impl FnMut(u64)) -> Result<u64, RemoteError> {
    let mut pending: VecDeque<ReadJob> = VecDeque::new();
    let (mut next, mut inflight, mut got, mut timeout) = (0u64, 0usize, 0u64, 0);
    let cancel = governor.cancel.clone();
    while got < size {
        let limit = governor.limit();
        if timeoutFor(limit) != timeout {
            timeout = timeoutFor(limit);
            link.raw.set_timeout(timeout);
        }
        while next < size && (pending.is_empty() || inflight + readChunk <= limit) {
            let len = (size - next).min(readChunk as u64) as usize;
            let (raw, h) = (link.raw.clone(), handle.clone());
            let offset = next;
            pending.push_back(ReadJob { len, task: tokio::spawn(async move { raw.read(h, offset, len as u32).await }) });
            inflight += len;
            next += len as u64;
        }
        let Some(job) = pending.pop_front() else { break };
        inflight -= job.len;
        let reply = match cancel.race(async { job.task.await.map_err(|_| readFailed(SftpError::Timeout)) }).await {
            Ok(reply) => reply,
            Err(error) => {
                abortAll(&mut pending);
                return Err(error);
            }
        };
        let data = match reply {
            Ok(data) if !data.data.is_empty() => data.data,
            Ok(_) => break,
            Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => break,
            Err(error) => {
                abortAll(&mut pending);
                return Err(readFailed(error));
            }
        };
        let short = data.len() < job.len;
        got += data.len() as u64;
        onRead(got);
        if out.send(Bytes::from(data)).await.is_err() {
            abortAll(&mut pending);
            return Err(uploadFailed("本机写入已中止"));
        }
        if short {
            // 短读：其后已发出的请求偏移失效，从实际读到的位置重新排队
            abortAll(&mut pending);
            inflight = 0;
            next = got;
        }
    }
    abortAll(&mut pending);
    Ok(got)
}

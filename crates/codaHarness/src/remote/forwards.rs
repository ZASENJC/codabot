//! 本机正向端口转发（`-L`，设计 §4.1 第 4 项）：只绑定 `127.0.0.1`，每个入站 TCP 连接对应一条
//! `direct-tcpip` 通道。通道读取方始终立即读空（只进本机缓冲，超 8 MiB 就断开该连接），
//! 绝不阻塞 SSH 连接的读循环（设计 §6.12）。

use super::RemoteError;
use super::api::{Event, Forward, ForwardRequest};
use super::connection::ConnectionPool;
use super::stream::StreamRegistry;
use bytes::Bytes;
use parking_lot::Mutex;
use russh::ChannelMsg;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

/// 每条转发连接允许在本机缓冲的远端数据上限。
const bufferLimit: usize = 8 * 1024 * 1024;
/// 本机读取块大小。
const readBlock: usize = 32 * 1024;
/// `forward.state` 连接数变化广播的合并间隔。
const notifyDelay: Duration = Duration::from_millis(200);
/// 打开远端通道的时限。
const openTimeout: Duration = Duration::from_secs(15);

/// 一条转发。
struct Entry {
    forwardId: String,
    hostId: String,
    remoteHost: String,
    remotePort: u16,
    localPort: u16,
    createdAt: u64,
    connections: AtomicU32,
    notifyPending: AtomicBool,
    cancel: watch::Sender<bool>,
    streams: Arc<StreamRegistry>,
}

impl Entry {
    fn view(&self) -> Forward {
        Forward {
            forwardId: self.forwardId.clone(),
            hostId: self.hostId.clone(),
            remoteHost: self.remoteHost.clone(),
            remotePort: self.remotePort,
            localPort: self.localPort,
            url: format!("http://127.0.0.1:{}", self.localPort),
            connections: self.connections.load(Ordering::Relaxed),
            createdAt: self.createdAt,
        }
    }

    /// 连接数变化：合并 200 ms 内的多次变化后广播一次。
    ///
    /// 转发停止后不再广播：停止会断开全部连接，计数归零触发的这次延迟广播若照发，
    /// 会排在 `forward.removed` 之后，让页面把已删除的转发重新加回来（再点关闭只得到「转发不存在」）。
    /// 广播期间持有 `cancel` 的读借用，[`stop`] 的 `send_replace` 须等它结束，二者不会交错。
    fn connectionsChanged(self: &Arc<Self>) {
        if self.notifyPending.swap(true, Ordering::AcqRel) {
            return;
        }
        let entry = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(notifyDelay).await;
            entry.notifyPending.store(false, Ordering::Release);
            let stopped = entry.cancel.borrow();
            if !*stopped {
                entry.streams.broadcast(Event::ForwardState { forward: entry.view() });
            }
        });
    }
}

/// 转发注册表。
pub(crate) struct ForwardRegistry {
    items: Mutex<HashMap<String, Arc<Entry>>>,
}

fn nowMillis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn forwardFailed(message: impl Into<String>) -> RemoteError {
    RemoteError::conflict("FORWARD_FAILED", message)
}

/// 远端目标主机名只允许主机名 / IP 字符（含 IPv6 的冒号）。
fn validRemoteHost(host: &str) -> bool {
    (1..=253).contains(&host.len()) && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'))
}

/// 绑定本机监听：指定端口则必须成功；否则优先与远端同号（≥1024 且空闲），再退回系统分配。
async fn bindLocal(requested: Option<u16>, remotePort: u16) -> Result<TcpListener, RemoteError> {
    if let Some(port) = requested {
        return TcpListener::bind(("127.0.0.1", port)).await.map_err(|_| forwardFailed(format!("本机端口 {port} 无法绑定，可能已被占用")));
    }
    if remotePort >= 1024
        && let Ok(listener) = TcpListener::bind(("127.0.0.1", remotePort)).await
    {
        return Ok(listener);
    }
    TcpListener::bind(("127.0.0.1", 0)).await.map_err(|_| forwardFailed("无法在本机绑定转发端口"))
}

impl ForwardRegistry {
    pub(crate) fn new() -> Self {
        Self { items: Mutex::new(HashMap::new()) }
    }

    pub(crate) fn list(&self, hostId: &str) -> Vec<Forward> {
        let mut forwards: Vec<Forward> = self.items.lock().values().filter(|e| e.hostId == hostId).map(|e| e.view()).collect();
        forwards.sort_by(|a, b| a.createdAt.cmp(&b.createdAt).then_with(|| a.forwardId.cmp(&b.forwardId)));
        forwards
    }

    /// 已有同目标的转发时直接复用：未指定本机端口，或指定的正是它的本机端口（重复点击「转发并打开」、
    /// 多个窗口同时恢复同一条记住的转发都不会堆出多条）。
    fn reusable(&self, hostId: &str, remoteHost: &str, request: &ForwardRequest) -> Option<Forward> {
        let items = self.items.lock();
        items
            .values()
            .find(|e| e.hostId == hostId && e.remoteHost == remoteHost && e.remotePort == request.remotePort && request.localPort.is_none_or(|port| port == e.localPort))
            .map(|e| e.view())
    }

    pub(crate) async fn open(&self, pool: &ConnectionPool, streams: &Arc<StreamRegistry>, hostId: &str, request: ForwardRequest) -> Result<Forward, RemoteError> {
        let remoteHost = request.remoteHost.clone().unwrap_or_else(|| "127.0.0.1".to_owned());
        if !validRemoteHost(&remoteHost) {
            return Err(RemoteError::bad("远端主机名只能包含字母、数字、点、连字符、下划线与冒号"));
        }
        if request.remotePort == 0 {
            return Err(RemoteError::bad("远端端口必须在 1–65535 之间"));
        }
        if let Some(existing) = self.reusable(hostId, &remoteHost, &request) {
            return Ok(existing);
        }
        let listener = bindLocal(request.localPort, request.remotePort).await?;
        let localPort = listener.local_addr().map_err(|_| forwardFailed("无法读取本机转发端口"))?.port();
        let entry = Arc::new(Entry {
            forwardId: uuid::Uuid::new_v4().simple().to_string(),
            hostId: hostId.to_owned(),
            remoteHost,
            remotePort: request.remotePort,
            localPort,
            createdAt: nowMillis(),
            connections: AtomicU32::new(0),
            notifyPending: AtomicBool::new(false),
            cancel: watch::channel(false).0,
            streams: streams.clone(),
        });
        self.items.lock().insert(entry.forwardId.clone(), entry.clone());
        tokio::spawn(acceptLoop(listener, entry.clone(), pool.clone()));
        let view = entry.view();
        streams.broadcast(Event::ForwardState { forward: view.clone() });
        Ok(view)
    }

    pub(crate) fn close(&self, forwardId: &str) -> Result<(), RemoteError> {
        let entry = self.items.lock().remove(forwardId).ok_or_else(|| RemoteError::notFound("FORWARD_NOT_FOUND", "转发不存在"))?;
        stop(&entry);
        Ok(())
    }

    /// 主机断开或被删除：移除其全部转发。
    pub(crate) fn removeHost(&self, hostId: &str) {
        let ids: Vec<String> = self.items.lock().values().filter(|e| e.hostId == hostId).map(|e| e.forwardId.clone()).collect();
        for id in ids {
            let _ = self.close(&id);
        }
    }
}

/// 先置停止标记再广播移除：此后连接数变化不再广播（见 [`Entry::connectionsChanged`]）。
fn stop(entry: &Arc<Entry>) {
    entry.cancel.send_replace(true);
    entry.streams.broadcast(Event::ForwardRemoved { forwardId: entry.forwardId.clone(), hostId: entry.hostId.clone() });
}

async fn acceptLoop(listener: TcpListener, entry: Arc<Entry>, pool: ConnectionPool) {
    let mut cancel = entry.cancel.subscribe();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((socket, peer)) => {
                    tokio::spawn(serve(socket, peer.port(), entry.clone(), pool.clone()));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
            _ = async { let _ = cancel.wait_for(|stopped| *stopped).await; } => break,
        }
    }
}

/// 连接数计数：创建时加一，丢弃时减一，并触发状态广播。
struct ConnGuard(Arc<Entry>);

impl ConnGuard {
    fn new(entry: Arc<Entry>) -> Self {
        entry.connections.fetch_add(1, Ordering::Relaxed);
        entry.connectionsChanged();
        Self(entry)
    }
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::Relaxed);
        self.0.connectionsChanged();
    }
}

async fn serve(socket: TcpStream, originPort: u16, entry: Arc<Entry>, pool: ConnectionPool) {
    let _guard = ConnGuard::new(entry.clone());
    let _ = socket.set_nodelay(true);
    let opened = tokio::time::timeout(openTimeout, pool.openDirectTcpip(&entry.hostId, &entry.remoteHost, entry.remotePort, originPort)).await;
    // 连接断开期间到达的连接、远端拒绝或超时：直接关闭本机连接
    let Ok(Ok(channel)) = opened else { return };
    let mut cancel = entry.cancel.subscribe();
    tokio::select! {
        _ = pump(socket, channel) => {}
        _ = async { let _ = cancel.wait_for(|stopped| *stopped).await; } => {}
    }
}

/// 双向搬运；任一方向出错、远端关闭或本机缓冲超限即结束。
async fn pump(socket: TcpStream, channel: russh::Channel<russh::client::Msg>) {
    let (mut read, write) = channel.split();
    let (mut sockRead, mut sockWrite) = socket.into_split();
    let queued = Arc::new(AtomicUsize::new(0));
    let (tx, mut rx) = mpsc::unbounded_channel::<Bytes>();
    let (overflowTx, mut overflowRx) = mpsc::channel::<()>(1);

    // 远端 -> 缓冲：只入队，永不等待本机写入
    let drainQueued = queued.clone();
    let drain = async move {
        while let Some(message) = read.wait().await {
            match message {
                ChannelMsg::Data { data } => {
                    if drainQueued.fetch_add(data.len(), Ordering::AcqRel) + data.len() > bufferLimit {
                        let _ = overflowTx.try_send(());
                        return;
                    }
                    let _ = tx.send(Bytes::copy_from_slice(&data));
                }
                ChannelMsg::Eof | ChannelMsg::Close => return,
                _ => {}
            }
        }
    };
    // 缓冲 -> 本机
    let writeQueued = queued.clone();
    let writer = async move {
        while let Some(bytes) = rx.recv().await {
            if sockWrite.write_all(&bytes).await.is_err() {
                return;
            }
            writeQueued.fetch_sub(bytes.len(), Ordering::AcqRel);
        }
        let _ = sockWrite.shutdown().await;
    };
    // 本机 -> 远端：正常读到结尾后只发 EOF，继续等远端收尾；出错则结束整条连接
    let upstream = async {
        let mut buf = vec![0u8; readBlock];
        loop {
            match sockRead.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if write.data_bytes(Bytes::copy_from_slice(&buf[..n])).await.is_err() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
        let _ = write.eof().await;
        std::future::pending::<()>().await;
    };
    // 远端收尾时 drain 结束并丢弃 overflowTx，recv 随即返回 None：只把真正的超限信号当作结束，
    // 否则会在 writer 把最后一段数据写给本机之前就拆掉连接（短响应整段丢失）。
    tokio::select! {
        _ = async { tokio::join!(drain, writer) } => {}
        Some(()) = overflowRx.recv() => {}
        _ = upstream => {}
    }
    let _ = write.close().await;
}

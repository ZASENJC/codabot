//! 远程联调的远端监听（设计 harnessRemoteLinkDesign §4，`L-D2`）。
//!
//! 本机发 `linkOpen` 后，助手在 `<缓存根>/run/`（`0700`）下建一个 Unix 套接字（`0600`），远端进程经 `coda-local`
//! （本程序的 `link` 子命令，见 [`crate::client`]）连进来。每个连接只承载一个请求：
//!
//! - 客户端 → 助手：一行 JSON `{"op":..,"cwd":..,"terminal":..,"args":{..},"payload":N}`，其后紧跟 N 字节载荷。
//! - 助手 → 本机：事件 `{"event":"link","reqId":..,"op":..,"cwd":..,"terminal":..,"args":{..},"payload":N}` 与载荷；
//!   客户端断开时补一条 `{"event":"linkCancel","reqId":..}`。
//! - 本机 → 助手：`linkSend { reqId, frame, payload, close }`，助手把 `frame`（一行 JSON）与载荷原样转给客户端，`close` 时随后断开。
//!
//! 连入的进程必须与助手同一 UID（`SO_PEERCRED`），否则立即断开。助手不解释请求内容，能做什么全部由本机决定。
//! 不打开网络套接字；`linkClose`、标准输入 EOF 或协议错误时关闭监听并删除自己建的套接字文件。

use crate::paths::cacheRoot;
use crate::{Fail, Reply, Request, Session, wire};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 同时连入的客户端上限。
const maxClients: usize = 32;
/// 客户端请求行上限。
const requestLineMax: u64 = 1 << 20;
/// 客户端载荷上限（与本机 `write` 上限一致）。
const requestPayloadMax: u64 = 32 << 20;
/// 发给客户端的单帧载荷上限。
const framePayloadMax: u64 = 8 << 20;

struct Client {
    /// 交给写线程的帧（`None` 表示写完后断开）。
    tx: mpsc::Sender<Option<Vec<u8>>>,
}

struct Shared {
    clients: Mutex<HashMap<u64, Client>>,
    next: AtomicU64,
    stop: AtomicBool,
}

/// 一个打开中的监听。
pub struct LinkServer {
    path: PathBuf,
    /// 自己建的套接字文件（设备号与 inode）：重连后新助手会在同一路径重建，旧助手退出时不能删掉它。
    /// 监听未释放时内核仍引用该 inode，不会被新文件复用。
    file: (u64, u64),
    listenerFd: i32,
    shared: Arc<Shared>,
    _listener: Arc<UnixListener>,
}

impl LinkServer {
    fn close(self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        // 唤醒阻塞中的 accept；随后关闭全部客户端连接
        unsafe { libc::shutdown(self.listenerFd, libc::SHUT_RDWR) };
        for (_, client) in self.shared.clients.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default() {
            let _ = client.tx.send(None);
        }
        removeSocket(&self.path, self.file);
    }
}

impl Drop for LinkServer {
    fn drop(&mut self) {
        removeSocket(&self.path, self.file);
    }
}

/// 只删自己建的套接字文件。
fn removeSocket(path: &Path, file: (u64, u64)) {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket() && (m.dev(), m.ino()) == file) {
        let _ = std::fs::remove_file(path);
    }
}

/// 套接字名只允许 `link-<字母数字与连字符>.sock`。
fn validName(name: &str) -> bool {
    name.len() <= 80 && name.starts_with("link-") && name.ends_with(".sock") && name[5..name.len() - 5].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && name.len() > 10
}

/// `<缓存根>/run/`：真实目录、属于自己、权限收紧到 `0700`。
fn runDir() -> Result<PathBuf, Fail> {
    let dir = cacheRoot()?.join("run");
    std::fs::create_dir_all(&dir).map_err(Fail::io)?;
    let meta = std::fs::symlink_metadata(&dir).map_err(Fail::io)?;
    if !meta.is_dir() {
        return Err(Fail::new("badPath", "run 目录不是普通目录"));
    }
    if std::os::unix::fs::MetadataExt::uid(&meta) != unsafe { libc::getuid() } {
        return Err(Fail::new("badPath", "run 目录不属于当前用户"));
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(Fail::io)?;
    Ok(dir)
}

/// 连入进程的 UID（Linux `SO_PEERCRED`）。
fn peerUid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len) };
    (rc == 0).then_some(cred.uid)
}

/// `linkOpen { socket }`：建立监听（已有监听时先关闭旧的）。
pub fn open(session: &mut Session, request: &Request) -> Result<Reply, Fail> {
    if !validName(&request.socket) {
        return Err(Fail::new("badArgs", "套接字名不合法"));
    }
    if let Some(old) = session.link.take() {
        old.close();
    }
    let path = runDir()?.join(&request.socket);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_socket() => std::fs::remove_file(&path).map_err(Fail::io)?,
        Ok(_) => return Err(Fail::new("badPath", "套接字位置已被其他文件占用")),
        Err(_) => {}
    }
    let listener = UnixListener::bind(&path).map_err(Fail::io)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(Fail::io)?;
    let meta = std::fs::symlink_metadata(&path).map_err(Fail::io)?;
    let listener = Arc::new(listener);
    let shared = Arc::new(Shared { clients: Mutex::new(HashMap::new()), next: AtomicU64::new(1), stop: AtomicBool::new(false) });
    let fd = listener.as_raw_fd();
    {
        let listener = listener.clone();
        let shared = shared.clone();
        std::thread::spawn(move || acceptLoop(&listener, &shared));
    }
    session.link = Some(LinkServer { path: path.clone(), file: (meta.dev(), meta.ino()), listenerFd: fd, shared, _listener: listener });
    Ok(Reply::json(json!({ "path": path.to_string_lossy() })))
}

/// `linkClose`：关闭监听并删除套接字。
pub fn close(session: &mut Session) -> Result<Reply, Fail> {
    if let Some(server) = session.link.take() {
        server.close();
    }
    Ok(Reply::json(json!({})))
}

/// 会话结束时清理。
pub fn shutdown(session: &mut Session) {
    if let Some(server) = session.link.take() {
        server.close();
    }
}

/// `linkSend { reqId, frame, payload, close }`：把一帧转给客户端；客户端已断开时照常成功（本机随后会收到 `linkCancel`）。
pub fn send(session: &mut Session, request: &Request, payload: Vec<u8>) -> Result<Reply, Fail> {
    let Some(server) = session.link.as_ref() else {
        return Err(Fail::new("linkClosed", "联调监听未打开"));
    };
    if payload.len() as u64 > framePayloadMax {
        return Err(Fail::new("badArgs", "单帧载荷过大"));
    }
    let Some(frame) = request.frame.as_ref().filter(|f| f.is_object()) else {
        return Err(Fail::new("badArgs", "缺少帧"));
    };
    let mut frame = frame.clone();
    if !payload.is_empty() {
        frame["payload"] = json!(payload.len());
    }
    let mut bytes = serde_json::to_vec(&frame).map_err(|_| Fail::new("badArgs", "帧无法编码"))?;
    bytes.push(b'\n');
    bytes.extend_from_slice(&payload);
    let mut clients = server.shared.clients.lock().map_err(|_| Fail::new("io", "客户端表不可用"))?;
    if let Some(client) = clients.get(&request.reqId) {
        let delivered = client.tx.send(Some(bytes)).is_ok();
        if (request.close || !delivered)
            && let Some(client) = clients.remove(&request.reqId)
        {
            let _ = client.tx.send(None);
        }
    }
    Ok(Reply::json(json!({})))
}

fn acceptLoop(listener: &UnixListener, shared: &Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else { continue };
        if peerUid(&stream) != Some(unsafe { libc::getuid() }) {
            continue;
        }
        let full = shared.clients.lock().map(|c| c.len() >= maxClients).unwrap_or(true);
        if full {
            let _ = rejectClient(stream, "同时连入的 coda-local 过多，请稍后再试");
            continue;
        }
        let shared = shared.clone();
        std::thread::spawn(move || serveClient(stream, &shared));
    }
}

fn rejectClient(mut stream: UnixStream, message: &str) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(&json!({"t": "end", "code": 75, "error": message}))?;
    bytes.push(b'\n');
    stream.write_all(&bytes)
}

/// 读一个请求并转给本机；之后只等待断开（断开即取消）。
fn serveClient(stream: UnixStream, shared: &Arc<Shared>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let Ok(reader) = stream.try_clone() else { return };
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    match (&mut reader).take(requestLineMax + 1).read_until(b'\n', &mut line) {
        Ok(n) if n > 0 && line.last() == Some(&b'\n') && line.len() as u64 <= requestLineMax => {}
        _ => return,
    }
    let Ok(Value::Object(mut fields)) = serde_json::from_slice::<Value>(&line) else {
        let _ = rejectClient(stream, "请求不是有效的 JSON");
        return;
    };
    if !fields.get("op").is_some_and(Value::is_string) {
        let _ = rejectClient(stream, "请求缺少 op");
        return;
    }
    let size = fields.get("payload").and_then(Value::as_u64).unwrap_or(0);
    if size > requestPayloadMax {
        let _ = rejectClient(stream, "载荷过大（上限 32 MiB）");
        return;
    }
    let mut payload = vec![0u8; size as usize];
    if reader.read_exact(&mut payload).is_err() {
        return;
    }
    let _ = stream.set_read_timeout(None);
    let reqId = shared.next.fetch_add(1, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel::<Option<Vec<u8>>>();
    if let Ok(mut clients) = shared.clients.lock() {
        clients.insert(reqId, Client { tx });
    }
    let writer = match stream.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    std::thread::spawn(move || writeLoop(writer, &rx));
    fields.insert("event".into(), json!("link"));
    fields.insert("reqId".into(), json!(reqId));
    fields.remove("payload");
    wire::eventWithPayload(Value::Object(fields), &payload);
    // 等客户端断开（读到 EOF 或出错）：仍在表里说明请求未结束，通知本机取消
    let mut sink = [0u8; 256];
    loop {
        match reader.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let pending = shared.clients.lock().map(|mut c| c.remove(&reqId)).ok().flatten();
    if let Some(client) = pending {
        let _ = client.tx.send(None);
        if !shared.stop.load(Ordering::SeqCst) {
            wire::event(json!({"event": "linkCancel", "reqId": reqId}));
        }
    }
}

fn writeLoop(mut stream: UnixStream, rx: &mpsc::Receiver<Option<Vec<u8>>>) {
    while let Ok(Some(bytes)) = rx.recv() {
        if stream.write_all(&bytes).is_err() {
            break;
        }
    }
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

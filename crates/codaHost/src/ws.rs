//! Managed outbound WebSocket (`socket.open`, `socket.send`, `socket.close`, `socket.authenticate`).
//!
//! All connections use strict public-IP DNS resolution, `tokio-rustls` with `webpki-roots`
//! (zero OpenSSL / `native-tls`), no redirects, 64 KiB frame limits, per-invocation caps,
//! and automatic cleanup on `Invocation` drop or `InstanceSession::revoke`.
use crate::{
    failure, fetch, forbidden, secret,
    session::{InstanceEventEmitter, InstanceSession},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{
    HostCapabilitiesNetworkCredentialsItem, HostEvent, HostFailure, HostId,
    HostSocketAuthenticateInput, HostSocketAuthenticateInputExchange, HostSocketCloseInput,
    HostSocketOpenInput, HostSocketOpenInputCredential, HostSocketSendInput, SocketFrame,
    WireBytes,
};
use coda_core::credentials::{CredentialHandle, SocketAuthExchange, Vault};
use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use rustls_pki_types::ServerName;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::{
        Arc, Mutex as StdMutex, OnceLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::{Semaphore, SemaphorePermit, mpsc, oneshot, watch},
    task::{JoinHandle, spawn_blocking},
    time::timeout,
};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::{
    client_async_with_config,
    tungstenite::{self, Message, client::IntoClientRequest, protocol::WebSocketConfig},
};
use zeroize::Zeroizing;

/// Connects a `wss://` endpoint over `tokio-rustls` using a caller-provided `rustls::ClientConfig`
/// (with public-IP verification and bounded WebSocket frame size).
pub async fn connectTlsWss(
    wssUrl: &str,
    tlsConfig: Arc<rustls::ClientConfig>,
    maxMessageBytes: usize,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>,
    HostFailure,
> {
    let parsed = Url::parse(wssUrl)
        .map_err(|_| failure(400, "INVALID_INPUT", "Invalid WebSocket URL"))?;
    if parsed.scheme() != "wss" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(forbidden());
    }
    let host = parsed
        .host_str()
        .filter(|h| fetch::publicName(h))
        .ok_or_else(forbidden)?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs = coda_core::origin::resolvePublicAddresses(host, port)
        .await
        .map_err(|err| match err {
            coda_core::origin::ResolvePublicError::Forbidden => forbidden(),
            coda_core::origin::ResolvePublicError::DohUnavailable(_) => failure(
                503,
                "DNS_UNAVAILABLE",
                "无法通过 DoH 解析真实公网地址，请检查网络或代理设置",
            ),
            coda_core::origin::ResolvePublicError::Unavailable(_) => {
                failure(503, "SERVICE_UNAVAILABLE", "WebSocket DNS lookup failed")
            }
        })?;
    let tcp = timeout(Duration::from_secs(15), TcpStream::connect(addrs.as_slice()))
        .await
        .map_err(|_| failure(504, "TIMEOUT", "WebSocket connect timed out"))?
        .map_err(|_| failure(503, "SERVICE_UNAVAILABLE", "WebSocket TCP connect failed"))?;
    let serverName = ServerName::try_from(host.to_owned())
        .map_err(|_| failure(400, "INVALID_INPUT", "Invalid WebSocket host"))?;
    let tlsStream = TlsConnector::from(tlsConfig)
        .connect(serverName, tcp)
        .await
        .map_err(|_| failure(503, "SERVICE_UNAVAILABLE", "WebSocket TLS handshake failed"))?;
    let mut wsConfig = WebSocketConfig::default();
    wsConfig.max_message_size = Some(maxMessageBytes);
    wsConfig.max_frame_size = Some(maxMessageBytes);
    let (ws, _) = client_async_with_config(parsed.as_str(), tlsStream, Some(wsConfig))
        .await
        .map_err(|_| failure(503, "SERVICE_UNAVAILABLE", "WebSocket handshake failed"))?;
    Ok(ws)
}

const maxSocketsPerInvocation: usize = 2;
const maxSocketFrameBytes: usize = 64 * 1024;
const socketOpenTimeout: Duration = Duration::from_secs(15);
const socketSendTimeout: Duration = Duration::from_secs(15);
const socketCloseTimeout: Duration = Duration::from_secs(2);
const socketSendQueueCapacity: usize = 32;

// ACT: Process-wide managed WSS cap; keeps file descriptors bounded across concurrent instances.
static socketSlots: Semaphore = Semaphore::const_new(64);

fn tlsConfig() -> Result<Arc<rustls::ClientConfig>, HostFailure> {
    static config: OnceLock<Result<Arc<rustls::ClientConfig>, ()>> = OnceLock::new();
    let res = config.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| ())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Arc::new(cfg))
    });
    res.clone().map_err(|_| fetch::upstream())
}

fn wssToHttpsOrigin(url: &Url) -> Option<String> {
    if url.scheme() != "wss" || url.port() == Some(0) {
        return None;
    }
    let host = url.host_str()?;
    let origin = match url.port() {
        Some(443) | None => format!("https://{host}"),
        Some(port) => format!("https://{host}:{port}"),
    };
    if fetch::validOrigin(&origin) {
        Some(origin)
    } else {
        None
    }
}

fn buildServerName(host: &str) -> Result<ServerName<'static>, HostFailure> {
    let stripped = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(ServerName::from(ip));
    }
    ServerName::try_from(host.to_owned()).map_err(|_| forbidden())
}

enum SocketCommand {
    SendText {
        text: String,
        reply: oneshot::Sender<Result<(), HostFailure>>,
    },
    SendAuthText {
        text: Zeroizing<String>,
        reply: oneshot::Sender<Result<(), HostFailure>>,
    },
    SendBinary {
        bytes: Vec<u8>,
        reply: oneshot::Sender<Result<(), HostFailure>>,
    },
    Close {
        reply: Option<oneshot::Sender<()>>,
    },
}

struct SocketEntry {
    origin: String,
    boundAccount: Option<HostId>,
    cmdTx: mpsc::Sender<SocketCommand>,
    cancelTx: watch::Sender<bool>,
    defaultCloseCode: Arc<AtomicI64>,
    task: JoinHandle<()>,
}

struct ManagedSocketsState {
    revoked: bool,
    entries: HashMap<HostId, SocketEntry>,
}

pub(crate) struct ManagedSockets {
    state: Arc<StdMutex<ManagedSocketsState>>,
}

struct TaskCleanup {
    state: Arc<StdMutex<ManagedSocketsState>>,
    socketId: HostId,
    session: Option<Arc<InstanceSession>>,
    emitter: Option<InstanceEventEmitter>,
    owned: bool,
    closedEmitted: AtomicBool,
    defaultCloseCode: Arc<AtomicI64>,
    _permit: SemaphorePermit<'static>,
}

impl TaskCleanup {
    fn emitClosedOnce(&self, code: i64) {
        if self.closedEmitted.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(emitter) = &self.emitter {
            let event = HostEvent::SocketClosed {
                socket: self.socketId.clone(),
                code,
            };
            if self.owned {
                let _ = emitter.emitOwned(event);
            } else {
                let _ = emitter.emit(event);
            }
        }
    }
}

impl Drop for TaskCleanup {
    fn drop(&mut self) {
        self.emitClosedOnce(self.defaultCloseCode.load(Ordering::Acquire));
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.entries.remove(&self.socketId);
        }
        if let Some(session) = &self.session {
            session.unregisterSocket(&self.socketId);
        }
    }
}

fn emitSocketEvent(emitter: &Option<InstanceEventEmitter>, owned: bool, event: HostEvent) {
    if let Some(em) = emitter {
        if owned {
            let _ = em.emitOwned(event);
        } else {
            let _ = em.emit(event);
        }
    }
}

impl ManagedSockets {
    pub(crate) fn new() -> Self {
        Self {
            state: Arc::new(StdMutex::new(ManagedSocketsState {
                revoked: false,
                entries: HashMap::new(),
            })),
        }
    }

    pub(crate) fn closeAll(&self) {
        let drained = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.revoked = true;
            std::mem::take(&mut guard.entries)
        };
        for (_, entry) in drained {
            let _ = entry.cancelTx.send(true);
            entry.task.abort();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn open(
        &self,
        input: HostSocketOpenInput,
        origins: &HashSet<String>,
        extra: Option<&String>,
        allowedCredentials: &HashSet<HostCapabilitiesNetworkCredentialsItem>,
        vault: Option<&Vault>,
        session: Option<&Arc<InstanceSession>>,
        emitter: Option<&InstanceEventEmitter>,
    ) -> Result<Value, HostFailure> {
        if session.is_some_and(|s| s.isRevoked()) {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.revoked {
                return Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ));
            }
            if guard.entries.len() >= maxSocketsPerInvocation {
                return Err(failure(429, "BUSY", "Too many open sockets"));
            }
        }

        if input.url.encode_utf16().count() > 8192 {
            return Err(forbidden());
        }
        let url = Url::parse(input.url.as_str()).map_err(|_| forbidden())?;
        if url.scheme() != "wss"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(forbidden());
        }
        let Some(origin) = wssToHttpsOrigin(&url) else {
            return Err(forbidden());
        };

        let boundAccount = match input.credential {
            Some(HostSocketOpenInputCredential::Gateway) => return Err(forbidden()),
            Some(HostSocketOpenInputCredential::PluginAccount(handleWire)) => {
                if !allowedCredentials
                    .contains(&HostCapabilitiesNetworkCredentialsItem::PluginAccount)
                {
                    return Err(forbidden());
                }
                let Some(vault) = vault else {
                    return Err(forbidden());
                };
                if !origins.contains(&origin) {
                    return Err(forbidden());
                }
                let handle = CredentialHandle::fromWire(handleWire.as_str())
                    .map_err(|_| failure(400, "INVALID_INPUT", "Invalid credential handle"))?;
                let vaultClone = vault.clone();
                let originClone = origin.clone();
                spawn_blocking(move || vaultClone.authorize(&handle, &originClone))
                    .await
                    .map_err(|_| failure(503, "UNAVAILABLE", "Credential store unavailable"))?
                    .map_err(secret::vaultFailure)?;
                Some(handleWire)
            }
            None => {
                if !origins.contains(&origin) && extra != Some(&origin) {
                    return Err(forbidden());
                }
                None
            }
        };

        let socketPermit = socketSlots
            .try_acquire()
            .map_err(|_| failure(429, "BUSY", "Too many open sockets"))?;

        let host = url.host_str().ok_or_else(forbidden)?.to_owned();
        let port = url.port_or_known_default().ok_or_else(forbidden)?;
        let serverName = buildServerName(&host)?;
        let tlsCfg = tlsConfig()?;
        let wsRequest = url
            .as_str()
            .into_client_request()
            .map_err(|_| failure(400, "INVALID_INPUT", "Invalid WebSocket URL"))?;

        let wsStream = timeout(socketOpenTimeout, async {
            let dnsSlot = fetch::acquireFetchSlot()?;
            let (_dnsSlot, addresses) = fetch::resolvePublicAddresses(&host, port, dnsSlot).await?;
            drop(_dnsSlot);

            let mut connected = None;
            for addr in &addresses {
                if let Ok(stream) = TcpStream::connect(*addr).await {
                    let peer = stream.peer_addr().map_err(|_| forbidden())?;
                    if !addresses.contains(&peer) || !fetch::publicIp(peer.ip()) {
                        return Err(forbidden());
                    }
                    connected = Some(stream);
                    break;
                }
            }
            let tcp = connected.ok_or_else(fetch::upstream)?;
            let tlsStream = TlsConnector::from(tlsCfg)
                .connect(serverName, tcp)
                .await
                .map_err(|_| fetch::upstream())?;

            let mut wsConfig = WebSocketConfig::default();
            wsConfig.max_message_size = Some(maxSocketFrameBytes);
            wsConfig.max_frame_size = Some(maxSocketFrameBytes);

            match client_async_with_config(wsRequest, tlsStream, Some(wsConfig)).await {
                Ok((stream, _response)) => Ok(stream),
                Err(tungstenite::Error::Http(resp)) if resp.status().is_redirection() => {
                    Err(failure(403, "REDIRECT_DENIED", "Redirects are not allowed"))
                }
                Err(_) => Err(fetch::upstream()),
            }
        })
        .await
        .map_err(|_| failure(504, "TIMEOUT", "WebSocket connection timed out"))??;

        let socketId = fetch::randomHandleId()?;
        let (cmdTx, mut cmdRx) = mpsc::channel::<SocketCommand>(socketSendQueueCapacity);
        let (cancelTx, mut cancelRx) = watch::channel(false);
        let defaultCloseCode = Arc::new(AtomicI64::new(1006));
        let taskDefaultCloseCode = Arc::clone(&defaultCloseCode);

        let owned = session.is_some();
        let sessionClone = session.cloned();
        let emitterClone = emitter.cloned();
        let stateClone = Arc::clone(&self.state);
        let taskSocketId = socketId.clone();

        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.revoked {
                return Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ));
            }
            if guard.entries.len() >= maxSocketsPerInvocation {
                return Err(failure(429, "BUSY", "Too many open sockets"));
            }
            if let Some(sess) = &sessionClone
                && !sess.registerSocket(socketId.clone())
            {
                return Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ));
            }

            let task = tokio::spawn(async move {
                let mut wsStream = wsStream;
                let cleanup = TaskCleanup {
                    state: stateClone,
                    socketId: taskSocketId.clone(),
                    session: sessionClone,
                    emitter: emitterClone.clone(),
                    owned,
                    closedEmitted: AtomicBool::new(false),
                    defaultCloseCode: taskDefaultCloseCode,
                    _permit: socketPermit,
                };
                let closeCode: i64 = loop {
                    tokio::select! {
                        biased;
                        _ = cancelRx.changed() => {
                            cleanup.defaultCloseCode.store(1000, Ordering::Release);
                            let _ = timeout(socketCloseTimeout, wsStream.close(None)).await;
                            break 1000;
                        }
                        cmd = cmdRx.recv() => {
                            match cmd {
                                Some(SocketCommand::SendText { text, reply }) => {
                                    match timeout(socketSendTimeout, wsStream.send(Message::Text(text.into()))).await {
                                        Ok(Ok(())) => { let _ = reply.send(Ok(())); }
                                        Ok(Err(_)) => {
                                            let _ = reply.send(Err(fetch::upstream()));
                                            break 1006;
                                        }
                                        Err(_) => {
                                            let _ = reply.send(Err(failure(504, "TIMEOUT", "WebSocket send timed out")));
                                            break 1006;
                                        }
                                    }
                                }
                                Some(SocketCommand::SendAuthText { mut text, reply }) => {
                                    let payload = std::mem::take(&mut *text);
                                    drop(text);
                                    match timeout(socketSendTimeout, wsStream.send(Message::Text(payload.into()))).await {
                                        Ok(Ok(())) => { let _ = reply.send(Ok(())); }
                                        Ok(Err(_)) => {
                                            let _ = reply.send(Err(fetch::upstream()));
                                            break 1006;
                                        }
                                        Err(_) => {
                                            let _ = reply.send(Err(failure(504, "TIMEOUT", "WebSocket send timed out")));
                                            break 1006;
                                        }
                                    }
                                }
                                Some(SocketCommand::SendBinary { bytes, reply }) => {
                                    match timeout(socketSendTimeout, wsStream.send(Message::Binary(bytes.into()))).await {
                                        Ok(Ok(())) => { let _ = reply.send(Ok(())); }
                                        Ok(Err(_)) => {
                                            let _ = reply.send(Err(fetch::upstream()));
                                            break 1006;
                                        }
                                        Err(_) => {
                                            let _ = reply.send(Err(failure(504, "TIMEOUT", "WebSocket send timed out")));
                                            break 1006;
                                        }
                                    }
                                }
                                Some(SocketCommand::Close { reply }) => {
                                    cleanup.defaultCloseCode.store(1000, Ordering::Release);
                                    let _ = timeout(socketCloseTimeout, wsStream.close(None)).await;
                                    cleanup.emitClosedOnce(1000);
                                    if let Some(tx) = reply {
                                        let _ = tx.send(());
                                    }
                                    break 1000;
                                }
                                None => {
                                    cleanup.defaultCloseCode.store(1000, Ordering::Release);
                                    let _ = timeout(socketCloseTimeout, wsStream.close(None)).await;
                                    break 1000;
                                }
                            }
                        }
                        incoming = wsStream.next() => {
                            match incoming {
                                Some(Ok(Message::Text(text))) => {
                                    if text.len() > maxSocketFrameBytes {
                                        let _ = timeout(socketCloseTimeout, wsStream.close(None)).await;
                                        break 1009;
                                    }
                                    emitSocketEvent(
                                        &emitterClone,
                                        owned,
                                        HostEvent::SocketMessage {
                                            socket: taskSocketId.clone(),
                                            frame: SocketFrame::Text {
                                                text: text.to_string(),
                                            },
                                        },
                                    );
                                }
                                Some(Ok(Message::Binary(data))) => {
                                    if data.len() > maxSocketFrameBytes {
                                        let _ = timeout(socketCloseTimeout, wsStream.close(None)).await;
                                        break 1009;
                                    }
                                    if let Ok(wire) = WireBytes::try_from(STANDARD.encode(&data)) {
                                        emitSocketEvent(
                                            &emitterClone,
                                            owned,
                                            HostEvent::SocketMessage {
                                                socket: taskSocketId.clone(),
                                                frame: SocketFrame::Binary { data: wire },
                                            },
                                        );
                                    }
                                }
                                Some(Ok(Message::Ping(_))) => {
                                    let _ = timeout(Duration::from_secs(5), wsStream.flush()).await;
                                }
                                Some(Ok(Message::Pong(_))) | Some(Ok(Message::Frame(_))) => {}
                                Some(Ok(Message::Close(frame))) => {
                                    break frame
                                        .map(|f| i64::from(u16::from(f.code)))
                                        .unwrap_or(1000);
                                }
                                Some(Err(_)) | None => {
                                    break 1006;
                                }
                            }
                        }
                    }
                };

                cleanup.emitClosedOnce(closeCode);
            });

            guard.entries.insert(
                socketId.clone(),
                SocketEntry {
                    origin,
                    boundAccount,
                    cmdTx,
                    cancelTx,
                    defaultCloseCode,
                    task,
                },
            );
        }

        Ok(Value::String(socketId.into()))
    }

    pub(crate) async fn send(&self, input: HostSocketSendInput) -> Result<Value, HostFailure> {
        let cmdTx = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.revoked {
                return Err(failure(400, "INVALID_INPUT", "Unknown or closed socket"));
            }
            let Some(entry) = guard.entries.get(&input.socket) else {
                return Err(failure(400, "INVALID_INPUT", "Unknown or closed socket"));
            };
            entry.cmdTx.clone()
        };

        let (replyTx, replyRx) = oneshot::channel();
        let cmd = match input.frame {
            SocketFrame::Text { text } => {
                if text.len() > maxSocketFrameBytes {
                    return Err(failure(413, "BODY_LIMIT", "WebSocket frame exceeds limit"));
                }
                SocketCommand::SendText {
                    text,
                    reply: replyTx,
                }
            }
            SocketFrame::Binary { data } => {
                let bytes = STANDARD
                    .decode(data.as_str())
                    .map_err(|_| failure(400, "INVALID_INPUT", "Invalid base64 frame payload"))?;
                if bytes.len() > maxSocketFrameBytes {
                    return Err(failure(413, "BODY_LIMIT", "WebSocket frame exceeds limit"));
                }
                SocketCommand::SendBinary {
                    bytes,
                    reply: replyTx,
                }
            }
        };

        cmdTx.try_send(cmd).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => {
                failure(429, "BUSY", "WebSocket send queue is full")
            }
            mpsc::error::TrySendError::Closed(_) => {
                failure(503, "UPSTREAM_UNAVAILABLE", "WebSocket connection closed")
            }
        })?;

        match timeout(socketSendTimeout + Duration::from_secs(1), replyRx).await {
            Ok(Ok(Ok(()))) => Ok(Value::Null),
            Ok(Ok(Err(err))) => Err(err),
            Ok(Err(_)) => Err(failure(
                503,
                "UPSTREAM_UNAVAILABLE",
                "WebSocket connection closed",
            )),
            Err(_) => Err(failure(504, "TIMEOUT", "WebSocket send timed out")),
        }
    }

    pub(crate) async fn close(&self, input: HostSocketCloseInput) -> Result<Value, HostFailure> {
        let removed = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.entries.remove(&input.socket)
        };
        let Some(entry) = removed else {
            return Err(failure(400, "INVALID_INPUT", "Unknown or closed socket"));
        };

        entry.defaultCloseCode.store(1000, Ordering::Release);
        let closeWait = socketCloseTimeout + Duration::from_millis(500);
        let (replyTx, replyRx) = oneshot::channel();
        let mut task = entry.task;
        if entry
            .cmdTx
            .try_send(SocketCommand::Close {
                reply: Some(replyTx),
            })
            .is_ok()
        {
            let _ = timeout(closeWait, replyRx).await;
            if timeout(Duration::from_millis(200), &mut task)
                .await
                .is_err()
            {
                task.abort();
            }
        } else {
            let _ = entry.cancelTx.send(true);
            if timeout(closeWait, &mut task).await.is_err() {
                task.abort();
            }
        }
        Ok(Value::Null)
    }

    pub(crate) async fn authenticate(
        &self,
        input: HostSocketAuthenticateInput,
        origins: &HashSet<String>,
        allowedCredentials: &HashSet<HostCapabilitiesNetworkCredentialsItem>,
        vault: Option<&Vault>,
    ) -> Result<Value, HostFailure> {
        if !allowedCredentials.contains(&HostCapabilitiesNetworkCredentialsItem::PluginAccount) {
            return Err(forbidden());
        }
        let Some(vault) = vault else {
            return Err(forbidden());
        };

        let (origin, boundAccount, cmdTx) = {
            let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard.revoked {
                return Err(failure(400, "INVALID_INPUT", "Unknown or closed socket"));
            }
            let Some(entry) = guard.entries.get(&input.socket) else {
                return Err(failure(400, "INVALID_INPUT", "Unknown or closed socket"));
            };
            (
                entry.origin.clone(),
                entry.boundAccount.clone(),
                entry.cmdTx.clone(),
            )
        };

        if !origins.contains(&origin) {
            return Err(forbidden());
        }
        if let Some(bound) = boundAccount
            && bound.as_str() != input.account_handle.as_str()
        {
            return Err(forbidden());
        }

        let handle = CredentialHandle::fromWire(input.account_handle.as_str())
            .map_err(|_| failure(400, "INVALID_INPUT", "Invalid credential handle"))?;
        let exchange = match input.exchange {
            HostSocketAuthenticateInputExchange::Identify => SocketAuthExchange::Identify,
            HostSocketAuthenticateInputExchange::Resume => SocketAuthExchange::Resume,
        };
        let params: HashMap<String, Value> = input
            .parameters
            .into_iter()
            .map(|(k, v)| (k, v.0))
            .collect();

        let frame = vault
            .buildSocketAuthFrame(&handle, &origin, exchange, &params)
            .await
            .map_err(secret::vaultFailure)?;
        let wireText = frame.intoWireText();
        if wireText.len() > maxSocketFrameBytes {
            return Err(failure(
                413,
                "BODY_LIMIT",
                "WebSocket auth frame exceeds limit",
            ));
        }

        let (replyTx, replyRx) = oneshot::channel();
        cmdTx
            .try_send(SocketCommand::SendAuthText {
                text: wireText,
                reply: replyTx,
            })
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => {
                    failure(429, "BUSY", "WebSocket send queue is full")
                }
                mpsc::error::TrySendError::Closed(_) => {
                    failure(503, "UPSTREAM_UNAVAILABLE", "WebSocket connection closed")
                }
            })?;

        match timeout(socketSendTimeout + Duration::from_secs(1), replyRx).await {
            Ok(Ok(Ok(()))) => Ok(Value::Null),
            Ok(Ok(Err(err))) => Err(err),
            Ok(Err(_)) => Err(failure(
                503,
                "UPSTREAM_UNAVAILABLE",
                "WebSocket connection closed",
            )),
            Err(_) => Err(failure(504, "TIMEOUT", "WebSocket send timed out")),
        }
    }
}

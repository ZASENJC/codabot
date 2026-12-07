//! SSH 传输层：建立 TCP 与握手，校验服务器公钥（强制 `knownHosts.json`，设计 §9 威胁 2），
//! 并让客户端 `Handler` 显式拒绝一切服务端发起的通道（设计 §4.1、§9 威胁 1）。

use parking_lot::Mutex;
use russh::client::{self, ChannelOpenHandle, Config, Handle, Handler, Msg, Session};
use russh::keys::{PublicKey, PublicKeyOrCertificate};
use russh::{Channel, ChannelId, ChannelOpenFailure};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::watch;

const tcpTimeout: Duration = Duration::from_secs(15);
const handshakeTimeout: Duration = Duration::from_secs(20);

/// 服务器出示的公钥信息。
#[derive(Clone)]
pub(super) struct Presented {
    pub keyType: String,
    pub fingerprint: String,
    pub key: PublicKey,
}

/// 公钥取舍依据：已确认指纹存在时必须一致；否则只接受用户本次明确信任的指纹。
struct KeyPolicy {
    confirmed: Option<String>,
    trust: Option<String>,
    presented: Mutex<Option<Presented>>,
    accepted: AtomicBool,
}

/// 客户端回调：校验公钥、拒绝服务端发起的通道、在连接结束时通知连接池。
pub(super) struct ClientHandler {
    policy: Arc<KeyPolicy>,
    closed: watch::Sender<bool>,
}

/// 握手成功的连接（尚未认证）。
pub(super) struct Dialed {
    pub handle: Handle<ClientHandler>,
    /// 连接结束（含对端断开、保活超时、`Handle` 丢弃）时变为 `true`，发送端被丢弃同样视为结束。
    pub closed: watch::Receiver<bool>,
    pub presented: Presented,
}

pub(super) enum DialError {
    /// 服务器公钥未确认（`Presented` 为其出示的密钥）。
    Untrusted(Box<Presented>),
    /// 与已确认指纹不同（硬阻断）。
    Changed(Box<Presented>),
    /// TCP 或握手失败（中文说明，不含凭据）。
    Failed(String),
}

fn clientConfig() -> Arc<Config> {
    Arc::new(Config {
        // 关闭 Nagle：否则按键会被攒包后再发，回显多等几十到上百毫秒（设计 §4.1）。
        nodelay: true,
        keepalive_interval: Some(Duration::from_secs(15)),
        keepalive_max: 3,
        ..Config::default()
    })
}

/// 第一段承载方式：直连 TCP，或经跳板主机的 `direct-tcpip` 通道（单跳 `ProxyJump`，设计 §4.1）。
pub(super) enum Via {
    Direct,
    Jump(Channel<Msg>),
}

/// 连接并完成密钥交换。`confirmed` 为已确认指纹，`trust` 为用户本次明确信任的指纹；
/// 经跳板时公钥校验与直连完全相同（目标主机的指纹仍须首次确认）。
pub(super) async fn dial(host: &str, port: u16, confirmed: Option<String>, trust: Option<String>, via: Via) -> Result<Dialed, DialError> {
    match via {
        Via::Direct => {
            let stream = match tokio::time::timeout(tcpTimeout, TcpStream::connect((host, port))).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => return Err(DialError::Failed(format!("无法连接到 {host}:{port}（{e}）"))),
                Err(_) => return Err(DialError::Failed(format!("连接 {host}:{port} 超时"))),
            };
            let _ = stream.set_nodelay(true);
            handshake(stream, confirmed, trust).await
        }
        Via::Jump(channel) => handshake(channel.into_stream(), confirmed, trust).await,
    }
}

async fn handshake<S>(stream: S, confirmed: Option<String>, trust: Option<String>) -> Result<Dialed, DialError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let policy = Arc::new(KeyPolicy { confirmed: confirmed.clone(), trust, presented: Mutex::new(None), accepted: AtomicBool::new(false) });
    let (closedTx, closedRx) = watch::channel(false);
    let handler = ClientHandler { policy: policy.clone(), closed: closedTx };
    let result = tokio::time::timeout(handshakeTimeout, client::connect_stream(clientConfig(), stream, handler)).await;
    let presented = policy.presented.lock().clone();
    match result {
        Ok(Ok(handle)) => match presented {
            Some(presented) if policy.accepted.load(Ordering::SeqCst) => Ok(Dialed { handle, closed: closedRx, presented }),
            _ => Err(DialError::Failed("SSH 握手异常：未能校验服务器公钥".to_owned())),
        },
        Ok(Err(e)) => Err(classify(&policy, presented, &e)),
        Err(_) => Err(DialError::Failed("SSH 握手超时".to_owned())),
    }
}

fn classify(policy: &KeyPolicy, presented: Option<Presented>, error: &russh::Error) -> DialError {
    match presented {
        Some(p) if !policy.accepted.load(Ordering::SeqCst) => {
            if policy.confirmed.is_some() { DialError::Changed(Box::new(p)) } else { DialError::Untrusted(Box::new(p)) }
        }
        _ => DialError::Failed(handshakeMessage(error)),
    }
}

fn handshakeMessage(error: &russh::Error) -> String {
    match error {
        russh::Error::NoCommonAlgo { .. } => "SSH 握手失败：与服务器没有可协商的加密算法".to_owned(),
        russh::Error::Disconnect | russh::Error::HUP => "SSH 握手失败：服务器关闭了连接".to_owned(),
        other => format!("SSH 握手失败（{other}）"),
    }
}

fn presentedOf(server: &PublicKeyOrCertificate) -> Presented {
    let key = match server {
        PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
        PublicKeyOrCertificate::Certificate(cert) => PublicKey::new(cert.public_key().clone(), ""),
    };
    Presented { keyType: key.algorithm().to_string(), fingerprint: super::knownHosts::fingerprintOf(&key), key }
}

impl Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(&mut self, server: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let presented = presentedOf(server);
        let accept = match (&self.policy.confirmed, &self.policy.trust) {
            (Some(confirmed), _) => *confirmed == presented.fingerprint,
            (None, Some(trust)) => *trust == presented.fingerprint,
            (None, None) => false,
        };
        self.policy.accepted.store(accept, Ordering::SeqCst);
        *self.policy.presented.lock() = Some(presented);
        Ok(accept)
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        _channel: Channel<Msg>,
        _connected_address: &str,
        _connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        Ok(())
    }

    async fn server_channel_open_forwarded_streamlocal(
        &mut self,
        _channel: Channel<Msg>,
        _socket_path: &str,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        Ok(())
    }

    async fn server_channel_open_agent_forward(&mut self, _channel: Channel<Msg>, reply: ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        Ok(())
    }

    async fn should_accept_unknown_server_channel(&mut self, _id: ChannelId, _channel_type: &str) -> bool {
        false
    }

    async fn server_channel_open_unknown(&mut self, _channel: Channel<Msg>, reply: ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::UnknownChannelType).await;
        Ok(())
    }

    async fn server_channel_open_session(&mut self, _channel: Channel<Msg>, reply: ChannelOpenHandle, _session: &mut Session) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        Ok(())
    }

    async fn server_channel_open_direct_tcpip(
        &mut self,
        _channel: Channel<Msg>,
        _host_to_connect: &str,
        _port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        Ok(())
    }

    async fn server_channel_open_direct_streamlocal(
        &mut self,
        _channel: Channel<Msg>,
        _socket_path: &str,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        Ok(())
    }

    async fn server_channel_open_x11(
        &mut self,
        _channel: Channel<Msg>,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
        Ok(())
    }

    async fn disconnected(&mut self, _reason: client::DisconnectReason<Self::Error>) -> Result<(), Self::Error> {
        let _ = self.closed.send(true);
        Ok(())
    }
}

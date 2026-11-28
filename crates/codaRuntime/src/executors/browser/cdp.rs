//! 最小 CDP 客户端：一条到本机浏览器的 WebSocket，扁平化会话。
use super::super::{failure, internal};
use coda_contracts::HostFailure;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

const protocolTimeout: Duration = Duration::from_secs(20);
const maxMessageBytes: usize = 64 * 1024 * 1024;

pub(super) struct Event {
    pub method: String,
    pub params: Value,
    pub session: Option<String>,
}

type Pending = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>>;

#[derive(Clone)]
pub(super) struct Cdp {
    outgoing: mpsc::UnboundedSender<Message>,
    pending: Pending,
    next: Arc<AtomicU64>,
}

fn closed() -> HostFailure {
    failure(503, "SERVICE_UNAVAILABLE", "浏览器连接已断开")
}

impl Cdp {
    /// `endpoint` 只接受本机回环的 DevTools 地址。
    pub async fn connect(
        endpoint: &str,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Event>), HostFailure> {
        let port = endpoint
            .strip_prefix("ws://127.0.0.1:")
            .and_then(|rest| rest.split('/').next())
            .and_then(|port| port.parse::<u16>().ok())
            .ok_or_else(|| internal("浏览器返回了无效的调试地址"))?;
        let stream = tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|_| closed())?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(maxMessageBytes))
            .max_frame_size(Some(maxMessageBytes));
        let (socket, _) =
            tokio_tungstenite::client_async_with_config(endpoint, stream, Some(config))
                .await
                .map_err(|_| closed())?;
        let (mut sink, mut source) = socket.split();
        let (outgoing, mut queue) = mpsc::unbounded_channel::<Message>();
        let (events, receiver) = mpsc::unbounded_channel();
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        tokio::spawn(async move {
            while let Some(message) = queue.recv().await {
                if sink.send(message).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        let waiting = pending.clone();
        tokio::spawn(async move {
            while let Some(Ok(message)) = source.next().await {
                let Message::Text(text) = message else {
                    continue;
                };
                // 不认识的消息直接忽略，浏览器版本新于本客户端时不中断连接。
                let Ok(mut data) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if let Some(id) = data["id"].as_u64() {
                    let waiter = waiting
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_mut()
                        .and_then(|map| map.remove(&id));
                    if let Some(waiter) = waiter {
                        let result = match data.get("error") {
                            Some(error) => {
                                Err(error["message"].as_str().unwrap_or("CDP error").to_owned())
                            }
                            None => Ok(data["result"].take()),
                        };
                        let _ = waiter.send(result);
                    }
                } else if let Some(method) = data["method"].as_str() {
                    let event = Event {
                        method: method.to_owned(),
                        session: data["sessionId"].as_str().map(str::to_owned),
                        params: data["params"].take(),
                    };
                    if events.send(event).is_err() {
                        break;
                    }
                }
            }
            // 连接结束：丢弃全部等待者，之后的调用立即失败。
            waiting.lock().unwrap_or_else(|e| e.into_inner()).take();
        });
        Ok((
            Self {
                outgoing,
                pending,
                next: Arc::new(AtomicU64::new(1)),
            },
            receiver,
        ))
    }

    /// 首次轮询时即发出命令，按序组合多个调用即按序发送。
    pub async fn call(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, HostFailure> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .ok_or_else(closed)?
            .insert(id, sender);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.outgoing
            .send(Message::text(message.to_string()))
            .map_err(|_| closed())?;
        match tokio::time::timeout(protocolTimeout, receiver).await {
            Ok(Ok(Ok(value))) => Ok(value),
            Ok(Ok(Err(message))) => Err(failure(502, "BROWSER_ERROR", message)),
            Ok(Err(_)) => Err(closed()),
            Err(_) => {
                if let Some(map) = self
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_mut()
                {
                    map.remove(&id);
                }
                Err(failure(504, "TIMEOUT", "浏览器没有响应"))
            }
        }
    }
}

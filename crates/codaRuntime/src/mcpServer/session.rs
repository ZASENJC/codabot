//! 一个 MCP 会话对应一个 rmcp 服务实例；这里只做响应到各条 HTTP 流的路由。
use super::handler::Handler;
use parking_lot::Mutex;
use rmcp::{
    RoleServer,
    model::{ClientJsonRpcMessage, ServerJsonRpcMessage},
    transport::Transport,
};
use serde_json::Value;
use std::{collections::HashMap, convert::Infallible, sync::Arc};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(super) type Frames = mpsc::UnboundedSender<Value>;

#[derive(Default)]
pub(super) struct Streams {
    /// 请求 ID（JSON 原文）到其 POST 响应流。同批请求共用一条流，全部应答后流结束。
    pub pending: HashMap<String, Frames>,
    pub standalone: Option<Frames>,
}

pub(super) struct Session {
    pub inbound: mpsc::Sender<ClientJsonRpcMessage>,
    pub streams: Arc<Mutex<Streams>>,
    pub ct: CancellationToken,
    /// 建立会话的远程工具包授权；全局令牌会话为 `None`。之后每个请求必须是同一身份。
    pub grantId: Option<String>,
}

pub(super) type Sessions = Arc<Mutex<HashMap<String, Arc<Session>>>>;

struct Channel {
    inbound: mpsc::Receiver<ClientJsonRpcMessage>,
    streams: Arc<Mutex<Streams>>,
}

impl Transport<RoleServer> for Channel {
    type Error = Infallible;

    fn send(
        &mut self,
        item: ServerJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        if let Ok(value) = serde_json::to_value(&item) {
            let mut streams = self.streams.lock();
            let response = value.get("method").is_none();
            let target = if response {
                streams.pending.remove(&value["id"].to_string())
            } else {
                streams.standalone.clone()
            };
            if let Some(target) = target {
                let _ = target.send(value);
            }
        }
        std::future::ready(Ok(()))
    }

    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        self.inbound.recv().await
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        let mut streams = self.streams.lock();
        streams.pending.clear();
        streams.standalone = None;
        Ok(())
    }
}

/// ACT: 与旧实现一样，会话只存本进程内存、不设空闲过期；由 DELETE 或停服结束。
pub(super) fn open(
    sessions: &Sessions,
    id: String,
    handler: Handler,
    ct: CancellationToken,
    grantId: Option<String>,
) -> Arc<Session> {
    let (inbound, receiver) = mpsc::channel(32);
    let streams = Arc::<Mutex<Streams>>::default();
    let session = Arc::new(Session {
        inbound,
        streams: streams.clone(),
        ct: ct.clone(),
        grantId,
    });
    sessions.lock().insert(id.clone(), session.clone());
    let sessions = sessions.clone();
    tokio::spawn(async move {
        let channel = Channel {
            inbound: receiver,
            streams: streams.clone(),
        };
        match rmcp::service::serve_server_with_ct(handler, channel, ct).await {
            Ok(running) => {
                let _ = running.waiting().await;
            }
            Err(error) => tracing::warn!("MCP 会话结束：{error}"),
        }
        let mut streams = streams.lock();
        streams.pending.clear();
        streams.standalone = None;
        sessions.lock().remove(&id);
    });
    session
}

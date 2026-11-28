//! 旧版 HTTP+SSE（2024-11-05）的窄适配：GET 长连接收消息，向服务给出的同源端点 POST。
//!
//! `rmcp` 已不含这一传输，这里只实现它的 `Transport`，协议层仍由 `rmcp` 处理。
//! ACT: 连接断开即关闭传输，下次使用时由连接池重建；不做事件流内的自动续连与 Last-Event-ID 重放，旧服务很少支持。
use reqwest::{
    Url,
    header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue},
};
use rmcp::{
    RoleClient,
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
    transport::Transport,
};
use std::{collections::VecDeque, io};
use tokio::{sync::mpsc, task::JoinHandle};

/// 单个事件上限，与 Streamable HTTP 默认值相同。
const eventLimit: usize = 16 * 1024 * 1024;
const errorBodyCharacters: usize = 500;

#[derive(Default)]
struct Events {
    line: Vec<u8>,
    name: String,
    data: String,
    skipFeed: bool,
}

impl Events {
    fn push(&mut self, chunk: &[u8], ready: &mut VecDeque<(String, String)>) -> io::Result<()> {
        for &byte in chunk {
            if std::mem::take(&mut self.skipFeed) && byte == b'\n' {
                continue;
            }
            if byte == b'\r' || byte == b'\n' {
                self.skipFeed = byte == b'\r';
                self.finishLine(ready);
            } else {
                self.line.push(byte);
            }
            if self.line.len() + self.data.len() > eventLimit {
                return Err(io::Error::other("SSE 事件超过 16 MB"));
            }
        }
        Ok(())
    }

    fn finishLine(&mut self, ready: &mut VecDeque<(String, String)>) {
        let line = std::mem::take(&mut self.line);
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_start_matches('\u{feff}');
        if line.is_empty() {
            let name = std::mem::take(&mut self.name);
            let mut data = std::mem::take(&mut self.data);
            if data.pop().is_some() {
                ready.push_back((name, data));
            }
            return;
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.name = value.to_owned(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            _ => (),
        }
    }
}

struct Stream {
    response: reqwest::Response,
    events: Events,
    ready: VecDeque<(String, String)>,
}

impl Stream {
    async fn next(&mut self) -> io::Result<Option<(String, String)>> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Ok(Some(event));
            }
            let Some(chunk) = self.response.chunk().await.map_err(io::Error::other)? else {
                return Ok(None);
            };
            self.events.push(&chunk, &mut self.ready)?;
        }
    }
}

pub(super) struct SseTransport {
    client: reqwest::Client,
    endpoint: Url,
    headers: HeaderMap,
    messages: mpsc::Receiver<RxJsonRpcMessage<RoleClient>>,
    reader: JoinHandle<()>,
}

impl SseTransport {
    /// 建立事件流并等待 `endpoint` 事件；超时由调用方的连接时限控制。
    pub async fn connect(
        client: reqwest::Client,
        url: &str,
        headers: HeaderMap,
    ) -> io::Result<Self> {
        let base = Url::parse(url).map_err(io::Error::other)?;
        let response = client
            .get(base.clone())
            .headers(headers.clone())
            .header(ACCEPT, HeaderValue::from_static("text/event-stream"))
            .send()
            .await
            .map_err(io::Error::other)?;
        let stream = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.trim_start().starts_with("text/event-stream"));
        if !response.status().is_success() || !stream {
            return Err(io::Error::other(format!(
                "SSE 连接失败（HTTP {}）",
                response.status().as_u16()
            )));
        }
        let mut stream = Stream {
            response,
            events: Events::default(),
            ready: VecDeque::new(),
        };
        let endpoint = loop {
            let Some((name, data)) = stream.next().await? else {
                return Err(io::Error::other("SSE 连接在给出消息端点前已关闭"));
            };
            if name == "endpoint" {
                break base.join(&data).map_err(io::Error::other)?;
            }
        };
        // 请求头可能带凭证，消息端点必须与连接地址同源。
        if endpoint.origin() != base.origin() {
            return Err(io::Error::other("SSE 消息端点与连接地址不同源"));
        }
        let (sender, messages) = mpsc::channel(64);
        let reader = tokio::spawn(async move {
            while let Ok(Some((name, data))) = stream.next().await {
                if !name.is_empty() && name != "message" {
                    continue;
                }
                let Ok(message) = serde_json::from_str(&data) else {
                    continue;
                };
                if sender.send(message).await.is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            client,
            endpoint,
            headers,
            messages,
            reader,
        })
    }
}

impl Transport<RoleClient> for SseTransport {
    type Error = io::Error;

    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        let request = serde_json::to_vec(&item).map(|body| {
            self.client
                .post(self.endpoint.clone())
                .headers(self.headers.clone())
                .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
                .body(body)
        });
        // 事件流结束后端点不再有效，让请求立即失败。
        let closed = self.reader.is_finished();
        async move {
            if closed {
                return Err(io::Error::other("SSE 连接已关闭"));
            }
            let response = request
                .map_err(io::Error::other)?
                .send()
                .await
                .map_err(io::Error::other)?;
            let status = response.status();
            if status.is_success() {
                return Ok(());
            }
            let body = response.text().await.unwrap_or_default();
            Err(io::Error::other(format!(
                "SSE 消息发送失败（HTTP {}）：{}",
                status.as_u16(),
                body.chars().take(errorBodyCharacters).collect::<String>()
            )))
        }
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        self.messages.recv().await
    }

    async fn close(&mut self) -> io::Result<()> {
        self.reader.abort();
        self.messages.close();
        Ok(())
    }
}

impl Drop for SseTransport {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

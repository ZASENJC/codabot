//! 最小 CDP 客户端：经 `--remote-debugging-pipe` 匿名管道以 NUL 分隔收发 JSON，扁平化会话。
use super::super::failure;
use coda_contracts::HostFailure;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, PipeReader, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

const protocolTimeout: Duration = Duration::from_secs(20);
const maxMessageBytes: usize = 64 * 1024 * 1024;
const readerBufferBytes: usize = 64 * 1024;
const frameShrinkThreshold: usize = 256 * 1024;

pub(super) struct Event {
    pub method: String,
    pub params: Value,
    pub session: Option<String>,
}

type Pending = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>>;

#[derive(Clone)]
pub(super) struct Cdp {
    outgoing: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: Arc<AtomicU64>,
}

fn closed() -> HostFailure {
    failure(503, "SERVICE_UNAVAILABLE", "浏览器连接已断开")
}

/// 从管道读取一帧以 `\0` 结尾的消息（不含尾部 `\0`）；EOF 返回 `Ok(false)`，超限返回错误。
fn readFrame(reader: &mut BufReader<PipeReader>, frame: &mut Vec<u8>) -> io::Result<bool> {
    frame.clear();
    loop {
        let chunk = match reader.fill_buf() {
            Ok([]) => return Ok(false),
            Ok(chunk) => chunk,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let (found, copyLen) = match chunk.iter().position(|&byte| byte == 0) {
            Some(pos) => (true, pos),
            None => (false, chunk.len()),
        };
        if frame.len().saturating_add(copyLen) > maxMessageBytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "CDP 消息超过长度上限",
            ));
        }
        frame.extend_from_slice(&chunk[..copyLen]);
        reader.consume(copyLen + usize::from(found));
        if found {
            return Ok(true);
        }
    }
}

impl Cdp {
    /// 在 `--remote-debugging-pipe` 匿名管道上建立 CDP 会话。
    pub fn connectPipe(pipe: super::launch::CdpPipe) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (outgoing, mut queue) = mpsc::unbounded_channel::<String>();
        let (events, receiver) = mpsc::unbounded_channel();
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        let mut writer = pipe.writer;
        std::thread::spawn(move || {
            while let Some(message) = queue.blocking_recv() {
                if writer.write_all(message.as_bytes()).is_err()
                    || writer.write_all(&[0]).is_err()
                    || writer.flush().is_err()
                {
                    break;
                }
            }
            drop(writer);
        });
        let waiting = pending.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::with_capacity(readerBufferBytes, pipe.reader);
            let mut frame = Vec::new();
            while matches!(readFrame(&mut reader, &mut frame), Ok(true)) {
                if frame.is_empty() {
                    continue;
                }
                // 不认识或格式异常的消息直接忽略，浏览器版本新于本客户端时不中断连接。
                let parsed = serde_json::from_slice::<Value>(&frame);
                if frame.capacity() > frameShrinkThreshold {
                    frame = Vec::new();
                }
                let Ok(mut data) = parsed else {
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
        (
            Self {
                outgoing,
                pending,
                next: Arc::new(AtomicU64::new(1)),
            },
            receiver,
        )
    }

    /// 会话结束：丢弃全部等待者，进行中与之后的调用立即以「连接已断开」失败，不必等到协议超时。
    pub fn shutdown(&self) {
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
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
        if self.outgoing.send(message.to_string()).is_err() {
            if let Some(map) = self
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
            {
                map.remove(&id);
            }
            return Err(closed());
        }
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

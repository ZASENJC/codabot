//! 通用快照订阅原语（`SnapshotStream`）。
//!
//! 封装高并发事件流的核心不变量：
//! 1. 单调递增 `eventId`；
//! 2. 严格先 `subscribe()` 再锁拍首帧全量快照，丢弃 `<= snapshotEventId` 的重叠事件；
//! 3. `broadcast` 非阻塞发送，慢网络绝不反压业务 worker，滞后（`Lagged`）时自动重拍全量快照；
//! 4. 30–50ms 合批高频增量事件，结构化事件立即直发；
//! 5. 复用 `events::pipe(StreamKind::Persistent, ...)` 提供 20s 心跳与断连清理。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{StreamKind, pipe};
use axum::body::Bytes;
use axum::response::Response;
use coda_kernel::embedded::CancellationToken;
use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

const broadcastCapacity: usize = 512;
const clientChannelCapacity: usize = 64;
const coalesceWindow: Duration = Duration::from_millis(35);

#[derive(Clone, Debug)]
pub struct StampedEvent {
    pub eventId: u64,
    pub coalescable: bool,
    pub payload: Value,
}

/// 进程内可广播的事件总线，供群聊及其他长连接订阅复用。
pub struct SnapshotBus {
    nextEventId: AtomicU64,
    tx: broadcast::Sender<StampedEvent>,
}

impl Default for SnapshotBus {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapshotBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(broadcastCapacity);
        Self {
            nextEventId: AtomicU64::new(0),
            tx,
        }
    }

    pub fn currentEventId(&self) -> u64 {
        self.nextEventId.load(Ordering::SeqCst)
    }

    /// 分配单调 `eventId` 并写入 `payload["eventId"]` 后广播；无订阅者或慢订阅者均不阻塞。
    pub fn publish(&self, mut payload: Value, coalescable: bool) -> u64 {
        let eventId = self.nextEventId.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("eventId".into(), Value::from(eventId));
        }
        let _ = self.tx.send(StampedEvent {
            eventId,
            coalescable,
            payload,
        });
        eventId
    }

    pub fn subscribe(&self) -> broadcast::Receiver<StampedEvent> {
        self.tx.subscribe()
    }
}

fn encodeLine(value: &Value) -> Bytes {
    let mut line = value.to_string().into_bytes();
    line.push(b'\n');
    Bytes::from(line)
}

/// 尝试合并两个连续的高频增量事件（例如同 `memberFile` + 同 `segmentId` 的 `memberStreamDelta`）。
fn tryMergeDelta(prev: &mut Value, next: &Value) -> bool {
    if prev.get("type").and_then(Value::as_str) != Some("memberStreamDelta")
        || next.get("type").and_then(Value::as_str) != Some("memberStreamDelta")
    {
        return false;
    }
    if prev.get("memberFile") != next.get("memberFile")
        || prev.get("segmentId") != next.get("segmentId")
        || prev.get("phase") != next.get("phase")
    {
        return false;
    }
    let Some(nextDelta) = next.get("delta").and_then(Value::as_str) else {
        return false;
    };
    let Some(prevDelta) = prev.get("delta").and_then(Value::as_str) else {
        return false;
    };
    let mut merged = String::with_capacity(prevDelta.len() + nextDelta.len());
    merged.push_str(prevDelta);
    merged.push_str(nextDelta);
    prev["delta"] = Value::String(merged);
    if let Some(eventId) = next.get("eventId").cloned() {
        prev["eventId"] = eventId;
    }
    true
}

/// 打开一条基于 `SnapshotBus` 的无损 NDJSON 持久事件流。
///
/// `takeSnapshot` 负责在短锁内拍摄全量同步帧并返回 `(snapshotEventId, snapshotFrame)`。
pub fn openSnapshotStream<F>(
    bus: Arc<SnapshotBus>,
    takeSnapshot: F,
    shutdown: CancellationToken,
    onDrop: impl FnOnce() + Send + 'static,
) -> Response
where
    F: Fn() -> (u64, Value) + Send + Sync + 'static,
{
    let (writer, reader) = mpsc::channel::<Bytes>(clientChannelCapacity);
    let clientGone = CancellationToken::new();
    let dropStop = clientGone.clone();
    let response = pipe(StreamKind::Persistent, reader, move || {
        dropStop.cancel();
        onDrop();
    });

    // 关键不变量：先 subscribe()，再锁拍首帧全量快照，彻底消除快照与订阅之间的丢事件窗口。
    let mut rx = bus.subscribe();
    let (mut lastSnapshotEventId, initialSnapshot) = takeSnapshot();

    tokio::spawn(async move {
        if sendBytes(&writer, encodeLine(&initialSnapshot), &clientGone, &shutdown)
            .await
            .is_err()
        {
            return;
        }
        let mut pendingBatch: Vec<Value> = Vec::new();
        let mut flushDeadline: Option<tokio::time::Instant> = None;

        loop {
            let sleep = async {
                match flushDeadline {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                _ = clientGone.cancelled() => break,
                _ = shutdown.cancelled() => break,
                _ = sleep => {
                    flushDeadline = None;
                    if !flushBatch(&writer, &mut pendingBatch, &clientGone, &shutdown).await {
                        break;
                    }
                }
                received = rx.recv() => {
                    match received {
                        Ok(ev) => {
                            if ev.eventId <= lastSnapshotEventId {
                                continue;
                            }
                            if ev.coalescable {
                                if let Some(last) = pendingBatch.last_mut()
                                    && tryMergeDelta(last, &ev.payload)
                                {
                                    // 已合并进队尾。
                                } else {
                                    pendingBatch.push(ev.payload);
                                }
                                if flushDeadline.is_none() {
                                    flushDeadline = Some(tokio::time::Instant::now() + coalesceWindow);
                                }
                            } else {
                                flushDeadline = None;
                                if !flushBatch(&writer, &mut pendingBatch, &clientGone, &shutdown).await {
                                    break;
                                }
                                if sendBytes(&writer, encodeLine(&ev.payload), &clientGone, &shutdown).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            pendingBatch.clear();
                            flushDeadline = None;
                            let (snapId, snap) = takeSnapshot();
                            lastSnapshotEventId = snapId;
                            if sendBytes(&writer, encodeLine(&snap), &clientGone, &shutdown).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    response
}

async fn flushBatch(
    writer: &mpsc::Sender<Bytes>,
    batch: &mut Vec<Value>,
    clientGone: &CancellationToken,
    shutdown: &CancellationToken,
) -> bool {
    if batch.is_empty() {
        return true;
    }
    let mut combined = Vec::new();
    for item in batch.drain(..) {
        combined.extend_from_slice(item.to_string().as_bytes());
        combined.push(b'\n');
    }
    sendBytes(writer, Bytes::from(combined), clientGone, shutdown)
        .await
        .is_ok()
}

async fn sendBytes(
    writer: &mpsc::Sender<Bytes>,
    bytes: Bytes,
    clientGone: &CancellationToken,
    shutdown: &CancellationToken,
) -> Result<(), ()> {
    tokio::select! {
        biased;
        _ = clientGone.cancelled() => Err(()),
        _ = shutdown.cancelled() => Err(()),
        res = writer.send(bytes) => res.map_err(|_| ()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mergesConsecutiveDeltasForSameSegment() {
        let mut a = json!({
            "type": "memberStreamDelta",
            "memberFile": "a.jsonl",
            "segmentId": "r1:0",
            "phase": "ack",
            "delta": "你好",
            "eventId": 1
        });
        let b = json!({
            "type": "memberStreamDelta",
            "memberFile": "a.jsonl",
            "segmentId": "r1:0",
            "phase": "ack",
            "delta": "世界",
            "eventId": 2
        });
        assert!(tryMergeDelta(&mut a, &b));
        assert_eq!(a["delta"], "你好世界");
        assert_eq!(a["eventId"], 2);
    }

    #[test]
    fn busStampsMonotonicEventIds() {
        let bus = SnapshotBus::new();
        let mut rx = bus.subscribe();
        let id1 = bus.publish(json!({"type": "ping"}), false);
        let id2 = bus.publish(json!({"type": "pong"}), false);
        assert_eq!(id1, 1);
        assert_eq!(id2, 2);
        let e1 = rx.try_recv().unwrap();
        let e2 = rx.try_recv().unwrap();
        assert_eq!(e1.payload["eventId"], 1);
        assert_eq!(e2.payload["eventId"], 2);
    }
}

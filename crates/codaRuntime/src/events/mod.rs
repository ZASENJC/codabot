//! 三个回合入口共用的公开 NDJSON 流。回合跟踪独立于页面连接，断页策略由路由传入。
#![allow(non_snake_case)]

mod lane;
mod mapping;
mod result;
pub mod snapshotStream;
pub mod thinkingFilter;
mod tracker;

pub use lane::{nowEpochMs, toolTrajectoryLane};
pub use mapping::{EventMapper, EventTarget};
pub use snapshotStream::{SnapshotBus, StampedEvent, openSnapshotStream};
pub use thinkingFilter::ThinkingStreamFilter;
pub use tracker::EventTracker;

use axum::body::{Body, Bytes};
use axum::response::{IntoResponse, Response};
use futures_util::stream;
use serde_json::Value;
use std::{convert::Infallible, task::Poll, time::Duration};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Persistent,
    Single,
}

#[derive(Clone)]
pub struct EventWriter(mpsc::Sender<Bytes>, tokio_util::sync::CancellationToken);

impl EventWriter {
    /// 活跃连接有背压。先取得槽位再编码，页面已断开时直接返回。
    pub async fn send(&self, event: &Value) {
        let slot =
            tokio::select! { biased; _=self.1.cancelled()=>return, slot=self.0.reserve()=>slot };
        if let Ok(slot) = slot {
            let mut line = event.to_string().into_bytes();
            line.push(b'\n');
            slot.send(Bytes::from(line));
        }
    }
}

struct OnDrop<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        if let Some(callback) = self.0.take() {
            callback();
        }
    }
}

/// Bot 的回调只释放页面桥，Work 与 single 的回调取消对应回合。
/// 守卫从创建起就归响应体所有，首次 poll 前被丢弃或在 Pending 时被丢弃均可通知。
pub fn channel(
    kind: StreamKind,
    onDrop: impl FnOnce() + Send + 'static,
) -> (EventWriter, Response) {
    channelUntil(kind, tokio_util::sync::CancellationToken::new(), onDrop)
}

pub(crate) fn channelUntil(
    kind: StreamKind,
    stop: tokio_util::sync::CancellationToken,
    onDrop: impl FnOnce() + Send + 'static,
) -> (EventWriter, Response) {
    let (writer, reader) = mpsc::channel::<Bytes>(32);
    (EventWriter(writer, stop), pipe(kind, reader, onDrop))
}

/// 把已有的 NDJSON 行接收端包成带心跳的响应；响应体被丢弃（页面断开）时调用 `onDrop`。
pub(crate) fn pipe(
    kind: StreamKind,
    mut reader: mpsc::Receiver<Bytes>,
    onDrop: impl FnOnce() + Send + 'static,
) -> Response {
    let (period, cache) = match kind {
        StreamKind::Persistent => (Duration::from_secs(20), "no-cache, no-transform"),
        StreamKind::Single => (Duration::from_secs(1), "no-store, no-transform"),
    };
    let mut timer = interval_at(Instant::now() + period, period);
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let guard = OnDrop(Some(onDrop));
    let frames = stream::poll_fn(move |cx| {
        let _guard = &guard;
        // 慢读页面先取已排队的业务帧。只有空闲流发送心跳，写端关闭后立即结束。
        match reader.poll_recv(cx) {
            Poll::Ready(line) => Poll::Ready(line.map(Ok::<_, Infallible>)),
            Poll::Pending if timer.poll_tick(cx).is_ready() => {
                Poll::Ready(Some(Ok(Bytes::from_static(b"\n"))))
            }
            Poll::Pending => Poll::Pending,
        }
    });
    let headers = [
        ("content-type", "application/x-ndjson; charset=utf-8"),
        ("cache-control", cache),
        ("x-accel-buffering", "no"),
    ];
    (headers, Body::from_stream(frames)).into_response()
}

//! N4-E2：FFmpeg 状态、下载、进度、取消、事件流与工作区流式执行的 6 条原生路由。
//! 旧 Bun 处理器（`routes/ffmpeg/*.ts`）为 Android 保留。
pub(crate) mod catalog;
pub(crate) mod download;
mod execute;

use super::{Caller, Control, Fail, Out, guard, text};
use crate::dispatch::LocaleService;
use axum::{
    body::Body,
    http::{HeaderValue, Method, header, request::Parts},
    response::Response,
};
use bytes::Bytes;
pub(crate) use download::FfmpegManager;
pub use download::resolveFfmpegPrograms;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Status,
    Progress,
    Download,
    Cancel,
    Events,
    Execute,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/ffmpeg/status" if get => Self::Status,
            "/api/ffmpeg/progress" if get => Self::Progress,
            "/api/ffmpeg/events" if get => Self::Events,
            "/api/ffmpeg/download" if post => Self::Download,
            "/api/ffmpeg/cancel" if post => Self::Cancel,
            "/api/ffmpeg/execute" if post => Self::Execute,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        matches!(self, Self::Status | Self::Progress)
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    if op == Op::Events {
        // ACT: 原生 EventSource 无自定义请求头；仅此只读通知流使用同源校验。
        guard::pageRequest(caller)?;
        let rx = control.ffmpeg.subscribeRequired();
        let stream = futures_util::stream::unfold(
            (rx, tokio::time::interval(Duration::from_secs(20)), false),
            |(mut rx, mut heartbeat, started)| async move {
                if !started {
                    heartbeat.reset();
                    return Some((
                        Ok::<Bytes, std::convert::Infallible>(Bytes::from_static(
                            b": connected\n\n",
                        )),
                        (rx, heartbeat, true),
                    ));
                }
                tokio::select! {
                    _ = heartbeat.tick() => Some((
                        Ok(Bytes::from_static(b": keepalive\n\n")),
                        (rx, heartbeat, true),
                    )),
                    next = rx.recv() => match next {
                        Ok(()) | Err(RecvError::Lagged(_)) => Some((
                            Ok(Bytes::from_static(b"data: {\"type\":\"required\"}\n\n")),
                            (rx, heartbeat, true),
                        )),
                        Err(RecvError::Closed) => None,
                    }
                }
            },
        );
        let mut response = Response::new(Body::from_stream(stream));
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream"),
        );
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-transform"),
        );
        headers.insert(
            header::HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        );
        return Ok(Out::Raw(response));
    }

    guard::appRequest(caller)?;
    let input = super::input(parts, body).await?;
    match op {
        Op::Status => Ok(Out::Data(
            control.ffmpeg.status(locale, &caller.language).await,
        )),
        Op::Progress => Ok(Out::Data(control.ffmpeg.progress(locale, &caller.language))),
        Op::Download => {
            let source = text(&input, "source", 1, 40)?;
            Ok(Out::Data(control.ffmpeg.startDownload(
                source,
                locale,
                &caller.language,
            )?))
        }
        Op::Cancel => Ok(Out::Data(
            control.ffmpeg.cancelDownload(locale, &caller.language),
        )),
        Op::Execute => execute::handle(control, caller, parts, &input).await,
        Op::Events => Err(super::unavailable()),
    }
}

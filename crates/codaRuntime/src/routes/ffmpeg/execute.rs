//! `POST /api/ffmpeg/execute`：工作区 FFmpeg 流式执行与显式取消。
//! 对照 `apps/desktop/server/src/routes/ffmpeg/execute.ts` 与 `packages/ffmpeg/src/remote.ts`。
use super::download::{ActiveExecute, FfmpegManager};
use crate::{
    desktop::Language,
    dispatch::LocaleService,
    executors::ffmpeg::{ExecuteRequest, RemoteEvent},
    routes::{Caller, Control, Fail, Out, invalidField, strictObject, text, workspace},
    turn::TurnError,
};
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::Response,
};
use bytes::Bytes;
use serde_json::{Map, Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

const maxCalls: usize = 2048;
const maxCallArgs: usize = 128;

fn intInRange(value: &Value, min: i64, max: i64) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return (min..=max).contains(&n).then_some(n);
    }
    if let Some(f) = value.as_f64()
        && f.is_finite()
        && f.fract() == 0.0
        && f >= min as f64
        && f <= max as f64
    {
        return Some(f as i64);
    }
    None
}

fn parseCall(raw: &Value, field: &str) -> Result<(String, Vec<Value>), Fail> {
    let Some(map) = raw.as_object() else {
        return Err(invalidField(field));
    };
    strictObject(map, &["method", "args", "undefinedArgs"])?;
    let method = text(map, "method", 1, 64)?.to_owned();
    let Some(args) = map.get("args").and_then(Value::as_array) else {
        return Err(invalidField("args"));
    };
    if args.len() > maxCallArgs {
        return Err(invalidField("args"));
    }
    let mut materialized = args.clone();
    if let Some(undef) = map.get("undefinedArgs") {
        let Some(indices) = undef.as_array() else {
            return Err(invalidField("undefinedArgs"));
        };
        if indices.len() > maxCallArgs {
            return Err(invalidField("undefinedArgs"));
        }
        for item in indices {
            let Some(index) = intInRange(item, 0, 127) else {
                return Err(invalidField("undefinedArgs"));
            };
            if let Some(slot) = materialized.get_mut(index as usize) {
                *slot = Value::Null;
            }
        }
    }
    Ok((method, materialized))
}

struct ParsedInput {
    requestId: String,
    directory: String,
    source: Option<String>,
    cwd: Option<String>,
    stdoutLines: Option<usize>,
    timeout: Option<f64>,
    calls: Vec<(String, Vec<Value>)>,
    operation: (String, Vec<Value>),
}

fn parseInput(input: &Map<String, Value>) -> Result<ParsedInput, Fail> {
    let requestId = input
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .ok_or_else(|| invalidField("requestId"))?
        .to_owned();
    let directory = text(input, "directory", 1, 4096)?.to_owned();
    let Some(options) = input.get("options").and_then(Value::as_object) else {
        return Err(invalidField("options"));
    };
    strictObject(
        options,
        &[
            "source",
            "cwd",
            "niceness",
            "priority",
            "stdoutLines",
            "timeout",
        ],
    )?;
    let source = match options.get("source") {
        None => None,
        Some(_) => Some(text(options, "source", 1, 4096)?.to_owned()),
    };
    let cwd = match options.get("cwd") {
        None => None,
        Some(_) => Some(text(options, "cwd", 1, 4096)?.to_owned()),
    };
    for key in ["niceness", "priority"] {
        if let Some(val) = options.get(key)
            && intInRange(val, -20, 20).is_none()
        {
            return Err(invalidField(key));
        }
    }
    let stdoutLines = match options.get("stdoutLines") {
        None => None,
        Some(val) => Some(
            intInRange(val, 0, i64::MAX)
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| invalidField("stdoutLines"))?,
        ),
    };
    let timeout = match options.get("timeout") {
        None => None,
        Some(val) => {
            let Some(n) = val.as_f64().filter(|n| n.is_finite() && *n >= 0.0) else {
                return Err(invalidField("timeout"));
            };
            Some(n)
        }
    };
    let Some(rawCalls) = input.get("calls").and_then(Value::as_array) else {
        return Err(invalidField("calls"));
    };
    if rawCalls.len() > maxCalls {
        return Err(invalidField("calls"));
    }
    let mut calls = Vec::with_capacity(rawCalls.len());
    for item in rawCalls {
        calls.push(parseCall(item, "calls")?);
    }
    let operation = match input.get("operation") {
        Some(raw) => parseCall(raw, "operation")?,
        None => return Err(invalidField("operation")),
    };
    Ok(ParsedInput {
        requestId,
        directory,
        source,
        cwd,
        stdoutLines,
        timeout,
        calls,
        operation,
    })
}

struct ActiveGuard {
    manager: Arc<FfmpegManager>,
    key: String,
    entry: Arc<ActiveExecute>,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        let mut active = self.manager.activeExecutes.lock();
        if active
            .get(&self.key)
            .is_some_and(|existing| Arc::ptr_eq(existing, &self.entry))
        {
            active.remove(&self.key);
        }
        drop(active);
        self.entry.done.store(true, Ordering::Release);
        self.entry.finished.notify_waiters();
    }
}

/// 客户端断开 SSE 时立即触发取消，回收子进程并清理半成品。
struct DisconnectCancel(CancellationToken);

impl Drop for DisconnectCancel {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn translateEvent(mut event: RemoteEvent, language: &str) -> RemoteEvent {
    if event.event == "error"
        && let Some(first) = event.args.first_mut().and_then(Value::as_object_mut)
    {
        first.remove("i18nMessage");
        if let Some(message) = first.get("message").and_then(Value::as_str) {
            let translated = Language.translate(language, message);
            first.insert("message".into(), json!(translated));
        }
    }
    event
}

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let parsed = parseInput(input)?;
    let cwd = workspace::resolveWorkspace(&control.data, &control.bots, caller, &parsed.directory)?;
    let requestKey = format!("{}\0{}", cwd.display(), parsed.requestId);

    if parsed.operation.0 == "cancel" {
        let active = control.ffmpeg.activeExecutes.lock().get(&requestKey).cloned();
        if let Some(entry) = active {
            let wait = entry.finished.notified();
            entry.cancel.cancel();
            if !entry.done.load(Ordering::Acquire) {
                wait.await;
            }
        }
        return Ok(Out::Data(Value::Null));
    }

    if parsed.operation.0 == "prepare" {
        control.ffmpeg.requirePrograms().await?;
        return Ok(Out::Data(Value::Null));
    }

    let cancel = CancellationToken::new();
    let entry = Arc::new(ActiveExecute {
        cancel: cancel.clone(),
        finished: Notify::new(),
        done: AtomicBool::new(false),
    });
    {
        let mut active = control.ffmpeg.activeExecutes.lock();
        if active.contains_key(&requestKey) {
            return Err(TurnError::new(StatusCode::CONFLICT, "FFmpeg 请求已在执行").into());
        }
        active.insert(requestKey.clone(), entry.clone());
    }
    let guard = ActiveGuard {
        manager: control.ffmpeg.clone(),
        key: requestKey,
        entry,
    };

    // 探测缺失 FFmpeg 在进入 SSE 之前返回 424 FFMPEG_REQUIRED，同时广播 required 事件。
    let programs = control.ffmpeg.requirePrograms().await?;

    let lease = parts
        .headers
        .get("x-coda-lease")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let execRequest = ExecuteRequest {
        workspaceRoot: cwd,
        source: parsed.source,
        cwd: parsed.cwd,
        stdoutLines: parsed.stdoutLines,
        timeout: parsed.timeout,
        calls: parsed.calls,
        operation: parsed.operation,
        lease,
    };

    let (eventTx, eventRx) = mpsc::unbounded_channel::<RemoteEvent>();
    let bridge = control.ffmpeg.bridge.clone();
    let cancelTask = cancel.clone();
    tokio::spawn(async move {
        let _guard = guard;
        bridge
            .executeStream(programs, execRequest, cancelTask, eventTx)
            .await;
    });

    let language = caller.language.clone();
    let disconnect = DisconnectCancel(cancel);
    let stream = futures_util::stream::unfold(
        (
            eventRx,
            tokio::time::interval(Duration::from_secs(1)),
            false,
            language,
            disconnect,
        ),
        |(mut rx, mut heartbeat, initialized, language, disconnect)| async move {
            if !initialized {
                heartbeat.reset();
            }
            loop {
                tokio::select! {
                    biased;
                    next = rx.recv() => match next {
                        Some(event) => {
                            let event = translateEvent(event, &language);
                            if let Ok(line) = serde_json::to_string(&event) {
                                return Some((
                                    Ok::<Bytes, std::convert::Infallible>(Bytes::from(format!("data: {line}\n\n"))),
                                    (rx, heartbeat, true, language, disconnect),
                                ));
                            }
                        }
                        None => return None,
                    },
                    _ = heartbeat.tick() => {
                        return Some((
                            Ok(Bytes::from_static(b": keepalive\n\n")),
                            (rx, heartbeat, true, language, disconnect),
                        ));
                    }
                }
            }
        },
    );

    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert(
        header::HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    Ok(Out::Raw(response))
}

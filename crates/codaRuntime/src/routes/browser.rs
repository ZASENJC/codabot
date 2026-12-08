//! N4-H2：浏览器画面流（`GET /api/browser/stream`）、人工输入（`POST /api/browser/input`）与交还控制权（`POST /api/browser/handback`）原生路由。
//!
//! 桌面目标下复用 N2-C `executors::browser::NativeBrowserBridge` 的 `subscribe` / `input` / `handback` 与 `BrowserViewer`；
//! 非桌面目标（如 Android）固定返回 404，与旧路由行为一致。
use super::{Caller, Control, Fail, Out, guard};
use crate::{dispatch::NativeDispatch, turn::TurnError};
use axum::{
    body::Body,
    http::{Method, StatusCode, request::Parts},
};

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use super::{input as readInput, invalidField, queryMap, strictObject, unavailable};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use crate::{
    dispatch::RequestSource,
    executors::browser::{BrowserOwner, BrowserViewer, Frame, NativeBrowserBridge},
    registry::control::sameDirectory,
};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use serde_json::{Map, Value};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use uuid::Uuid;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use axum::{
    body::Bytes,
    http::{HeaderName, HeaderValue, header},
    response::Response,
};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use coda_contracts::HostFailure;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use futures_util::stream;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use serde_json::json;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Stream,
    Input,
    Handback,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/browser/stream" if get => Self::Stream,
            "/api/browser/input" if post => Self::Input,
            "/api/browser/handback" if post => Self::Handback,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        // Stream 自行携带 `Cache-Control: no-store, no-transform`，避免被外层覆盖掉 `no-transform`。
        matches!(self, Self::Input | Self::Handback)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn parseOptionalDirectory(map: &Map<String, Value>) -> Result<Option<String>, Fail> {
    match map.get("directory") {
        None => Ok(None),
        Some(Value::String(raw)) if (1..=4096).contains(&raw.encode_utf16().count()) => {
            Ok(Some(raw.clone()))
        }
        Some(_) => Err(invalidField("directory")),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn parseOptionalUuid(map: &Map<String, Value>, key: &str) -> Result<Option<Uuid>, Fail> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(raw)) if raw.len() == 36 => Uuid::parse_str(raw)
            .map(Some)
            .map_err(|_| invalidField(key)),
        Some(_) => Err(invalidField(key)),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn parseRequiredUuid(map: &Map<String, Value>, key: &str) -> Result<Uuid, Fail> {
    match map.get(key) {
        Some(Value::String(raw)) if raw.len() == 36 => {
            Uuid::parse_str(raw).map_err(|_| invalidField(key))
        }
        _ => Err(invalidField(key)),
    }
}

/// 兼容旧 Puppeteer UUID 与 N2-C CDP `targetId`（32 位十六进制字符串，最长 100 字符、不含控制字符）。
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn parseTabId(map: &Map<String, Value>) -> Result<String, Fail> {
    match map.get("tabId") {
        Some(Value::String(raw))
            if (1..=100).contains(&raw.encode_utf16().count())
                && !raw.chars().any(char::is_control) =>
        {
            Ok(raw.clone())
        }
        _ => Err(invalidField("tabId")),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn checkFiniteRange(map: &Map<String, Value>, key: &str, min: f64, max: f64) -> Result<(), Fail> {
    match map.get(key).and_then(Value::as_f64) {
        Some(v) if v.is_finite() && (min..=max).contains(&v) => Ok(()),
        _ => Err(invalidField(&format!("input.{key}"))),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn checkOptionalButton(map: &Map<String, Value>) -> Result<(), Fail> {
    match map.get("button") {
        None => Ok(()),
        Some(Value::String(s)) if matches!(s.as_str(), "left" | "right" | "middle") => Ok(()),
        Some(_) => Err(invalidField("input.button")),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn checkOptionalClickCount(map: &Map<String, Value>) -> Result<(), Fail> {
    match map.get("clickCount") {
        None => Ok(()),
        Some(Value::Number(n)) if n.as_u64().is_some_and(|v| v == 1 || v == 2) => Ok(()),
        Some(_) => Err(invalidField("input.clickCount")),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn checkOptionalModifiers(map: &Map<String, Value>) -> Result<(), Fail> {
    match map.get("modifiers") {
        None => Ok(()),
        Some(Value::Array(items))
            if items.len() <= 4
                && items.iter().all(|item| {
                    item.as_str()
                        .is_some_and(|k| matches!(k, "Alt" | "Control" | "Meta" | "Shift"))
                }) =>
        {
            Ok(())
        }
        Some(_) => Err(invalidField("input.modifiers")),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn checkWebUrl(value: Option<&Value>) -> Result<(), Fail> {
    let Some(Value::String(raw)) = value else {
        return Err(invalidField("input.url"));
    };
    let Ok(url) = url::Url::parse(raw) else {
        return Err(TurnError::bad("仅支持不含账号密码的 HTTP/HTTPS 网页地址").into());
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(TurnError::bad("仅支持不含账号密码的 HTTP/HTTPS 网页地址").into());
    }
    Ok(())
}

/// 严格对齐 `apps/desktop/web/src/components/builtinTools/browser/browserTypes.ts` 的 `BrowserInput` 契约。
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn validateBrowserInput(raw: &Value) -> Result<Value, Fail> {
    let Some(map) = raw.as_object() else {
        return Err(invalidField("input"));
    };
    let Some(kind) = map.get("type").and_then(Value::as_str) else {
        return Err(invalidField("input.type"));
    };
    match kind {
        "mouse" => {
            strictObject(
                map,
                &["type", "event", "x", "y", "button", "clickCount", "modifiers"],
            )?;
            if !map
                .get("event")
                .and_then(Value::as_str)
                .is_some_and(|e| matches!(e, "move" | "down" | "up"))
            {
                return Err(invalidField("input.event"));
            }
            checkFiniteRange(map, "x", -100_000.0, 100_000.0)?;
            checkFiniteRange(map, "y", -100_000.0, 100_000.0)?;
            checkOptionalButton(map)?;
            checkOptionalClickCount(map)?;
            checkOptionalModifiers(map)?;
        }
        "click" => {
            strictObject(map, &["type", "x", "y", "button", "clickCount", "modifiers"])?;
            checkFiniteRange(map, "x", 0.0, 100_000.0)?;
            checkFiniteRange(map, "y", 0.0, 100_000.0)?;
            checkOptionalButton(map)?;
            checkOptionalClickCount(map)?;
            checkOptionalModifiers(map)?;
        }
        "wheel" => {
            strictObject(map, &["type", "x", "y", "deltaX", "deltaY", "modifiers"])?;
            checkFiniteRange(map, "x", 0.0, 100_000.0)?;
            checkFiniteRange(map, "y", 0.0, 100_000.0)?;
            checkFiniteRange(map, "deltaX", -10_000.0, 10_000.0)?;
            checkFiniteRange(map, "deltaY", -10_000.0, 10_000.0)?;
            checkOptionalModifiers(map)?;
        }
        "key" => {
            strictObject(map, &["type", "key", "event", "modifiers"])?;
            match map.get("key") {
                Some(Value::String(k)) if (1..=50).contains(&k.encode_utf16().count()) => {}
                _ => return Err(invalidField("input.key")),
            }
            match map.get("event") {
                None => {}
                Some(Value::String(e)) if matches!(e.as_str(), "down" | "up" | "press") => {}
                Some(_) => return Err(invalidField("input.event")),
            }
            checkOptionalModifiers(map)?;
        }
        "text" => {
            strictObject(map, &["type", "text"])?;
            match map.get("text") {
                Some(Value::String(t)) if (1..=20_000).contains(&t.encode_utf16().count()) => {}
                _ => return Err(invalidField("input.text")),
            }
        }
        "navigate" => {
            strictObject(map, &["type", "url"])?;
            checkWebUrl(map.get("url"))?;
        }
        "release" | "back" | "forward" | "reload" => {
            strictObject(map, &["type"])?;
        }
        _ => return Err(invalidField("input.type")),
    }
    Ok(raw.clone())
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn hostFail(error: HostFailure) -> Fail {
    let status = u16::try_from(error.status)
        .ok()
        .and_then(|s| StatusCode::from_u16(s).ok())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: if status.is_server_error() {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.message
        },
        code: Some(error.code.as_str().to_owned()),
    }
    .into()
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn requireBridge(control: &Control) -> Result<Arc<NativeBrowserBridge>, Fail> {
    control.browser.get().cloned().ok_or_else(unavailable)
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
enum BrowserScope {
    Workspace(String),
    Temporary(Uuid),
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn parseScope(map: &Map<String, Value>) -> Result<BrowserScope, Fail> {
    let directory = parseOptionalDirectory(map)?;
    let toolSessionId = parseOptionalUuid(map, "toolSessionId")?;
    match (directory, toolSessionId) {
        (Some(dir), None) => Ok(BrowserScope::Workspace(dir)),
        (None, Some(id)) => Ok(BrowserScope::Temporary(id)),
        _ => Err(TurnError::bad("请提供工作目录或临时对话身份，不能同时提供").into()),
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
async fn resolveViewer(
    control: &Control,
    dispatch: &NativeDispatch,
    bridge: &NativeBrowserBridge,
    caller: &Caller,
    parts: &Parts,
    scope: BrowserScope,
    browserSessionId: &str,
) -> Result<BrowserViewer, Fail> {
    let restricted = matches!(caller.source, RequestSource::Paired(_));
    let mobile = false;
    match scope {
        BrowserScope::Temporary(toolId) => {
            if restricted {
                return Err(TurnError::forbidden("共享连接不能访问本机管理接口").into());
            }
            let lease = parts
                .headers
                .get("x-coda-lease")
                .and_then(|v| v.to_str().ok());
            let Some((workspaceId, ownerSessionId)) = dispatch.singleSessions().browserOwnerFor(
                toolId,
                &caller.source,
                lease,
                caller.localOwner,
            ) else {
                return Err(
                    TurnError::new(StatusCode::NOT_FOUND, "浏览器会话不属于此临时对话").into(),
                );
            };
            Ok(BrowserViewer {
                owner: BrowserOwner {
                    workspaceId,
                    ownerSessionId,
                },
                restricted,
                mobile,
            })
        }
        BrowserScope::Workspace(dir) => {
            if restricted {
                return Err(TurnError::forbidden("当前环境不允许调用本地浏览器").into());
            }
            let cwd = super::resolveWorkspace(&control.data, &control.bots, caller, &dir)?;
            let Some(owner) = bridge.ownerOf(browserSessionId).await else {
                return Err(TurnError::new(StatusCode::NOT_FOUND, "浏览器会话不存在或已关闭").into());
            };
            if dispatch
                .singleSessions()
                .isTemporaryBrowserOwner(owner.workspaceId.as_deref(), &owner.ownerSessionId)
            {
                return Err(TurnError::forbidden("请通过临时对话身份访问此浏览器").into());
            }
            let cwdText = cwd.to_string_lossy();
            if !owner
                .workspaceId
                .as_deref()
                .is_some_and(|ws| sameDirectory(Some(ws), &cwdText))
            {
                return Err(TurnError::new(StatusCode::NOT_FOUND, "浏览器会话不存在或已关闭").into());
            }
            Ok(BrowserViewer {
                owner,
                restricted,
                mobile,
            })
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn frameLine(frame: &Frame) -> String {
    format!(
        "{}\n",
        json!({
            "type": "frame",
            "sessionId": frame.sessionId,
            "tabId": frame.tabId,
            "data": frame.data.as_ref(),
            "mimeType": "image/jpeg",
            "width": frame.width,
            "height": frame.height,
        })
    )
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn closedLine(sessionId: &str) -> String {
    format!("{}\n", json!({ "type": "closed", "sessionId": sessionId }))
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    dispatch: &NativeDispatch,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (control, dispatch, parts, body);
        let message = match op {
            Op::Stream => "浏览器画面仅在桌面客户端中可用",
            Op::Input | Op::Handback => "浏览器操作仅在桌面客户端中可用",
        };
        return Err(TurnError::new(StatusCode::NOT_FOUND, message).into());
    }

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    match op {
        Op::Stream => {
            let query = queryMap(parts);
            let scope = parseScope(&query)?;
            let sessionId = parseRequiredUuid(&query, "sessionId")?.to_string();
            let bridge = requireBridge(control)?;
            let viewer = resolveViewer(
                control,
                dispatch,
                &bridge,
                caller,
                parts,
                scope,
                &sessionId,
            )
            .await?;
            let mut subscription = bridge
                .subscribe(&viewer, &sessionId)
                .await
                .map_err(hostFail)?;

            let mut queued = VecDeque::new();
            let initialState = subscription.state.borrow_and_update().clone();
            let mut done = false;
            let currentTabId = initialState.tabId.clone();
            if initialState.status == "closed" {
                queued.push_back(Bytes::from(closedLine(&sessionId)));
                done = true;
            } else {
                queued.push_back(Bytes::from(format!(
                    "{}\n",
                    json!({ "type": "state", "session": initialState })
                )));
                if let Some(frame) = subscription.frames.borrow_and_update().clone()
                    && frame.tabId == currentTabId
                {
                    queued.push_back(Bytes::from(frameLine(&frame)));
                }
            }
            let start = tokio::time::Instant::now() + Duration::from_secs(1);
            let mut heartbeat = tokio::time::interval_at(start, Duration::from_secs(1));
            heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            struct StreamState {
                subscription: crate::executors::browser::Subscription,
                sessionId: String,
                currentTabId: String,
                heartbeat: tokio::time::Interval,
                queued: VecDeque<Bytes>,
                done: bool,
            }

            let state = StreamState {
                subscription,
                sessionId,
                currentTabId,
                heartbeat,
                queued,
                done,
            };

            // 客户端断开时 Axum 丢弃流与其中的 `Subscription`，`Drop` 自动减计数、停流并释放键鼠输入。
            let bodyStream = stream::unfold(state, |mut st| async move {
                if let Some(chunk) = st.queued.pop_front() {
                    return Some((Ok::<_, Infallible>(chunk), st));
                }
                if st.done {
                    return None;
                }
                loop {
                    tokio::select! {
                        biased;
                        changed = st.subscription.state.changed() => {
                            match changed {
                                Ok(()) => {
                                    let next = st.subscription.state.borrow_and_update().clone();
                                    if next.status == "closed" {
                                        st.done = true;
                                        return Some((Ok(Bytes::from(closedLine(&st.sessionId))), st));
                                    }
                                    st.currentTabId = next.tabId.clone();
                                    let line = format!("{}\n", json!({ "type": "state", "session": next }));
                                    return Some((Ok(Bytes::from(line)), st));
                                }
                                Err(_) => {
                                    st.done = true;
                                    return Some((Ok(Bytes::from(closedLine(&st.sessionId))), st));
                                }
                            }
                        }
                        changed = st.subscription.frames.changed() => {
                            match changed {
                                Ok(()) => {
                                    let frame = st.subscription.frames.borrow_and_update().clone();
                                    if let Some(f) = frame
                                        && f.tabId == st.currentTabId
                                    {
                                        return Some((Ok(Bytes::from(frameLine(&f))), st));
                                    }
                                }
                                Err(_) => {
                                    st.done = true;
                                    return Some((Ok(Bytes::from(closedLine(&st.sessionId))), st));
                                }
                            }
                        }
                        _ = st.heartbeat.tick() => {
                            return Some((Ok(Bytes::from_static(b"\n")), st));
                        }
                    }
                }
            });

            let mut resp = Response::new(Body::from_stream(bodyStream));
            *resp.status_mut() = StatusCode::OK;
            let headers = resp.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
            );
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-store, no-transform"),
            );
            headers.insert(
                HeaderName::from_static("x-accel-buffering"),
                HeaderValue::from_static("no"),
            );
            Ok(Out::Raw(resp))
        }
        Op::Input => {
            let payload = readInput(parts, body).await?;
            strictObject(
                &payload,
                &["directory", "toolSessionId", "sessionId", "tabId", "input"],
            )?;
            let scope = parseScope(&payload)?;
            let sessionId = parseRequiredUuid(&payload, "sessionId")?.to_string();
            let tabId = parseTabId(&payload)?;
            let rawInput = payload
                .get("input")
                .ok_or_else(|| invalidField("input"))?;
            let validatedInput = validateBrowserInput(rawInput)?;
            let bridge = requireBridge(control)?;
            let viewer = resolveViewer(
                control,
                dispatch,
                &bridge,
                caller,
                parts,
                scope,
                &sessionId,
            )
            .await?;
            let state = bridge
                .input(&viewer, &sessionId, &tabId, validatedInput)
                .await
                .map_err(hostFail)?;
            let value = serde_json::to_value(state).map_err(|_| unavailable())?;
            Ok(Out::Data(value))
        }
        Op::Handback => {
            let payload = readInput(parts, body).await?;
            strictObject(&payload, &["directory", "toolSessionId", "sessionId"])?;
            let scope = parseScope(&payload)?;
            let sessionId = parseRequiredUuid(&payload, "sessionId")?.to_string();
            let bridge = requireBridge(control)?;
            let viewer = resolveViewer(
                control,
                dispatch,
                &bridge,
                caller,
                parts,
                scope,
                &sessionId,
            )
            .await?;
            let state = bridge
                .handback(&viewer, &sessionId)
                .await
                .map_err(hostFail)?;
            let value = serde_json::to_value(state).map_err(|_| unavailable())?;
            Ok(Out::Data(value))
        }
    }
}

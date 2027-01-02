//! 7 条媒体生成与任务管理路由：
//! - `GET /api/ai/media/models`
//! - `POST /api/ai/media/price`
//! - `POST /api/ai/media/generate`（支持音乐异步、带 `taskId` 异步、无 `taskId` 20 秒 `\n` 保活同步等待）
//! - `GET /api/ai/media/tasks/list`
//! - `POST /api/ai/media/tasks/status`
//! - `POST /api/ai/media/tasks/recover`
//! - `POST /api/ai/media/tasks/cancel`
use super::super::{
    Caller, Control, Fail, Out,
    files::pairedGuard,
    guard, invalidField, resolveWorkspace, strictObject, text,
};
use crate::{
    dispatch::RequestSource,
    media::{
        musicCatalog::validateMusicInput,
        storage::MediaFailure,
        validation::{isValidUuid, validateMediaGenerationRequest},
    },
    turn::TurnError,
};
use axum::{
    Json,
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use coda_core::oidc::Tenant;
use futures_util::stream;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn mediaFail(err: MediaFailure) -> Fail {
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    if status.is_server_error() || err.upstreamTerminal || err.upstreamAuth {
        tracing::warn!(
            status = err.status,
            code = err.code.as_deref().unwrap_or("-"),
            upstreamTerminal = err.upstreamTerminal,
            upstreamAuth = err.upstreamAuth,
            "媒体生成失败：{}",
            err.message
        );
    }
    let message = if status.is_server_error() && err.message.is_empty() {
        "服务暂时不可用，请稍后再试".to_owned()
    } else {
        err.message
    };
    TurnError {
        status,
        message,
        code: err.code,
    }
    .into()
}

fn taskNotCreatedResponse(err: &MediaFailure, expectedId: &str) -> Option<Response> {
    let evidenceId = err.taskNotCreated.as_deref()?;
    if evidenceId != expectedId {
        return None;
    }
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::BAD_REQUEST);
    let mut resp = (
        status,
        Json(json!({
            "code": status.as_u16(),
            "data": { "requestId": evidenceId, "taskNotCreated": true },
            "message": err.clientMessage(),
        })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Some(resp)
}

fn parseTenantOpt(input: &Map<String, Value>) -> Result<Option<Tenant>, Fail> {
    match input.get("siteId") {
        None => Ok(None),
        Some(Value::String(s)) => match s.as_str() {
            "coda" => Ok(Some(Tenant::Coda)),
            "siteA" => Ok(Some(Tenant::SiteA)),
            "siteB" => Ok(Some(Tenant::SiteB)),
            _ => Err(invalidField("siteId")),
        },
        Some(_) => Err(invalidField("siteId")),
    }
}

fn parseUuidList(input: &Map<String, Value>, key: &str) -> Result<Vec<String>, Fail> {
    let arr = input
        .get(key)
        .and_then(Value::as_array)
        .filter(|a| (1..=100).contains(&a.len()))
        .ok_or_else(|| invalidField(key))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .filter(|s| isValidUuid(s))
            .ok_or_else(|| invalidField(key))?;
        out.push(s.to_owned());
    }
    Ok(out)
}

fn allowCustomModels(caller: &Caller) -> bool {
    !matches!(caller.source, RequestSource::Relay(_))
}

async fn checkPairedMedia(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<(), Fail> {
    if !matches!(caller.source, RequestSource::Paired(_)) {
        return Ok(());
    }
    let bots = control.bots.clone();
    let data = control.data.clone();
    let caller = caller.clone();
    let input = input.clone();
    tokio::task::spawn_blocking(move || {
        pairedGuard::checkAiOrMedia(&bots, &data, &caller, &input, true)
    })
    .await
    .map_err(|_| super::super::unavailable())?
}

fn resolveDir(control: &Control, caller: &Caller, raw: &str) -> Result<PathBuf, Fail> {
    guard::appRequest(caller)?;
    super::super::workspace::avatarDirectoryGuard(&control.bots, caller, raw)?;
    Ok(resolveWorkspace(&control.data, &control.bots, caller, raw)?)
}

pub(super) async fn handleModels(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::localClient(caller)?;
    strictObject(input, &["siteId"])?;
    let isLocal = matches!(caller.source, RequestSource::Local);
    let siteId = if isLocal { parseTenantOpt(input)? } else { None };
    let (models, pending) = control.media.pageMediaModels(siteId, allowCustomModels(caller)).await;
    let mut response = Json(json!({ "code": 200, "data": models, "message": "成功" })).into_response();
    if pending {
        // 与文本目录相同：页面看到后稍后再取一次。
        response.headers_mut().insert("x-coda-linked-models", HeaderValue::from_static("pending"));
    }
    Ok(Out::Raw(response))
}

pub(super) async fn handlePrice(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    let directory = match input.get("directory") {
        None => None,
        Some(_) => Some(text(input, "directory", 1, 4096)?),
    };
    let siteId = parseTenantOpt(input)?;
    let mediaType = match input.get("mediaType").and_then(Value::as_str) {
        Some(m @ ("image" | "video" | "audio")) => m,
        _ => return Err(invalidField("mediaType")),
    };
    let mut rest = input.clone();
    rest.remove("directory");
    rest.remove("siteId");
    rest.remove("mediaType");
    let validated = validateMediaGenerationRequest(mediaType, &rest, true, true)
        .map_err(|msg| TurnError::bad(&msg))?;
    let resolvedDir = directory
        .map(|d| resolveDir(control, caller, d))
        .transpose()?;
    let price = control
        .media
        .estimatePrice(
            resolvedDir.as_deref(),
            siteId,
            mediaType,
            &validated,
            allowCustomModels(caller),
        )
        .await;
    Ok(Out::Data(price))
}

pub(super) async fn handleGenerate(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    control.media.backgroundActivity().check()?;
    checkPairedMedia(control, caller, input).await?;
    let directoryRaw = text(input, "directory", 1, 4096)?;
    let mediaType = match input.get("mediaType").and_then(Value::as_str) {
        Some(m @ ("image" | "video" | "audio")) => m,
        _ => return Err(invalidField("mediaType")),
    };
    let taskId = match input.get("taskId") {
        None => None,
        Some(Value::String(s)) if isValidUuid(s) => Some(s.clone()),
        Some(_) => return Err(invalidField("taskId")),
    };
    let mut rest = input.clone();
    rest.remove("directory");
    rest.remove("mediaType");
    rest.remove("taskId");

    let allowCustom = allowCustomModels(caller);

    // 音乐异步任务提交分支
    if rest.get("kind").and_then(Value::as_str) == Some("music") {
        strictObject(&rest, &["kind", "input", "requestId"])?;
        let reqId = rest
            .get("requestId")
            .and_then(Value::as_str)
            .filter(|s| isValidUuid(s))
            .ok_or_else(|| invalidField("requestId"))?
            .to_owned();
        let musicInput = rest
            .get("input")
            .cloned()
            .ok_or_else(|| invalidField("input"))?;
        validateMusicInput(&musicInput).map_err(|msg| TurnError::bad(&msg))?;
        if mediaType != "audio" || taskId.as_deref() != Some(reqId.as_str()) {
            return Err(TurnError::bad("音乐任务标识或媒体类型不匹配").into());
        }
        let cwd = resolveDir(control, caller, directoryRaw)?;
        let cancel = CancellationToken::new();
        let _drop = cancel.clone().drop_guard();
        let submitted = tokio::time::timeout(
            Duration::from_secs(30),
            control
                .media
                .submitMusic(&cwd, &reqId, musicInput, allowCustom, &cancel),
        )
        .await;
        return match submitted {
            Ok(Ok(data)) => Ok(Out::Data(data)),
            Ok(Err(err)) => {
                if let Some(resp) = taskNotCreatedResponse(&err, &reqId) {
                    Ok(Out::Raw(resp))
                } else {
                    Err(mediaFail(err))
                }
            }
            Err(_) => {
                cancel.cancel();
                Err(TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "服务暂时不可用，请稍后再试").into())
            }
        };
    }

    let validated = validateMediaGenerationRequest(mediaType, &rest, false, true)
        .map_err(|msg| TurnError::bad(&msg))?;
    let cwd = resolveDir(control, caller, directoryRaw)?;

    // 异步提交（带 taskId）
    if let Some(tid) = taskId {
        let cancel = CancellationToken::new();
        let _drop = cancel.clone().drop_guard();
        return match control
            .media
            .submitMedia(&cwd, &tid, mediaType, validated, allowCustom, &cancel)
            .await
        {
            Ok(_) => Ok(Out::Data(json!({ "taskId": tid }))),
            Err(err) => {
                if let Some(resp) = taskNotCreatedResponse(&err, &tid) {
                    Ok(Out::Raw(resp))
                } else {
                    Err(mediaFail(err))
                }
            }
        };
    }

    // 同步等待（不带 taskId）：每 20 秒发 `\n` 保活并保留 JSON 契约，客户端断开即取消上游任务。
    let engine = Arc::clone(&control.media);
    let mediaTypeOwned = mediaType.to_owned();
    let syncTaskId = uuid::Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    let streamCancel = cancel.clone();
    tokio::spawn(async move {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        heartbeat.tick().await;
        let genFut = engine.generateMedia(
            &cwd,
            &mediaTypeOwned,
            validated,
            Some(syncTaskId.clone()),
            allowCustom,
            &streamCancel,
        );
        tokio::pin!(genFut);
        loop {
            tokio::select! {
                biased;
                _ = streamCancel.cancelled() => {
                    let _ = engine.cancelMedia(&cwd, std::slice::from_ref(&syncTaskId)).await;
                    break;
                }
                res = &mut genFut => {
                    let payload = match res {
                        Ok(files) => json!({ "code": 200, "data": files, "message": "成功" }),
                        Err(err) => json!({ "code": err.status, "data": null, "message": err.clientMessage() }),
                    };
                    if let Ok(bytes) = serde_json::to_vec(&payload) {
                        let _ = tx.send(Ok(Bytes::from(bytes))).await;
                    }
                    break;
                }
                _ = heartbeat.tick() => {
                    if tx.send(Ok(Bytes::from_static(b"\n"))).await.is_err() {
                        streamCancel.cancel();
                        let _ = engine.cancelMedia(&cwd, std::slice::from_ref(&syncTaskId)).await;
                        break;
                    }
                }
            }
        }
    });

    // DropGuard 挂在响应体流上：一旦客户端断开、Hyper 丢弃 Body，立即触发 CancellationToken::cancel()！
    let dropGuard = Arc::new(cancel.drop_guard());
    let bodyStream = stream::unfold((rx, dropGuard), |(mut rx, guard)| async move {
        rx.recv().await.map(|item| (item, (rx, guard)))
    });
    let mut resp = Response::new(Body::from_stream(bodyStream));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(Out::Raw(resp))
}

pub(super) async fn handleTasksList(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    strictObject(input, &["directory", "limit", "offset"])?;
    let directory = text(input, "directory", 1, 4096)?;
    let parseInt = |key: &str, default: usize, min: usize, max: usize| -> Result<usize, Fail> {
        match input.get(key) {
            None => Ok(default),
            Some(Value::String(s)) => s
                .parse::<usize>()
                .ok()
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(|| invalidField(key)),
            Some(Value::Number(n)) => n
                .as_u64()
                .map(|v| v as usize)
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(|| invalidField(key)),
            Some(_) => Err(invalidField(key)),
        }
    };
    let limit = parseInt("limit", 20, 1, 100)?;
    let offset = parseInt("offset", 0, 0, 100_000)?;
    let cwd = resolveDir(control, caller, directory)?;
    let list = control
        .media
        .listTasks(&cwd, limit, offset)
        .await
        .map_err(mediaFail)?;
    Ok(Out::Data(Value::Array(list)))
}

pub(super) async fn handleTasksStatus(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    control.media.backgroundActivity().check()?;
    let directory = text(input, "directory", 1, 4096)?;
    let taskIds = parseUuidList(input, "taskIds")?;
    let isMusic = match input.get("kind") {
        None => false,
        Some(Value::String(s)) if s == "music" => true,
        Some(_) => return Err(invalidField("kind")),
    };
    let cwd = resolveDir(control, caller, directory)?;
    let statuses = if isMusic {
        control
            .media
            .statusMusic(&cwd, &taskIds)
            .await
            .map_err(mediaFail)?
    } else {
        control
            .media
            .statusMedia(&cwd, &taskIds, allowCustomModels(caller))
            .await
            .map_err(mediaFail)?
    };
    Ok(Out::Data(Value::Array(statuses)))
}

pub(super) async fn handleTasksRecover(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    control.media.backgroundActivity().check()?;
    strictObject(input, &["directory", "taskId"])?;
    let directory = text(input, "directory", 1, 4096)?;
    let taskId = input
        .get("taskId")
        .and_then(Value::as_str)
        .filter(|s| isValidUuid(s))
        .ok_or_else(|| invalidField("taskId"))?;
    let cwd = resolveDir(control, caller, directory)?;
    let data = control
        .media
        .recoverMusic(&cwd, taskId, allowCustomModels(caller))
        .await
        .map_err(mediaFail)?;
    Ok(Out::Data(data))
}

pub(super) async fn handleTasksCancel(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    guard::appRequest(caller)?;
    let directory = text(input, "directory", 1, 4096)?;
    let taskIds = parseUuidList(input, "taskIds")?;
    let cwd = resolveDir(control, caller, directory)?;
    control
        .media
        .cancelMedia(&cwd, &taskIds)
        .await
        .map_err(mediaFail)?;
    Ok(Out::Data(Value::Null))
}

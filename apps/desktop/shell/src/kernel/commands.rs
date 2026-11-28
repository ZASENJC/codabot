use super::{
    Bridge, Failure, ResponseResult, Running,
    callbacks::{Action, Answer, ModelOverride, result},
    invalid, unavailable,
};
use axum::{
    Json,
    body::Body,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_contracts::{
    CompactSession, KernelEvent, KernelModel, KernelToolResult, RunOptions, ToolDescriptor,
};
use coda_kernel::transport::DesktopModelGrant;
use futures_util::stream;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{convert::Infallible, num::NonZeroU16, sync::Arc};
use tokio::sync::mpsc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Run {
    handle: String,
    options: RunOptions,
    tools: Vec<ToolDescriptor>,
    route: DesktopModelGrant,
}

pub(super) async fn run(
    State(state): State<Bridge>,
    Json(input): Json<Run>,
) -> ResponseResult<Response> {
    let session = state.session(&input.handle)?;
    let model = state
        .proxy
        .bind(input.route, &session.workspace)
        .await
        .map_err(|error| {
            let (status, code) = coda_kernel::transport::preflightFailure(&error);
            Failure(status, code)
        })?;
    let (tx, rx) = mpsc::channel(64);
    let id = input.options.run_id.to_string();
    let action = Arc::new(
        Action::new(
            Some(id.clone()),
            Arc::new(model),
            input.tools,
            Some(tx.clone()),
        )
        .map_err(|_| invalid())?,
    );
    let session = state.activate(&input.handle, action.clone())?;
    let guard = Running {
        session: session.clone(),
        finished: action.finished.clone(),
    };
    let (mut events, turnInput) = session.kernel.run(
        &session.id,
        input.options,
        NonZeroU16::new(64).expect("positive request limit"),
    )?;
    *session.input.lock() = Some((id.clone(), turnInput));
    action.started.cancel();
    tokio::spawn(async move {
        let mut guard = Some(guard);
        let forward = async {
            while let Some(event) = events.recv().await {
                let done = matches!(
                    event,
                    coda_kernel::RunFrame::Event(KernelEvent::Done { .. })
                );
                if done {
                    drop(guard.take());
                }
                // A send can lose the reader between the two select polls.
                if tx.send(json!(event)).await.is_err() {
                    return false;
                }
                if done {
                    break;
                }
            }
            true
        };
        let delivered = tokio::select! {
            biased;
            _ = action.disconnected() => false,
            delivered = forward => delivered,
        };
        if !delivered {
            // Keep the session and callback registration alive through the engine's final append.
            session.kernel.abort(&session.id, &id).await;
        }
    });
    let body = Body::from_stream(stream::unfold(rx, |mut rx| async move {
        rx.recv()
            .await
            .map(|line| (Ok::<_, Infallible>(format!("{line}\n")), rx))
    }));
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Reply {
    handle: String,
    session_id: String,
    run_id: String,
    request_id: String,
    approved: Option<bool>,
    decision: Option<Decision>,
    #[serde(default, deserialize_with = "presentOverrides")]
    overrides: Option<Vec<ModelOverride>>,
    result: Option<KernelToolResult>,
    partial: Option<KernelToolResult>,
    error: Option<bool>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Decision {
    Continue,
    Compact {
        instructions: String,
        #[serde(rename = "tokensBefore")]
        tokens_before: u64,
    },
}
// 缺少字段表示旧协议；显式的 null 不是合法覆盖列表。
fn presentOverrides<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Vec<ModelOverride>>, D::Error> {
    Vec::deserialize(input).map(Some)
}

pub(super) async fn reply(
    State(state): State<Bridge>,
    Json(input): Json<Reply>,
) -> ResponseResult<Json<Value>> {
    let session = state.session(&input.handle)?;
    if session.id != input.session_id {
        return Err(invalid());
    }
    let action = session
        .host
        .action(Some(&input.run_id))
        .map_err(|_| Failure(StatusCode::CONFLICT, "STALE_RUN"))?;
    let answer = match (
        input.decision,
        input.approved,
        input.overrides,
        input.result,
        input.partial,
        input.error,
    ) {
        (None, Some(true), Some(overrides), None, None, None) => Answer::ModelOverrides(overrides),
        (None, Some(value), None, None, None, None) => Answer::Approved(value),
        (None, None, None, Some(value), None, None) => {
            Answer::Result(result(value).map_err(|_| invalid())?)
        }
        (None, None, None, None, Some(value), None) => {
            Answer::Partial(result(value).map_err(|_| invalid())?)
        }
        (None, None, None, None, None, Some(true)) => Answer::Error,
        (Some(Decision::Continue), None, None, None, None, None) => {
            Answer::Decision(coda_kernel::embedded::CompactionDecision::Continue)
        }
        (
            Some(Decision::Compact {
                instructions,
                tokens_before,
            }),
            None,
            None,
            None,
            None,
            None,
        ) if tokens_before <= 9_007_199_254_740_991 && instructions.len() <= 64 * 1024 => {
            Answer::Decision(coda_kernel::embedded::CompactionDecision::Compact {
                instructions,
                tokens_before,
            })
        }
        _ => return Err(invalid()),
    };
    action
        .reply(&input.request_id, answer)
        .await
        .map_err(|_| Failure(StatusCode::CONFLICT, "STALE_CALLBACK"))?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Abort {
    handle: String,
    session_id: String,
    run_id: Option<String>,
}
pub(super) async fn abort(
    State(state): State<Bridge>,
    Json(input): Json<Abort>,
) -> ResponseResult<Json<Value>> {
    let session = state.session(&input.handle)?;
    if session.id != input.session_id {
        return Err(invalid());
    }
    // An abort may arrive while the run is still awaiting the asynchronous route grant.
    *session.pendingAbort.lock() = Some(input.run_id.clone());
    if let Ok(action) = session.host.action(input.run_id.as_deref()) {
        if let Some(id) = input.run_id {
            tokio::select! {
                _ = action.started.cancelled() => session.kernel.abort(&session.id,&id).await,
                _ = action.finished.cancelled() => (),
            }
        } else {
            action.stop.cancel();
        }
        action.finished.cancelled().await;
    }
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Compact {
    handle: String,
    tokensBefore: u64,
    model: KernelModel,
    instructions: Option<String>,
    route: DesktopModelGrant,
}
pub(super) async fn compact(
    State(state): State<Bridge>,
    Json(input): Json<Compact>,
) -> ResponseResult<Json<Value>> {
    let session = state.session(&input.handle)?;
    let model = state
        .proxy
        .bind(input.route, &session.workspace)
        .await
        .map_err(|error| {
            let (status, code) = coda_kernel::transport::preflightFailure(&error);
            Failure(status, code)
        })?;
    let action = Arc::new(Action::new(None, Arc::new(model), vec![], None).map_err(|_| invalid())?);
    let session = state.activate(&input.handle, action.clone())?;
    let guard = Running {
        session: session.clone(),
        finished: action.finished.clone(),
    };
    let command = CompactSession {
        session_id: session.id.as_str().try_into().map_err(|_| invalid())?,
        model: input.model,
        instructions: input.instructions,
    };
    // A closed HTTP reader cannot drop the engine's compaction future mid-commit.
    let result = tokio::spawn(async move {
        let _guard = guard;
        session.kernel.compact(command, input.tokensBefore).await
    })
    .await
    .map_err(|_| unavailable())??;
    Ok(Json(json!(result)))
}

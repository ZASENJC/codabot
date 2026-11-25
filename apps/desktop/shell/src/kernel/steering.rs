use super::{Bridge, Failure, ResponseResult, Session, invalid};
use axum::{Json, extract::State, http::StatusCode};
use coda_contracts::ToolDescriptor;
use coda_kernel::embedded::{Content, EnqueueError, SteeringMessage, TurnInput};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Target {
    handle: String,
    session_id: String,
    run_id: String,
}
impl Target {
    fn session(&self, state: &Bridge) -> ResponseResult<Arc<Session>> {
        let session = state.session(&self.handle)?;
        if session.id != self.session_id {
            return Err(invalid());
        }
        Ok(session)
    }
    fn input(&self, session: &Session) -> ResponseResult<TurnInput> {
        session
            .input
            .lock()
            .as_ref()
            .filter(|(id, _)| id == &self.run_id)
            .map(|(_, input)| input.clone())
            .ok_or(Failure(StatusCode::CONFLICT, "STALE_RUN"))
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Enqueue {
    target: Target,
    message: SteeringMessage,
}
pub(super) async fn enqueue(
    State(state): State<Bridge>,
    Json(command): Json<Enqueue>,
) -> ResponseResult<Json<Value>> {
    let session = command.target.session(&state)?;
    let input = command.target.input(&session)?;
    let content = match &command.message {
        SteeringMessage::User { content } => content,
        SteeringMessage::Custom(m)
            if !m.custom_type.is_empty() && m.custom_type.encode_utf16().count() <= 1024 =>
        {
            &m.content
        }
        _ => return Err(invalid()),
    };
    if !matches!(content.as_slice(), [Content::Text { .. }]) {
        return Err(invalid());
    }
    input.enqueue(command.message).map_err(|err| match err {
        EnqueueError::Full(_) => Failure(StatusCode::TOO_MANY_REQUESTS, "STEERING_FULL"),
        EnqueueError::Closed(_) => Failure(StatusCode::CONFLICT, "STEERING_CLOSED"),
    })?;
    Ok(Json(json!({})))
}
pub(super) async fn pending(
    State(state): State<Bridge>,
    Json(target): Json<Target>,
) -> ResponseResult<Json<Value>> {
    let session = target.session(&state)?;
    Ok(Json(json!({"messages":target.input(&session)?.pending()})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Clear {
    target: Target,
    finished: bool,
}
pub(super) async fn clear(
    State(state): State<Bridge>,
    Json(command): Json<Clear>,
) -> ResponseResult<Json<Value>> {
    let session = command.target.session(&state)?;
    let input = command.target.input(&session)?;
    let messages = if command.finished {
        let mut messages = if let Some(batch) = input.take_unconfirmed().await {
            session.kernel.reconcileInput(&session.id, batch)?
        } else {
            Vec::new()
        };
        messages.extend(input.take_remaining().await);
        messages
    } else {
        input.clear_queue()
    };
    Ok(Json(json!({"messages":messages})))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetTools {
    target: Target,
    tools: Vec<ToolDescriptor>,
}
pub(super) async fn setTools(
    State(state): State<Bridge>,
    Json(command): Json<SetTools>,
) -> ResponseResult<Json<Value>> {
    let session = command.target.session(&state)?;
    let action = session
        .host
        .action(Some(&command.target.run_id))
        .map_err(|_| Failure(StatusCode::CONFLICT, "STALE_RUN"))?;
    action.updateTools(command.tools).map_err(|_| invalid())?;
    Ok(Json(json!({})))
}

//! Loopback-only control plane (`/_control/fs/queue/*`) exposing the unified `WriteQueue`
//! to the trusted Bun sidecar, authenticated by the per-launch 256-bit `x-coda-vault-proxy-token`.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::storage::{LockKind, PathKey, StorageError, WriteQueue};
use axum::{
    Router,
    body::to_bytes,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;
use serde_json::json;
use std::{path::Path, sync::Arc, time::Duration};

const proxyTokenHeader: &str = "x-coda-vault-proxy-token";
const maxBodyBytes: usize = 64 * 1024;
const maxPathsPerRequest: usize = 64;
const maxPathUtf16: usize = 4096;
const maxTimeoutMs: u64 = 30_000;
const maxIdLen: usize = 128;

#[derive(Clone)]
struct StorageProxyState {
    ownerId: Arc<str>,
    proxyToken: Arc<str>,
}

/// Build the `/_control/fs/queue/*` Axum router backed by `WriteQueue::global()`.
/// Callers should invoke `WriteQueue::global().releaseOwner(&ownerId)` when the owner shuts down.
pub fn router(ownerId: String, proxyToken: String) -> Router {
    let state = StorageProxyState {
        ownerId: ownerId.into(),
        proxyToken: proxyToken.into(),
    };
    Router::new()
        .route("/_control/fs/queue/acquire", post(handleAcquire))
        .route("/_control/fs/queue/renew", post(handleRenew))
        .route("/_control/fs/queue/release", post(handleRelease))
        .route(
            "/_control/fs/queue/checkAncestors",
            post(handleCheckAncestors),
        )
        .layer(DefaultBodyLimit::max(maxBodyBytes))
        .with_state(state)
}

fn tokenMatches(expected: &str, candidate: &str) -> bool {
    let a = expected.as_bytes();
    let b = candidate.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn verifyControlAuth(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(proxyTokenHeader)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| tokenMatches(expected, v))
}

fn jsonResponse(status: StatusCode, value: serde_json::Value) -> Response {
    let body = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

fn errorJson(status: StatusCode, code: &str, message: &str) -> Response {
    jsonResponse(status, json!({ "code": code, "message": message }))
}

fn invalidRequest(message: &str) -> Response {
    errorJson(StatusCode::BAD_REQUEST, "INVALID_REQUEST", message)
}

fn unauthorized() -> Response {
    errorJson(
        StatusCode::UNAUTHORIZED,
        "UNAUTHORIZED",
        "Invalid proxy token",
    )
}

fn isValidTokenId(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= maxIdLen
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn validatePaths(rawPaths: &[String]) -> Result<Vec<PathKey>, &'static str> {
    if rawPaths.is_empty() || rawPaths.len() > maxPathsPerRequest {
        return Err("paths must contain 1..=64 entries");
    }
    let mut keys = Vec::with_capacity(rawPaths.len());
    for raw in rawPaths {
        if raw.is_empty() || raw.contains('\0') || raw.encode_utf16().count() > maxPathUtf16 {
            return Err("path is invalid or exceeds length limit");
        }
        let path = Path::new(raw);
        if !path.is_absolute() {
            return Err("path must be absolute");
        }
        let key = PathKey::resolve(path).map_err(|_| "path could not be resolved safely")?;
        keys.push(key);
    }
    Ok(keys)
}

async fn readJsonBody<T: for<'de> Deserialize<'de>>(req: Request) -> Result<T, &'static str> {
    let bytes = to_bytes(req.into_body(), maxBodyBytes)
        .await
        .map_err(|_| "request body too large or unreadable")?;
    serde_json::from_slice(&bytes).map_err(|_| "invalid JSON body")
}

fn mapStorageError(err: StorageError) -> Response {
    match err {
        StorageError::Busy => errorJson(StatusCode::CONFLICT, "EBUSY", "Target path is busy"),
        StorageError::TooManyLocks => errorJson(
            StatusCode::TOO_MANY_REQUESTS,
            "TOO_MANY_LOCKS",
            "Active lock ticket limit exceeded",
        ),
        StorageError::Invalid => invalidRequest("Invalid lock parameters"),
        other => {
            let status =
                StatusCode::from_u16(other.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            errorJson(status, other.code(), other.code())
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum WireLockKind {
    Read,
    Write,
}

impl From<WireLockKind> for LockKind {
    fn from(value: WireLockKind) -> Self {
        match value {
            WireLockKind::Read => Self::Read,
            WireLockKind::Write => Self::Write,
        }
    }
}

#[derive(Deserialize)]
struct AcquireInput {
    paths: Vec<String>,
    kind: WireLockKind,
    #[serde(default)]
    nowait: bool,
    scopeId: Option<String>,
    timeoutMs: Option<u64>,
}

async fn handleAcquire(State(state): State<StorageProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorized();
    }
    let input: AcquireInput = match readJsonBody(req).await {
        Ok(v) => v,
        Err(msg) => return invalidRequest(msg),
    };
    let keys = match validatePaths(&input.paths) {
        Ok(k) => k,
        Err(msg) => return invalidRequest(msg),
    };
    if let Some(ref sid) = input.scopeId
        && !isValidTokenId(sid)
    {
        return invalidRequest("scopeId must be 1..=128 ASCII alphanumeric, '_' or '-'");
    }
    let timeoutMs = match input.timeoutMs {
        Some(ms) if ms > maxTimeoutMs => {
            return invalidRequest("timeoutMs must be <= 30000");
        }
        Some(ms) => ms,
        None => maxTimeoutMs,
    };

    match WriteQueue::global()
        .acquireTicket(
            &state.ownerId,
            &keys,
            input.kind.into(),
            input.nowait,
            input.scopeId,
            Some(Duration::from_millis(timeoutMs)),
        )
        .await
    {
        Ok(info) => jsonResponse(
            StatusCode::OK,
            json!({
                "ticketId": info.ticketId,
                "scopeId": info.scopeId,
                "ttlMs": info.ttlMs,
            }),
        ),
        Err(err) => mapStorageError(err),
    }
}

#[derive(Deserialize)]
struct TicketInput {
    ticketId: String,
}

async fn handleRenew(State(state): State<StorageProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorized();
    }
    let input: TicketInput = match readJsonBody(req).await {
        Ok(v) => v,
        Err(msg) => return invalidRequest(msg),
    };
    if !isValidTokenId(&input.ticketId) {
        return invalidRequest("ticketId must be 1..=128 ASCII alphanumeric, '_' or '-'");
    }
    match WriteQueue::global().renewTicket(&state.ownerId, &input.ticketId) {
        Ok(ttlMs) => jsonResponse(StatusCode::OK, json!({ "ttlMs": ttlMs })),
        Err(StorageError::NotFound) => errorJson(
            StatusCode::NOT_FOUND,
            "TICKET_NOT_FOUND",
            "Lock ticket not found or expired",
        ),
        Err(err) => mapStorageError(err),
    }
}

async fn handleRelease(State(state): State<StorageProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorized();
    }
    let input: TicketInput = match readJsonBody(req).await {
        Ok(v) => v,
        Err(msg) => return invalidRequest(msg),
    };
    if !isValidTokenId(&input.ticketId) {
        return invalidRequest("ticketId must be 1..=128 ASCII alphanumeric, '_' or '-'");
    }
    let released = WriteQueue::global().releaseTicket(&state.ownerId, &input.ticketId);
    jsonResponse(StatusCode::OK, json!({ "released": released }))
}

#[derive(Deserialize)]
struct CheckAncestorsInput {
    paths: Vec<String>,
    scopeId: Option<String>,
}

async fn handleCheckAncestors(State(state): State<StorageProxyState>, req: Request) -> Response {
    if !verifyControlAuth(req.headers(), &state.proxyToken) {
        return unauthorized();
    }
    let input: CheckAncestorsInput = match readJsonBody(req).await {
        Ok(v) => v,
        Err(msg) => return invalidRequest(msg),
    };
    let keys = match validatePaths(&input.paths) {
        Ok(k) => k,
        Err(msg) => return invalidRequest(msg),
    };
    if let Some(ref sid) = input.scopeId
        && !isValidTokenId(sid)
    {
        return invalidRequest("scopeId must be 1..=128 ASCII alphanumeric, '_' or '-'");
    }
    match WriteQueue::global().assertAncestorsIdle(&keys, input.scopeId.as_deref()) {
        Ok(()) => jsonResponse(StatusCode::OK, json!({ "idle": true })),
        Err(err) => mapStorageError(err),
    }
}

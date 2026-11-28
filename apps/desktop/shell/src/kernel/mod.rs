//! Private, per-generation bridge between the desktop sidecar and the embedded kernel.
#![allow(non_snake_case, non_upper_case_globals)]
mod callbacks;
mod commands;
mod steering;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use callbacks::{Action, Host};
use coda_core::lease::Leases;
use coda_kernel::{Kernel, KernelError, embedded::CancellationToken, transport::DesktopModelProxy};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::Arc};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone)]
struct Bridge {
    sessions: Arc<Mutex<Registry>>,
    proxy: DesktopModelProxy,
}
#[derive(Default)]
struct Registry {
    stopped: bool,
    handles: HashMap<String, Arc<Session>>,
}
struct Session {
    id: String,
    workspace: String,
    kernel: Kernel,
    host: Arc<Host>,
    pendingAbort: Mutex<Option<Option<String>>>,
    input: Mutex<Option<(String, coda_kernel::embedded::TurnInput)>>,
}
#[derive(Default, Clone)]
pub struct Generation {
    sessions: Arc<Mutex<Registry>>,
}
impl Generation {
    pub fn router(&self, models: Router, token: Arc<Zeroizing<String>>) -> Router {
        let state = Bridge {
            sessions: self.sessions.clone(),
            proxy: DesktopModelProxy::new(models, token.clone()),
        };
        let api = Router::new()
            .route(
                "/status",
                post(|| async { Json(json!({"available":true,"version":Kernel::version})) }),
            )
            .route(
                "/open",
                post(open).layer(DefaultBodyLimit::max(160 * 1024 * 1024)),
            )
            .route("/run", post(commands::run))
            .route("/reply", post(commands::reply))
            .route("/enqueue", post(steering::enqueue))
            .route("/pending", post(steering::pending))
            .route("/clearQueue", post(steering::clear))
            .route("/setTools", post(steering::setTools))
            .route("/abort", post(commands::abort))
            .route("/compact", post(commands::compact))
            .route("/snapshot", post(snapshot))
            .route("/close", post(close))
            .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
            .layer(middleware::from_fn_with_state(token, authorize))
            .with_state(state);
        Router::new().nest("/_control/kernel", api)
    }
    pub async fn drain(&self) {
        let finished: Vec<_> = {
            let mut registry = self.sessions.lock();
            registry.stopped = true;
            registry
                .handles
                .values()
                .filter_map(|session| {
                    let active = session.host.active.lock();
                    let action = active.as_ref()?;
                    action.stop.cancel();
                    Some(action.finished.clone())
                })
                .collect()
        };
        futures_util::future::join_all(
            finished.into_iter().map(CancellationToken::cancelled_owned),
        )
        .await;
    }
    #[cfg(unix)]
    pub fn resume(&self) {
        self.sessions.lock().stopped = false;
    }
    pub async fn shutdown(&self) {
        self.drain().await;
        self.sessions.lock().handles.clear();
    }
}

pub(crate) async fn authorize(
    State(token): State<Arc<Zeroizing<String>>>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    if !headers
        .get("x-coda-vault-proxy-token")
        .is_some_and(|v| bool::from(token.as_bytes().ct_eq(v.as_bytes())))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

struct Failure(StatusCode, &'static str);
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"code":self.1}))).into_response()
    }
}
impl From<KernelError> for Failure {
    fn from(err: KernelError) -> Self {
        let status = match err.0 {
            "SESSION_BUSY"
            | "SESSION_ID_COLLISION"
            | "ESTALE"
            | "leaseLost"
            | "leaseHeld"
            | "EBUSY" => StatusCode::CONFLICT,
            "WORKSPACE_DENIED" | "EACCES" => StatusCode::FORBIDDEN,
            "SESSION_WRITE" | "SESSION_READ" | "EIO" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::BAD_REQUEST,
        };
        Self(status, err.0)
    }
}
impl From<coda_core::storage::StorageError> for Failure {
    fn from(err: coda_core::storage::StorageError) -> Self {
        Self(
            StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
            err.code(),
        )
    }
}
fn invalid() -> Failure {
    Failure(StatusCode::BAD_REQUEST, "INVALID_KERNEL_REQUEST")
}
fn busy() -> Failure {
    Failure(StatusCode::CONFLICT, "SESSION_BUSY")
}
fn unavailable() -> Failure {
    Failure(StatusCode::SERVICE_UNAVAILABLE, "KERNEL_UNAVAILABLE")
}
type ResponseResult<T> = Result<T, Failure>;
impl Bridge {
    fn session(&self, handle: &str) -> ResponseResult<Arc<Session>> {
        self.sessions
            .lock()
            .handles
            .get(handle)
            .cloned()
            .ok_or(Failure(StatusCode::NOT_FOUND, "UNKNOWN_HANDLE"))
    }
    fn activate(&self, handle: &str, action: Arc<Action>) -> ResponseResult<Arc<Session>> {
        let registry = self.sessions.lock();
        if registry.stopped {
            return Err(unavailable());
        }
        let session = registry
            .handles
            .get(handle)
            .ok_or(Failure(StatusCode::NOT_FOUND, "UNKNOWN_HANDLE"))?;
        let mut active = session.host.active.lock();
        if active.is_some() {
            return Err(busy());
        }
        if session.pendingAbort.lock().as_ref() == Some(&action.id) {
            return Err(Failure(StatusCode::CONFLICT, "RUN_ABORTED"));
        }
        *active = Some(action);
        Ok(session.clone())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Open {
    session_id: String,
    workspace: String,
    directory: String,
    storage: coda_contracts::CreateSessionStorage,
    file: Option<String>,
    leaf_id: Option<String>,
    #[serde(default)]
    root: bool,
    client_id: Option<String>,
    scope_id: Option<String>,
    jsonl: Option<String>,
}
async fn open(State(state): State<Bridge>, Json(input): Json<Open>) -> ResponseResult<Json<Value>> {
    let session = tokio::task::spawn_blocking(move || openSession(input))
        .await
        .map_err(|_| unavailable())??;
    let mut registry = state.sessions.lock();
    if registry.stopped {
        return Err(unavailable());
    }
    if registry
        .handles
        .values()
        .any(|s| s.id == session.id && s.workspace == session.workspace)
    {
        return Err(busy());
    }
    let handle = Uuid::new_v4().to_string();
    let reply = json!({"handle":handle,"sessionId":session.id});
    registry.handles.insert(handle, Arc::new(session));
    Ok(Json(reply))
}
fn openSession(input: Open) -> ResponseResult<Session> {
    use coda_contracts::{CreateSession, CreateSessionStorage as Storage, ResumeSession};
    let path = Path::new(&input.workspace);
    let memory = matches!(input.storage, Storage::Memory);
    if !path.is_absolute()
        || (!memory
            && input.directory != ".agent/sessions"
            && !input.directory.starts_with(".agent/sessions/"))
        || (memory && input.file.is_some())
    {
        return Err(invalid());
    }
    if input.root && input.leaf_id.is_some() {
        return Err(invalid());
    }
    let id = input.session_id;
    let unclaimed = Uuid::new_v4().to_string();
    let lease = Leases::open(path, input.client_id.as_deref().unwrap_or(&unclaimed))?;
    let files = lease.scopeInQueue(
        if memory { "" } else { &input.directory },
        input.scope_id.as_deref(),
    )?;
    let host = Arc::new(Host::new(&input.workspace));
    let kernel = Kernel::new(&input.workspace, files, host.clone(), host.clone())?;
    let handle = match (input.storage, input.file, input.jsonl) {
        (Storage::Memory, None, Some(jsonl)) => {
            kernel.resumeMemory(&input.workspace, &jsonl, input.leaf_id.as_deref())?
        }
        (Storage::Memory, None, None) if input.leaf_id.is_none() => kernel.createSessionWithId(
            CreateSession {
                workspace: input.workspace.as_str().try_into().map_err(|_| invalid())?,
                parent_session: None,
                storage: Storage::Memory,
            },
            &id,
            None,
        )?,
        (Storage::File, Some(file), None) => kernel.resumeSession(ResumeSession {
            workspace: input.workspace.as_str().try_into().map_err(|_| invalid())?,
            file: file.as_str().try_into().map_err(|_| invalid())?,
            leaf_id: input
                .leaf_id
                .as_deref()
                .map(TryInto::try_into)
                .transpose()
                .map_err(|_| invalid())?,
        })?,
        _ => return Err(invalid()),
    };
    if handle.id.as_str() != id {
        return Err(Failure(StatusCode::CONFLICT, "SESSION_ID_MISMATCH"));
    }
    if input.root {
        kernel.selectRoot(&id)?;
    }
    Ok(Session {
        id,
        workspace: input.workspace,
        pendingAbort: Mutex::default(),
        input: Mutex::default(),
        kernel,
        host,
    })
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Handle {
    handle: String,
}
async fn close(
    State(state): State<Bridge>,
    Json(input): Json<Handle>,
) -> ResponseResult<Json<Value>> {
    let mut registry = state.sessions.lock();
    if let Some(session) = registry.handles.get(&input.handle) {
        if session.host.active.lock().is_some() {
            return Err(busy());
        }
        session.kernel.closeSession(&session.id)?;
        registry.handles.remove(&input.handle);
    }
    Ok(Json(json!({})))
}
async fn snapshot(
    State(state): State<Bridge>,
    Json(input): Json<Handle>,
) -> ResponseResult<Json<Value>> {
    let session = state.session(&input.handle)?;
    let value = tokio::task::spawn_blocking(move || -> Result<Value, KernelError> {
        Ok(match session.kernel.diskRevision(&session.id)? {
            Some(hash) => json!({"sha256":hash}),
            None => json!({"jsonl":session.kernel.memorySnapshot(&session.id)?}),
        })
    })
    .await
    .map_err(|_| unavailable())??;
    Ok(Json(value))
}
struct Running {
    session: Arc<Session>,
    finished: CancellationToken,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.session.host.active.lock().take();
        self.finished.cancel();
    }
}

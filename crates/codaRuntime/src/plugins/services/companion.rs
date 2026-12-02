//! `companionWindow` 服务：桌宠状态存取、127.0.0.1 上的悬浮页服务与窗口开合。
//! 状态目录与悬浮页服务按调用插件实例隔离：`fishPet` 全局实例沿用
//! `<数据根>/toolData/fishPet/.fishPet/state.json`，其他全局插件存
//! `<数据根>/toolData/<pluginId>/.companion/state.json`，账号实例另按实例标识摘要分目录，
//! 窗口只经宿主注入的 `OverlayWindows` 按实例标签管理；悬浮页只监听 127.0.0.1，
//! 核对 Host/Origin 与每代 256-bit 随机令牌（常量时间比对），令牌不进日志、不进 state.json、不进 Bun。
use super::{
    common::{badRequest, failure, storage, unavailable},
    schema::{Shape, int, list, optional, parse, required, text, trimmed},
};
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::Response,
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use bytes::Bytes;
use coda_contracts::HostFailure;
use coda_core::storage::{ScopedFiles, WriteMode};
use coda_host::BoxFuture;
use futures_util::StreamExt;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use parking_lot::{Mutex, RwLock};
use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    convert::Infallible,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{net::TcpListener, sync::broadcast, task::JoinSet};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const overlayHtml: &str = include_str!("overlay.html");
const spriteJson: &str = include_str!("../../../assets/petSprites.json");
const moods: &[&str] = &[
    "idle",
    "thinking",
    "reading",
    "writing",
    "executing",
    "eating",
    "sleeping",
    "excited",
    "confused",
];
const interactions: &[&str] = &["pat", "poke", "bubble", "nap", "wake"];
const maxActionBytes: usize = 4096;
const companionTokenHeader: &str = "x-coda-companion-token";
// ACT: 单个悬浮页实例最多同时保持 8 条 SSE 连接，避免本机异常连接占满广播与内存。
const maxCompanionSseClients: usize = 8;

/// 宿主管理悬浮窗口的接口，由 Tauri 外壳按实例标签隔离管理。
pub trait OverlayWindows: Send + Sync {
    fn open(&self, label: &str, url: &str, title: &str) -> Result<(), String>;
    fn close(&self, label: &str) -> Result<(), String>;
}

/// 悬浮页互动（`feed` / `interact`）回调：交由原生插件实例以独立入站上下文执行并落盘。
pub type CompanionActionHandler = Arc<
    dyn Fn(String, String, Map<String, Value>) -> BoxFuture<'static, Result<Value, HostFailure>>
        + Send
        + Sync,
>;

struct Shared {
    pluginId: String,
    instanceId: String,
    label: String,
    latest: Mutex<Value>,
    events: broadcast::Sender<String>,
    origin: String,
    token: Zeroizing<String>,
    sseClients: Arc<AtomicUsize>,
    sprites: HashMap<String, Bytes>,
    windows: Option<Arc<dyn OverlayWindows>>,
    actionHandler: Arc<RwLock<Option<CompanionActionHandler>>>,
    stop: CancellationToken,
}

struct Running {
    label: String,
    port: u16,
    url: String,
    authedUrl: Zeroizing<String>,
    requested: u16,
    shared: Arc<Shared>,
    server: tokio::task::JoinHandle<()>,
}

pub(crate) struct Companion {
    dataRoot: PathBuf,
    windows: Option<Arc<dyn OverlayWindows>>,
    actionHandler: Arc<RwLock<Option<CompanionActionHandler>>>,
    running: tokio::sync::Mutex<HashMap<String, Running>>,
}

fn generateToken() -> Result<Zeroizing<String>, HostFailure> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| unavailable("无法生成桌宠悬浮页令牌"))?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes)))
}

fn verifyToken(expected: &str, provided: &str) -> bool {
    !expected.is_empty() && bool::from(expected.as_bytes().ct_eq(provided.as_bytes()))
}

fn extractQueryToken(query: Option<&str>) -> Option<String> {
    let query = query?;
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        if k == "token" {
            return Some(v.into_owned());
        }
    }
    None
}

struct SseClientGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for SseClientGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

fn validPluginId(pluginId: &str) -> bool {
    pluginId.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && pluginId.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn shortHash(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn windowLabel(instanceId: &str) -> String {
    if instanceId == "fishPet" {
        "fishPetOverlay".to_owned()
    } else {
        format!("companionOverlay-{}", shortHash(instanceId))
    }
}

fn stateLayout(pluginId: &str, instanceId: &str) -> Result<(String, String), HostFailure> {
    if !validPluginId(pluginId) || instanceId.is_empty() || instanceId.len() > 256 {
        return Err(badRequest("插件实例标识无效"));
    }
    if instanceId == pluginId {
        let dir = if pluginId == "fishPet" {
            ".fishPet"
        } else {
            ".companion"
        };
        Ok((dir.to_owned(), format!("{dir}/state.json")))
    } else {
        let dir = format!("instances/{}", shortHash(instanceId));
        Ok((dir.clone(), format!("{dir}/state.json")))
    }
}

fn stateSchema() -> Vec<super::schema::Field> {
    let log = vec![
        required("timestamp", text(0, 64)),
        required("event", text(0, 64)),
        required("detail", text(0, 400)),
        required("mood", Shape::Choice(moods)),
    ];
    let level = |min: f64| Shape::Float { min, max: 100.0 };
    vec![
        required("petName", trimmed(1, 40)),
        required("mood", Shape::Choice(moods)),
        required("satiety", level(0.0)),
        required("happiness", level(0.0)),
        required("energy", level(0.0)),
        required("tokensFed", int(0, 1_000_000_000_000)),
        required("level", int(1, 999)),
        required("xp", int(0, 1_000_000_000)),
        required("nextLevelXp", int(100, 10_000_000)),
        required("streakDays", int(1, 1_000_000)),
        required("lastFedAt", text(0, 64)),
        required("lastInteractAt", text(0, 64)),
        required("lastUpdatedAt", text(0, 64)),
        required("bubbleText", text(0, 500)),
        required("currentActivity", text(0, 300)),
        required("recentLogs", list(Shape::Object(log), 0, 16)),
        optional("overlayUrl", text(0, 256)),
    ]
}

fn loopbackUrl(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| {
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn checkedState(raw: Value) -> Result<Value, HostFailure> {
    let Value::Object(map) = raw else {
        return Err(badRequest("服务参数无效：state"));
    };
    let state = parse(stateSchema(), map).map_err(badRequest)?;
    if state["overlayUrl"]
        .as_str()
        .is_some_and(|url| !loopbackUrl(url))
    {
        return Err(badRequest("overlayUrl 仅允许 127.0.0.1 本地地址"));
    }
    Ok(state)
}

/// `{state}`，用于 `saveState` 与 `sync`。
pub(super) fn stateArgument(args: Map<String, Value>) -> Result<Value, HostFailure> {
    let mut args = args;
    let state = args.remove("state").unwrap_or(Value::Null);
    if !args.is_empty() {
        return Err(badRequest("服务参数无效"));
    }
    checkedState(state)
}

pub(super) fn emptyArguments(args: &Map<String, Value>) -> Result<(), HostFailure> {
    args.is_empty()
        .then_some(())
        .ok_or_else(|| badRequest("服务参数无效"))
}

struct OpenInput {
    port: u16,
    petName: String,
    state: Value,
}

fn openArguments(mut args: Map<String, Value>) -> Result<OpenInput, HostFailure> {
    let state = args.remove("state").unwrap_or(Value::Null);
    let parsed = parse(
        vec![
            required("port", int(1024, 65535)),
            required("petName", trimmed(1, 40)),
            required("appetiteRate", int(1, 20)),
        ],
        args,
    )
    .map_err(badRequest)?;
    Ok(OpenInput {
        port: parsed["port"].as_u64().unwrap_or(0) as u16,
        petName: parsed["petName"].as_str().unwrap_or_default().to_owned(),
        state: checkedState(state)?,
    })
}

fn response(status: StatusCode, kind: &str, body: impl Into<Body>) -> Response {
    let mut out = Response::new(body.into());
    *out.status_mut() = status;
    out.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(kind).expect("static header"),
    );
    out.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out
}

fn jsonResponse(status: StatusCode, value: &Value) -> Response {
    response(status, "application/json", value.to_string())
}

async fn handle(State(shared): State<Arc<Shared>>, request: Request) -> Response {
    let headers = request.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let originOk = headers
        .get(header::ORIGIN)
        .is_none_or(|v| v.to_str().ok() == Some(shared.origin.as_str()));
    if host != shared.origin.trim_start_matches("http://") || !originOk {
        return response(StatusCode::FORBIDDEN, "text/plain", "Forbidden");
    }
    let method = request.method().clone();
    let headerToken = headers
        .get(companionTokenHeader)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let queryToken = if method == Method::GET {
        extractQueryToken(request.uri().query())
    } else {
        None
    };
    let provided = headerToken.as_deref().or(queryToken.as_deref()).unwrap_or("");
    if !verifyToken(&shared.token, provided) {
        return response(StatusCode::FORBIDDEN, "text/plain", "Forbidden");
    }
    let path = request.uri().path().to_owned();
    match (method, path.as_str()) {
        (Method::GET, "/") => response(StatusCode::OK, "text/html; charset=utf-8", overlayHtml),
        (Method::GET, "/api/state") => jsonResponse(StatusCode::OK, &shared.latest.lock().clone()),
        (Method::GET, "/api/events") => events(&shared),
        (Method::POST, "/api/action") => action(&shared, request).await,
        (Method::GET, name) => name
            .strip_prefix("/assets/")
            .and_then(|file| file.strip_suffix(".png"))
            .and_then(|sprite| shared.sprites.get(sprite))
            .map_or_else(
                || response(StatusCode::NOT_FOUND, "text/plain", "Not Found"),
                |bytes| response(StatusCode::OK, "image/png", bytes.clone()),
            ),
        _ => response(StatusCode::NOT_FOUND, "text/plain", "Not Found"),
    }
}

fn frame(state: &str) -> Bytes {
    Bytes::from(format!("data: {state}\n\n"))
}

fn events(shared: &Arc<Shared>) -> Response {
    let mut current = shared.sseClients.load(Ordering::Acquire);
    loop {
        if current >= maxCompanionSseClients {
            return response(StatusCode::TOO_MANY_REQUESTS, "text/plain", "Too Many Requests");
        }
        match shared.sseClients.compare_exchange(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(observed) => current = observed,
        }
    }
    let guard = SseClientGuard {
        counter: shared.sseClients.clone(),
    };
    let first = frame(&shared.latest.lock().to_string());
    let receiver = shared.events.subscribe();
    let stop = shared.stop.clone();
    let stream = futures_util::stream::once(async move { Ok::<_, Infallible>(first) }).chain(
        futures_util::stream::unfold(
            (receiver, stop, guard),
            |(mut receiver, stop, guard)| async move {
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => return None,
                        next = receiver.recv() => match next {
                            Ok(state) => return Some((Ok(frame(&state)), (receiver, stop, guard))),
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => return None,
                        },
                    }
                }
            },
        ),
    );
    response(
        StatusCode::OK,
        "text/event-stream; charset=utf-8",
        Body::from_stream(stream),
    )
}

async fn action(shared: &Arc<Shared>, request: Request) -> Response {
    let isJson = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if !isJson {
        return response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "text/plain",
            "Unsupported Media Type",
        );
    }
    let bytes = match axum::body::to_bytes(request.into_body(), maxActionBytes).await {
        Ok(bytes) => bytes,
        Err(_) => return jsonResponse(StatusCode::BAD_REQUEST, &json!({"error": "操作失败"})),
    };
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let Some(map) = body.as_object() else {
        return jsonResponse(StatusCode::BAD_REQUEST, &json!({"error": "无效的桌宠操作"}));
    };
    match map.get("type").and_then(Value::as_str) {
        Some("close") => {
            if let Some(windows) = &shared.windows {
                let _ = windows.close(&shared.label);
            }
            jsonResponse(StatusCode::OK, &json!({"closed": true}))
        }
        Some("feed") => {
            let mut args = Map::new();
            args.insert("action".into(), json!("feed"));
            if let Some(tokens) = map.get("tokens") {
                let Some(n) = tokens.as_i64().filter(|n| (10..=1_000_000).contains(n)) else {
                    return jsonResponse(
                        StatusCode::BAD_REQUEST,
                        &json!({"error": "投喂数量无效"}),
                    );
                };
                args.insert("tokens".into(), json!(n));
            }
            if let Some(label) = map.get("foodLabel") {
                let Some(text) = label.as_str().map(str::trim).filter(|s| s.chars().count() <= 80) else {
                    return jsonResponse(
                        StatusCode::BAD_REQUEST,
                        &json!({"error": "食物名称无效"}),
                    );
                };
                if !text.is_empty() {
                    args.insert("foodLabel".into(), json!(text));
                }
            }
            dispatchOverlayAction(shared, args).await
        }
        Some("interact") => {
            let mut args = Map::new();
            args.insert("action".into(), json!("interact"));
            if let Some(kind) = map.get("interactionType") {
                let Some(text) = kind.as_str().filter(|s| interactions.contains(s)) else {
                    return jsonResponse(
                        StatusCode::BAD_REQUEST,
                        &json!({"error": "无效的互动类型"}),
                    );
                };
                args.insert("interactionType".into(), json!(text));
            }
            dispatchOverlayAction(shared, args).await
        }
        _ => jsonResponse(StatusCode::BAD_REQUEST, &json!({"error": "无效的桌宠操作"})),
    }
}

async fn dispatchOverlayAction(shared: &Arc<Shared>, args: Map<String, Value>) -> Response {
    let handler = shared.actionHandler.read().clone();
    let Some(handler) = handler else {
        return jsonResponse(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"error": "桌宠互动尚未就绪"}),
        );
    };
    match handler(shared.pluginId.clone(), shared.instanceId.clone(), args).await {
        Ok(state) => jsonResponse(StatusCode::OK, &state),
        Err(err) => {
            let status = StatusCode::from_u16(err.status as u16)
                .unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
            jsonResponse(status, &json!({"error": err.message}))
        }
    }
}

fn sprites() -> HashMap<String, Bytes> {
    serde_json::from_str::<Value>(spriteJson)
        .ok()
        .and_then(|doc| doc["sprites"].as_object().cloned())
        .into_iter()
        .flatten()
        .filter_map(|(name, data)| {
            let bytes = STANDARD.decode(data.as_str()?).ok()?;
            Some((name, Bytes::from(bytes)))
        })
        .collect()
}

async fn serve(socket: TcpListener, shared: Arc<Shared>) {
    let app = Router::new().fallback(handle).with_state(shared.clone());
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = shared.stop.cancelled() => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            next = socket.accept() => {
                let Ok((stream, peer)) = next else {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    continue;
                };
                if peer.ip() != Ipv4Addr::LOCALHOST { continue; }
                let service = TowerToHyperService::new(app.clone());
                connections.spawn(async move {
                    let _ = http1::Builder::new()
                        .timer(TokioTimer::new())
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        }
    }
    drop(socket);
    connections.shutdown().await;
}

async fn bind(port: u16) -> Result<TcpListener, HostFailure> {
    let local = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    match TcpListener::bind(local(port)).await {
        Ok(socket) => Ok(socket),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => TcpListener::bind(local(0))
            .await
            .map_err(|_| unavailable("无法监听桌宠本地端口")),
        Err(_) => Err(unavailable("无法监听桌宠本地端口")),
    }
}

impl Companion {
    pub(crate) fn new(dataRoot: PathBuf, windows: Option<Arc<dyn OverlayWindows>>) -> Self {
        Self {
            dataRoot,
            windows,
            actionHandler: Arc::new(RwLock::new(None)),
            running: tokio::sync::Mutex::default(),
        }
    }

    #[cfg_attr(not(feature = "bot"), allow(dead_code))]
    pub(crate) fn setActionHandler(&self, handler: CompanionActionHandler) {
        *self.actionHandler.write() = Some(handler);
    }

    fn files(&self, pluginId: &str) -> Result<ScopedFiles, HostFailure> {
        if !validPluginId(pluginId) {
            return Err(badRequest("插件标识无效"));
        }
        let dir = self.dataRoot.join("toolData").join(pluginId);
        std::fs::create_dir_all(&dir)
            .map_err(|_| failure(503, "STORAGE_UNAVAILABLE", "插件数据目录不可用"))?;
        ScopedFiles::openUnleased(&dir).map_err(storage)
    }

    pub(super) async fn loadState(
        &self,
        pluginId: &str,
        instanceId: &str,
    ) -> Result<Value, HostFailure> {
        let (_, stateFile) = stateLayout(pluginId, instanceId)?;
        let files = self.files(pluginId)?;
        let state = files
            .read(&stateFile, 1024 * 1024)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(Value::is_object);
        Ok(json!({ "state": state }))
    }

    pub(super) async fn saveState(
        &self,
        pluginId: &str,
        instanceId: &str,
        state: &Value,
    ) -> Result<Value, HostFailure> {
        let (stateDirectory, stateFile) = stateLayout(pluginId, instanceId)?;
        let files = self.files(pluginId)?;
        files.mkdir(&stateDirectory, true).map_err(storage)?;
        let text = serde_json::to_string_pretty(state).map_err(|_| badRequest("状态无法序列化"))?;
        files
            .write(&stateFile, text.as_bytes(), WriteMode::Atomic, None)
            .map_err(storage)?;
        Ok(json!({ "ok": true }))
    }

    pub(super) async fn open(
        &self,
        pluginId: &str,
        instanceId: &str,
        args: Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        if !validPluginId(pluginId) || instanceId.is_empty() || instanceId.len() > 256 {
            return Err(badRequest("插件实例标识无效"));
        }
        let input = openArguments(args)?;
        let title = format!("{} · 桌面伴侣", input.petName);
        let label = windowLabel(instanceId);
        let mut slots = self.running.lock().await;
        if let Some(active) = slots.get(instanceId).filter(|r| r.requested == input.port) {
            let mut state = input.state;
            state["overlayUrl"] = json!(active.url);
            *active.shared.latest.lock() = state.clone();
            let _ = active.shared.events.send(state.to_string());
            self.openWindow(&active.label, &active.authedUrl, &title);
            return Ok(self.opened(active));
        }
        if let Some(active) = slots.remove(instanceId) {
            Self::stop(active).await;
        }
        let token = generateToken()?;
        let socket = bind(input.port).await?;
        let port = socket
            .local_addr()
            .map_err(|_| unavailable("无法监听桌宠本地端口"))?
            .port();
        let url = format!("http://127.0.0.1:{port}");
        let authedUrl = Zeroizing::new(format!("{url}/?token={}", token.as_str()));
        let mut state = input.state;
        state["overlayUrl"] = json!(url);
        let shared = Arc::new(Shared {
            pluginId: pluginId.to_owned(),
            instanceId: instanceId.to_owned(),
            label: label.clone(),
            latest: Mutex::new(state),
            events: broadcast::channel(16).0,
            origin: url.clone(),
            token,
            sseClients: Arc::new(AtomicUsize::new(0)),
            sprites: sprites(),
            windows: self.windows.clone(),
            actionHandler: self.actionHandler.clone(),
            stop: CancellationToken::new(),
        });
        let server = tokio::spawn(serve(socket, shared.clone()));
        let active = Running {
            label,
            port,
            url,
            authedUrl,
            requested: input.port,
            shared,
            server,
        };
        self.openWindow(&active.label, &active.authedUrl, &title);
        let out = self.opened(&active);
        slots.insert(instanceId.to_owned(), active);
        Ok(out)
    }

    fn openWindow(&self, label: &str, url: &str, title: &str) {
        if let Some(windows) = &self.windows {
            // 窗口打不开不影响悬浮页服务；插件从 `nativeWindow` 之外的字段看不到差别。
            let _ = windows.open(label, url, title);
        }
    }

    fn opened(&self, active: &Running) -> Value {
        json!({
            "running": true,
            "url": active.url,
            "port": active.port,
            "nativeWindow": self.windows.is_some(),
        })
    }

    async fn stop(active: Running) {
        active.shared.stop.cancel();
        let _ = active.server.await;
    }

    pub(super) async fn close(&self, instanceId: &str) -> Result<Value, HostFailure> {
        let removed = self.running.lock().await.remove(instanceId);
        let label = removed
            .as_ref()
            .map(|active| active.label.clone())
            .unwrap_or_else(|| windowLabel(instanceId));
        if let Some(windows) = &self.windows {
            let _ = windows.close(&label);
        }
        let closed = match removed {
            Some(active) => {
                Self::stop(active).await;
                true
            }
            None => false,
        };
        Ok(json!({ "running": false, "closed": closed }))
    }

    pub(super) async fn sync(&self, instanceId: &str, state: Value) -> Result<Value, HostFailure> {
        let slots = self.running.lock().await;
        if let Some(active) = slots.get(instanceId) {
            let mut state = state;
            state["overlayUrl"] = json!(active.url);
            *active.shared.latest.lock() = state.clone();
            let _ = active.shared.events.send(state.to_string());
            Ok(json!({ "running": true }))
        } else {
            Ok(json!({ "running": false }))
        }
    }

    pub(super) async fn status(&self, instanceId: &str) -> Result<Value, HostFailure> {
        Ok(json!({ "running": self.running.lock().await.contains_key(instanceId) }))
    }
}

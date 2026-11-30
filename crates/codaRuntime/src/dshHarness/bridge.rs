//! DSH 本机模型回环桥（`http://127.0.0.1:<port>/v1/{chat/completions,responses}`）。
//!
//! 凭据全程留在 `coda-core`（账号经 `desktopAccount::proxy::router`，离线供应商与 Magpie 经
//! `modelProxy::customRouter`，均以进程内 `callLocal` 零端口转发），明文令牌与 API Key 绝不进入 DSH 子进程或日志。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    mcpBridge::{bearerMatches, randomToken},
    protocol::{DshModel, isBridgeFallbackEligible},
};
use crate::model::ModelAuthority;
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::Response,
    routing::any,
};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountSnapshot, proxy as accountProxy, sameAccountSnapshot},
    gateway::callLocal,
    modelProxy::{MagpieBridge, customRouter},
    offlineProviders::OfflineProviderStore,
    oidc::Tenant,
};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use parking_lot::RwLock;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    future::Future,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    pin::Pin,
    sync::{Arc, LazyLock},
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinSet};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

const maxBridgeBodyBytes: usize = 256 * 1024 * 1024;
const maxErrPreviewBytes: usize = 16 * 1024;

static idempotencyPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._:-]{1,128}$").expect("static regex"));

pub type FallbackCallback = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync,
>;

pub struct BridgeConfig {
    pub account: Option<Arc<DesktopAccountAuthority>>,
    pub providers: Arc<OfflineProviderStore>,
    pub modelAuthority: Option<ModelAuthority>,
    pub bridgeHomes: Vec<PathBuf>,
    pub appVersion: String,
    pub siteId: Tenant,
    pub boundSnapshot: Option<DesktopAccountSnapshot>,
    pub models: Arc<RwLock<Vec<DshModel>>>,
    pub cancel: CancellationToken,
    pub onFallback: FallbackCallback,
}

#[derive(Clone, Copy)]
struct PeerAddr(SocketAddr);

#[derive(Clone)]
struct BridgeState {
    port: u16,
    bridgeKey: Arc<Zeroizing<String>>,
    internalToken: Arc<Zeroizing<String>>,
    accountRouter: Option<Router>,
    customModelRouter: Router,
    account: Option<Arc<DesktopAccountAuthority>>,
    modelAuthority: Option<ModelAuthority>,
    bridgeHomes: Vec<PathBuf>,
    appVersion: String,
    siteId: Tenant,
    boundSnapshot: Option<DesktopAccountSnapshot>,
    models: Arc<RwLock<Vec<DshModel>>>,
    cancel: CancellationToken,
    onFallback: FallbackCallback,
}

pub struct DshModelBridge {
    port: u16,
    bridgeKey: Arc<Zeroizing<String>>,
    cancel: CancellationToken,
    shutdownTx: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl DshModelBridge {
    pub async fn start(config: BridgeConfig) -> Result<Self, String> {
        let bridgeKey = Arc::new(randomToken()?);
        let internalToken = Arc::new(randomToken()?);
        let accountRouter = config.account.as_ref().map(|acc| {
            accountProxy::router(acc.clone(), None, internalToken.clone())
        });
        let customModelRouter = customRouter(
            config.providers.clone(),
            internalToken.as_str().to_owned(),
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| format!("无法绑定 DSH 模型桥端口：{e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("无法读取 DSH 模型桥端口：{e}"))?
            .port();
        let state = BridgeState {
            port,
            bridgeKey: bridgeKey.clone(),
            internalToken,
            accountRouter,
            customModelRouter,
            account: config.account,
            modelAuthority: config.modelAuthority,
            bridgeHomes: config.bridgeHomes,
            appVersion: config.appVersion,
            siteId: config.siteId,
            boundSnapshot: config.boundSnapshot,
            models: config.models,
            cancel: config.cancel.clone(),
            onFallback: config.onFallback,
        };
        let app = Router::new()
            .route("/v1/chat/completions", any(handleBridgeRequest))
            .route("/v1/responses", any(handleBridgeRequest))
            .fallback(handleNotFound)
            .with_state(state);
        let (shutdownTx, mut shutdownRx) = oneshot::channel();
        let loopCancel = config.cancel.clone();
        let task = tokio::spawn(async move {
            let mut conns = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut shutdownRx => break,
                    _ = loopCancel.cancelled() => break,
                    Some(_) = conns.join_next(), if !conns.is_empty() => {}
                    next = listener.accept() => {
                        let Ok((stream, peer)) = next else { break; };
                        if !peer.ip().is_loopback() {
                            continue;
                        }
                        let app = app.clone().layer(axum::Extension(PeerAddr(peer)));
                        let service = TowerToHyperService::new(app);
                        conns.spawn(async move {
                            let _ = http1::Builder::new()
                                .timer(TokioTimer::new())
                                .serve_connection(TokioIo::new(stream), service)
                                .await;
                        });
                    }
                }
            }
            drop(listener);
            conns.shutdown().await;
        });
        Ok(Self {
            port,
            bridgeKey,
            cancel: config.cancel,
            shutdownTx: Some(shutdownTx),
            task: Some(task),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn bridgeKey(&self) -> &str {
        self.bridgeKey.as_str()
    }

    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(tx) = self.shutdownTx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for DshModelBridge {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(tx) = self.shutdownTx.take() {
            let _ = tx.send(());
        }
    }
}

fn errJson(status: StatusCode, message: &str) -> Response {
    let body = json!({ "error": { "message": message } }).to_string();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(body))
        .expect("static response")
}

async fn handleNotFound(State(state): State<BridgeState>, req: Request) -> Response {
    if !authorizeBridge(&state, &req) {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .expect("static response");
    }
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Body::empty())
        .expect("static response")
}

fn authorizeBridge(state: &BridgeState, req: &Request) -> bool {
    let peerOk = req
        .extensions()
        .get::<PeerAddr>()
        .is_some_and(|c| c.0.ip().is_loopback());
    let hostOk = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|h| h == format!("127.0.0.1:{}", state.port));
    !state.cancel.is_cancelled()
        && peerOk
        && hostOk
        && !req.headers().contains_key(header::ORIGIN)
        && bearerMatches(req.headers(), state.bridgeKey.as_str())
}

async fn handleBridgeRequest(State(state): State<BridgeState>, req: Request) -> Response {
    if !authorizeBridge(&state, &req) {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .body(Body::empty())
            .expect("static response");
    }
    if *req.method() != Method::POST {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .expect("static response");
    }
    let isResponses = req.uri().path() == "/v1/responses";
    let idempotencyRaw = req
        .headers()
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let hasMultipleIdempotency = req.headers().get_all("idempotency-key").iter().count() > 1;
    let Ok(bytes) = to_bytes(req.into_body(), maxBridgeBodyBytes).await else {
        return errJson(StatusCode::PAYLOAD_TOO_LARGE, "请求体过大");
    };
    if state.cancel.is_cancelled() {
        return errJson(StatusCode::CONFLICT, "账号已切换，请刷新模型");
    }
    let Ok(body) = serde_json::from_slice::<Value>(&bytes) else {
        return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
    };
    dispatchModelCall(&state, body, isResponses, idempotencyRaw, hasMultipleIdempotency).await
}

async fn dispatchModelCall(
    state: &BridgeState,
    body: Value,
    isResponses: bool,
    idempotencyRaw: Option<String>,
    hasMultipleIdempotency: bool,
) -> Response {
    let Some(obj) = body.as_object() else {
        return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
    };
    let Some(modelId) = obj.get("model").and_then(Value::as_str).map(str::to_owned) else {
        return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
    };
    if let Some(tools) = obj.get("tools")
        && !tools.as_array().is_some_and(|a| a.len() <= 1024)
    {
        return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
    }
    let usesTools = obj
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
        || if isResponses {
            let validInput = match obj.get("input") {
                Some(Value::String(s)) => !s.is_empty() && s.len() <= 4_000_000,
                Some(Value::Array(arr)) => {
                    !arr.is_empty() && arr.len() <= 20000 && arr.iter().all(Value::is_object)
                }
                _ => false,
            };
            if !validInput {
                return errJson(StatusCode::BAD_REQUEST, "Responses 请求输入无效");
            }
            obj.get("input")
                .and_then(Value::as_array)
                .is_some_and(|arr| {
                    arr.iter().any(|item| {
                        matches!(
                            item.get("type").and_then(Value::as_str),
                            Some(
                                "function_call"
                                    | "custom_tool_call"
                                    | "function_call_output"
                                    | "custom_tool_call_output"
                            )
                        )
                    })
                })
        } else {
            let Some(messages) = obj.get("messages").and_then(Value::as_array) else {
                return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
            };
            if messages.is_empty() || messages.len() > 20000 {
                return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
            }
            if !messages.iter().all(Value::is_object) {
                return errJson(StatusCode::BAD_REQUEST, "模型消息格式无效");
            }
            messages.iter().any(|m| {
                m.get("role").and_then(Value::as_str) == Some("tool")
                    || m.get("tool_calls")
                        .and_then(Value::as_array)
                        .is_some_and(|a| !a.is_empty())
            })
        };

    // 先查离线自定义供应商（含 Magpie），不依赖登录态。
    let customEntry = state
        .models
        .read()
        .iter()
        .find(|m| m.modelId == modelId && m.streaming && m.customProviderId.is_some())
        .cloned();
    if let Some(entry) = customEntry {
        return forwardCustomModel(state, body, &entry, isResponses, usesTools).await;
    }

    if state.boundSnapshot.is_none() {
        let hasAny = !state.models.read().is_empty();
        return if hasAny {
            errJson(StatusCode::FORBIDDEN, "所选模型不在当前离线供应商目录内")
        } else {
            errJson(StatusCode::UNAUTHORIZED, "当前账号未登录")
        };
    }

    forwardGatewayModel(
        state,
        body,
        &modelId,
        isResponses,
        usesTools,
        idempotencyRaw,
        hasMultipleIdempotency,
    )
    .await
}

fn upstreamCustomModelId(modelId: &str, providerId: &str) -> String {
    let prefix = format!("custom:{providerId}:");
    modelId.strip_prefix(&prefix).unwrap_or(modelId).to_owned()
}

async fn forwardCustomModel(
    state: &BridgeState,
    mut body: Value,
    entry: &DshModel,
    isResponses: bool,
    usesTools: bool,
) -> Response {
    if !entry.streaming {
        return errJson(StatusCode::FORBIDDEN, "所选模型不在已启用的离线自定义供应商内");
    }
    if usesTools && !entry.toolCalls {
        return errJson(StatusCode::BAD_REQUEST, "所选模型未开放工具调用");
    }
    let Some(providerId) = entry.customProviderId.as_deref() else {
        return errJson(StatusCode::FORBIDDEN, "所选模型不在已启用的离线自定义供应商内");
    };
    let upstreamId = upstreamCustomModelId(&entry.modelId, providerId);
    if let Some(obj) = body.as_object_mut() {
        obj.insert("model".into(), json!(upstreamId));
        if isResponses {
            obj.insert("store".into(), json!(false));
        }
    }
    let tail = if isResponses {
        "responses"
    } else {
        "chat/completions"
    };
    let uri = format!("/m/custom/{providerId}/openai/{tail}");
    let Ok(mut req) = Request::builder()
        .method(Method::POST)
        .uri(&uri)
        .header("content-type", "application/json")
        .header("x-coda-vault-proxy-token", state.internalToken.as_str())
        .header("x-coda-device-access", "localOwner")
        .header("x-coda-model-id", &upstreamId)
        .body(Body::from(body.to_string()))
    else {
        return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
    };

    if providerId == "magpie" {
        let mut foundBridge = None;
        for home in &state.bridgeHomes {
            if let Ok(Some(sel)) = MagpieBridge::readHome(home, &upstreamId, &state.appVersion) {
                foundBridge = Some(sel.bridge);
                break;
            }
        }
        let Some(bridge) = foundBridge else {
            return errJson(StatusCode::FORBIDDEN, "所选模型不在已启用的离线自定义供应商内");
        };
        req.extensions_mut().insert(bridge);
    }

    let upstream = tokio::select! {
        biased;
        _ = state.cancel.cancelled() => return errJson(StatusCode::CONFLICT, "账号已切换，请刷新模型"),
        resp = callLocal(state.customModelRouter.clone(), req) => resp,
    };
    relayUpstreamResponse(state, upstream, &entry.modelId, entry.protocolMode.as_deref(), isResponses, false).await
}

async fn forwardGatewayModel(
    state: &BridgeState,
    mut body: Value,
    modelId: &str,
    isResponses: bool,
    usesTools: bool,
    idempotencyRaw: Option<String>,
    hasMultipleIdempotency: bool,
) -> Response {
    let Some(bound) = state.boundSnapshot.as_ref() else {
        return errJson(StatusCode::UNAUTHORIZED, "当前账号未登录");
    };
    let (Some(account), Some(accountRouter), Some(authority)) = (
        state.account.as_ref(),
        state.accountRouter.as_ref(),
        state.modelAuthority.as_ref(),
    ) else {
        return errJson(StatusCode::SERVICE_UNAVAILABLE, "模型请求未完成，结果待确认");
    };

    let checkIdentity = || async {
        if state.cancel.is_cancelled() {
            return Err(errJson(StatusCode::CONFLICT, "账号已切换，请刷新模型"));
        }
        let Ok(cur) = account.currentAccount().await else {
            return Err(errJson(StatusCode::CONFLICT, "账号已切换，请刷新模型"));
        };
        if !cur
            .snapshot
            .as_ref()
            .is_some_and(|s| sameAccountSnapshot(s, bound) && s.tenant == state.siteId)
        {
            return Err(errJson(StatusCode::CONFLICT, "账号已切换，请刷新模型"));
        }
        Ok(())
    };

    if let Err(resp) = checkIdentity().await {
        return resp;
    }
    let catalog = match authority.listTextCatalog(true, Some(state.siteId), false).await {
        Ok(list) => list,
        Err(_) => return errJson(StatusCode::SERVICE_UNAVAILABLE, "模型请求未完成，结果待确认"),
    };
    if let Err(resp) = checkIdentity().await {
        return resp;
    }
    let matched = catalog
        .iter()
        .filter_map(DshModel::fromCatalogValue)
        .find(|m| m.modelId == modelId && m.streaming);
    let Some(model) = matched else {
        return errJson(StatusCode::FORBIDDEN, "所选模型不在当前账号权益内");
    };
    if usesTools && !model.toolCalls {
        return errJson(StatusCode::BAD_REQUEST, "所选模型未开放工具调用");
    }
    if model.customProviderId.is_some() {
        return forwardCustomModel(state, body, &model, isResponses, usesTools).await;
    }

    if hasMultipleIdempotency {
        return errJson(StatusCode::BAD_REQUEST, "Idempotency-Key 头无效");
    }
    let idempotencyKey = match idempotencyRaw {
        Some(raw) => {
            let trimmed = raw.trim();
            if !idempotencyPattern.is_match(trimmed) {
                return errJson(StatusCode::BAD_REQUEST, "Idempotency-Key 头无效");
            }
            trimmed.to_owned()
        }
        None => Uuid::new_v4().to_string(),
    };

    if isResponses
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("store".into(), json!(false));
    }
    let uri = if isResponses {
        "/a/gateway/bearer/v1/responses"
    } else {
        "/a/gateway/bearer/v1/chat/completions"
    };
    let Ok(req) = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("content-type", "application/json")
        .header("x-coda-vault-proxy-token", state.internalToken.as_str())
        .header("x-coda-account-tenant", bound.tenant.asStr())
        .header("x-coda-account-epoch", bound.epoch.to_string())
        .header("idempotency-key", &idempotencyKey)
        .body(Body::from(body.to_string()))
    else {
        return errJson(StatusCode::BAD_REQUEST, "模型请求无效");
    };

    let upstream = tokio::select! {
        biased;
        _ = state.cancel.cancelled() => return errJson(StatusCode::CONFLICT, "账号已切换，请刷新模型"),
        resp = callLocal(accountRouter.clone(), req) => resp,
    };
    relayUpstreamResponse(state, upstream, &model.modelId, model.protocolMode.as_deref(), isResponses, true).await
}

async fn relayUpstreamResponse(
    state: &BridgeState,
    upstream: Response,
    modelId: &str,
    protocolMode: Option<&str>,
    isResponses: bool,
    viaGateway: bool,
) -> Response {
    let status = upstream.status();
    if status.is_success() {
        let contentType = upstream
            .headers()
            .get(header::CONTENT_TYPE)
            .cloned()
            .unwrap_or_else(|| HeaderValue::from_static("application/json"));
        let mut resp = Response::new(upstream.into_body());
        *resp.status_mut() = status;
        let headers = resp.headers_mut();
        headers.insert(header::CONTENT_TYPE, contentType);
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
        return resp;
    }

    let noCharge = upstream
        .headers()
        .get("x-coda-no-charge")
        .and_then(|v| v.to_str().ok())
        == Some("true")
        || upstream
            .headers()
            .get("x-partner-no-charge")
            .and_then(|v| v.to_str().ok())
            == Some("true");
    let contentType = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or_else(|| HeaderValue::from_static("application/json"));
    let errBytes = to_bytes(upstream.into_body(), maxErrPreviewBytes)
        .await
        .unwrap_or_default();
    let errText = String::from_utf8_lossy(&errBytes).into_owned();

    let fixedProtocol = matches!(
        protocolMode,
        Some("openai-completions" | "openai-responses")
    );
    let mut switched = false;
    if !fixedProtocol && isBridgeFallbackEligible(status.as_u16(), &errText, noCharge, viaGateway) {
        let nextProtocol = if isResponses {
            "openai-completions"
        } else {
            "openai-responses"
        };
        switched = (state.onFallback)(modelId.to_owned(), nextProtocol.to_owned()).await;
    }

    let outStatus = if viaGateway || (400..600).contains(&status.as_u16()) {
        status
    } else {
        StatusCode::BAD_GATEWAY
    };
    let outBody = if viaGateway {
        if switched {
            json!({
                "error": {
                    "code": "endpoint_not_supported",
                    "no_charge": true,
                    "message": "已探测到该模型协议变更并自动切换路由，请重新发送消息"
                }
            })
            .to_string()
        } else if !errText.is_empty() {
            errText
        } else {
            json!({ "error": { "message": format!("网关请求未完成（HTTP {}）", status.as_u16()) } }).to_string()
        }
    } else {
        let msg = if switched {
            "已探测到供应商不支持当前协议并自动切换至备用协议，请重新发送消息".to_owned()
        } else {
            format!("自定义供应商请求未完成（HTTP {}）", status.as_u16())
        };
        json!({ "error": { "message": msg } }).to_string()
    };

    let mut resp = Response::new(Body::from(outBody));
    *resp.status_mut() = outStatus;
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        if viaGateway && !switched {
            contentType
        } else {
            HeaderValue::from_static("application/json; charset=utf-8")
        },
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}


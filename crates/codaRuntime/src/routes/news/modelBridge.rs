use crate::{
    desktop::model::official,
    dispatch::RequestSource,
    model::{
        CatalogDefaults, ModelAuthority, ModelInputs, ModelSelection, ProjectBinding,
        ProviderCatalog,
    },
    turn::TurnError,
};
use async_trait::async_trait;
use axum::{
    body::Body,
    http::{HeaderValue, header},
    response::Response,
};
use bytes::Bytes;
use coda_core::{
    desktopAccount::DesktopAccountError,
    model::{DeviceAccess, ModelError},
    offlineProviders::OfflineProviderError,
    oidc::Tenant,
};
use coda_kernel::{
    KernelError,
    embedded::{
        Block, BoxFuture, Content, Message, ModelDelta, ModelReply, ModelRequest, ModelSettings,
        ModelTransport, RequestPurpose,
    },
};
use coda_news::{
    companion::{NewsChatRequest, NewsChatResponse, NewsModelClient, NewsStreamDelta},
    error::{NewsError, NewsResult},
};
use futures_util::stream;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const commentaryHeartbeatInterval: Duration = Duration::from_secs(5);

pub(super) fn relayIdentityFromSource(source: &RequestSource) -> Option<(Tenant, String)> {
    let RequestSource::Relay(raw) = source else {
        return None;
    };
    let (tenantRaw, userId) = raw.split_once(':')?;
    let tenant: Tenant = serde_json::from_value(Value::String(tenantRaw.to_owned())).ok()?;
    (!userId.is_empty()).then(|| (tenant, userId.to_owned()))
}

fn parseModelAndProvider(
    modelId: &str,
    explicitProviderId: Option<&str>,
) -> NewsResult<(String, Option<String>)> {
    let trimmedModel = modelId.trim();
    if trimmedModel.is_empty() {
        return Err(NewsError::bad("模型 ID 不能为空"));
    }
    let explicitProvider = explicitProviderId
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(rest) = trimmedModel.strip_prefix("custom:") {
        let (pid, inner) = rest
            .split_once(':')
            .ok_or_else(|| NewsError::bad("自定义模型标识格式无效"))?;
        if pid.is_empty() || inner.is_empty() {
            return Err(NewsError::bad("自定义模型标识格式无效"));
        }
        if let Some(ref exp) = explicitProvider
            && exp != pid
        {
            return Err(NewsError::bad("自定义供应商标识与模型前缀不一致"));
        }
        Ok((trimmedModel.to_owned(), Some(pid.to_owned())))
    } else {
        Ok((trimmedModel.to_owned(), explicitProvider))
    }
}

struct NewsModelInputs {
    requestId: String,
    modelId: String,
    customProviderId: Option<String>,
    localOwner: bool,
    relayIdentity: Option<(Tenant, String)>,
}

impl ModelInputs for NewsModelInputs {
    fn current(&self) -> BoxFuture<'_, anyhow::Result<ModelSelection>> {
        Box::pin(async {
            Ok(ModelSelection {
                modelId: self.modelId.clone(),
                customProviderId: self.customProviderId.clone(),
                project: ProjectBinding {
                    projectId: self.requestId.clone(),
                    cloud: false,
                    siteId: None,
                    userId: None,
                },
                device: if self.localOwner {
                    DeviceAccess::LocalOwner
                } else {
                    DeviceAccess::Remote
                },
            })
        })
    }

    fn relayIdentity(&self) -> Option<(Tenant, String)> {
        self.relayIdentity.clone()
    }

    fn official(&self, upstream: &str) -> CatalogDefaults {
        official(upstream)
    }

    fn providerCatalog(&self, _: &str, _: &str, _: u64, _: &str) -> ProviderCatalog {
        ProviderCatalog::default()
    }
}

fn mapModelError(err: anyhow::Error) -> NewsError {
    if let Some(ne) = err.downcast_ref::<NewsError>() {
        return ne.clone();
    }
    if let Some(te) = err.downcast_ref::<TurnError>() {
        let status = te.status.as_u16();
        let code = match status {
            401 => "UNAUTHORIZED",
            403 => "FORBIDDEN",
            409 => "CONFLICT",
            429 => "RATE_LIMITED",
            499 => "CANCELLED",
            503 => "MODEL_GATEWAY_UNAVAILABLE",
            _ => "BAD_GATEWAY",
        };
        return NewsError::new(status, code, &te.message);
    }
    if let Some(ke) = err.downcast_ref::<KernelError>() {
        return match ke.0 {
            "CANCELLED" => NewsError::cancelled(),
            "MODEL_OFFLINE" => NewsError::new(404, "MODEL_OFFLINE", "模型已下线，请重选"),
            "ENDPOINT_NOT_SUPPORTED" => {
                NewsError::new(400, "ENDPOINT_NOT_SUPPORTED", "该模型不支持当前协议")
            }
            _ => NewsError::badGateway("MODEL_GATEWAY_UNAVAILABLE", ke.to_string()),
        };
    }
    if let Some(detail) = coda_kernel::transport::proxyFailureDetail(&err) {
        let status = detail.status.as_u16();
        let mapped = coda_core::desktopAccount::mapGatewayErrorMessage(
            status,
            detail.code,
            detail.message,
            detail.retryAfterSecs,
        )
        .unwrap_or_else(|| {
            if detail.status.is_server_error() {
                "服务暂时不可用，请稍后再试".to_owned()
            } else {
                detail
                    .message
                    .map(str::to_owned)
                    .unwrap_or_else(|| "模型调用失败".to_owned())
            }
        });
        let text = if detail.noCharge && !mapped.contains("未扣费") {
            format!("{mapped}（本次未扣费，可重试）")
        } else {
            mapped
        };
        let code = match status {
            401 => "UNAUTHORIZED",
            402 => "PAYMENT_REQUIRED",
            403 => "FORBIDDEN",
            404 => "NOT_FOUND",
            409 => "CONFLICT",
            429 => "RATE_LIMITED",
            _ => "MODEL_GATEWAY_UNAVAILABLE",
        };
        return NewsError::new(status, code, text);
    }
    if let Some(me) = err.downcast_ref::<ModelError>() {
        return NewsError::new(me.status(), "MODEL_GATEWAY_UNAVAILABLE", me.to_string());
    }
    if let Some(ae) = err.downcast_ref::<DesktopAccountError>() {
        return NewsError::new(ae.status(), "MODEL_GATEWAY_UNAVAILABLE", ae.to_string());
    }
    if let Some(pe) = err.downcast_ref::<OfflineProviderError>() {
        return NewsError::new(pe.status(), "PROVIDER_VAULT_UNAVAILABLE", pe.to_string());
    }
    let msg = err.to_string();
    if msg.contains("CANCELLED") || msg.contains("已取消") {
        NewsError::cancelled()
    } else if msg.trim().is_empty() {
        NewsError::badGateway("MODEL_GATEWAY_UNAVAILABLE", "模型调用失败")
    } else {
        NewsError::badGateway("MODEL_GATEWAY_UNAVAILABLE", msg)
    }
}

fn extractReplyText(reply: &ModelReply) -> String {
    let mut out = String::new();
    for block in &reply.blocks {
        if let Block::Text { text } = block {
            out.push_str(text);
        }
    }
    out
}

#[derive(Clone)]
pub(super) struct AuthorityNewsModelClient {
    authority: ModelAuthority,
    localOwner: bool,
    relayIdentity: Option<(Tenant, String)>,
}

impl AuthorityNewsModelClient {
    pub(super) fn new(
        authority: ModelAuthority,
        localOwner: bool,
        relayIdentity: Option<(Tenant, String)>,
    ) -> Self {
        Self {
            authority,
            localOwner,
            relayIdentity,
        }
    }
}

#[async_trait]
impl NewsModelClient for AuthorityNewsModelClient {
    async fn complete<'a>(&'a self, req: NewsChatRequest<'a>) -> NewsResult<NewsChatResponse> {
        let (parsedModel, parsedProvider) =
            parseModelAndProvider(req.modelId, req.customProviderId)?;
        if parsedProvider.is_some() && !self.localOwner {
            return Err(NewsError::forbidden("接力或配对连接不可使用本机离线自定义供应商"));
        }
        let reqId = Uuid::new_v4().to_string();
        let inputs = Arc::new(NewsModelInputs {
            requestId: reqId.clone(),
            modelId: parsedModel.clone(),
            customProviderId: parsedProvider,
            localOwner: self.localOwner,
            relayIdentity: self.relayIdentity.clone(),
        });

        let bound = self
            .authority
            .open(inputs, "", req.cancel)
            .await
            .map_err(mapModelError)?;
        let desc = bound.description().clone();

        let modelRequest = ModelRequest {
            purpose: RequestPurpose::Generation,
            session_id: reqId.clone(),
            run_id: Some(reqId),
            settings: ModelSettings {
                thinking_level: None,
                context_window: Some(desc.contextWindow),
                max_output_tokens: Some(desc.maxOutputTokens),
            },
            model: bound.selectedModel(),
            system_prompt: req.systemPrompt.to_owned(),
            messages: vec![Message::User {
                content: vec![Content::Text {
                    text: req.userPrompt.to_owned(),
                }],
            }],
            tools: Vec::new(),
        };

        bound
            .preflight(&modelRequest)
            .map_err(|err| NewsError::bad(format!("模型请求预检失败：{err}")))?;

        let onDelta = Arc::clone(&req.onDelta);
        let emit = move |delta: ModelDelta| -> anyhow::Result<()> {
            if let ModelDelta::Text { delta, .. } = delta
                && !delta.is_empty()
            {
                onDelta(NewsStreamDelta::Text(delta));
            }
            Ok(())
        };

        let reply = bound
            .complete(&modelRequest, &emit, req.cancel.clone())
            .await
            .map_err(mapModelError)?;

        Ok(NewsChatResponse {
            text: extractReplyText(&reply),
            modelId: parsedModel,
        })
    }
}

pub(super) fn ndjsonResponse(
    rx: mpsc::UnboundedReceiver<Bytes>,
    cancel: CancellationToken,
) -> Response {
    struct DropCancel(CancellationToken);
    impl Drop for DropCancel {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }
    let guard = Arc::new(DropCancel(cancel));
    let ticker = tokio::time::interval_at(
        tokio::time::Instant::now() + commentaryHeartbeatInterval,
        commentaryHeartbeatInterval,
    );
    let bodyStream = stream::unfold((rx, guard, ticker), |(mut rx, guard, mut ticker)| async move {
        tokio::select! {
            biased;
            maybeChunk = rx.recv() => {
                maybeChunk.map(|chunk| (Ok::<Bytes, std::io::Error>(chunk), (rx, guard, ticker)))
            }
            _ = ticker.tick() => {
                Some((Ok::<Bytes, std::io::Error>(Bytes::from_static(b"\n")), (rx, guard, ticker)))
            }
        }
    });
    let mut resp = Response::new(Body::from_stream(bodyStream));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

pub(super) fn sendNdjsonEvent<T: serde::Serialize>(
    tx: &mpsc::UnboundedSender<Bytes>,
    event: &T,
) {
    if let Ok(mut line) = serde_json::to_vec(event) {
        line.push(b'\n');
        let _ = tx.send(Bytes::from(line));
    }
}

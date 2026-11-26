use super::super::{
    customRouter, modelErrorDefaultMessage, modelErrorResponse, providerErrorResponse,
    verifyControlAuth,
};
use super::{MagpieBridge, ModelError, ModelProtocol, Zeroizing};
use crate::offlineProviders::{
    EmbeddedTextModel, OfflineModelType, OfflineProviderProtocol, OfflineProviderStore,
    OfflineProviderView,
};
use axum::{
    Router,
    extract::Request,
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use std::sync::Arc;

impl OfflineProviderStore {
    /// 本机回合的专用代理，只接收同进程绑定的供应商和模型。实际目标与密钥从同一条记录取出，
    /// 即使读钥匙串期间有人修改地址，也不能把原轮次的数据发到新地址。
    pub fn boundTextRouter(
        self: &Arc<Self>,
        token: String,
        selected: OfflineProviderView,
        upstream: String,
        protocol: ModelProtocol,
    ) -> Router {
        let router = customRouter(self.clone(), token.clone());
        let state = Arc::new(ProviderBinding {
            store: self.clone(),
            token: Zeroizing::new(token),
            selected,
            upstream,
            protocol,
        });
        router.layer(from_fn(move |request: Request, next: Next| {
            let state = state.clone();
            async move { state.dispatch(request, next).await }
        }))
    }
}

struct ProviderBinding {
    store: Arc<OfflineProviderStore>,
    token: Zeroizing<String>,
    selected: OfflineProviderView,
    upstream: String,
    protocol: ModelProtocol,
}

impl ProviderBinding {
    fn allows(&self, request: &EmbeddedTextModel, row: &OfflineProviderView) -> bool {
        use ModelProtocol as M;
        use OfflineProviderProtocol as P;
        let protocolAllowed = matches!(
            (row.protocol, self.protocol),
            (P::Openai, M::OpenAiCompletions | M::OpenAiResponses)
                | (P::OpenaiCompletions, M::OpenAiCompletions)
                | (P::OpenaiResponses, M::OpenAiResponses)
                | (P::Anthropic, M::AnthropicMessages)
        );
        let model = row
            .models
            .iter()
            .find(|m| m.id == self.upstream && m.modelType == OfflineModelType::Text);
        row.enabled
            && row.createdAt == self.selected.createdAt
            && row.updatedAt == self.selected.updatedAt
            && row.protocol == self.selected.protocol
            && row.baseUrl == self.selected.baseUrl
            && protocolAllowed
            && request.id == self.upstream
            && request.protocol == self.protocol
            && model.is_some_and(|m| {
                self.selected.models.iter().any(|s| s == m)
                    && m.streaming != Some(false)
                    && (!request.tools || m.toolCalls != Some(false))
                    && !request
                        .thinking
                        .as_ref()
                        .zip(m.reasoningLevels.as_ref())
                        .is_some_and(|(v, levels)| !levels.is_empty() && !levels.contains(v))
                    && !request
                        .contextWindow
                        .zip(m.contextWindow)
                        .is_some_and(|(n, max)| n as u64 > max)
                    && !request
                        .maxOutputTokens
                        .zip(m.maxOutputTokens)
                        .is_some_and(|(n, max)| n as u64 > max)
            })
    }

    async fn dispatch(&self, mut request: Request, next: Next) -> Response {
        if !verifyControlAuth(request.headers(), &self.token) {
            return axum::http::StatusCode::FORBIDDEN.into_response();
        }
        let fail =
            |err: ModelError| modelErrorResponse(err.clone(), modelErrorDefaultMessage(&err));
        let Some(selection) = request.extensions().get::<EmbeddedTextModel>() else {
            return fail(ModelError::Denied);
        };
        let preflight = request.uri().path() == "/_control/model/custom/preflight";
        if !preflight
            && !request
                .uri()
                .path()
                .starts_with(&format!("/m/custom/{}/", self.selected.id))
        {
            return fail(ModelError::Denied);
        }
        let key = if preflight {
            Zeroizing::new(String::new())
        } else {
            let (record, bytes) = match self.store.resolveForProxy(&self.selected.id, None).await {
                Ok(pair) => pair,
                Err(e) => return providerErrorResponse(e),
            };
            if !record.enabled
                || record.baseUrl != self.selected.baseUrl
                || record.protocol != self.selected.protocol
            {
                return fail(ModelError::Conflict);
            }
            let Ok(key) =
                std::str::from_utf8(bytes.as_deref().map(Vec::as_slice).unwrap_or_default())
            else {
                return fail(ModelError::Invalid);
            };
            Zeroizing::new(key.to_owned())
        };
        let rows = match self.store.list().await {
            Ok(rows) => rows,
            Err(e) => return providerErrorResponse(e),
        };
        if !rows
            .iter()
            .find(|row| row.id == self.selected.id)
            .is_some_and(|row| self.allows(selection, row))
        {
            return fail(ModelError::Conflict);
        }
        // 复用 B4 的内部扩展、协议构造、流与凭据脱敏；授权的地址及密钥只供本次请求。
        let userAgent = request
            .headers()
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        request.extensions_mut().insert(MagpieBridge {
            v1BaseUrl: self.selected.baseUrl.clone(),
            apiKey: Arc::new(key),
            userAgent,
            provider: Some((
                self.selected.id.clone(),
                self.upstream.clone(),
                self.protocol,
            )),
        });
        next.run(request).await
    }
}

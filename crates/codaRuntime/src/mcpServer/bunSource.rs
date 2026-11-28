//! N3-C 之前的过渡来源：现有 Bun 工具注册在回环地址上提供列表与调用。
//! 地址与令牌只经该代 Bun 的私有代理登记，Bun 退出后调用直接失败，不重试、不补发。
//! ACT: 工具与技能资源暂借 Bun；N3-C 注册原生工具、技能目录迁出后换掉本来源，连同开发开关删除。
use super::source::{CallContext, SourceFuture, ToolSource};
use crate::bridge::ToolBridge;
use parking_lot::RwLock;
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, ContentBlock, ErrorCode, JsonObject, ListResourcesResult, ListToolsResult,
        ReadResourceResult,
    },
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::Arc;
use zeroize::Zeroizing;

#[derive(Deserialize)]
pub(super) struct Endpoint {
    url: String,
    token: Zeroizing<String>,
}

/// 端点随该代 Bun 的工具桥代标识绑定；那一代被撤销或被新一代取代后，端点即失效。
struct Attached {
    endpoint: Endpoint,
    bridge: Arc<ToolBridge>,
    generation: String,
}

impl Attached {
    fn live(&self) -> bool {
        self.bridge
            .current()
            .is_some_and(|g| g.id() == self.generation)
    }
}

enum Failure {
    /// 请求没有送达，工具确定未执行。
    Unavailable,
    /// 已发出但没有拿到完整应答。
    Unknown,
    Protocol(ErrorData),
}

pub(super) struct BunSource {
    endpoint: RwLock<Option<Arc<Attached>>>,
    client: reqwest::Client,
}

impl BunSource {
    pub fn new() -> anyhow::Result<Self> {
        // 工作区的 reqwest 用 rustls-no-provider，不显式给出密码套件时建客户端会 panic。
        // 回调只走回环明文 HTTP，这里给一个不信任任何根证书的配置，HTTPS 一律失败。
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
        Ok(Self {
            endpoint: RwLock::default(),
            client: reqwest::Client::builder()
                .tls_backend_preconfigured(tls)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .pool_max_idle_per_host(0)
                .build()?,
        })
    }

    /// 只接受回环根地址，且只接受仍是当前代的登记：晚到的旧代请求不会覆盖新一代。
    pub fn attach(&self, endpoint: Endpoint, bridge: Arc<ToolBridge>, generation: String) -> bool {
        let valid = url::Url::parse(&endpoint.url).is_ok_and(|url| {
            url.scheme() == "http"
                && url.host_str() == Some("127.0.0.1")
                && url.port().is_some()
                && url.path() == "/"
        }) && endpoint.token.len() >= 32;
        let attached = Attached {
            endpoint,
            bridge,
            generation,
        };
        // 在写锁内核对当前代：新一代开出后，旧代的登记不再生效。
        let mut slot = self.endpoint.write();
        let accepted = valid && attached.live();
        if accepted {
            *slot = Some(Arc::new(attached));
        }
        accepted
    }

    /// 取当前可用端点；该代已退出或被取代时清掉，不再向旧地址发送令牌与参数。
    fn current(&self) -> Option<Arc<Attached>> {
        let attached = self.endpoint.read().clone()?;
        if attached.live() {
            return Some(attached);
        }
        let mut slot = self.endpoint.write();
        if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &attached)) {
            *slot = None;
        }
        None
    }

    async fn send<T: DeserializeOwned>(
        &self,
        action: &str,
        body: Value,
        context: &CallContext,
    ) -> Result<T, Failure> {
        let attached = self.current().ok_or(Failure::Unavailable)?;
        let endpoint = &attached.endpoint;
        let reply = self
            .client
            .post(format!("{}{action}", endpoint.url))
            .header(
                "authorization",
                format!("Bearer {}", endpoint.token.as_str()),
            )
            .header("content-type", "application/json")
            .header("accept-language", &context.locale)
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() {
                    Failure::Unavailable
                } else {
                    Failure::Unknown
                }
            })?;
        if !reply.status().is_success() {
            return Err(Failure::Unknown);
        }
        let bytes = reply.bytes().await.map_err(|_| Failure::Unknown)?;
        let mut value: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::Unknown)?;
        if let Some(error) = value.get("error") {
            let code = error["code"].as_i64().and_then(|c| i32::try_from(c).ok());
            return Err(Failure::Protocol(ErrorData::new(
                ErrorCode(code.ok_or(Failure::Unknown)?),
                error["message"].as_str().unwrap_or_default().to_owned(),
                None,
            )));
        }
        serde_json::from_value(value["result"].take()).map_err(|_| Failure::Unknown)
    }

    async fn read<T: DeserializeOwned>(
        &self,
        action: &str,
        body: Value,
        context: CallContext,
    ) -> Result<T, ErrorData> {
        self.send(action, body, &context)
            .await
            .map_err(|failure| match failure {
                Failure::Protocol(error) => error,
                _ => ErrorData::internal_error("桌面服务未连接", None),
            })
    }
}

impl ToolSource for BunSource {
    fn listTools(&self, context: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(self.read("tools", json!({}), context))
    }

    fn callTool(
        &self,
        name: String,
        arguments: JsonObject,
        context: CallContext,
    ) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            let body = json!({"name":name,"arguments":arguments,"sessionId":context.sessionId});
            let failed = |text| Ok(CallToolResult::error(vec![ContentBlock::text(text)]));
            match self.send("call", body, &context).await {
                Ok(result) => Ok(result),
                Err(Failure::Protocol(error)) => Err(error),
                Err(Failure::Unavailable) => failed("桌面服务未连接"),
                Err(Failure::Unknown) => failed("工具执行结果未知，不要自动重试，先向主人确认"),
            }
        })
    }

    fn listResources(&self, context: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(self.read("resources", json!({}), context))
    }

    fn readResource(
        &self,
        uri: String,
        context: CallContext,
    ) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(self.read("read", json!({"uri":uri}), context))
    }
}

//! 接力的配置与状态。运行状态（连接、局域网地址、已连接客户端）与 `cloudRelay` 配置的唯一写者仍是 Bun，
//! 在 N4-I 接管接力执行路径之前，本模块只做守卫、校验与响应，状态读写经私有适配器转交。
use super::{Control, Fail, Reply, strictObject};
use crate::turn::TurnError;
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_core::gateway::GatewayUpstream;
use parking_lot::RwLock;
use serde_json::{Map, Value};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Config,
    Status,
}

pub struct BackendError {
    pub status: u16,
    pub message: String,
    pub code: Option<String>,
}

#[async_trait]
pub trait RelayBackend: Send + Sync {
    async fn call(&self, op: &str, body: Value, language: &str) -> Result<Value, BackendError>;
}

/// 当前代 Bun 接力控制入口的专用令牌，外壳每代重新生成并经启动握手交给该代 Bun。
pub type RelayControlToken = Arc<RwLock<Option<Zeroizing<String>>>>;

/// ACT: 经 Bun 的私有回环入口（`/_control/native/relay/*`）读写接力状态。配对与接力请求同样从回环进入 Bun，
/// 回环地址不能作为凭据，该入口只认本代专用令牌；网关内部认证头只用于通过 Bun 的连接层。
/// N4-I 把 RelayAgent 与局域网状态收进 Rust 后删除本适配器。
pub struct BunRelay {
    upstream: Arc<OnceLock<GatewayUpstream>>,
    control: RelayControlToken,
    client: reqwest::Client,
}

impl BunRelay {
    pub fn new(
        upstream: Arc<OnceLock<GatewayUpstream>>,
        control: RelayControlToken,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            upstream,
            control,
            client: crate::loopback::clientBuilder()?
                .timeout(Duration::from_secs(30))
                .build()?,
        })
    }
}

fn unavailable() -> BackendError {
    BackendError {
        status: 503,
        message: "服务暂时不可用，请稍后再试".into(),
        code: None,
    }
}

#[async_trait]
impl RelayBackend for BunRelay {
    async fn call(&self, op: &str, body: Value, language: &str) -> Result<Value, BackendError> {
        let (port, token) = self
            .upstream
            .get()
            .and_then(GatewayUpstream::endpoint)
            .ok_or_else(unavailable)?;
        let control = self.control.read().clone().ok_or_else(unavailable)?;
        let mut request = self
            .client
            .post(format!(
                "http://127.0.0.1:{port}/_control/native/relay/{op}"
            ))
            .header("content-type", "application/json")
            .header("accept-language", language)
            .header("x-coda-relay-control", control.as_str())
            .body(serde_json::to_vec(&body).map_err(|_| unavailable())?);
        if let Some(token) = token {
            request = request.header("x-coda-internal-auth", token);
        }
        let response = request.send().await.map_err(|_| unavailable())?;
        if !response.status().is_success() {
            return Err(unavailable());
        }
        let bytes = response.bytes().await.map_err(|_| unavailable())?;
        let envelope: Value = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
        if envelope["ok"] == Value::Bool(true) {
            return Ok(envelope["value"].clone());
        }
        Err(BackendError {
            status: envelope["status"].as_u64().map_or(503, |s| s as u16),
            message: envelope["message"]
                .as_str()
                .unwrap_or("服务暂时不可用，请稍后再试")
                .to_owned(),
            code: envelope["code"].as_str().map(str::to_owned),
        })
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    language: &str,
    input: &Map<String, Value>,
) -> Reply {
    let (name, body) = match op {
        Op::Status => ("status", Value::Object(Map::new())),
        Op::Config => {
            strictObject(
                input,
                &["autoStart", "primaryWorkspace", "primaryDirectory"],
            )?;
            for key in ["autoStart", "primaryWorkspace"] {
                if input.get(key).is_some_and(|v| !v.is_boolean()) {
                    return Err(super::invalidField(key));
                }
            }
            if input
                .get("primaryDirectory")
                .is_some_and(|v| v.as_str().is_none_or(|s| s.encode_utf16().count() > 4096))
            {
                return Err(super::invalidField("primaryDirectory"));
            }
            ("config", Value::Object(input.clone()))
        }
    };
    if let Some(ref link) = control.mobileLink {
        let value = match op {
            Op::Status => link.cloudRelayStatus().await?,
            Op::Config => {
                let autoStart = input.get("autoStart").and_then(Value::as_bool);
                let primaryWorkspace = input.get("primaryWorkspace").and_then(Value::as_bool);
                let primaryDirectory = input
                    .get("primaryDirectory")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                link.updateCloudRelayConfig(autoStart, primaryWorkspace, primaryDirectory)
                    .await?
            }
        };
        return Ok((value, "成功"));
    }
    let value = control
        .relay
        .call(name, body, language)
        .await
        .map_err(|e| -> Fail {
            TurnError {
                status: StatusCode::from_u16(e.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                message: e.message,
                code: e.code,
            }
            .into()
        })?;
    Ok((value, "成功"))
}

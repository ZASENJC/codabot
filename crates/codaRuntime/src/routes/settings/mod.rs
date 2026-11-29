//! N4-D：设置与个性化原生路由（9 个 method/path）与 `settings.json` 单一写者。
//!
//! 接管路径：
//! - `GET /api/settings/get`、`PUT /api/settings/save`
//! - `GET /api/settings/kernelStatus`、`GET /api/settings/systemPrompt`
//! - `GET /api/settings/personalization/get`、`PUT /api/settings/personalization/save`
//! - `POST /api/settings/personalization/clearMemories`、`GET /api/settings/personalization/embeddingModels`
//! - `POST /api/audioTranscription/config`
mod personalization;
mod restricted;
mod store;
mod validate;
mod zod;

pub use store::{MutateOp, SettingsStore, StoreError};

use super::{BackendError, Caller, Control, Fail, RelayControlToken, Reply, guard};
use crate::{
    approval::redactSecrets,
    dispatch::{LocaleService, RequestSource},
    tools::trimJs,
    turn::TurnError,
};
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_core::gateway::GatewayUpstream;
use serde_json::{Map, Value, json};
use std::{
    sync::{Arc, LazyLock, OnceLock},
    time::Duration,
};

static defaultWorkPrompt: LazyLock<String> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/workPrompt.json")))
        .expect("内置默认系统提示词无效")
});

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Get,
    Save,
    KernelStatus,
    SystemPrompt,
    PersonalizationGet,
    PersonalizationSave,
    PersonalizationClearMemories,
    PersonalizationEmbeddingModels,
    AudioTranscriptionConfig,
}

impl Op {
    pub(super) fn noStore(self) -> bool {
        matches!(
            self,
            Self::Get
                | Self::KernelStatus
                | Self::SystemPrompt
                | Self::PersonalizationGet
                | Self::PersonalizationSave
                | Self::PersonalizationClearMemories
                | Self::PersonalizationEmbeddingModels
        )
    }
}

/// 过渡期通知 Bun 重载 MCP 运行时与后台补齐记忆向量的窄适配。
#[async_trait]
pub trait SettingsBackend: Send + Sync {
    async fn reloadMcp(&self, language: &str) -> Result<(), BackendError>;
    async fn indexMemories(&self, language: &str) -> Result<(), BackendError>;
    /// N4-H2 仅开开关而未启用原生 `McpHost` 时，读取 Bun 侧独立 MCP 监听状态；Bun 不在时返回 `None`。
    async fn mcpRuntime(&self) -> Option<Value> {
        None
    }
}

/// ACT: 经 Bun 的私有回环入口（`/_control/native/settings/*`）重载 Bun 侧 MCP 服务并触发后台记忆向量补齐。
/// 与 `BunRelay` 共用外壳每代随机生成、经启动握手交付的专用令牌；Bun 未运行时静默跳过，不阻断断 Bun 场景。
/// N4-E/N5 把 MCP 与嵌入客户端完全收进 Rust 后删除。
pub struct BunSettings {
    upstream: Arc<OnceLock<GatewayUpstream>>,
    control: RelayControlToken,
    client: reqwest::Client,
}

impl BunSettings {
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

    async fn callValue(&self, op: &str, language: &str) -> Result<Option<Value>, BackendError> {
        let Some((port, token)) = self.upstream.get().and_then(GatewayUpstream::endpoint) else {
            return Ok(None);
        };
        let unavailable = || BackendError {
            status: 503,
            message: "服务暂时不可用，请稍后再试".into(),
            code: None,
        };
        let control = self.control.read().clone().ok_or_else(unavailable)?;
        let mut request = self
            .client
            .post(format!(
                "http://127.0.0.1:{port}/_control/native/settings/{op}"
            ))
            .header("content-type", "application/json")
            .header("accept-language", language)
            .header("x-coda-relay-control", control.as_str())
            .body("{}");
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
            return Ok(Some(envelope["value"].clone()));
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

    async fn call(&self, op: &str, language: &str) -> Result<(), BackendError> {
        self.callValue(op, language).await.map(|_| ())
    }
}

#[async_trait]
impl SettingsBackend for BunSettings {
    async fn reloadMcp(&self, language: &str) -> Result<(), BackendError> {
        self.call("reloadMcp", language).await
    }
    async fn indexMemories(&self, language: &str) -> Result<(), BackendError> {
        self.call("indexMemories", language).await
    }
    async fn mcpRuntime(&self) -> Option<Value> {
        self.callValue("mcpRuntime", "zh-CN").await.ok().flatten()
    }
}

pub(super) fn storeFail(error: StoreError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: if status.is_server_error() {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.message
        },
        code: error.code.map(str::to_owned),
    }
    .into()
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    match op {
        Op::Get => getSettings(control, caller).await,
        Op::Save => saveSettings(control, caller, locale, input).await,
        Op::KernelStatus => kernelStatus(caller),
        Op::SystemPrompt => systemPrompt(caller),
        Op::PersonalizationGet => personalization::get(control, caller, locale, input).await,
        Op::PersonalizationSave => personalization::save(control, caller, locale, input).await,
        Op::PersonalizationClearMemories => {
            personalization::clearMemories(control, caller, locale, input).await
        }
        Op::PersonalizationEmbeddingModels => {
            personalization::embeddingModels(control, caller).await
        }
        Op::AudioTranscriptionConfig => {
            audioTranscriptionConfig(control, caller, locale, input).await
        }
    }
}

async fn getSettings(control: &Control, caller: &Caller) -> Reply {
    guard::appRequest(caller)?;
    let store = control.settings.clone();
    let settings = tokio::task::spawn_blocking(move || -> Result<Map<String, Value>, StoreError> {
        let root = store.read()?;
        let mut settings = root
            .get("settings")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if restricted::cleanNodeMenu(&mut settings, store.dataDir())? {
            // 在写队列内重读并清理，避免 GET 清理覆盖并发的 PUT 保存。
            settings = store.updateIf(|map| {
                let mut current = map
                    .get("settings")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let changed = restricted::cleanNodeMenu(&mut current, store.dataDir())?;
                if changed {
                    map.insert("settings".into(), Value::Object(current.clone()));
                }
                Ok((current, changed))
            })?;
        }
        Ok(settings)
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(storeFail)?;

    let mut view = if matches!(caller.source, RequestSource::Local) {
        Value::Object(settings)
    } else {
        redactSecrets(&Value::Object(settings))
    };
    if let Some(obj) = view.as_object_mut() {
        let modelId = obj
            .get("botLastModel")
            .and_then(Value::as_object)
            .and_then(|pick| pick.get("modelId"));
        if restricted::isMagpieModelId(modelId) {
            obj.remove("botLastModel");
        }
    }
    Ok((view, "成功"))
}

async fn saveSettings(
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    let incoming = validate::validateSettingsSave(input, &caller.language, locale)?.clone();
    let source = caller.source.clone();
    let store = control.settings.clone();
    let memory = control.memory.clone();

    let nodeMenu = tokio::task::spawn_blocking(move || -> Result<Value, StoreError> {
        let (memoryEnabled, embeddingModel, nodeMenu) = store.update(|map| {
            let currentStored = map
                .get("settings")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut next = match &source {
                RequestSource::Local => incoming,
                RequestSource::Paired(_) => {
                    restricted::protectDeviceSettings(&incoming, &currentStored)?
                }
                RequestSource::Relay(_) => {
                    restricted::keepDeviceSecrets(&incoming, &currentStored)?
                }
            };
            restricted::sanitizePersistedBotLastModel(&mut next, &currentStored);
            store::stripLegacyKeys(&mut next);
            restricted::cleanNodeMenu(&mut next, store.dataDir())?;

            let personalization = next.get("personalization").and_then(Value::as_object);
            let memoryEnabled = personalization
                .and_then(|p| p.get("memoryEnabled"))
                .is_none_or(|v| v != &Value::Bool(false));
            let embeddingModel = personalization
                .and_then(|p| p.get("embeddingModelId"))
                .and_then(Value::as_str)
                .map(trimJs)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let nodeMenu = next
                .get("general")
                .and_then(Value::as_object)
                .and_then(|g| g.get("nodeMenu"))
                .cloned()
                .unwrap_or(Value::Null);

            map.insert("settings".into(), Value::Object(next));
            Ok((memoryEnabled, embeddingModel, nodeMenu))
        })?;
        store::removeLegacyProvidersDir(store.dataDir())?;
        memory
            .configure(memoryEnabled, embeddingModel.as_deref())
            .map_err(|err| StoreError {
                status: err.status,
                code: None,
                message: err.message,
            })?;
        Ok(nodeMenu)
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(storeFail)?;

    // 写成功后按旧时点对账：原生 mcpServer / mcpAccess / mcpClients（若开关开启）+ Bun MCP 运行时。
    if let Some(mcpServer) = &control.mcpServer {
        mcpServer.reconcile().await;
    } else if let Some(access) = control.mcpAccess.get() {
        access.current();
    }
    if let Some(mcpClients) = &control.mcpClients {
        mcpClients.reconcile().await.map_err(|err| -> Fail {
            let status =
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            TurnError {
                status,
                message: if status.is_server_error() {
                    "服务暂时不可用，请稍后再试".into()
                } else {
                    err.message
                },
                code: None,
            }
            .into()
        })?;
    }
    control
        .settingsBackend
        .reloadMcp(&caller.language)
        .await
        .map_err(|e| -> Fail {
            let status =
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
            TurnError {
                status,
                message: if status.is_server_error() && e.message.is_empty() {
                    "服务暂时不可用，请稍后再试".into()
                } else {
                    e.message
                },
                code: e.code,
            }
            .into()
        })?;

    Ok((json!({ "nodeMenu": nodeMenu }), "设置已保存"))
}

fn kernelStatus(caller: &Caller) -> Reply {
    guard::localClient(caller)?;
    Ok((json!({ "available": true }), "成功"))
}

fn systemPrompt(caller: &Caller) -> Reply {
    guard::appRequest(caller)?;
    Ok((
        json!({
            "defaultSystemPrompt": defaultWorkPrompt.as_str(),
            "maxLength": validate::maxSystemPromptLength,
        }),
        "成功",
    ))
}

async fn audioTranscriptionConfig(
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    let config = validate::validateAudioFields(input, &caller.language, locale)?;
    if !caller.localOwner {
        return Err(TurnError::forbidden("只能在执行设备本机配置音频转写引擎").into());
    }
    validate::checkAudioStrictKeys(input, &caller.language)?;

    let value = json!({
        "engine": config.engine,
        "executablePath": config.executablePath,
        "modelPath": config.modelPath,
    });
    let persisted = value.clone();
    let store = control.settings.clone();
    tokio::task::spawn_blocking(move || {
        store.update(|map| {
            map.insert("audioTranscription".into(), persisted);
            Ok(())
        })
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(storeFail)?;

    Ok((value, "成功"))
}

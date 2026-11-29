//! 插件宿主能力的注入点。
//!
//! `PluginServices` 把四类受信桥交给每次调用的 `Invocation`：
//! - `service`（10 个业务服务、60 个动作）由 N2-B 实现，权威表在 `coda_host::service`；
//! - `browser`、`ffmpeg`、`asr` 由 N2-C 实现（`executors` 模块），协议见 `coda_host` 同名模块；
//! - `extension` 是留给 N2-B 的钩子，用于挂 secretStore、KV、工作区租约与回环路由等实例级能力。
//!
//! 未接入的桥统一返回 503 `SERVICE_UNAVAILABLE`，不回落到 Bun。
mod canvas;
mod question;
mod schema;
mod turn;

pub(crate) use turn::{CallScope, TurnService, maxPendingServiceCalls};

use super::{CallKind, TrustedContext};
use coda_contracts::{HostBrowserInput, HostCapabilities, HostFailure, HostId, HostServiceInput};
use coda_host::{
    AsrBridge, AsrContext, BoxFuture, BrowserBridge, BrowserContext, FfmpegBridge, FfmpegContext,
    Invocation, ServiceBridge, ServiceContext,
};
use serde_json::Value;
use std::sync::Arc;

/// 挂在 `Invocation` 上的实例级能力扩展。只能在宿主构造调用时运行，插件无法触发或替换。
pub trait InvocationExtension: Send + Sync {
    fn extend(
        &self,
        invocation: Invocation,
        context: &TrustedContext,
        kind: CallKind,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
    ) -> Result<Invocation, HostFailure>;
}

#[derive(Clone)]
pub struct PluginServices {
    pub service: Arc<dyn ServiceBridge>,
    pub browser: Arc<dyn BrowserBridge>,
    pub ffmpeg: Arc<dyn FfmpegBridge>,
    pub asr: Arc<dyn AsrBridge>,
    pub extension: Option<Arc<dyn InvocationExtension>>,
}

impl PluginServices {
    /// 全部能力暂不可用。N2-B、N2-C 各自替换自己负责的那一项。
    pub fn unavailable() -> Self {
        let none = Arc::new(Unavailable);
        Self {
            service: none.clone(),
            browser: none.clone(),
            ffmpeg: none.clone(),
            asr: none,
            extension: None,
        }
    }

    pub fn withService(mut self, bridge: Arc<dyn ServiceBridge>) -> Self {
        self.service = bridge;
        self
    }

    pub fn withBrowser(mut self, bridge: Arc<dyn BrowserBridge>) -> Self {
        self.browser = bridge;
        self
    }

    pub fn withFfmpeg(mut self, bridge: Arc<dyn FfmpegBridge>) -> Self {
        self.ffmpeg = bridge;
        self
    }

    pub fn withAsr(mut self, bridge: Arc<dyn AsrBridge>) -> Self {
        self.asr = bridge;
        self
    }

    pub fn withExtension(mut self, extension: Arc<dyn InvocationExtension>) -> Self {
        self.extension = Some(extension);
        self
    }
}

struct Unavailable;

fn unavailable() -> HostFailure {
    HostFailure {
        status: 503,
        code: HostId::try_from("SERVICE_UNAVAILABLE").expect("static host code"),
        message: "该能力尚未接入原生宿主".into(),
    }
}

impl ServiceBridge for Unavailable {
    fn call<'a>(
        &'a self,
        _: &'a ServiceContext,
        _: HostServiceInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async { Err(unavailable()) })
    }
}

impl BrowserBridge for Unavailable {
    fn call<'a>(
        &'a self,
        _: &'a BrowserContext,
        _: HostBrowserInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async { Err(unavailable()) })
    }
}

impl FfmpegBridge for Unavailable {
    fn call<'a>(
        &'a self,
        _: &'a FfmpegContext,
        _: coda_contracts::HostFfmpegInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async { Err(unavailable()) })
    }
}

impl AsrBridge for Unavailable {
    fn call<'a>(
        &'a self,
        _: &'a AsrContext,
        _: coda_contracts::HostAsrInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async { Err(unavailable()) })
    }
}

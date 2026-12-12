//! 插件宿主能力的注入点。
//!
//! `PluginServices` 把四类受信桥交给每次调用的 `Invocation`：
//! - `service`（9 个业务服务、52 个动作）由 N2-B 实现（落点见 `native`），权威表在 `coda_host::service`；
//! - `browser`、`ffmpeg`、`asr` 由 N2-C 实现（`executors` 模块），协议见 `coda_host` 同名模块；
//! - `extension` 是留给 N2-B 的钩子，用于挂 secretStore、KV、工作区租约与回环路由等实例级能力。
//!
//! 未接入的桥统一返回 503 `SERVICE_UNAVAILABLE`，不回落到 Bun。
pub(crate) mod builder;
pub(crate) mod canvas;
mod catalog;
mod common;
mod companion;
#[cfg(feature = "bot")]
pub(crate) mod mailbox;
mod media;
mod native;
pub(crate) mod outbound;
pub(crate) mod question;
mod schema;
pub(crate) mod search;
pub(crate) mod skills;
mod storage;
mod turn;

pub use companion::{CompanionActionHandler, OverlayWindows};
pub use media::MediaTasks;
pub use native::{NativeServices, NativeServicesConfig};
pub(crate) use skills::SkillService;
pub(crate) use storage::{currentAccountScope, openPluginKv};
pub(crate) use turn::{CallScope, TurnService};

use std::time::Duration;
use tokio::sync::Semaphore;

use super::{CallKind, TrustedContext};
use coda_contracts::{HostBrowserInput, HostCapabilities, HostFailure, HostId, HostServiceInput};
use coda_host::{
    AsrBridge, AsrContext, BoxFuture, BrowserBridge, BrowserContext, FfmpegBridge, FfmpegContext,
    Invocation, ServiceBridge, ServiceContext,
};
use crate::{driver::DriverFilePolicy, files::WorkspaceFiles};
use serde_json::Value;
use std::sync::Arc;

pub type PolicyProvider = Arc<dyn Fn() -> anyhow::Result<DriverFilePolicy> + Send + Sync>;

/// 当前回合授予的工作区文件与保护策略，由宿主按已验证入口构造，不来自路由或插件参数。
#[derive(Clone)]
pub struct WorkspaceAccess {
    pub files: Arc<WorkspaceFiles>,
    pub policy: PolicyProvider,
    pub vision: bool,
}

/// 挂在 `Invocation` 上的实例级能力扩展。只能在宿主构造调用时运行，插件无法触发或替换。
pub trait InvocationExtension: Send + Sync {
    fn extend(
        &self,
        invocation: Invocation,
        context: &TrustedContext,
        kind: CallKind,
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        target: &InstanceTarget<'_>,
    ) -> Result<Invocation, HostFailure>;
}

/// 本次调用所属的插件实例，由宿主按已加载的实例填写。
pub struct InstanceTarget<'a> {
    pub pluginId: &'a str,
    pub instanceId: &'a str,
}

/// 实例被撤销（停用、覆盖、卸载、账号退出、关闭）后的清理钩子，在旧实例回收之后调用。
pub trait InstanceLifecycle: Send + Sync {
    fn unloaded<'a>(
        &'a self,
        pluginId: &'a str,
        instanceId: &'a str,
    ) -> coda_host::BoxFuture<'a, ()>;
}

/// 服务桥的在途上限与单次超时（沿用 N5-B 前的取值）；长任务服务（question / media）按具名期限放宽。
pub(crate) const maxPendingServiceCalls: usize = 64;
const serviceTimeout: Duration = Duration::from_secs(110);
const questionServiceTimeout: Duration = Duration::from_secs(1800);
const mediaServiceTimeout: Duration = Duration::from_secs(660);

struct CancelOnDrop(tokio_util::sync::CancellationToken);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(crate) enum LimitedTarget {
    Turn(Box<TurnService>),
    Shared(Arc<dyn ServiceBridge>),
}

/// 在任意服务桥外套上在途上限与具名超时；超时或外层取消时经 RAII 守卫立即触发本次调用的子取消令牌，
/// 使 `TurnService` 内的阻塞与异步任务（`skills`/`question`/`canvas`/`builder`）感知取消。
pub(crate) struct Limited {
    pub target: LimitedTarget,
    pub permits: Arc<Semaphore>,
}

impl ServiceBridge for Limited {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        input: HostServiceInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            let _permit = self.permits.try_acquire().map_err(|_| HostFailure {
                status: 429,
                code: HostId::try_from("BUSY").expect("static host code"),
                message: "Too many concurrent service calls".into(),
            })?;
            let limit = match input.service {
                coda_contracts::HostServiceInputService::Question => questionServiceTimeout,
                coda_contracts::HostServiceInputService::Media => mediaServiceTimeout,
                _ => serviceTimeout,
            };
            let outcome = match &self.target {
                LimitedTarget::Turn(turn) => {
                    let callCancel = turn.scope.cancel.child_token();
                    let _guard = CancelOnDrop(callCancel.clone());
                    tokio::time::timeout(limit, turn.callWithCancel(context, input, callCancel))
                        .await
                }
                LimitedTarget::Shared(inner) => {
                    tokio::time::timeout(limit, inner.call(context, input)).await
                }
            };
            outcome.unwrap_or_else(|_| {
                Err(HostFailure {
                    status: 504,
                    code: HostId::try_from("TIMEOUT").expect("static host code"),
                    message: "Service call timed out".into(),
                })
            })
        })
    }
}

#[derive(Clone)]
pub struct PluginServices {
    pub service: Arc<dyn ServiceBridge>,
    pub browser: Arc<dyn BrowserBridge>,
    pub ffmpeg: Arc<dyn FfmpegBridge>,
    pub asr: Arc<dyn AsrBridge>,
    pub routes: Option<Arc<super::routes::LoopbackRouteManager>>,
    pub native: Option<Arc<NativeServices>>,
    pub extension: Option<Arc<dyn InvocationExtension>>,
    pub lifecycle: Option<Arc<dyn InstanceLifecycle>>,
    pub profile: String,
}

impl PluginServices {
    pub(crate) fn nativeMedia(&self) -> Option<&crate::media::NativeMediaTasks> {
        self.native.as_ref()?.media.as_deref()
    }

    /// 全部能力暂不可用。N2-B、N2-C 各自替换自己负责的那一项。
    pub fn unavailable() -> Self {
        let none = Arc::new(Unavailable);
        Self {
            service: none.clone(),
            browser: none.clone(),
            ffmpeg: none.clone(),
            asr: none,
            routes: None,
            native: None,
            extension: None,
            lifecycle: None,
            profile: "default".into(),
        }
    }

    /// 原生业务服务加实例级存储、回环路由与清理（N2-B / N2-B2）。浏览器、ffmpeg、ASR 仍由 N2-C 的桥接入。
    pub fn native(config: NativeServicesConfig) -> Self {
        let routes = Arc::new(super::routes::LoopbackRouteManager::new());
        let native = NativeServices::new(&config, routes.clone());
        let profile = config.profile.clone();
        let storage = Arc::new(storage::InstanceStorage {
            root: config.dataRoot.join("pluginKv"),
            profile: config.profile,
        });
        let mut services = Self::unavailable().withService(native.clone());
        services.routes = Some(routes);
        services.native = Some(native.clone());
        services.extension = Some(storage);
        services.lifecycle = Some(native);
        services.profile = profile;
        services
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

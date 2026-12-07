//! 进程级业务服务分派。`isAllowedServiceAction` 与参数校验在 `coda_host` 的 `Invocation` 里已做过一遍；
//! 这里按服务落点分派，不经 HTTP 回 Bun。回合内的 `question`、`canvas`、`skills`、`assets`、`pluginBuilder`
//! 由 `turn::TurnService` 处理，后台调用没有回合通道，对这五个服务一律 403。
//!
//! 60 个动作的落点：
//! - 已原生（44）：`question`(1)、`canvas`(18)、`skills`(4)、`assets`(8，复用 `routes::files::assets`)、
//!   `pluginBuilder`(3，原生 v2 编译、安装与工作区源码同步)、`search`(1)、`modelCatalog`(1)、
//!   `companionWindow`(6，按插件实例隔离，互动三项见 `companion.rs` 的 ACT)、
//!   `media` 只读两项（`listModels`、`musicConnectionStatus`）；
//! - 返回 503（16）：`media` 持久化/上游任务 15 项（归属 N4-E，边界见 `media.rs`）、
//!   `mailboxDelivery`(1，归属 N2-B2 的后台入口)。
use super::{
    InstanceLifecycle, catalog,
    common::{arguments, badRequest, forbidden},
    companion::{Companion, OverlayWindows, emptyArguments, stateArgument},
    media::{self, MediaTasks},
    search,
};
#[cfg(feature = "bot")]
use super::{companion::CompanionActionHandler, mailbox};
#[cfg(feature = "bot")]
use crate::desktop::DesktopHost;
use crate::{
    model::ModelAuthority,
    plugins::routes::LoopbackRouteManager,
};
use coda_contracts::{HostFailure, HostServiceInput, HostServiceInputService};
use coda_core::{desktopAccount::DesktopAccountAuthority, offlineProviders::OfflineProviderStore};
use coda_host::{BoxFuture, ServiceBridge, ServiceContext};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct NativeServicesConfig {
    pub dataRoot: PathBuf,
    pub account: Option<Arc<DesktopAccountAuthority>>,
    pub providers: Option<Arc<OfflineProviderStore>>,
    pub model: Option<ModelAuthority>,
    /// 悬浮窗口由外壳管理；没有时桌宠只有本机悬浮页服务，`nativeWindow` 为假。
    pub overlay: Option<Arc<dyn OverlayWindows>>,
    /// 区分开发与正式的存储命名空间，同 `OfflineProviderStore` 的凭据库配置。
    pub profile: String,
}

pub struct NativeServices {
    account: Option<Arc<DesktopAccountAuthority>>,
    providers: Option<Arc<OfflineProviderStore>>,
    model: Option<ModelAuthority>,
    companion: Companion,
    routes: Arc<LoopbackRouteManager>,
    // 类型擦除断开 `DesktopHost → PluginRuntime → PluginServices → NativeServices → DesktopHost` 环。
    #[cfg(feature = "bot")]
    desktopHost: parking_lot::RwLock<Option<Arc<dyn std::any::Any + Send + Sync>>>,
    media: parking_lot::RwLock<Arc<dyn MediaTasks>>,
}

impl NativeServices {
    pub fn new(config: &NativeServicesConfig, routes: Arc<LoopbackRouteManager>) -> Arc<Self> {
        Arc::new(Self {
            account: config.account.clone(),
            providers: config.providers.clone(),
            model: config.model.clone(),
            companion: Companion::new(config.dataRoot.clone(), config.overlay.clone()),
            routes,
            #[cfg(feature = "bot")]
            desktopHost: parking_lot::RwLock::new(None),
            media: parking_lot::RwLock::new(Arc::new(media::Pending)),
        })
    }

    /// N4-E 实现媒体任务后注入，同一组方法也给 `/api/ai/media/*` 使用。
    pub fn withMedia(&self, tasks: Arc<dyn MediaTasks>) {
        *self.media.write() = tasks;
    }

    /// N2-B2：注入桌面宿主供 `mailboxDelivery` 写入主 Coda 会话。
    #[cfg(feature = "bot")]
    pub fn attachDesktopHost(&self, host: Arc<DesktopHost>) {
        let erased: Arc<dyn std::any::Any + Send + Sync> = host;
        *self.desktopHost.write() = Some(erased);
    }

    /// N2-B2：绑定悬浮页互动（摸头/投喂/休息）到插件实例入站执行。
    #[cfg(feature = "bot")]
    pub(crate) fn setCompanionActionHandler(&self, handler: CompanionActionHandler) {
        self.companion.setActionHandler(handler);
    }

    async fn dispatch(
        &self,
        context: &ServiceContext,
        input: HostServiceInput,
    ) -> Result<Value, HostFailure> {
        let action = input.action.as_str().to_owned();
        let service = input.service;
        let args = arguments(input);
        match service {
            HostServiceInputService::Search => search::query(args).await,
            HostServiceInputService::ModelCatalog => {
                emptyArguments(&args)?;
                catalog::list(self.model.as_ref(), self.providers.as_deref()).await
            }
            HostServiceInputService::CompanionWindow => {
                self.companion(context, &action, args).await
            }
            HostServiceInputService::Media => {
                let Some(workspace) = context.workspaceId.as_deref().map(Path::new) else {
                    return Err(forbidden("当前宿主回合未开放媒体服务"));
                };
                let args = media::validate(&action, args)?;
                match action.as_str() {
                    "listModels" => {
                        media::listModels(
                            workspace,
                            self.account.as_deref(),
                            self.providers.as_deref(),
                        )
                        .await
                    }
                    "musicConnectionStatus" => {
                        let siteId = args.get("siteId").and_then(Value::as_str);
                        media::musicConnectionStatus(workspace, siteId)
                    }
                    _ => {
                        let tasks = self.media.read().clone();
                        tasks.call(context, &action, args).await
                    }
                }
            }
            HostServiceInputService::MailboxDelivery => {
                #[cfg(feature = "bot")]
                {
                    let host = self
                        .desktopHost
                        .read()
                        .as_ref()
                        .and_then(|h| h.clone().downcast::<DesktopHost>().ok());
                    mailbox::handleServiceCall(host.as_ref(), context, &action, args).await
                }
                #[cfg(not(feature = "bot"))]
                {
                    let _ = (context, &action, args);
                    Err(forbidden("当前产品未启用邮箱后台投递"))
                }
            }
            HostServiceInputService::Question
            | HostServiceInputService::Canvas
            | HostServiceInputService::Skills
            | HostServiceInputService::Assets
            | HostServiceInputService::PluginBuilder => Err(forbidden("当前调用没有回合通道")),
        }
    }

    async fn companion(
        &self,
        context: &ServiceContext,
        action: &str,
        args: serde_json::Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        let pluginId = &context.pluginId;
        let instanceId = &context.instanceId;
        match action {
            "loadState" => {
                emptyArguments(&args)?;
                self.companion.loadState(pluginId, instanceId).await
            }
            "saveState" => {
                self.companion
                    .saveState(pluginId, instanceId, &stateArgument(args)?)
                    .await
            }
            "open" => self.companion.open(pluginId, instanceId, args).await,
            "close" => {
                emptyArguments(&args)?;
                self.companion.close(instanceId).await
            }
            "sync" => self.companion.sync(instanceId, stateArgument(args)?).await,
            "status" => {
                emptyArguments(&args)?;
                self.companion.status(instanceId).await
            }
            _ => Err(badRequest("无效的服务动作")),
        }
    }
}

impl ServiceBridge for NativeServices {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        input: HostServiceInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(self.dispatch(context, input))
    }
}

impl InstanceLifecycle for NativeServices {
    /// 任意持有悬浮页、悬浮窗口或回环路由的插件实例在停用、覆盖、卸载、账号退出或宿主关闭时按实例隔离回收。
    fn unloaded<'a>(&'a self, _: &'a str, instanceId: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let _ = self.companion.close(instanceId).await;
            self.routes.revokeInstance(instanceId).await;
        })
    }
}

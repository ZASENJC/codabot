//! 进程级业务服务分派。`isAllowedServiceAction` 与参数校验在 `coda_host` 的 `Invocation` 里已做过一遍；
//! 这里按服务落点分派，不经 HTTP 回 Bun。回合内的 `question`、`canvas`、`skills` 由 `turn::TurnService`
//! 处理，后台调用没有回合通道，对这三个服务一律 403。
//!
//! 60 个动作的落点：
//! - 已原生：`question`(1)、`canvas`(18)、`skills`(4)、`search`(1)、`modelCatalog`(1)、
//!   `companionWindow`(6，互动三项见 `companion.rs` 的 ACT)；
//! - 返回 503：`media`(17，归属 N4-E，边界见 `media.rs`)、`pluginBuilder`(3，归属 N2-D)、
//!   `mailboxDelivery`(1，归属 N2-B2 的后台入口)、`assets`(8，等 N4-B 的素材业务合入后复用)。
use super::{
    InstanceLifecycle, catalog,
    common::{arguments, badRequest, forbidden, unavailable},
    companion::{Companion, OverlayWindows, emptyArguments, stateArgument},
    media::{self, MediaTasks},
    search,
};
use coda_contracts::{HostFailure, HostServiceInput, HostServiceInputService};
use coda_core::desktopAccount::DesktopAccountAuthority;
use coda_host::{BoxFuture, ServiceBridge, ServiceContext};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};

pub struct NativeServicesConfig {
    pub dataRoot: PathBuf,
    pub account: Option<Arc<DesktopAccountAuthority>>,
    /// 悬浮窗口由外壳管理；没有时桌宠只有本机悬浮页服务，`nativeWindow` 为假。
    pub overlay: Option<Arc<dyn OverlayWindows>>,
    /// 区分开发与正式的存储命名空间，同 `OfflineProviderStore` 的凭据库配置。
    pub profile: String,
}

pub struct NativeServices {
    account: Option<Arc<DesktopAccountAuthority>>,
    companion: Companion,
    media: parking_lot::RwLock<Arc<dyn MediaTasks>>,
}

impl NativeServices {
    pub fn new(config: &NativeServicesConfig) -> Arc<Self> {
        Arc::new(Self {
            account: config.account.clone(),
            companion: Companion::new(config.dataRoot.clone(), config.overlay.clone()),
            media: parking_lot::RwLock::new(Arc::new(media::Pending)),
        })
    }

    /// N4-E 实现媒体任务后注入，同一组方法也给 `/api/ai/media/*` 使用。
    pub fn withMedia(&self, tasks: Arc<dyn MediaTasks>) {
        *self.media.write() = tasks;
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
                let Some(account) = &self.account else {
                    return Err(unavailable("账号服务未启用"));
                };
                catalog::list(account).await
            }
            HostServiceInputService::CompanionWindow => self.companion(&action, args).await,
            HostServiceInputService::Media => {
                let args = media::validate(&action, args)?;
                let tasks = self.media.read().clone();
                tasks.call(context, &action, args).await
            }
            HostServiceInputService::MailboxDelivery => {
                Err(unavailable("后台能力尚未原生接入（归属 N2-B2）"))
            }
            HostServiceInputService::PluginBuilder => {
                Err(unavailable("插件构建器尚未原生接入（归属 N2-D）"))
            }
            HostServiceInputService::Assets => Err(unavailable(
                "素材服务尚未原生接入（等待 N4-B 的素材业务合入）",
            )),
            HostServiceInputService::Question
            | HostServiceInputService::Canvas
            | HostServiceInputService::Skills => Err(forbidden("当前调用没有回合通道")),
        }
    }

    async fn companion(
        &self,
        action: &str,
        args: serde_json::Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        match action {
            "loadState" => {
                emptyArguments(&args)?;
                self.companion.loadState().await
            }
            "saveState" => self.companion.saveState(&stateArgument(args)?).await,
            "open" => self.companion.open(args).await,
            "close" => {
                emptyArguments(&args)?;
                self.companion.close().await
            }
            "sync" => self.companion.sync(stateArgument(args)?).await,
            "status" => {
                emptyArguments(&args)?;
                self.companion.status().await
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
    /// 桌宠插件被停用、覆盖、卸载或宿主关闭时收起悬浮页与窗口。
    fn unloaded<'a>(&'a self, pluginId: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if pluginId == "fishPet" {
                let _ = self.companion.close().await;
            }
        })
    }
}

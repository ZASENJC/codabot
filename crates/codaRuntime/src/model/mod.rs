//! 一次产品回合共享一个绑定。宿主提供可信设备来源和经项目契约验证的清单，
//! 模型权威自己读取权益、供应商或本机桥接，密钥不参与可序列化的模型描述。
#![allow(non_snake_case, non_upper_case_globals)]
mod catalog;
mod embedding;
mod project;
mod routes;
pub(crate) use project::project;
pub(crate) use catalog::{CatalogError, official};
pub(crate) use embedding::CustomEmbedder;
#[cfg(feature = "science")]
pub(crate) use embedding::embedTexts;
pub(crate) use routes::isEmbedding;

use anyhow::{Context as _, Result, ensure};
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountError, DesktopAccountSnapshot},
    model::{DeviceAccess, ModelError, ModelProtocol},
    modelProxy::{MagpieBridge, customRouter, onlineRouter},
    offlineProviders::{OfflineProviderError, OfflineProviderStore, OfflineProviderView},
    oidc::Tenant,
};
use coda_kernel::{
    KernelError,
    embedded::{
        BoxFuture, CancellationToken, ModelDelta, ModelReply, ModelRequest, ModelTransport,
    },
    transport::{DesktopModelGrant, DesktopModelProxy, DesktopModelTransport, Target},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelDescription {
    pub modelId: String,
    pub protocol: ModelProtocol,
    pub vision: bool,
    pub toolCalls: bool,
    pub contextWindow: usize,
    pub maxOutputTokens: usize,
    pub reasoningLevels: Vec<RunOptionsThinkingLevel>,
}

/// 只保存会影响模型选择的清单字段；素材的普通变更不撤销模型选择。
#[derive(Clone, Eq, PartialEq)]
pub struct ProjectBinding {
    pub projectId: String,
    pub cloud: bool,
    pub siteId: Option<Tenant>,
    pub userId: Option<String>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct ModelSelection {
    pub modelId: String,
    pub customProviderId: Option<String>,
    pub project: ProjectBinding,
    pub device: DeviceAccess,
}

/// 宿主的官方目录与协议探测表。前者按精确 ID 查找，后者只作当前来源的协议偏好。
#[derive(Default)]
pub struct CatalogDefaults {
    pub preferred: Option<ModelProtocol>,
    pub contextWindow: Option<usize>,
    pub maxOutputTokens: Option<usize>,
    pub reasoningLevels: Vec<RunOptionsThinkingLevel>,
}

/// 只可根据已启用供应商的 ID、地址、修订及该上游模型查询。此表不能增加供应商已登记的模型。
#[derive(Default)]
pub struct ProviderCatalog {
    pub supportedProtocols: Vec<ModelProtocol>,
    pub reasoningLevels: Vec<RunOptionsThinkingLevel>,
}

pub trait ModelInputs: Send + Sync {
    /// 从当前执行设备、工作区、经完整契约校验的清单和当前会话读取，不能接受请求体声明的主人身份。
    fn current(&self) -> BoxFuture<'_, Result<ModelSelection>>;
    /// 账号接力仅可使用受信连接所绑定的桌面账号；重新登录后原请求直接撤销。
    fn relayIdentity(&self) -> Option<(Tenant, String)> {
        None
    }
    fn official(&self, upstream: &str) -> CatalogDefaults;
    fn providerCatalog(
        &self,
        providerId: &str,
        baseUrl: &str,
        updatedAt: u64,
        upstream: &str,
    ) -> ProviderCatalog;
    /// 可选的协议探测结果，只能在所选目录允许的协议中选择。
    fn observedOpenAi(&self, _modelId: &str) -> Option<ModelProtocol> {
        None
    }
}

#[derive(Clone)]
pub struct ModelAuthority {
    account: Arc<DesktopAccountAuthority>,
    providers: Arc<OfflineProviderStore>,
    bridgeHomes: Vec<std::path::PathBuf>,
    appVersion: String,
    usageDataDir: Option<std::path::PathBuf>,
}

impl ModelAuthority {
    /// bridgeHomes 是宿主确定的绝对目录（botHome 优先，其次可选的默认 .coda）。每次沿原路径无链接重开。
    pub fn new(
        account: Arc<DesktopAccountAuthority>,
        providers: Arc<OfflineProviderStore>,
        bridgeHomes: Vec<std::path::PathBuf>,
        appVersion: String,
    ) -> Self {
        Self {
            account,
            providers,
            bridgeHomes,
            appVersion,
            usageDataDir: None,
        }
    }

    pub fn withUsageDir(mut self, dataDir: std::path::PathBuf) -> Self {
        self.usageDataDir = Some(dataDir);
        self
    }

    pub(crate) fn account(&self) -> &Arc<DesktopAccountAuthority> {
        &self.account
    }

    pub async fn open(
        &self,
        inputs: Arc<dyn ModelInputs>,
        workspace: &str,
        cancel: &CancellationToken,
    ) -> Result<BoundModel> {
        tokio::select! { biased; _ = cancel.cancelled() => Err(KernelError("CANCELLED").into()), result = self.openInner(inputs,workspace,true) => result }
    }

    // 外部单聊只为辅助任务提前绑定，允许使用当前账号仍有效的目录。实际请求前后仍强制复核。
    #[cfg(feature = "harness")]
    pub(crate) async fn openAuxiliary(
        &self,
        inputs: Arc<dyn ModelInputs>,
        workspace: &str,
    ) -> Result<BoundModel> {
        self.openInner(inputs, workspace, false).await
    }

    async fn openInner(&self, inputs: Arc<dyn ModelInputs>, workspace: &str, fresh: bool) -> Result<BoundModel> {
        let selection = inputs.current().await?;
        let resolved = self.resolve(&selection, inputs.as_ref(), fresh).await?;
        let proxy = match resolved.provider {
            Some(view) => DesktopModelProxy::inProcess(|token| {
                self.providers.boundTextRouter(
                    token,
                    view,
                    resolved.upstream,
                    resolved.description.protocol,
                )
            }),
            None if selection.customProviderId.is_some() => {
                DesktopModelProxy::inProcess(|token| customRouter(self.providers.clone(), token))
            }
            None => DesktopModelProxy::inProcess(|token| onlineRouter(self.account.clone(), token)),
        };
        let transport = proxy.bind(resolved.grant, workspace).await?;
        ensure!(
            inputs.current().await? == selection,
            KernelError("MODEL_GRANT_CHANGED")
        );
        if let Identity::Account { snapshot, .. } = &resolved.identity {
            self.account.assertAccountSnapshot(snapshot).await?;
        }
        Ok(BoundModel {
            authority: self.clone(),
            inputs,
            workspace: workspace.to_owned(),
            selection,
            identity: resolved.identity,
            description: resolved.description,
            usageMeta: resolved.usageMeta,
            transport,
            revoked: AtomicBool::new(false),
        })
    }
}

// 此快照始终私有。Magpie 的比较包括本轮凭据、地址及 UA，既不序列化也不做 Debug 输出。
#[derive(PartialEq, Eq)]
enum Identity {
    Account {
        snapshot: DesktopAccountSnapshot,
        upstream: String,
        group: Option<String>,
    },
    Provider {
        id: String,
        endpoint: String,
        createdAt: u64,
        updatedAt: u64,
    },
    Magpie {
        bridge: MagpieBridge,
        directoryId: (u64, u64),
    },
}
struct ResolvedModel {
    identity: Identity,
    description: ModelDescription,
    usageMeta: crate::usage::UsageModelInfo,
    grant: DesktopModelGrant,
    upstream: String,
    provider: Option<OfflineProviderView>,
}

pub struct BoundModel {
    authority: ModelAuthority,
    inputs: Arc<dyn ModelInputs>,
    workspace: String,
    selection: ModelSelection,
    identity: Identity,
    description: ModelDescription,
    usageMeta: crate::usage::UsageModelInfo,
    transport: DesktopModelTransport,
    revoked: AtomicBool,
}

impl BoundModel {
    pub fn selectedModel(&self) -> coda_kernel::embedded::Model {
        coda_kernel::embedded::Model {
            id: self.description.modelId.clone(),
            provider: self.selection.customProviderId.clone(),
        }
    }
    pub fn description(&self) -> &ModelDescription {
        &self.description
    }
    pub(crate) fn workspace(&self) -> &str {
        &self.workspace
    }
    pub(crate) fn isLocalOwner(&self) -> bool {
        self.selection.device == DeviceAccess::LocalOwner
    }
    pub(crate) fn isCustom(&self) -> bool {
        self.selection.customProviderId.is_some()
    }
    pub(crate) fn authority(&self) -> &ModelAuthority {
        &self.authority
    }
    pub(crate) fn relayTenant(&self) -> Option<Tenant> {
        self.inputs.relayIdentity().map(|(tenant, _)| tenant)
    }
    /// 保留原会话的工程绑定、设备访问级别、原账号快照、接力身份与目录表，只替换 modelId 重新授权绑定。
    pub(crate) async fn rebind(&self, modelId: &str, cancel: &CancellationToken) -> Result<Self> {
        let changed = KernelError("MODEL_GRANT_CHANGED");
        ensure!(!self.revoked.load(Ordering::Acquire), changed);
        if let Identity::Account { snapshot, .. } = &self.identity {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(KernelError("CANCELLED").into()),
                res = self.authority.account.assertAccountSnapshot(snapshot) => res?,
            }
        }
        struct ReboundInputs {
            base: Arc<dyn ModelInputs>,
            modelId: String,
            expectedProject: ProjectBinding,
            expectedDevice: DeviceAccess,
        }
        impl ModelInputs for ReboundInputs {
            fn current(&self) -> BoxFuture<'_, Result<ModelSelection>> {
                Box::pin(async {
                    let mut selection = self.base.current().await?;
                    ensure!(
                        selection.project == self.expectedProject
                            && selection.device == self.expectedDevice,
                        KernelError("MODEL_GRANT_CHANGED")
                    );
                    let provider = self
                        .modelId
                        .strip_prefix("custom:")
                        .map(|rest| -> Result<String> {
                            let (id, model) =
                                rest.split_once(':').context("自定义模型标识无效")?;
                            ensure!(!id.is_empty() && !model.is_empty(), "自定义模型标识无效");
                            Ok(id.to_owned())
                        })
                        .transpose()?;
                    selection.modelId = self.modelId.clone();
                    selection.customProviderId = provider;
                    Ok(selection)
                })
            }
            fn relayIdentity(&self) -> Option<(Tenant, String)> {
                self.base.relayIdentity()
            }
            fn official(&self, upstream: &str) -> CatalogDefaults {
                self.base.official(upstream)
            }
            fn providerCatalog(
                &self,
                providerId: &str,
                baseUrl: &str,
                updatedAt: u64,
                upstream: &str,
            ) -> ProviderCatalog {
                self.base
                    .providerCatalog(providerId, baseUrl, updatedAt, upstream)
            }
            fn observedOpenAi(&self, modelId: &str) -> Option<ModelProtocol> {
                self.base.observedOpenAi(modelId)
            }
        }
        let inputs: Arc<dyn ModelInputs> = Arc::new(ReboundInputs {
            base: self.inputs.clone(),
            modelId: modelId.to_owned(),
            expectedProject: self.selection.project.clone(),
            expectedDevice: self.selection.device,
        });
        let rebound = self.authority.open(inputs, &self.workspace, cancel).await?;
        ensure!(!self.revoked.load(Ordering::Acquire), changed);
        if let Identity::Account {
            snapshot: origSnap, ..
        } = &self.identity
        {
            if let Identity::Account {
                snapshot: newSnap, ..
            } = &rebound.identity
            {
                ensure!(newSnap == origSnap, changed);
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(KernelError("CANCELLED").into()),
                res = self.authority.account.assertAccountSnapshot(origSnap) => res?,
            }
        }
        Ok(rebound)
    }
    pub async fn revalidate(&self, cancel: &CancellationToken) -> Result<()> {
        let result = tokio::select! { biased; _ = cancel.cancelled() => return Err(KernelError("CANCELLED").into()), result = self.check() => result };
        if let Err(error) = &result {
            let status = error
                .downcast_ref::<ModelError>()
                .map(ModelError::status)
                .or_else(|| {
                    error
                        .downcast_ref::<DesktopAccountError>()
                        .map(DesktopAccountError::status)
                })
                .or_else(|| {
                    error
                        .downcast_ref::<OfflineProviderError>()
                        .map(OfflineProviderError::status)
                });
            if matches!(status, Some(401 | 403 | 404 | 409))
                || error
                    .downcast_ref::<KernelError>()
                    .is_some_and(|e| e.0 == "MODEL_GRANT_CHANGED")
            {
                self.revoked.store(true, Ordering::Release);
                return Err(KernelError("MODEL_GRANT_CHANGED").into());
            }
        }
        result
    }
    async fn check(&self) -> Result<()> {
        let changed = KernelError("MODEL_GRANT_CHANGED");
        ensure!(!self.revoked.load(Ordering::Acquire), changed);
        let selection = self.inputs.current().await?;
        ensure!(self.selection == selection, changed);
        let live = self
            .authority
            .resolve(&selection, self.inputs.as_ref(), true)
            .await?;
        ensure!(
            live.identity == self.identity && live.description == self.description,
            changed
        );
        // 权益读取包含异步 I/O，取回时还要确认发起方和工程仍在相同的选择上。
        ensure!(
            self.inputs.current().await? == selection && !self.revoked.load(Ordering::Acquire),
            changed
        );
        Ok(())
    }
}

impl ModelTransport for BoundModel {
    fn preflight(&self, request: &ModelRequest) -> Result<()> {
        ensure!(
            !self.revoked.load(Ordering::Acquire),
            KernelError("MODEL_GRANT_CHANGED")
        );
        self.transport.preflight(request)
    }
    fn complete<'a>(
        &'a self,
        request: &'a ModelRequest,
        emit: &'a (dyn Fn(ModelDelta) -> Result<()> + Send + Sync),
        cancel: CancellationToken,
    ) -> BoxFuture<'a, Result<ModelReply>> {
        Box::pin(async move {
            self.revalidate(&cancel).await?;
            let reply = self
                .transport
                .complete(request, emit, cancel.clone())
                .await?;
            // 等待首字或流结束期间可能退出账号、撤销权益或断开桥接。失效结果不能交内核写摘要。
            self.revalidate(&cancel).await?;
            if let (Some(dataDir), Some(usage)) = (&self.authority.usageDataDir, &reply.usage) {
                crate::usage::recordModelUsage(
                    dataDir.clone(),
                    self.usageMeta.clone(),
                    crate::usage::TokenUsage {
                        input: usage.input,
                        output: usage.output,
                        cacheRead: usage.cache_read,
                        cacheWrite: usage.cache_write,
                    },
                );
            }
            Ok(reply)
        })
    }
}

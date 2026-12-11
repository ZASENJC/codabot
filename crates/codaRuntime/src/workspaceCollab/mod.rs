//! Coda for Work 协作空间原生运行时枢纽：
//! 统一持有进程唯一的 `WorkspaceAdapter`、`CfDeployer`（内存态 CF Token 会话表）、
//! `CfCardRegistry`（对话流 `cfDeployCard.vue` 安全预检交互等待通道）与外部授权收件箱，
//! 供原生内置工具（`builtinTools::workspace`）、`/api/workspace/*` 路由、本机 MCP 与协作空间工具包授权会话共用。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    driver::{UpdateSink, toolResult},
    registry::control::PageControl,
};
use async_trait::async_trait;
use coda_kernel::embedded::CancellationToken;
use coda_work::{
    CfDeployCardBridge, CfDeployParams, CfDeployResult, CfDeployer, CfPreflightResult,
    NotionImporter, WorkError, WorkResult, WorkspaceAdapter, WorkspacePageOpener,
};
use parking_lot::Mutex;
use serde_json::json;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::sync::oneshot;
use uuid::Uuid;

const cfCardWaitTimeout: Duration = Duration::from_secs(900);

/// 管理对话中 `workspaceCfPreflight` 与 `cfDeployCard.vue` 之间的内存态一次性回调通道。
/// 密钥仅由前端卡片直接提交至本机 `/api/workspace/cf/preflight`，通道只传递脱敏后的 `CfPreflightResult`。
#[derive(Default)]
pub struct CfCardRegistry {
    pending: Mutex<HashMap<String, oneshot::Sender<WorkResult<CfPreflightResult>>>>,
}

impl CfCardRegistry {
    pub fn register(&self) -> (String, oneshot::Receiver<WorkResult<CfPreflightResult>>) {
        let id = format!("cfcard_{}", Uuid::new_v4().simple());
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id.clone(), tx);
        (id, rx)
    }

    pub fn resolve(&self, cardRequestId: &str, result: WorkResult<CfPreflightResult>) -> bool {
        let tx = self.pending.lock().remove(cardRequestId);
        match tx {
            Some(sender) => sender.send(result).is_ok(),
            None => false,
        }
    }

    pub fn abort(&self, cardRequestId: &str) -> bool {
        self.resolve(cardRequestId, Err(WorkError::cancelled()))
    }

    pub fn remove(&self, cardRequestId: &str) {
        self.pending.lock().remove(cardRequestId);
    }
}

struct RemoveCardOnDrop {
    registry: Arc<CfCardRegistry>,
    cardRequestId: String,
}

impl Drop for RemoveCardOnDrop {
    fn drop(&mut self) {
        self.registry.remove(&self.cardRequestId);
    }
}

pub struct WorkspaceHub {
    adapter: Arc<WorkspaceAdapter>,
    deployer: Arc<CfDeployer>,
    notion: Arc<NotionImporter>,
    cfCards: Arc<CfCardRegistry>,
    /// 外部来源的主人授权卡收件箱（workWorkspaceToolkitDesign §4），只在 Coda 桌面订阅时可用。
    approvals: Arc<crate::workspaceToolkit::inbox::WorkspaceApprovals>,
}

impl WorkspaceHub {
    pub fn new(dataRoot: PathBuf, vaultProfile: impl Into<String>) -> WorkResult<Self> {
        let adapter = Arc::new(WorkspaceAdapter::new(dataRoot, vaultProfile)?);
        let deployer = Arc::new(CfDeployer::new(adapter.remoteClient().clone()));
        let notion = Arc::new(NotionImporter::new(adapter.remoteClient().clone()));
        Ok(Self {
            adapter,
            deployer,
            notion,
            cfCards: Arc::new(CfCardRegistry::default()),
            approvals: Arc::new(crate::workspaceToolkit::inbox::WorkspaceApprovals::new()),
        })
    }

    pub fn adapter(&self) -> &Arc<WorkspaceAdapter> {
        &self.adapter
    }

    pub fn deployer(&self) -> &Arc<CfDeployer> {
        &self.deployer
    }

    pub fn notion(&self) -> &Arc<NotionImporter> {
        &self.notion
    }

    pub fn cfCards(&self) -> &Arc<CfCardRegistry> {
        &self.cfCards
    }

    pub(crate) fn approvals(&self) -> &Arc<crate::workspaceToolkit::inbox::WorkspaceApprovals> {
        &self.approvals
    }
}

pub struct HostCfDeployCardBridge {
    pub cfCards: Arc<CfCardRegistry>,
    pub update: Option<UpdateSink>,
}

#[async_trait]
impl CfDeployCardBridge for HostCfDeployCardBridge {
    async fn runPreflightCard(
        &self,
        _deployer: &CfDeployer,
        optionalAccountId: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<CfPreflightResult> {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let (cardRequestId, rx) = self.cfCards.register();
        let _cleanup = RemoveCardOnDrop {
            registry: self.cfCards.clone(),
            cardRequestId: cardRequestId.clone(),
        };

        if let Some(sink) = &self.update {
            let payload = json!({
                "cardRequestId": cardRequestId,
                "accountId": optionalAccountId,
                "waiting": true,
            });
            if let Ok(partial) = toolResult(json!({
                "content": [{ "type": "text", "text": payload.to_string() }],
                "details": payload,
            })) {
                sink(partial);
            }
        }

        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(WorkError::cancelled()),
            _ = tokio::time::sleep(cfCardWaitTimeout) => {
                Err(WorkError::timeout("Cloudflare 安全预检交互卡等待超时，请重试"))
            }
            res = rx => match res {
                Ok(inner) => inner,
                Err(_) => Err(WorkError::cancelled()),
            }
        }
    }

    async fn confirmAndDeploy(
        &self,
        deployer: &CfDeployer,
        adapter: &WorkspaceAdapter,
        sessionId: &str,
        params: CfDeployParams,
        cancel: &CancellationToken,
    ) -> WorkResult<CfDeployResult> {
        let sink = self.update.clone();
        deployer
            .deployWithProgress(adapter, sessionId, params, cancel, move |progress| {
                if let Some(update) = &sink {
                    let payload = json!({
                        "deploying": true,
                        "step": progress.step,
                        "totalSteps": progress.totalSteps,
                        "message": progress.message,
                    });
                    if let Ok(partial) = toolResult(json!({
                        "content": [{ "type": "text", "text": payload.to_string() }],
                        "details": payload,
                    })) {
                        update(partial);
                    }
                }
            })
            .await
    }
}

pub struct HostWorkspaceOpener {
    pub adapter: Arc<WorkspaceAdapter>,
    pub pageControl: Option<Arc<PageControl>>,
    pub mcpTrigger: bool,
}

#[async_trait]
impl WorkspacePageOpener for HostWorkspaceOpener {
    async fn openWorkspace(
        &self,
        workspaceId: &str,
        docId: Option<&str>,
        section: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let _ = self.adapter.getOverview(workspaceId, cancel).await?;
        if self.mcpTrigger
            && let Some(control) = &self.pageControl
            && let Ok(Some(conn)) = control.getConnection(None, None)
        {
            let _ = control
                .callControl(
                    &conn.id,
                    Some(conn.instanceId),
                    "openWorkspace",
                    json!({
                        "workspaceId": workspaceId,
                        "docId": docId,
                        "section": section,
                    }),
                    None,
                    None,
                    cancel,
                )
                .await;
        }
        Ok(())
    }
}

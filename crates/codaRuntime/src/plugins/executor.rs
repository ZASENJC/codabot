//! 授权后的插件工具执行器：构造受信 `Invocation`，驱动 QuickJS 实例，回收旧代结果。
use super::services::{CallScope, WorkspaceAccess};
use super::{CallKind, PluginRuntime, ReadyPlugin, TrustedContext};
use crate::{
    approval::ApprovedCall,
    bridge::{PageInteractions, UpdateSink},
    driver::{ApprovedExecutor, toolResult},
};
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::{Cancellation, ExecuteRequest, PluginError};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub struct PluginExecutor {
    runtime: Arc<PluginRuntime>,
    plugin: ReadyPlugin,
    context: Arc<TrustedContext>,
    pages: Arc<PageInteractions>,
    workspaceAccess: Option<WorkspaceAccess>,
}

impl PluginExecutor {
    pub(super) fn new(
        runtime: Arc<PluginRuntime>,
        plugin: ReadyPlugin,
        context: Arc<TrustedContext>,
        pages: Arc<PageInteractions>,
        workspaceAccess: Option<WorkspaceAccess>,
    ) -> Self {
        Self {
            runtime,
            plugin,
            context,
            pages,
            workspaceAccess,
        }
    }
}

/// 插件抛出的业务错误是工具错误（下一轮推理可见），不是宿主故障。
fn failure(error: &PluginError) -> Result<KernelToolResult> {
    toolResult(json!({
        "content": [{"type": "text", "text": format!("{} ({})", error.message, error.code)}],
        "details": {"status": error.status, "code": error.code},
        "isError": true,
    }))
}

#[async_trait]
impl ApprovedExecutor for PluginExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        self.runtime
            .verify(&self.plugin.instanceId, self.plugin.generation)
            .map_err(|message| anyhow!(message))?;
        let Value::Object(args) = approved.params().clone() else {
            bail!("工具参数必须是对象");
        };
        let serviceCancel = CancellationToken::new();
        let proofs = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let invocation = self
            .runtime
            .invocation(
                &self.plugin,
                &self.context,
                approved.toolCallId(),
                CallKind::Tool,
                Some(CallScope {
                    toolCallId: approved.toolCallId().to_owned(),
                    toolName: approved.name().to_owned(),
                    params: approved.params().clone(),
                    pages: self.pages.clone(),
                    workspace: self.context.workspace.clone(),
                    leaseClient: self.context.leaseClient.clone(),
                    workspaceAccess: self.workspaceAccess.clone(),
                    cancel: serviceCancel.clone(),
                    ownerAsk: self.plugin.builtin
                        && self.plugin.id == "askUser"
                        && approved.name() == "askUser",
                    proofs: proofs.clone(),
                }),
            )
            .map_err(|e| anyhow!("{} ({})", e.message, e.code.as_str()))?;
        // 调用结束或被取消后不再向当前 toolCallId 转发进度。
        let live = Arc::new(AtomicBool::new(true));
        let onUpdate: coda_plugin_host::UpdateCallback = {
            let live = live.clone();
            Arc::new(move |part| {
                if live.load(Ordering::Acquire) {
                    update(part);
                }
            })
        };
        let stop = Cancellation::new();
        let run = self.plugin.loaded.handle.execute(ExecuteRequest {
            invocation: Arc::new(invocation),
            config: (*self.plugin.config).clone(),
            toolName: approved.name().to_owned(),
            args,
            callId: approved.toolCallId().to_owned(),
            cancel: stop.clone(),
            onUpdate: Some(onUpdate),
        });
        tokio::pin!(run);
        let mut stopped = false;
        let outcome = loop {
            tokio::select! {
                result = &mut run => break result,
                _ = cancel.cancelled(), if !stopped => { stop.cancel(); serviceCancel.cancel(); stopped = true; }
                _ = approved.cancelled(), if !stopped => { stop.cancel(); serviceCancel.cancel(); stopped = true; }
            }
        };
        live.store(false, Ordering::Release);
        match outcome {
            Ok(result) => {
                // 内置 askUser 收到的主人回答记作本轮原话，其他插件拿不到凭据。
                let answers: Vec<_> = proofs.lock().drain(..).collect();
                for answer in answers {
                    approved
                        .recordAnswer(answer)
                        .map_err(|error| anyhow!("{error}"))?;
                }
                Ok(approved.finish(result, false))
            }
            Err(_) if stopped => bail!("工具调用已取消"),
            Err(error) if error.code == "CANCELLED" => bail!("工具调用已取消"),
            Err(error) => Ok(approved.finish(failure(&error)?, false)),
        }
    }
}

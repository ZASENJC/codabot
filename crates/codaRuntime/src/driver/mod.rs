//! 单一 C3 回合。宿主提供已授权的模型、工作区、工具与页面。
#![allow(non_snake_case)]
mod history;
mod images;
mod native;
mod operation;
mod projection;
mod tools;
use crate::{
    approval::TurnApproval,
    context::{
        self,
        projection::{ProjectionHost, ProjectionOptions},
    },
    events::EventTarget,
    history::History,
    model::BoundModel,
    steering::Steering,
};
use anyhow::{Result, anyhow, ensure};
use async_trait::async_trait;
use coda_contracts::{KernelContent, RunOptions};
use coda_kernel::{
    Kernel, KernelError,
    embedded::{self as e, CancellationToken},
};
pub use history::DriverHistory;
pub use native::*;
pub(crate) use projection::snapshot;
use serde_json::{Value, json};
use std::{
    num::{NonZeroU16, NonZeroUsize},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tools::Callbacks;
pub use tools::{ApprovedExecutor, DriverTools, ToolEffect, UpdateSink, toolResult};

/// 保留内核发出的结构化错误代号、可选 HTTP 状态与原文，避免拼入字符串丢失机器可读的错误类型。
#[derive(Debug)]
pub struct KernelFailure {
    pub code: String,
    pub message: String,
    pub status: Option<u16>,
    pub noCharge: bool,
}
impl std::fmt::Display for KernelFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            f.write_str(&self.code)
        } else {
            f.write_str(&self.message)
        }
    }
}
impl std::error::Error for KernelFailure {}

/// 工具授权被拒或授权环节失败时内核结束本轮（与迁移前 Bun 路径一致：不把拒绝结果交回模型）。
/// 这是对主人的明确答复，不是服务故障：`code` 固定为内核代号，`message` 只带可给主人看的拒绝原因。
#[derive(Debug)]
pub struct ToolStopped {
    pub code: &'static str,
    pub message: String,
}
impl std::fmt::Display for ToolStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ToolStopped {}

#[async_trait]
pub trait DriverHost: Send + Sync {
    fn allowReadPair(&self) -> bool {
        false
    }
    fn tracksRecovery(&self) -> bool {
        false
    }
    fn checkInheritedReplay(&self, _name: &str, _params: &Value) -> crate::history::Result<()> {
        Ok(())
    }
    async fn emit(&self, event: Value) -> Result<()>;
    fn projection(
        &self,
        history: DriverHistory,
    ) -> Result<(ProjectionOptions, Box<dyn ProjectionHost + Send + '_>)>;
    async fn enterAction(&self, _: &CancellationToken) -> Result<Option<Box<dyn Send + Sync>>> {
        Ok(None)
    }
    async fn beforeAction(&self, cancel: &CancellationToken) -> Result<()> {
        ensure!(!cancel.is_cancelled(), KernelError("ABORTED"));
        Ok(())
    }
    async fn beforeToolStart(&self, _toolName: &str, _toolCallId: &str) {}
    async fn afterToolExecuted(&self, _toolName: &str) {}
    fn stopping(&self) -> bool {
        false
    }
    fn compactEvent(&self, _: context::CompactEvent<'_>) {}
}
pub struct DriverConfig {
    pub approval: Arc<TurnApproval>,
    pub runId: String,
    pub target: EventTarget,
    pub maxRequests: NonZeroU16,
    pub autoCompact: bool,
}
#[derive(Clone)]
pub struct DriverHandles {
    pub history: DriverHistory,
    pub steering: Arc<Steering>,
    pub approval: Arc<TurnApproval>,
    callbacks: Arc<Callbacks>,
}
pub struct WeakDriverHandles {
    history: history::WeakHistory,
    steering: std::sync::Weak<Steering>,
    callbacks: std::sync::Weak<Callbacks>,
}
impl WeakDriverHandles {
    pub fn upgrade(&self) -> Option<DriverHandles> {
        let callbacks = self.callbacks.upgrade()?;
        Some(DriverHandles {
            history: self.history.upgrade()?,
            steering: self.steering.upgrade()?,
            approval: callbacks.approval.clone(),
            callbacks,
        })
    }
}
impl DriverHandles {
    pub fn downgrade(&self) -> WeakDriverHandles {
        WeakDriverHandles {
            history: self.history.downgrade(),
            steering: Arc::downgrade(&self.steering),
            callbacks: Arc::downgrade(&self.callbacks),
        }
    }
    pub async fn replaceTools(&self, runId: &str, next: Arc<DriverTools>) -> Result<()> {
        self.replaceToolsWith(runId, next, || Ok(())).await
    }
    pub async fn replaceToolsWith(
        &self,
        runId: &str,
        next: Arc<DriverTools>,
        persist: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.steering
            .updateTools(runId, || {
                let mut current = self.callbacks.tools.write();
                ensure!(next.revision > current.revision, "STALE_TOOL_REVISION");
                persist()?;
                *current = next;
                Ok(())
            })
            .await
            .map_err(|e| anyhow!(e.message))?
    }
}
pub struct Driver {
    kernel: Kernel,
    handles: DriverHandles,
    transport: Arc<operation::Transport>,
    model: Arc<BoundModel>,
    config: DriverConfig,
    cancel: CancellationToken,
    started: AtomicBool,
    terminal: Arc<parking_lot::Mutex<Vec<Value>>>,
    session: String,
}
impl Driver {
    pub fn open(
        history: History,
        model: Arc<BoundModel>,
        config: DriverConfig,
        tools: Arc<DriverTools>,
        host: Arc<dyn DriverHost>,
        cancel: CancellationToken,
    ) -> Result<Self> {
        ensure!(!cancel.is_cancelled(), KernelError("ABORTED"));
        ensure!(
            model.description().toolCalls || tools.descriptors().is_empty(),
            "MODEL_TOOLS_UNSUPPORTED"
        );
        let cancel = cancel.child_token();
        let session = history.id().to_owned();
        let callbacks = Arc::new(Callbacks {
            history: Default::default(),
            singleImages: Default::default(),
            toolFailure: Default::default(),
            deniedCalls: Default::default(),
            single: config.target == EventTarget::Single,
            session: session.clone(),
            activeRun: parking_lot::RwLock::new(config.runId.clone()),
            host: host.clone(),
            cancel: cancel.clone(),
            approval: config.approval.clone(),
            tools: parking_lot::RwLock::new(tools),
        });
        let track = !callbacks.single && host.tracksRecovery();
        let transport = Arc::new(operation::Transport::new(host));
        let (history, kernel) =
            DriverHistory::open(history, transport.clone(), callbacks.clone(), track)?;
        callbacks
            .history
            .set(history.downgrade())
            .map_err(|_| anyhow!("HISTORY_ALREADY_BOUND"))?;
        let steering = Arc::new(Steering::new(
            kernel.clone(),
            session.clone(),
            Arc::new(history::SteeringLog {
                history: history.clone(),
            }),
            Some(config.approval.clone()),
        ));
        let handles = DriverHandles {
            history,
            steering,
            approval: config.approval.clone(),
            callbacks,
        };
        Ok(Self {
            kernel,
            handles,
            config,
            model,
            cancel,
            transport,
            session,
            started: AtomicBool::new(false),
            terminal: Default::default(),
        })
    }
    pub fn handles(&self) -> DriverHandles {
        self.handles.clone()
    }
    pub fn append(&self, body: Value) -> Result<String> {
        self.handles.history.append(body)
    }
    pub async fn run(&self, options: RunOptions) -> Result<()> {
        self.operation(options, false).await
    }
    pub async fn manualCompact(&self, options: RunOptions) -> Result<()> {
        self.operation(options, true).await
    }
    async fn operation(&self, mut options: RunOptions, compact: bool) -> Result<()> {
        ensure!(options.run_id.as_str() == self.config.runId, "STALE_RUN");
        let model = self.model.description();
        let modelId = options.model.custom_provider_id.as_ref().map_or_else(
            || options.model.model_id.to_string(),
            |p| format!("custom:{}:{}", p.as_str(), options.model.model_id.as_str()),
        );
        ensure!(modelId == model.modelId, KernelError("MODEL_GRANT_CHANGED"));
        let window =
            (model.contextWindow as u64).min(options.context_window.map_or(u64::MAX, |n| n.get()));
        options.context_window = std::num::NonZeroU64::new(window);
        let output = (model.maxOutputTokens as u64)
            .min(options.max_output_tokens.map_or(u64::MAX, |n| n.get()));
        options.max_output_tokens = std::num::NonZeroU64::new(output);
        ensure!(
            !self.started.swap(true, Ordering::AcqRel),
            "RUN_ALREADY_STARTED"
        );
        let hasImages = options
            .content
            .iter()
            .any(|v| matches!(v, KernelContent::Image { .. }));
        let level = options.thinking_level.map(|level| level.to_string());
        let _promptScope = (self.config.autoCompact && !compact)
            .then(|| self.kernel.beginPrompt(&self.session))
            .transpose()?;
        let op = Arc::new(operation::Operation::new(self, options)?);
        *self.transport.operation.write() = Arc::downgrade(&op);
        let mut prompt = context::PromptContext::new(
            op.clone(),
            self.model.clone(),
            self.cancel.clone(),
            self.config.autoCompact || compact,
        );
        if let Some(window) = NonZeroUsize::new(window as usize) {
            prompt = prompt.withContextWindow(window);
        }
        if let Some(output) = NonZeroUsize::new(output as usize) {
            prompt = prompt.withOutput(output, level.as_deref());
        }
        let result = if compact {
            prompt.manualCompact().await
        } else {
            prompt.prompt("", hasImages).await
        };
        self.transport.clear();
        result
    }
    pub async fn finish(self) -> Result<History> {
        self.config.approval.close();
        let tracked = self
            .handles
            .steering
            .finish()
            .await
            .map_err(|e| anyhow!(e.message));
        if let Err(error) = tracked {
            self.handles.history.prepareRepair();
            return Err(error);
        }
        let catchup = async {
            if self.config.target != EventTarget::Single {
                let events = self
                    .handles
                    .steering
                    .deliveredSince(&mut None)
                    .map_err(|e| anyhow!(e.message))?;
                for event in events {
                    self.transport.host.emit(event).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        let history = self.handles.history.finish()?;
        catchup?;
        let terminal = std::mem::take(&mut *self.terminal.lock());
        for event in terminal {
            self.transport.host.emit(event).await?;
        }
        Ok(history)
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.handles.history.abandon();
        self.config.approval.close();
        self.transport.clear();
    }
}

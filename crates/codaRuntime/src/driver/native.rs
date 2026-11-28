use super::*;
use crate::{
    approval::ApprovedCall,
    bridge::{BoundContext, Execution, UpdateSink},
    files::{FilePolicy, ImageOptions, WorkspaceFiles, WorkspaceMode},
    memory::{MemoryContext, MemoryEmbedder, MemoryStore},
    shell::{ShellMode, ShellRequest, runShell},
};
use coda_contracts::KernelToolResult;
use std::{path::PathBuf, time::Duration};

pub struct BridgeExecutor {
    pub context: Arc<BoundContext>,
    pub deadline: Duration,
}
#[async_trait]
impl ApprovedExecutor for BridgeExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        Ok(self
            .context
            .execute(
                Execution {
                    approved,
                    deadline: self.deadline,
                    onUpdate: update,
                },
                &cancel,
            )
            .await?)
    }
}
pub struct DriverFilePolicy {
    pub mode: WorkspaceMode,
    pub protectedPaths: Vec<PathBuf>,
    pub openDocuments: Vec<PathBuf>,
    pub builtinSkills: Vec<String>,
}
pub struct FileExecutor {
    pub files: Arc<WorkspaceFiles>,
    pub policy: Arc<dyn Fn() -> Result<DriverFilePolicy> + Send + Sync>,
    pub image: ImageOptions,
}
fn finished(approved: &ApprovedCall, result: Result<Value>) -> Result<KernelToolResult> {
    let result = result.unwrap_or_else(
        |e| json!({"content":[{"type":"text","text":e.to_string()}],"isError":true}),
    );
    Ok(approved.finish(toolResult(result)?, false))
}
#[async_trait]
impl ApprovedExecutor for FileExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _: UpdateSink,
    ) -> Result<KernelToolResult> {
        let files = self.files.clone();
        let policy = self.policy.clone();
        let image = self.image;
        tokio::task::spawn_blocking(move || {
            let current = policy()?;
            approved.checkActive()?;
            let result = files
                .execute(
                    approved.name(),
                    approved.params(),
                    &FilePolicy {
                        mode: current.mode,
                        protectedPaths: &current.protectedPaths,
                        openDocuments: &current.openDocuments,
                        builtinSkills: &current.builtinSkills,
                    },
                    &image,
                    &cancel,
                )
                .map_err(anyhow::Error::msg);
            finished(&approved, result)
        })
        .await?
    }
}
pub struct ShellExecutor {
    pub cwd: PathBuf,
    pub shellPath: Option<PathBuf>,
    pub mode: ShellMode,
}
#[async_trait]
impl ApprovedExecutor for ShellExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        let (cwd, path, mode) = (self.cwd.clone(), self.shellPath.clone(), self.mode);
        tokio::task::spawn_blocking(move || {
            approved.checkActive()?;
            ensure!(approved.name() == "bash", "TOOL_NOT_ACTIVE");
            let args = approved.params();
            let command = args["command"]
                .as_str()
                .ok_or_else(|| anyhow!("INVALID_COMMAND"))?;
            let timeout = args
                .get("timeout")
                .map(|v| v.as_f64().ok_or_else(|| anyhow!("INVALID_TIMEOUT")))
                .transpose()?;
            let result = runShell(
                ShellRequest {
                    command,
                    cwd: &cwd,
                    shellPath: path.as_deref(),
                    timeout,
                    mode,
                },
                || cancel.is_cancelled() || approved.checkActive().is_err(),
                Some(&mut |v| {
                    if let Ok(part) = toolResult(v) {
                        update(part)
                    }
                }),
            );
            finished(&approved, result.map_err(Into::into))
        })
        .await?
    }
}
pub struct MemoryExecutor {
    pub store: Arc<MemoryStore>,
    pub context: MemoryContext,
    pub embedder: Option<Arc<dyn MemoryEmbedder>>,
}
#[async_trait]
impl ApprovedExecutor for MemoryExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        ensure!(
            approved.name() == "memory" && !cancel.is_cancelled(),
            "TOOL_NOT_ACTIVE"
        );
        let result = self
            .store
            .execute(
                &self.context,
                approved.params().clone(),
                self.embedder.clone(),
            )
            .await;
        finished(&approved, result.map_err(Into::into))
    }
}

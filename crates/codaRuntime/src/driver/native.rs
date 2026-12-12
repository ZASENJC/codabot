use super::*;
use crate::{
    approval::ApprovedCall,
    files::{FilePolicy, ImageOptions, WorkspaceFiles, WorkspaceMode},
    memory::{MemoryContext, MemoryEmbedder, MemoryStore},
    shell::{ShellMode, ShellRequest, runShell, services},
};
use coda_contracts::KernelToolResult;
use std::path::PathBuf;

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
    fn effect(&self, name: &str) -> ToolEffect {
        ToolEffect::files(name)
    }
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
    /// Harness 对话的后台服务归属；有值时 bash 接受 background，并执行 bashOutput、bashStop。
    pub services: Option<services::Owner>,
}
#[async_trait]
impl ApprovedExecutor for ShellExecutor {
    fn effect(&self, name: &str) -> ToolEffect {
        match name {
            "bashOutput" => ToolEffect::Session,
            _ => ToolEffect::External,
        }
    }
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        let (cwd, path, mode) = (self.cwd.clone(), self.shellPath.clone(), self.mode);
        let owner = self.services.clone();
        tokio::task::spawn_blocking(move || {
            approved.checkActive()?;
            let args = approved.params();
            let id = || {
                args.get("id")
                    .map(|v| v.as_str().ok_or_else(|| anyhow!("INVALID_ID")))
                    .transpose()
            };
            match (approved.name(), &owner) {
                ("bash", _) => {}
                ("bashOutput", Some(owner)) => {
                    let result = services::read(owner, id()?);
                    return finished(&approved, Ok(result));
                }
                ("bashStop", Some(owner)) => {
                    let id = id()?.ok_or_else(|| anyhow!("INVALID_ID"))?;
                    let result = services::stopTool(owner, id);
                    return finished(&approved, Ok(result));
                }
                _ => anyhow::bail!("TOOL_NOT_ACTIVE"),
            }
            let command = args["command"]
                .as_str()
                .ok_or_else(|| anyhow!("INVALID_COMMAND"))?;
            let background = match args.get("background") {
                None | Some(Value::Null) => false,
                Some(v) => v.as_bool().ok_or_else(|| anyhow!("INVALID_BACKGROUND"))?,
            };
            if background {
                let owner = owner.as_ref().ok_or_else(|| anyhow!("TOOL_NOT_ACTIVE"))?;
                let result = services::start(owner, command, &cwd, path.as_deref(), || {
                    cancel.is_cancelled() || approved.checkActive().is_err()
                });
                if let Err(error) = &result
                    && matches!(
                        error.kind(),
                        std::io::ErrorKind::Interrupted | std::io::ErrorKind::TimedOut
                    )
                {
                    approved.uncertain();
                }
                return finished(&approved, result.map_err(Into::into));
            }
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
            // 正常非零退出仍有进程回执；超时、被中断或丢失进程输出则不能假定未生效。
            if let Err(error) = &result
                && error.kind() != std::io::ErrorKind::InvalidInput
            {
                approved.uncertain();
            }
            finished(&approved, result.map_err(Into::into))
        })
        .await?
    }
}
pub struct MemoryExecutor {
    pub store: Arc<MemoryStore>,
    pub context: MemoryContext,
    pub embedder: Option<Arc<dyn MemoryEmbedder>>,
    /// 权限连接器：检索到的流程类记忆卡记入本轮，任务卡授权据此匹配。
    pub standing: Option<Arc<dyn crate::approval::StandingGrants>>,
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
        if let (Some(standing), Ok(value)) = (&self.standing, &result) {
            let cards = crate::approval::procedureCards(&value["details"]);
            if !cards.is_empty() {
                standing.noteMemoryCards(cards);
            }
        }
        finished(&approved, result.map_err(Into::into))
    }
}

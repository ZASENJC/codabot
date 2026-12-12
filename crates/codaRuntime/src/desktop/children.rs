use super::*;
use crate::{
    delegation::{ChildReply, ChildTurn, DelegationHost, team::Team},
    history::{History, Selection},
    turn::TurnExecution,
};
use tokio_util::sync::CancellationToken;

pub(super) struct Children {
    exec: Arc<Execution>,
    context: RequestContext,
    modelId: String,
    thinking: Option<String>,
}
impl Children {
    pub(super) fn new(
        exec: Arc<Execution>,
        context: RequestContext,
        modelId: String,
        thinking: Option<String>,
    ) -> Self {
        Self {
            exec,
            context,
            modelId,
            thinking,
        }
    }
}
#[async_trait]
impl DelegationHost for Children {
    async fn run(&self, history: History, child: ChildTurn) -> Result<(History, ChildReply)> {
        if child.forked {
            ensure!(
                !child.tools.iter().any(|t| t == "report"),
                "分叉子回合不得携带 report 工具"
            );
            ensure!(
                child.routing.isForkChild(),
                "分叉子回合缺少分叉路由标记"
            );
        }
        let modelId = child.routing.model["modelId"]
            .as_str()
            .unwrap_or(&self.modelId)
            .to_owned();
        let thinking = child.routing.model["thinkingLevel"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| self.thinking.clone());
        self.exec
            .child(&self.context, &modelId, thinking.as_deref(), history, child)
            .await
    }
    async fn parent(&self, file: &str, row: Value, event: Value) -> Result<()> {
        if let Some(active) = self.exec.host.active(&self.exec.workspace, file) {
            if row["customType"] == "subAgentReport"
                && let Some(queue) = active.steering()
            {
                return queue
                    .report(
                        row["content"].as_str().context("上报正文无效")?.into(),
                        row["details"].clone(),
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!(e.message));
            }
            active.writer().context("父回合尚未就绪")?.append(row)?;
            active.send(event)?;
        } else {
            let dir = self
                .exec
                .host
                .history(&self.exec.workspace, ".agent/sessions", &self.context)
                .map_err(|e| anyhow::anyhow!(e.message))?;
            dir.take(file, Selection::Last)?.appendHost(row)?;
        }
        Ok(())
    }
    async fn team(&self, name: &str, cancel: &CancellationToken) -> Result<Option<Team>> {
        ensure!(!cancel.is_cancelled(), "任务已取消");
        let data = self.exec.host.data.clone();
        let teamName = name.to_owned();
        tokio::task::spawn_blocking(move || crate::registry::teams::openLocalTeam(&data, &teamName))
            .await?
    }
    async fn resources(
        &self,
        team: &str,
        member: &str,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        ensure!(!cancel.is_cancelled(), "任务已取消");
        let data = self.exec.host.data.clone();
        let bundleTools = self.exec.host.bundleTools.clone();
        let protectedRoots = self.exec.host.protectedRoots.clone();
        let teamName = team.to_owned();
        let memberName = member.to_owned();
        let args = args.clone();
        tokio::task::spawn_blocking(move || {
            crate::registry::teams::executeTeamResources(
                &data,
                bundleTools.as_deref(),
                &protectedRoots,
                &teamName,
                &memberName,
                &args,
            )
        })
        .await?
    }
    async fn remote(&self, task: &Value, cancel: CancellationToken) -> Result<Value> {
        let name = task["team"].as_str().context("缺少远端团队名称")?;
        let prompt = task["task"].as_str().context("缺少远端团队任务")?;
        let taskId = task.get("taskId").and_then(Value::as_str);
        let contextId = task.get("contextId").and_then(Value::as_str);
        let (settings, vaultProfile) = {
            let active = self.exec.host.activeRoutes()?;
            let control = active.routes.control();
            (control.settings().clone(), control.vaultProfile().to_owned())
        };
        crate::routes::teams::runRemoteTeam(
            &settings,
            &vaultProfile,
            name,
            prompt,
            taskId,
            contextId,
            cancel,
        )
        .await
    }
}

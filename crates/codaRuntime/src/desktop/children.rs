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
    async fn transport(&self, args: Value, cancel: &CancellationToken) -> Result<Value> {
        Ok(self
            .exec
            .host
            .bridge
            .current()
            .context("桌面团队传输不可用")?
            .team(args, cancel)
            .await?)
    }
}
#[async_trait]
impl DelegationHost for Children {
    async fn run(&self, history: History, child: ChildTurn) -> Result<(History, ChildReply)> {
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
        if self.exec.host.pageControl.is_some() {
            let data = self.exec.host.data.clone();
            let teamName = name.to_owned();
            return tokio::task::spawn_blocking(move || {
                crate::registry::teams::openLocalTeam(&data, &teamName)
            })
            .await?;
        }
        let value = self
            .transport(json!({"action":"open","name":name}), cancel)
            .await?;
        Ok(serde_json::from_value(value)?)
    }
    async fn resources(
        &self,
        team: &str,
        member: &str,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        if self.exec.host.pageControl.is_some() {
            let data = self.exec.host.data.clone();
            let bundleTools = self.exec.host.bundleTools.clone();
            let protectedRoots = self.exec.host.protectedRoots.clone();
            let teamName = team.to_owned();
            let memberName = member.to_owned();
            let args = args.clone();
            return tokio::task::spawn_blocking(move || {
                crate::registry::teams::executeTeamResources(
                    &data,
                    bundleTools.as_deref(),
                    &protectedRoots,
                    &teamName,
                    &memberName,
                    &args,
                )
            })
            .await?;
        }
        self.transport(
            json!({"action":"resources","name":team,"member":member,"args":args}),
            cancel,
        )
        .await
    }
    async fn remote(&self, task: &Value, cancel: CancellationToken) -> Result<Value> {
        let mut args = json!({"action":"remote","name":task["team"],"task":task["task"]});
        for key in ["taskId", "contextId"] {
            if let Some(value) = task.get(key) {
                args[key] = value.clone();
            }
        }
        self.transport(args, &cancel).await
    }
}

//! 已批准的子任务由同一个宿主驱动执行。持久文件、内存团队与远端任务分别持有自己的状态。
#![allow(non_snake_case, non_upper_case_globals)]
pub mod background;
mod fork;
pub mod remote;
pub mod team;
mod tools;
mod work;
use crate::{
    approval::{ApprovedCall, GuardSeed},
    history::{History, HistoryDirectory},
};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;
use team::{MemberRoute, Team};
use tokio_util::sync::CancellationToken;
pub use work::WorkChild;

#[derive(Clone)]
pub struct Delegation {
    pub workspace: String,
    directory: HistoryDirectory,
    file: String,
    pub model: Value,
    tools: Vec<String>,
    teams: Vec<Value>,
    host: Arc<dyn DelegationHost>,
    child: Option<WorkChild>,
    member: Option<MemberRoute>,
    /// 分叉预览开关（只在本机主人的顶层 Work 回合为真）；子回合沿用以保持工具 Schema 与父回合一致。
    forkPreview: bool,
    /// 当前回合是分叉子回合：不上报、不再委派子代理或调用团队，也不做压缩记忆提取。
    forked: bool,
}
pub struct ChildTurn {
    pub prompt: String,
    pub name: String,
    pub tools: Vec<String>,
    pub cancel: CancellationToken,
    pub routing: Delegation,
    /// 子回合安全护栏初值：分叉子回合继承发起回合的污点与本机内容指纹。
    pub seed: GuardSeed,
}
pub struct ChildReply {
    pub status: String,
    pub text: String,
}
#[async_trait]
pub trait DelegationHost: Send + Sync {
    async fn run(&self, history: History, turn: ChildTurn) -> Result<(History, ChildReply)>;
    /// 按文件投递给当前写入者，落盘成功后再发布事件；空闲时先获取历史锁。
    async fn parent(&self, file: &str, row: Value, event: Value) -> Result<()>;
    /// 返回当前可信的已启用团队。None 表示交给受信远端传输按名称查找。
    async fn team(&self, name: &str, cancel: &CancellationToken) -> Result<Option<Team>>;
    async fn remote(&self, task: &Value, cancel: CancellationToken) -> Result<Value>;
    /// 发起回合当前分支（含 pending）的原始 C3 行，供分叉子会话复制。
    async fn branch(&self) -> Result<Vec<Value>> {
        anyhow::bail!("当前入口不支持分叉子代理")
    }
    async fn teamTools(
        &self,
        _team: &str,
        _member: &str,
        hostTools: &[String],
    ) -> Result<Vec<String>> {
        Ok(hostTools.to_vec())
    }
    async fn resources(
        &self,
        team: &str,
        member: &str,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value>;
}
impl Delegation {
    pub fn withTools(&self, tools: Vec<String>) -> Self {
        Self {
            tools,
            ..self.clone()
        }
    }
    pub fn withTeams(&self, teams: Vec<Value>) -> Self {
        Self {
            teams,
            ..self.clone()
        }
    }
    pub fn withHost(&self, host: Arc<dyn DelegationHost>) -> Self {
        Self {
            host,
            ..self.clone()
        }
    }
    pub fn work(
        workspace: String,
        directory: HistoryDirectory,
        file: String,
        model: Value,
        tools: Vec<String>,
        host: Arc<dyn DelegationHost>,
    ) -> Self {
        Self {
            workspace,
            directory,
            file,
            model,
            tools,
            teams: vec![],
            host,
            child: None,
            member: None,
            forkPreview: false,
            forked: false,
        }
    }
    pub fn withForkPreview(self, forkPreview: bool) -> Self {
        Self {
            forkPreview,
            ..self
        }
    }
    pub fn forked(&self) -> bool {
        self.forked
    }
    pub fn withChild(self, child: WorkChild) -> Result<Self> {
        ensure!(self.file == child.file(), "子会话文件不匹配");
        // 续开分叉子会话时恢复限制，并沿用分叉时的工具 Schema（含 context）以保持提示缓存前缀。
        let forked = child.forked();
        Ok(Self {
            forked,
            forkPreview: self.forkPreview || forked,
            child: Some(child),
            ..self
        })
    }
    pub fn event(&self, event: Value) -> Value {
        self.child
            .as_ref()
            .map_or_else(|| event.clone(), |child| child.event(event.clone()))
    }
    pub fn waiting(&self) -> bool {
        self.member
            .as_ref()
            .and_then(|member| member.question.as_ref())
            .is_some_and(|q| q.lock().map_or(true, |q| q.is_some()))
    }
    pub async fn publishState(
        &self,
        child: &WorkChild,
        status: &str,
        result: Option<&str>,
    ) -> Result<()> {
        let row = child.stateRow(status, result);
        let event = json!({"type":"subAgent","agent":row["data"]});
        self.host.parent(child.parentFile(), row, event).await
    }
    async fn run(&self, history: History, mut turn: ChildTurn) -> Result<(History, Value)> {
        for desc in turn.routing.descriptors() {
            if let Some(name) = desc["name"].as_str()
                && !turn.tools.iter().any(|t| t == name)
            {
                turn.tools.push(name.to_owned());
            }
        }
        let before = history.work()?.rows().len();
        let name = turn.name.clone();
        let cancel = turn.cancel.clone();
        let (history, reply) = self.host.run(history, turn).await?;
        let view = history.work()?;
        let rows = view.rows().get(before..).context("子回合历史意外缩短")?;
        let mut usage = emptyUsage();
        for row in rows {
            let msg = &row["message"];
            if row["type"] == "message"
                && (msg["role"] == "assistant" || msg["role"] == "toolResult")
            {
                addUsage(&mut usage, &msg["usage"]);
            }
        }
        let status = if cancel.is_cancelled() {
            "cancelled"
        } else {
            &reply.status
        };
        ensure!(
            [
                "completed",
                "limited",
                "error",
                "cancelled",
                "inputRequired"
            ]
            .contains(&status),
            "子回合未返回终态"
        );
        Ok((
            history,
            json!({"result":{"name":name,"status":status,"result":reply.text},"usage":usage}),
        ))
    }
    async fn workTask(
        &self,
        call: &ApprovedCall,
        name: &str,
        task: &str,
        fork: bool,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let mut spec = json!({"name":name,"task":task,"modelId":self.model["modelId"],"providerId":self.model["providerId"],"thinkingLevel":self.model["thinkingLevel"]});
        // 分叉：先取发起回合的模型可见区间（不含发起消息），子会话建档后整批复制（F-D2、F-D11）。
        let snapshot = if fork {
            let branch = self.host.branch().await?;
            let rows = fork::range(&branch, call.toolCallId())?.to_vec();
            spec["context"] = json!("fork");
            spec["forkedFrom"] =
                json!({"file":self.file,"leafId":rows.last().map(|r| r["id"].clone())});
            Some(rows)
        } else {
            None
        };
        let (child, mut history) = WorkChild::create(&self.directory, &self.file, &spec, &cancel)?;
        self.publishState(&child, "running", None).await?;
        let routing = Self {
            child: Some(child.clone()),
            file: child.file().into(),
            forked: fork,
            ..self.clone()
        };
        let completed = async {
            if let Some(rows) = &snapshot {
                let copied = fork::copy(rows, history.leaf());
                history.appendEntries(&copied)?;
            }
            self.run(
                history,
                ChildTurn {
                    prompt: if fork {
                        fork::prompt(name, task)
                    } else {
                        task.into()
                    },
                    name: name.into(),
                    tools: self.tools.clone(),
                    cancel: child.cancel.clone(),
                    routing,
                    seed: if fork {
                        call.guardSeed()
                    } else {
                        GuardSeed::default()
                    },
                },
            )
            .await
        }
        .await;
        let result = match completed {
            Ok((_, r)) => r,
            Err(err) => failure(name, &err, &cancel),
        };
        self.publishState(
            &child,
            result["result"]["status"].as_str().context("缺少子状态")?,
            result["result"]["result"].as_str(),
        )
        .await?;
        Ok(result)
    }
}
pub(crate) fn emptyUsage() -> Value {
    json!({"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}})
}
fn addUsage(total: &mut Value, increment: &Value) {
    for (key, v) in total.as_object_mut().expect("usage object") {
        if key == "cost" {
            addUsage(v, &increment[key]);
        } else if let Some(n) = increment[key].as_f64() {
            *v = json!(v.as_f64().unwrap_or_default() + n);
        }
    }
}
fn failure(name: &str, err: &anyhow::Error, cancel: &CancellationToken) -> Value {
    json!({"result":{"name":name,"status":if cancel.is_cancelled(){"cancelled"}else{"error"},"result":err.to_string()},"usage":emptyUsage()})
}

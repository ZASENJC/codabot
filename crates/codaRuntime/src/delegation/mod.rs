//! 已批准的子任务由同一个宿主驱动执行。持久文件、内存团队与远端任务分别持有自己的状态。
#![allow(non_snake_case, non_upper_case_globals)]
pub mod background;
pub mod remote;
pub mod team;
mod tools;
mod work;
use crate::{
    approval::{ApprovedCall, InitialTurnGuard},
    history::{History, HistoryDirectory, HistoryReader},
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
    history: Option<HistoryReader>,
    forkPreview: bool,
    workTopLevel: bool,
}
pub struct ChildTurn {
    pub prompt: String,
    pub name: String,
    pub tools: Vec<String>,
    pub cancel: CancellationToken,
    pub routing: Delegation,
    pub forked: bool,
    pub initialGuard: InitialTurnGuard,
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
    pub fn withHistory(&self, history: HistoryReader) -> Self {
        Self {
            history: Some(history),
            ..self.clone()
        }
    }
    pub fn withForkPreview(&self, enabled: bool) -> Self {
        Self {
            forkPreview: enabled,
            ..self.clone()
        }
    }
    pub fn withWorkTopLevel(&self, topLevel: bool) -> Self {
        Self {
            workTopLevel: topLevel,
            ..self.clone()
        }
    }
    pub fn isForkChild(&self) -> bool {
        self.child.as_ref().is_some_and(WorkChild::isFork)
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
            history: None,
            forkPreview: false,
            workTopLevel: false,
        }
    }
    pub fn withChild(self, child: WorkChild) -> Result<Self> {
        ensure!(self.file == child.file(), "子会话文件不匹配");
        Ok(Self {
            child: Some(child),
            history: None,
            forkPreview: false,
            workTopLevel: false,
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
    async fn workTask(&self, name: &str, task: &str, cancel: CancellationToken) -> Result<Value> {
        let spec = json!({"name":name,"task":task,"modelId":self.model["modelId"],"providerId":self.model["providerId"],"thinkingLevel":self.model["thinkingLevel"]});
        let (child, history) = WorkChild::create(&self.directory, &self.file, &spec, &cancel)?;
        self.publishState(&child, "running", None).await?;
        let routing = Self {
            child: Some(child.clone()),
            file: child.file().into(),
            history: None,
            forkPreview: false,
            workTopLevel: false,
            ..self.clone()
        };
        let completed = self
            .run(
                history,
                ChildTurn {
                    prompt: task.into(),
                    name: name.into(),
                    tools: self.tools.clone(),
                    cancel: child.cancel.clone(),
                    routing,
                    forked: false,
                    initialGuard: Default::default(),
                },
            )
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
    async fn forkTask(
        &self,
        call: &ApprovedCall,
        name: &str,
        task: &str,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let historyReader = self.history.clone().context("缺少父会话运行中历史")?;
        let directory = self.directory.clone();
        let file = self.file.clone();
        let spec = json!({
            "name": name,
            "task": task,
            "modelId": self.model["modelId"],
            "providerId": self.model["providerId"],
            "thinkingLevel": self.model["thinkingLevel"]
        });
        let cancelForFork = cancel.clone();
        let toolCallId = call.toolCallId().to_owned();
        let (child, history) =
            tokio::task::spawn_blocking(move || -> Result<(WorkChild, History)> {
                let (parentView, parentLeaf) = historyReader.view()?;
                let branch = parentView.branch(parentLeaf.as_deref())?;
                Ok(WorkChild::createFork(
                    &directory,
                    &file,
                    &spec,
                    &cancelForFork,
                    &branch,
                    &toolCallId,
                )?)
            })
            .await??;
        self.publishState(&child, "running", None).await?;
        let routing = Self {
            child: Some(child.clone()),
            file: child.file().into(),
            history: None,
            workTopLevel: false,
            ..self.clone()
        };
        let prompt = format!(
            "你是从父会话分叉出的独立子代理（任务：{name}），已继承父会话当前分支的上下文。请独立完成以下任务，完成后直接给出最终结论与关键依据，不要再委派子代理。\n\n{task}"
        );
        let completed = self
            .run(
                history,
                ChildTurn {
                    prompt,
                    name: name.into(),
                    tools: self.tools.clone(),
                    cancel: child.cancel.clone(),
                    routing,
                    forked: true,
                    initialGuard: call.guardSnapshot(),
                },
            )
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

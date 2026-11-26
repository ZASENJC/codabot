use super::*;
use crate::{
    bridge::UpdateSink,
    driver::{ApprovedExecutor, toolResult},
};
use coda_contracts::KernelToolResult;
use futures_util::future::join_all;

fn object(props: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":props,"required":required,"additionalProperties":false})
}
fn text(max: usize) -> Value {
    json!({"type":"string","minLength":1,"maxLength":max})
}
fn descriptor(name: &str, description: &str, parameters: Value) -> Value {
    json!({"name":name,"description":description,"parameters":parameters})
}
fn content(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}],"details":{}})
}
fn field<'a>(v: &'a Value, key: &str, max: usize) -> Result<&'a str> {
    let value = v[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= max);
    value.with_context(|| format!("无效字段 {key}"))
}
impl Delegation {
    pub fn descriptors(&self) -> Vec<Value> {
        if let Some(member) = &self.member {
            let mut items = vec![descriptor(
                "teamResources",
                "访问当前团队成员授权范围内的资料",
                object(
                    json!({"action":{"enum":["list","read","write"]},"path":text(1024),"content":{"type":"string"}}),
                    &["action"],
                ),
            )];
            if !member.team.members[&member.name].delegates.is_empty() {
                items.push(descriptor("delegate","将任务并行委派给清单允许的团队成员",object(json!({"tasks":{"type":"array","minItems":1,"items":object(json!({"member":{"enum":member.team.members[&member.name].delegates},"task":text(24000)}),&["member","task"])}}),&["tasks"])));
            }
            if member.question.is_some() {
                items.push(descriptor(
                    "requestInput",
                    "请调用方补充信息并暂停此任务",
                    object(json!({"question":text(8000)}), &["question"]),
                ));
            }
            return items;
        }
        let props = json!({"name":text(80),"task":text(24000),"team":text(128),"taskId":text(512),"contextId":text(512)});
        let tasks =
            |keys: &[&str]| json!({"type":"array","minItems":1,"items":object(props.clone(),keys)});
        let mut run = props.clone();
        run["tasks"] = tasks(&["team", "task"]);
        run["modelId"] = text(512);
        run["thinkingLevel"] = text(64);
        let mut items = vec![
            descriptor(
                "subAgent",
                "并行执行独立的工作台子任务；指定 team 可调用已安装的团队",
                object(json!({"tasks":tasks(&["name","task"])}), &["tasks"]),
            ),
            descriptor(
                "runTeam",
                "通过 team/task 或 tasks 调用团队。仅远端团队可传回 taskId/contextId",
                object(run, &[]),
            ),
        ];
        if self.child.is_some() {
            items.push(descriptor(
                "report",
                "将本轮进度或结论上报给父会话",
                object(json!({"content":text(16000)}), &["content"]),
            ));
        }
        items
    }
    async fn executeTasks(&self, call: &ApprovedCall, cancel: &CancellationToken) -> Result<Value> {
        let name = call.name();
        let params = call.params();
        let single;
        let tasks = if let Some(items) = params["tasks"].as_array() {
            ensure!(
                params.get("team").is_none() && params.get("task").is_none(),
                "不能混用两种任务形式"
            );
            items.as_slice()
        } else {
            ensure!(name == "runTeam", "缺少任务列表");
            single = [params.clone()];
            &single
        };
        ensure!(!tasks.is_empty(), "任务列表为空");
        let mut parent = self.clone();
        if name == "runTeam" {
            for key in ["modelId", "thinkingLevel"] {
                if let Some(v) = params.get(key) {
                    parent.model[key] = v.clone();
                }
            }
        }
        // 完整验证整批后才启动，防止一项越权时其它任务已经产生副作用。
        for task in tasks {
            field(task, "task", 24000)?;
            if name == "delegate" {
                let m = self.member.as_ref().context("不是团队成员")?;
                ensure!(
                    m.team.members[&m.name]
                        .delegates
                        .iter()
                        .any(|s| Some(s.as_str()) == task["member"].as_str()),
                    "不能委派给未授权的成员"
                );
            } else {
                if name == "runTeam" || task.get("team").is_some() {
                    field(task, "team", 128)?;
                }
                if name == "subAgent" || task.get("name").is_some() {
                    field(task, "name", 80)?;
                }
                for k in ["taskId", "contextId"] {
                    if task.get(k).is_some() {
                        field(task, k, 512)?;
                        ensure!(task.get("team").is_some(), "仅远端任务可使用续开标识");
                    }
                }
            }
        }
        let outputs = join_all(
            tasks
                .iter()
                .map(|task| parent.task(call, task, cancel.child_token())),
        )
        .await;
        let mut usage = emptyUsage();
        let mut results = vec![];
        for output in outputs {
            addUsage(&mut usage, &output["usage"]);
            results.push(output["result"].clone());
        }
        let mut out = content(json!({"tasks":results}));
        out["details"] = json!({"codaHostToolResult":1,"details":{},"usage":usage});
        Ok(out)
    }
    async fn task(&self, call: &ApprovedCall, task: &Value, cancel: CancellationToken) -> Value {
        let name = ["name", "member", "team"]
            .iter()
            .find_map(|k| task[k].as_str())
            .unwrap_or_default();
        let prompt = task["task"].as_str().unwrap_or_default();
        let result = async {
            call.checkActive()?;
            ensure!(!cancel.is_cancelled(), "已中断");
            if let Some(route) = &self.member {
                let route = MemberRoute {
                    name: name.into(),
                    question: None,
                    ..route.clone()
                };
                let history = History::newMemory(&self.workspace, None)?;
                return Ok(self.member(history, route, prompt, cancel.clone()).await?.1);
            }
            if let Some(team) = task["team"].as_str() {
                if let Some(team) = self.host.team(team, &cancel).await? {
                    ensure!(
                        task.get("taskId").is_none() && task.get("contextId").is_none(),
                        "本地团队不接受远端任务标识"
                    );
                    return team::TeamRun::new(self.clone(), team)?
                        .run(prompt, cancel.clone(), false)
                        .await;
                }
                let mut remote = remote::RemoteTask::new(
                    task["taskId"].as_str().map(str::to_owned),
                    task["contextId"].as_str().map(str::to_owned),
                );
                let out = self.host.remote(task, cancel.clone()).await?;
                remote.identify(out["taskId"].as_str(), out["contextId"].as_str())?;
                ensure!(
                    matches!(
                        out["status"].as_str(),
                        Some("completed" | "limited" | "error" | "cancelled" | "inputRequired")
                    ),
                    "远端返回无效状态"
                );
                return Ok(json!({"result":out,"usage":emptyUsage()}));
            }
            self.workTask(name, prompt, cancel.clone()).await
        }
        .await;
        match result {
            Ok(mut value) => {
                value["result"]["name"] = json!(name);
                value
            }
            Err(err) => failure(name, &err, &cancel),
        }
    }
    pub async fn execute(&self, call: &ApprovedCall, cancel: CancellationToken) -> Result<Value> {
        call.checkActive()?;
        ensure!(
            !cancel.is_cancelled() && !self.waiting(),
            "任务已暂停或取消"
        );
        ensure!(
            self.descriptors().iter().any(|d| d["name"] == call.name()),
            "工具不属于当前委派上下文"
        );
        let params = call.params();
        match call.name() {
            "report" => {
                let child = self.child.as_ref().context("缺少父会话")?;
                let (row, event) = child.report(field(params, "content", 16000)?);
                let id = event["id"].clone();
                self.host.parent(child.parentFile(), row, event).await?;
                Ok(content(json!({"id":id})))
            }
            "requestInput" => {
                let q = field(params, "question", 8000)?;
                let slot = self
                    .member
                    .as_ref()
                    .and_then(|m| m.question.as_ref())
                    .context("仅协调者可请求输入")?;
                let mut value = slot
                    .lock()
                    .map_err(|_| anyhow::anyhow!("协调者状态不可用"))?;
                ensure!(value.is_none(), "已有待回答的问题");
                *value = Some(q.into());
                Ok(content(json!(format!("等待调用方回答：{q}"))))
            }
            "teamResources" => {
                let route = self.member.as_ref().context("缺少成员")?;
                let action = params["action"].as_str();
                ensure!(
                    matches!(action, Some("list" | "read" | "write")),
                    "无效资料操作"
                );
                if action != Some("list") {
                    let path = field(params, "path", 1024)?;
                    ensure!(
                        !path.contains('\\')
                            && path
                                .split('/')
                                .all(|p| !p.is_empty() && p != ".." && p != "."),
                        "资料路径无效"
                    );
                    ensure!(
                        route.team.members[&route.name]
                            .resources
                            .iter()
                            .any(|root| path == root
                                || path
                                    .strip_prefix(root)
                                    .is_some_and(|tail| tail.starts_with('/'))),
                        "资料不属于当前成员"
                    );
                }
                Ok(content(
                    self.host
                        .resources(&route.team.name, &route.name, params, &cancel)
                        .await?,
                ))
            }
            _ => self.executeTasks(call, &cancel).await,
        }
    }
}
#[async_trait]
impl ApprovedExecutor for Delegation {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        let out = Delegation::execute(self, &approved, cancel).await?;
        Ok(approved.finish(toolResult(out)?, false))
    }
}

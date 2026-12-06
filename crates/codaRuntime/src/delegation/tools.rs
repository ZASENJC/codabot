use super::*;
use crate::driver::{ApprovedExecutor, UpdateSink, toolResult};
use coda_contracts::KernelToolResult;
use futures_util::future::join_all;

fn object(props: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":props,"required":required,"additionalProperties":false})
}
fn text(max: usize) -> Value {
    json!({"type":"string","minLength":1,"maxLength":max})
}
fn descriptor(
    name: &str,
    label: &str,
    description: &str,
    parameters: Value,
    guidelines: Vec<String>,
) -> Value {
    json!({
        "name": name,
        "label": label,
        "description": description,
        "parameters": parameters,
        "promptGuidelines": guidelines,
        "executionMode": "sequential",
    })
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
            let current = &member.team.members[&member.name];
            let mut items = vec![descriptor(
                "teamResources",
                "团队资料",
                "Read or maintain the private resources this member is allowed to use. list returns paths, read returns content, write creates or fully rewrites a text file. Content belongs to this team only and is never registered as a global skill. Changes to member instructions take effect from the next team task. New lessons must be real and general, with no private project content.",
                object(
                    json!({
                        "action": {"enum": ["list", "read", "write"]},
                        "path": text(1024),
                        "content": {"type": "string", "maxLength": 200000}
                    }),
                    &["action"],
                ),
                vec![format!(
                    "This member's private resource scope: {}. On the first task, list first, then read the relevant SKILL.md and references as needed. Never claim to use a skill from its path alone.",
                    json!(current.resources)
                )],
            )];
            if !current.delegates.is_empty() {
                let delegateSummary: Vec<Value> = current
                    .delegates
                    .iter()
                    .filter_map(|name| {
                        member.team.members.get(name).map(|m| {
                            json!({"name": name, "description": m.description})
                        })
                    })
                    .collect();
                items.push(descriptor(
                    "delegate",
                    "团队委派",
                    &format!(
                        "Hand independent tasks to permitted members. Available members: {}. Parallel tasks must not modify the same file or workbench; verify and consolidate the results yourself.",
                        json!(delegateSummary)
                    ),
                    object(
                        json!({
                            "tasks": {
                                "type": "array",
                                "minItems": 1,
                                "items": object(
                                    json!({
                                        "member": {"type": "string", "minLength": 1, "enum": current.delegates},
                                        "task": text(24000)
                                    }),
                                    &["member", "task"]
                                )
                            }
                        }),
                        &["tasks"],
                    ),
                    vec![],
                ));
            }
            if member.question.is_some() {
                items.push(descriptor(
                    "requestInput",
                    "等待补充",
                    "Ask the caller a question when you need more information or explicit authorization. The task pauses until the caller continues the current A2A task. Never treat no answer or silence as consent.",
                    object(json!({"question": text(8000)}), &["question"]),
                    vec![],
                ));
            }
            return items;
        }
        let teamsJson = serde_json::to_string(&self.teams).unwrap_or_else(|_| "[]".into());
        let teamName = json!({"type": "string", "pattern": "^[a-z][a-zA-Z0-9]{0,95}$"});
        let mut subTaskProps = json!({
            "name": {"type": "string", "minLength": 1, "maxLength": 80, "description": "Task name"},
            "task": {"type": "string", "minLength": 1, "maxLength": 24000, "description": "Full task, needed context, relative paths, granted authorizations and expected deliverables; the main conversation history is not inherited"},
            "team": {"type": "string", "pattern": "^[a-z][a-zA-Z0-9]{0,95}$", "description": "Installed team or remote A2A connection name; omit to create a temporary sub-agent"},
            "taskId": {"type": "string", "minLength": 1, "maxLength": 512, "description": "Pass back unchanged to continue a remote A2A task awaiting input"},
            "contextId": {"type": "string", "minLength": 1, "maxLength": 512, "description": "Pass back unchanged to continue a remote A2A conversation"}
        });
        // 预览开关打开时才出现 context；分叉子回合沿用同一开关，工具 Schema 与父回合保持一致。
        if self.forkPreview {
            subTaskProps["task"]["description"] = json!("Full task, needed context, relative paths, granted authorizations and expected deliverables; with context fresh the main conversation history is not inherited, with context fork the sub-agent already sees this conversation and the task only needs the specific instruction");
            subTaskProps["context"] = json!({"type": "string", "enum": ["fresh", "fork"], "description": "fresh (default): start a blank sub-agent. fork: start the sub-agent from a copy of this conversation so far; cannot be combined with team, taskId or contextId"});
        }
        let delegationNote = if self.forkPreview {
            "Fresh sub-agents can delegate further; fork sub-agents cannot report, delegate or run teams."
        } else {
            ""
        };
        let runTaskProps = json!({
            "name": {"type": "string", "minLength": 1, "maxLength": 80, "description": "Task name; defaults to the team name"},
            "team": teamName,
            "task": {"type": "string", "minLength": 1, "maxLength": 24000, "description": "Full task, needed context, relative paths, granted authorizations and expected deliverables; the main conversation history is not inherited"},
            "taskId": {"type": "string", "minLength": 1, "maxLength": 512, "description": "Pass back unchanged to continue a remote A2A task awaiting input"},
            "contextId": {"type": "string", "minLength": 1, "maxLength": 512, "description": "Pass back unchanged to continue a remote A2A conversation"}
        });
        let runProps = json!({
            "team": {"type": "string", "pattern": "^[a-z][a-zA-Z0-9]{0,95}$", "description": "For a single team task: installed local team or remote A2A team name"},
            "task": {"type": "string", "minLength": 1, "maxLength": 24000, "description": "For a single team task: full task description"},
            "name": {"type": "string", "minLength": 1, "maxLength": 80, "description": "Single team task name; defaults to the team name"},
            "taskId": {"type": "string", "minLength": 1, "maxLength": 512, "description": "taskId to pass back when continuing a single remote A2A task"},
            "contextId": {"type": "string", "minLength": 1, "maxLength": 512, "description": "contextId to pass back when continuing a single remote A2A conversation"},
            "tasks": {
                "type": "array",
                "minItems": 1,
                "description": "Multiple team tasks to run in parallel; use either this or top-level team/task",
                "items": object(runTaskProps, &["team", "task"])
            },
            "modelId": {"type": "string", "minLength": 1, "description": "Text model ID for local teams; defaults to the current conversation model"},
            "thinkingLevel": {"type": "string", "enum": ["off", "minimal", "low", "medium", "high", "xhigh", "ultra"], "description": "Thinking level for local teams"}
        });
        let mut hostNames = self.tools.clone();
        if !hostNames.iter().any(|n| n == "subAgent") {
            hostNames.push("subAgent".into());
        }
        let mut items = vec![
            descriptor(
                "subAgent",
                "子任务与团队",
                &format!(
                    "Run delegated independent tasks in parallel. Omit team to create a sub-agent that can continue the conversation and inherits the host tools, including asking questions, further delegation and report; set team to call an installed team or external A2A. Host tools: {}. Teams: {}. Local teams split work per their manifest. No fixed limit on task count, concurrency, turns or total duration; the user can stop them.{}",
                    hostNames.join(", "),
                    teamsJson,
                    if delegationNote.is_empty() { String::new() } else { format!(" {delegationNote}") }
                ),
                object(
                    json!({"tasks": {"type": "array", "minItems": 1, "items": object(subTaskProps, &["name", "task"])}}),
                    &["tasks"],
                ),
                vec![
                    "Do simple tasks yourself. Delegate only independent work, with the needed context and the actual authorizations granted. Parallel tasks must not modify the same file or workbench; run dependent tasks in separate calls.".into(),
                    "Delegation never widens permissions or compute-spending authorization. Remote teams receive the task text: send only what the task needs and what may be shared. They cannot access local tools or unsent files.".into(),
                    "Check results and status. inputRequired means more input is needed: confirm with the user, then continue that remote team with the original taskId/contextId. Errors, cancellation and hitting limits do not mean done; never auto-retry a task that may already have had side effects.".into(),
                ],
            ),
            descriptor(
                "runTeam",
                "调用团队",
                &format!(
                    "Run a task with an installed multi-member team or a remote A2A team. Available teams: {}. Pass team and task for one task, or tasks to run several in parallel.",
                    teamsJson
                ),
                object(runProps, &[]),
                vec![
                    "Give full context, relative paths and expected deliverables. Parallel tasks must not modify the same file or workbench. Remote teams receive only the task text and cannot access local tools or unsent files.".into(),
                    "Check the returned status. inputRequired means the remote team needs more input: confirm with the user, then call again with the original taskId/contextId.".into(),
                ],
            ),
        ];
        if self.child.is_some() && !self.forked {
            items.push(descriptor(
                "report",
                "上报父 Agent",
                "Send important progress or the final conclusion of the current subtask to the parent Agent. The report enters the parent's context; it does not replace direct conversation with the user and does not wake an idle parent Agent.",
                object(
                    json!({
                        "content": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 16000,
                            "description": "Conclusion, progress or issue needing coordination to report to the parent Agent"
                        }
                    }),
                    &["content"],
                ),
                vec![
                    "When the delegated task is done or something needs the parent Agent's coordination, use report to send the actual conclusion, changes, verification status and unfinished items.".into(),
                ],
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
        ensure!(!self.forked, "分叉子代理不能再委派子代理或调用团队");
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
                if let Some(context) = task.get("context") {
                    ensure!(name == "subAgent", "仅 subAgent 接受 context");
                    match context.as_str() {
                        Some("fresh") => (),
                        // 预览开关只由本机主人的顶层 Work 回合带入；子回合与团队成员一律拒绝（F-D6、F-D10）。
                        Some("fork") => {
                            ensure!(self.forkPreview, "分叉子代理未开启");
                            ensure!(
                                self.child.is_none() && self.member.is_none(),
                                "只有顶层对话能发起分叉子代理"
                            );
                            ensure!(
                                ["team", "taskId", "contextId"]
                                    .iter()
                                    .all(|k| task.get(*k).is_none()),
                                "分叉任务不能指定团队或远端续开标识"
                            );
                        }
                        _ => anyhow::bail!("无效字段 context"),
                    }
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
            self.workTask(call, name, prompt, task["context"] == "fork", cancel.clone())
                .await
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

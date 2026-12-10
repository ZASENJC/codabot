use super::*;
use std::collections::HashMap;
use tokio::sync::Mutex;

/// 安装清单与已加载的成员说明由宿主从同一个团队版本取得。
#[derive(Clone, serde::Deserialize)]
pub struct Team {
    pub name: String,
    #[serde(default)]
    pub displayName: String,
    pub entry: String,
    pub members: HashMap<String, Member>,
}
#[derive(Clone, serde::Deserialize)]
pub struct Member {
    #[serde(default)]
    pub description: String,
    pub instructions: String,
    pub tools: Option<Vec<String>>,
    pub delegates: Vec<String>,
    pub resources: Vec<String>,
}
#[derive(Clone)]
pub(super) struct MemberRoute {
    pub team: Arc<Team>,
    pub name: String,
    pub question: Option<Arc<std::sync::Mutex<Option<String>>>>,
}

const excluded: &[&str] = &[
    "subAgent",
    "runTeam",
    "report",
    "askUser",
    "delegate",
    "teamResources",
    "requestInput",
    "loadTools",
    "updateGoal",
    "bash",
    "bashOutput",
    "bashStop",
    "otherAgentMemory",
    "listProjects",
    "openInHarness",
    "workbench",
    "listBots",
    "readBotChat",
    "messageBot",
    "replyInGroup",
    "interruptGroupMember",
    "copyBotFile",
    "routine",
    "listAppOperations",
    "appOperation",
    "literatureSearch",
    "literatureFeed",
    "zoteroLibrary",
    "listScienceProjects",
    "createScienceProject",
    "scienceKnowledge",
    "scienceManuscript",
    "runScienceFigure",
    "scienceOcrWorkflow",
    "openInScience",
    "openScienceProject",
];

pub struct TeamRun {
    team: Arc<Team>,
    parent: Delegation,
    history: Mutex<Option<History>>,
    waiting: std::sync::Mutex<Option<String>>,
}
impl TeamRun {
    pub fn new(parent: Delegation, team: Team) -> Result<Self> {
        // 清单解析已验证引用；驱动再次拒绝缺失成员及循环委派。
        fn visit<'a>(
            team: &'a Team,
            name: &'a str,
            path: &mut Vec<&'a str>,
            done: &mut Vec<&'a str>,
        ) -> Result<()> {
            ensure!(!path.contains(&name), "团队委派形成循环");
            if done.contains(&name) {
                return Ok(());
            }
            let member = team.members.get(name).context("团队成员不存在")?;
            path.push(name);
            for next in &member.delegates {
                visit(team, next, path, done)?;
            }
            path.pop();
            done.push(name);
            Ok(())
        }
        visit(&team, &team.entry, &mut vec![], &mut vec![])?;
        let history = History::newMemory(&parent.workspace, None)?;
        Ok(Self {
            team: Arc::new(team),
            parent,
            history: Mutex::new(Some(history)),
            waiting: Default::default(),
        })
    }
    /// 同一实例在 inputRequired 后接受调用方回答并继续同一内存树。并发续开返回占用。
    pub async fn run(
        &self,
        task: &str,
        cancel: CancellationToken,
        allowInput: bool,
    ) -> Result<Value> {
        ensure!(!task.trim().is_empty(), "团队任务或补充输入为空");
        let mut slot = self
            .history
            .try_lock()
            .map_err(|_| anyhow::anyhow!("EBUSY"))?;
        let mut waiting = self
            .waiting
            .lock()
            .map_err(|_| anyhow::anyhow!("团队状态不可用"))?
            .take();
        let history = slot.take().context("团队任务已结束")?;
        let prompt = if let Some(q) = waiting.take() {
            format!("调用方对 {} 的补充输入：{}", json!(q), json!(task))
        } else {
            task.to_owned()
        };
        let question = allowInput.then(|| Arc::new(std::sync::Mutex::new(None)));
        let route = MemberRoute {
            team: self.team.clone(),
            name: self.team.entry.clone(),
            question: question.clone(),
        };
        let (history, mut result) = self.parent.member(history, route, &prompt, cancel).await?;
        if let Some(q) = question.and_then(|q| q.lock().ok()?.clone()) {
            result["result"]["status"] = json!("inputRequired");
            result["result"]["result"] = json!(q);
            *self
                .waiting
                .lock()
                .map_err(|_| anyhow::anyhow!("团队状态不可用"))? = Some(q);
            *slot = Some(history);
        }
        Ok(result)
    }
}
impl Delegation {
    pub fn teamMember(&self) -> Option<(&str, &str)> {
        self.member
            .as_ref()
            .map(|m| (m.team.name.as_str(), m.name.as_str()))
    }
    pub fn memberSelection(&self) -> Option<&[String]> {
        let m = self.member.as_ref()?;
        m.team.members.get(&m.name)?.tools.as_deref()
    }
    pub(super) async fn member(
        &self,
        history: History,
        route: MemberRoute,
        task: &str,
        cancel: CancellationToken,
    ) -> Result<(History, Value)> {
        let member = route
            .team
            .members
            .get(&route.name)
            .context("团队成员不存在")?;
        let available = self
            .host
            .teamTools(&route.team.name, &route.name, &self.tools)
            .await?;
        let available: Vec<_> = available
            .into_iter()
            .filter(|name| !excluded.contains(&name.as_str()))
            .collect();
        let tools = member.tools.clone().unwrap_or_else(|| available.clone());
        ensure!(
            tools.iter().all(|name| !excluded.contains(&name.as_str())),
            "成员配置了专用控制工具"
        );
        let routing = Self {
            member: Some(route.clone()),
            child: None,
            history: None,
            workTopLevel: false,
            ..self.clone()
        };
        let prompt = format!(
            "你是团队 {} 的成员 {}。职责不能扩大宿主授权。\n{}\n\n任务：{}",
            json!(route.team.name),
            json!(route.name),
            member.instructions,
            json!(task)
        );
        self.run(
            history,
            ChildTurn {
                prompt,
                name: route.name,
                tools,
                cancel,
                routing,
                forked: false,
                initialGuard: Default::default(),
            },
        )
        .await
    }
}

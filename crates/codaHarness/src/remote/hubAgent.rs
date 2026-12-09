//! 本地 Harness 原生工具的中枢入口（设计 §5、§8.2）：会话总览、开新会话、控制权（接管 / 借用 / 收回）、
//! 读屏、发送、等待、会话记录与非交互执行。授权卡由工具执行器在调用前弹出，这里只执行已获许可的动作。

use super::RemoteError;
use super::RemoteHub;
use super::agentApi::{HarnessOpen, HostSummary, SessionsOverview, TerminalSummary};
use super::api::{ControlView, Launch, OpenTerminal, OpenedBy, Persistence, PersistencePreference, TerminalView, Adapter};
use super::terminal::Terminal;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Harness 开新终端的初始尺寸（侧边栏挂载后按实际尺寸调整）。
const openCols: u16 = 120;
const openRows: u16 = 36;

/// 回合级的许可：主人在借用授权卡上选「本轮都允许」后，本回合对同一终端不再询问；
/// 外部来源在远端命令卡上选「本会话都允许」后，本会话对同一主机不再询问。回合（或外部会话）结束时清除。
#[derive(Default)]
pub(crate) struct BorrowBook {
    allowed: Mutex<HashSet<(String, String)>>,
    exec: Mutex<HashSet<(String, String)>>,
}

impl RemoteHub {
    fn summaryOf(term: &Terminal, aliases: &HashMap<String, String>) -> TerminalSummary {
        let view = term.view();
        TerminalSummary {
            hostAlias: aliases.get(&view.hostId).cloned().unwrap_or_default(),
            terminalId: view.terminalId,
            hostId: view.hostId,
            title: term.agentTitle(),
            agent: view.agent,
            status: view.status,
            persistence: view.persistence,
            cols: view.cols,
            rows: view.rows,
            control: view.control,
            openedBy: view.openedBy,
        }
    }

    async fn aliases(&self) -> Result<HashMap<String, String>, RemoteError> {
        Ok(self.hosts.views().await?.into_iter().map(|h| (h.hostId, h.alias)).collect())
    }

    /// 单个终端的摘要（授权卡展示目标终端用）。
    pub async fn terminalSummary(&self, terminalId: &str) -> Result<TerminalSummary, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        Ok(Self::summaryOf(&term, &self.aliases().await?))
    }

    /// `vpsListSessions`
    pub async fn sessionsOverview(&self) -> Result<SessionsOverview, RemoteError> {
        let list = self.listHosts().await?;
        let aliases: HashMap<String, String> = list.hosts.iter().map(|h| (h.hostId.clone(), h.alias.clone())).collect();
        let hosts = list
            .hosts
            .iter()
            .zip(list.states.iter())
            .map(|(h, s)| HostSummary { hostId: h.hostId.clone(), alias: h.alias.clone(), status: s.status })
            .collect();
        let mut terminals: Vec<TerminalSummary> =
            self.terminals.all().iter().map(|t| Self::summaryOf(t, &aliases)).collect();
        terminals.sort_by(|a, b| a.hostAlias.cmp(&b.hostAlias).then_with(|| a.terminalId.cmp(&b.terminalId)));
        let bindings = self.bindingBriefs().await.iter().filter_map(|b| serde_json::to_value(b).ok()).collect();
        Ok(SessionsOverview { hosts, terminals, bindings })
    }

    /// `vpsTerminalOpen`（主人已授权）：开新终端，标记「由 Harness 打开」并由本回合接管。
    pub async fn harnessOpen(self: &Arc<Self>, runId: &str, request: HarnessOpen) -> Result<TerminalSummary, RemoteError> {
        let persistence = match request.persistence {
            Some(p) => p,
            None => match self.hosts.get(&request.hostId).await?.persistencePreference {
                PersistencePreference::Tmux => Persistence::Tmux,
                PersistencePreference::Ask | PersistencePreference::Plain => Persistence::Plain,
            },
        };
        let launch = match request.adapter {
            Adapter::ClaudeCode => Launch::ClaudeCode,
            Adapter::Codex => Launch::Codex,
            Adapter::Agy => Launch::Agy,
            Adapter::Generic => Launch::Shell,
        };
        let goal = request.title.clone().unwrap_or_else(|| "由 Harness 打开".to_owned());
        let open = OpenTerminal {
            hostId: request.hostId,
            launch,
            persistence,
            cwd: request.cwd,
            cols: openCols,
            rows: openRows,
            title: request.title,
            attachSession: None,
            resumeSession: None,
            model: None,
            effort: None,
        };
        let view = self.openTerminalAs(open, OpenedBy::Harness).await?;
        let term = self.terminals.get(&view.terminalId)?;
        term.takeControl(runId, &goal, false)?;
        self.terminalSummary(&view.terminalId).await
    }

    /// `vpsTerminalTakeover`（主人已授权）：由本回合接管。
    pub async fn takeover(&self, terminalId: &str, runId: &str, goal: &str) -> Result<ControlView, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        term.takeControl(runId, goal, false)?;
        Ok(term.controlView())
    }

    /// 主动交还（仅交还本回合持有的控制权）。
    pub async fn releaseControl(&self, terminalId: &str, runId: &str) -> Result<ControlView, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        term.releaseControl(runId);
        Ok(term.controlView())
    }

    /// 回合结束（完成、出错或主人点停止）：交还该回合的全部控制权并清除借用许可，远端任务照常运行。
    pub fn releaseRun(&self, runId: &str) {
        self.linkRunReleasing(runId);
        self.terminals.releaseRun(runId);
        self.borrows.allowed.lock().retain(|(run, _)| run != runId);
        self.borrows.exec.lock().retain(|(run, _)| run != runId);
    }

    /// 真人收回控制权（侧边栏「收回」）。
    pub async fn reclaim(&self, terminalId: &str) -> Result<TerminalView, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        term.reclaim();
        Ok(term.view())
    }

    /// 记录主人在借用授权卡上选了「本轮都允许」。
    pub fn allowBorrowForRun(&self, runId: &str, terminalId: &str) {
        self.borrows.allowed.lock().insert((runId.to_owned(), terminalId.to_owned()));
    }

    pub fn borrowAllowedForRun(&self, runId: &str, terminalId: &str) -> bool {
        self.borrows.allowed.lock().contains(&(runId.to_owned(), terminalId.to_owned()))
    }

    /// 记录主人在外部来源的远端命令卡上选了「本会话都允许」（按主机）。
    pub fn allowExecForRun(&self, runId: &str, hostId: &str) {
        self.borrows.exec.lock().insert((runId.to_owned(), hostId.to_owned()));
    }

    pub fn execAllowedForRun(&self, runId: &str, hostId: &str) -> bool {
        self.borrows.exec.lock().contains(&(runId.to_owned(), hostId.to_owned()))
    }
}

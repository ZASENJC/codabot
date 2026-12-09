//! 中栏 CC 会话索引（设计 harnessTermViewDesign §6.2）：`<data>/harness/ccSessions.json` 只存元数据
//! （会话 id、主机、远端目录、受管 tmux 会话名、标题、所属工程），不存会话内容。
//! 新建 = 在远端开受管 tmux 终端运行原版 CC TUI（`--session-id`，不用 `claude -p`）；Coda 重启后终端按 tmux 会话名接回并认领。

use super::api::{Adapter, CloseMode, Launch, OpenTerminal, OpenedBy, Persistence, TerminalStatus};
use super::convApi::{CcAttach, CcCreate, CcHistory, CcHistoryItem, CcPatch, CcSession, CcSessionList};
use super::hosts::{readJson, writeBytes};
use super::hubConversation::sessionIdOf;
use super::procTree::runSh;
use super::remoteShell::shellQuote;
use super::transcript::validSessionId;
use super::transcriptTail::conversationRef;
use super::transcriptView::agyTitleFromContent;
use super::{RemoteError, RemoteHub};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const fileName: &str = "ccSessions.json";
/// 索引条目上限（超出时丢掉最久未更新的）。
const sessionsMax: usize = 200;
const titleMax: usize = 120;
const historyMax: usize = 24;
/// 新建终端的缺省尺寸（之后由右栏终端视图按实际大小调整）。
const defaultCols: u16 = 120;
const defaultRows: u16 = 36;

#[derive(Default, Serialize, Deserialize)]
struct IndexFile {
    #[serde(default)]
    sessions: Vec<CcSession>,
}

pub(crate) struct CcIndex {
    dir: PathBuf,
    /// 串行化读改写；内容另在内存里缓存一份。
    cache: Mutex<Option<Vec<CcSession>>>,
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn notFound() -> RemoteError {
    RemoteError::notFound("CC_SESSION_NOT_FOUND", "中栏会话不存在")
}

fn cleanTitle(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(titleMax).collect::<String>().trim().to_owned()
}

fn validCwd(cwd: &str) -> bool {
    cwd.starts_with('/') && cwd.len() < 1024 && !cwd.chars().any(char::is_control)
}

impl CcIndex {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir, cache: Mutex::new(None) }
    }

    fn with<T>(&self, change: impl FnOnce(&mut Vec<CcSession>) -> T) -> Result<T, RemoteError> {
        let mut cache = self.cache.lock();
        if cache.is_none() {
            let file: IndexFile = readJson(&self.dir, fileName)?;
            // 终端编号只在本次运行内有效
            *cache = Some(file.sessions.into_iter().map(|s| CcSession { terminalId: None, ..s }).collect());
        }
        let list = cache.as_mut().expect("loaded");
        let before = list.clone();
        let out = change(list);
        if *list != before {
            list.sort_by_key(|s| std::cmp::Reverse(s.updatedAt));
            list.truncate(sessionsMax);
            let persisted: Vec<CcSession> = list.iter().map(|s| CcSession { terminalId: None, ..s.clone() }).collect();
            let bytes = serde_json::to_vec_pretty(&IndexFile { sessions: persisted }).map_err(|_| RemoteError::new(500, None, "写入中栏会话索引失败"))?;
            writeBytes(&self.dir, fileName, &bytes)?;
        }
        Ok(out)
    }
}

impl RemoteHub {
    /// 索引里的会话，各自认领当前接入的终端：已记的终端还在就沿用，否则按 tmux 会话名在本机已打开的终端里找。
    fn claimTerminals(&self, list: &mut [CcSession]) {
        for item in list.iter_mut() {
            let alive = item.terminalId.as_deref().and_then(|id| self.terminals.find(id)).is_some_and(|t| t.status() != TerminalStatus::Ended);
            if alive {
                continue;
            }
            item.terminalId = item.tmuxSession.as_deref().and_then(|name| self.terminals.sessionTerminals(&item.hostId).remove(name));
        }
    }

    /// `GET /cc/sessions`：全部中栏 CC 会话（新的在前）；标题跟随会话记录的 `ai-title` 由前端回写。
    pub fn ccSessions(&self) -> Result<CcSessionList, RemoteError> {
        let sessions = self.ccIndex.with(|list| {
            self.claimTerminals(list);
            list.clone()
        })?;
        Ok(CcSessionList { sessions })
    }

    /// 按受管 tmux 会话名反查索引里的 CC 会话（Coda 重启自动接回时直接透传已知 `sessionId` 与 `cwd`，省去 4 轮进程探测）。
    pub(crate) fn ccSessionByTmux(&self, hostId: &str, tmuxSession: &str) -> Option<CcSession> {
        self.ccIndex
            .with(|list| list.iter().find(|s| s.hostId == hostId && s.tmuxSession.as_deref() == Some(tmuxSession)).cloned())
            .ok()
            .flatten()
    }

    /// 索引里的一项（带上当前接入的终端）。
    pub(crate) fn ccSession(&self, sessionId: &str) -> Result<CcSession, RemoteError> {
        self.ccIndex
            .with(|list| {
                self.claimTerminals(list);
                list.iter().find(|s| s.sessionId == sessionId).cloned()
            })?
            .ok_or_else(notFound)
    }

    /// `POST /cc/sessions`：在远端新开受管 tmux 终端运行 CC（`--session-id` / `--resume`）或 `agy`（新建 / `--conversation`，可带 `--model` / `--effort`），登记索引。
    /// 续接索引里已有的会话（含它 `/clear` 或 `/new` 后的最新 id）时换掉原条目，沿用标题、创建时间与所属工程，左栏仍是同一个会话。
    pub async fn ccCreate(self: &Arc<Self>, request: CcCreate) -> Result<CcSession, RemoteError> {
        let adapter = request.adapter;
        let (launch, defaultTitle) = match adapter {
            Adapter::ClaudeCode => (Launch::ClaudeCode, "Claude Code"),
            Adapter::Agy => (Launch::Agy, "Antigravity"),
            _ => return Err(RemoteError::bad("中栏会话只支持 Claude Code 与 Antigravity")),
        };
        let cwd = request.cwd.trim().to_owned();
        if !validCwd(&cwd) {
            return Err(RemoteError::bad("远端目录须是绝对路径"));
        }
        if request.resume.as_deref().is_some_and(|id| !validSessionId(id)) {
            return Err(RemoteError::bad("要续接的会话标识无效"));
        }
        self.hosts.get(&request.hostId).await?;
        if let Some(resume) = request.resume.as_deref() {
            self.ccCheckResumable(&request.hostId, resume).await?;
        }
        let open = OpenTerminal {
            hostId: request.hostId.clone(),
            launch,
            persistence: Persistence::Tmux,
            cwd: Some(cwd.clone()),
            cols: request.cols.unwrap_or(defaultCols),
            rows: request.rows.unwrap_or(defaultRows),
            title: Some(defaultTitle.to_owned()),
            attachSession: None,
            resumeSession: request.resume.clone(),
            model: request.model.clone(),
            effort: request.effort.clone(),
        };
        let view = self.openTerminalAs(open, OpenedBy::Human).await?;
        let term = self.terminals.get(&view.terminalId)?;
        let sessionId = match adapter {
            Adapter::ClaudeCode => term.ctx().sessionId.clone().ok_or_else(|| RemoteError::new(500, None, "新终端没有会话标识"))?,
            // `agy` 新建时不在命令行传入虚拟 UUID，待首条消息写出 `transcript.jsonl` 后经 `lastSessionId` 指向真实 UUID
            Adapter::Agy => term.ctx().sessionId.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            _ => unreachable!(),
        };
        let now = nowMs();
        let mut session = CcSession {
            sessionId,
            adapter,
            hostId: request.hostId,
            cwd,
            tmuxSession: term.tmux().map(|b| b.sessionName.clone()),
            terminalId: Some(view.terminalId),
            title: String::new(),
            project: request.project.filter(|p| !p.trim().is_empty()),
            model: request.model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty()),
            effort: request.effort.map(|e| e.trim().to_owned()).filter(|e| !e.is_empty()),
            lastSessionId: None,
            createdAt: now,
            updatedAt: now,
        };
        let id = session.sessionId.clone();
        session = self.ccIndex.with(move |list| {
            let resumed = |s: &CcSession| s.sessionId == id || s.lastSessionId.as_deref() == Some(id.as_str());
            if let Some(previous) = list.iter().find(|s| resumed(s)) {
                session.title = previous.title.clone();
                session.createdAt = previous.createdAt;
                if session.project.is_none() {
                    session.project = previous.project.clone();
                }
            }
            list.retain(|s| !resumed(s));
            list.push(session.clone());
            session
        })?;
        Ok(session)
    }

    /// 续接前核对原会话已经结束：还在跑时另开 `--resume` 会让两个 CC 同时写同一份会话记录，原来的受管 tmux 会话也会成为
    /// 接不回、删不掉的孤儿。终端仍接着返回 `CC_SESSION_OPEN`；Coda 重启后还没接回、但远端受管会话仍在（会话命令即 CC，
    /// 程序退出会话就结束）返回 `CC_SESSION_ALIVE`。远端状态暂时查不到时照常续接（打开终端本身会报连接错误）。
    async fn ccCheckResumable(&self, hostId: &str, resume: &str) -> Result<(), RemoteError> {
        let previous = self.ccIndex.with(|list| {
            self.claimTerminals(list);
            list.iter().find(|s| s.hostId == hostId && (s.sessionId == resume || s.lastSessionId.as_deref() == Some(resume))).cloned()
        })?;
        let Some(previous) = previous else { return Ok(()) };
        if previous.terminalId.is_some() {
            return Err(RemoteError::new(409, Some("CC_SESSION_OPEN"), "这个会话的终端还开着，直接在中栏接着发消息即可"));
        }
        if let Some(name) = previous.tmuxSession.as_deref()
            && matches!(super::persist::sessionExists(self, hostId, name).await, Ok(true))
        {
            return Err(RemoteError::new(409, Some("CC_SESSION_ALIVE"), "远端这个会话还在运行、还没接回：请在右栏接回它的终端后继续（Coda 刚重启时稍候会自动接回）"));
        }
        Ok(())
    }

    /// `PATCH /cc/sessions/:sessionId`：改标题（前端跟随会话记录的 `ai-title` 回写，或用户重命名）。
    pub fn ccPatch(&self, sessionId: &str, patch: CcPatch) -> Result<CcSession, RemoteError> {
        self.ccIndex
            .with(|list| {
                self.claimTerminals(list);
                let item = list.iter_mut().find(|s| s.sessionId == sessionId)?;
                if let Some(title) = patch.title.as_deref().map(cleanTitle).filter(|t| *t != item.title) {
                    item.title = title;
                    item.updatedAt = nowMs();
                }
                if let Some(id) = patch.lastSessionId.as_deref().filter(|id| validSessionId(id)) {
                    item.lastSessionId = (id != item.sessionId).then(|| id.to_owned());
                }
                if patch.ended && item.terminalId.is_none() {
                    item.tmuxSession = None;
                }
                Some(item.clone())
            })?
            .ok_or_else(notFound)
    }

    /// `DELETE /cc/sessions/:sessionId[?mode=kill|detach]`：从历史里删掉；`kill` 同时结束远端会话，缺省只断开终端（tmux 会话保留）。
    /// 终端里的 CC 自己退出不会走这里：会话留在索引里，左栏照常列为历史，可读记录、可续接。
    /// `kill` 先结束远端，成功后才从索引删除：主机断线等导致结束失败时条目留着、报错，可稍后再删，不会留下没人管的远端 CC
    /// （主机已从列表删除时照常删除条目）。断开终端只是本机动作，失败也照常删除。
    pub async fn ccDelete(&self, sessionId: &str, mode: Option<CloseMode>) -> Result<(), RemoteError> {
        let session = self.ccSession(sessionId)?;
        let killed = match (session.terminalId, mode) {
            (Some(terminalId), Some(CloseMode::Kill)) => self.closeTerminal(&terminalId, Some(CloseMode::Kill)).await,
            (None, Some(CloseMode::Kill)) => match session.tmuxSession {
                Some(name) => self.killSession(&session.hostId, &name).await,
                None => Ok(()),
            },
            (Some(terminalId), _) => {
                let _ = self.closeTerminal(&terminalId, Some(CloseMode::Detach)).await;
                Ok(())
            }
            (None, _) => Ok(()),
        };
        if let Err(error) = killed
            && error.code != Some("HOST_NOT_FOUND")
        {
            return Err(error);
        }
        self.ccIndex.with(|list| list.retain(|s| s.sessionId != sessionId))?;
        Ok(())
    }

    /// `POST /cc/attach`（TV5）：把已打开、正在运行 Claude Code 或 Antigravity 的终端（手动启动的也行）认作中栏会话。
    pub async fn ccAttach(self: &Arc<Self>, request: CcAttach) -> Result<CcSession, RemoteError> {
        let term = self.terminals.get(&request.terminalId)?;
        let adapter = term.agentView().adapter;
        if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy) {
            return Err(RemoteError::conflict("NOT_CLAUDE_CODE", "这个终端里没有运行 Claude Code 或 Antigravity"));
        }
        let tr = conversationRef(self, &term).await.ok_or_else(super::transcript::transcriptUnavailable)?;
        let sessionId = sessionIdOf(&tr.path);
        if !validSessionId(&sessionId) {
            return Err(super::transcript::transcriptUnavailable());
        }
        let view = term.view();
        let cwd = view.workDir.or(view.cwd).unwrap_or_default();
        let now = nowMs();
        let session = CcSession {
            sessionId,
            adapter,
            hostId: term.hostId().to_owned(),
            cwd,
            tmuxSession: term.tmux().map(|b| b.sessionName.clone()),
            terminalId: Some(term.terminalId().to_owned()),
            title: String::new(),
            project: request.project.filter(|p| !p.trim().is_empty()),
            model: None,
            effort: None,
            lastSessionId: None,
            createdAt: now,
            updatedAt: now,
        };
        let saved = session.clone();
        self.ccIndex.with(move |list| {
            // 同一终端只认一个会话：先去掉之前认领过它的条目
            list.retain(|s| s.sessionId != saved.sessionId && s.terminalId.as_deref() != saved.terminalId.as_deref());
            list.push(saved);
        })?;
        Ok(session)
    }

    /// `POST /hosts/:hostId/cc/history`（TV5）：远端最近的 Claude Code（按目录）或 Antigravity（按主机）历史会话（续接用）。
    pub async fn ccHistory(&self, hostId: &str, cwd: &str) -> Result<CcHistory, RemoteError> {
        self.ccHistoryFor(hostId, cwd, Adapter::ClaudeCode).await
    }

    pub async fn ccHistoryFor(&self, hostId: &str, cwd: &str, adapter: Adapter) -> Result<CcHistory, RemoteError> {
        match adapter {
            Adapter::ClaudeCode => self.claudeHistory(hostId, cwd).await,
            Adapter::Agy => self.agyHistory(hostId).await,
            _ => Err(RemoteError::bad("中栏历史会话只支持 Claude Code 与 Antigravity")),
        }
    }

    async fn claudeHistory(&self, hostId: &str, cwd: &str) -> Result<CcHistory, RemoteError> {
        if !validCwd(cwd) {
            return Err(RemoteError::bad("远端目录须是绝对路径"));
        }
        self.hosts.get(hostId).await?;
        let dir: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let script = format!(
            "H=\"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}\"\nd=\"$H/projects/\"{}\n[ -d \"$d\" ] || exit 0\ncd \"$d\" || exit 0\nls -t 2>/dev/null | awk '/\\.jsonl$/{{print; if(++n>={historyMax}) exit}}' | while IFS= read -r f; do\n  sm=$(stat -c '%s %Y' \"$f\" 2>/dev/null || stat -f '%z %m' \"$f\" 2>/dev/null) || continue\n  set -- $sm\n  t=$(tail -c 131072 \"$f\" 2>/dev/null | awk -F'\"aiTitle\":\"' 'NF>1{{s=$NF;sub(/\".*/,\"\",s)}} END{{printf \"%s\", s}}')\n  printf '%s\\t%s\\t%s\\t%s\\n' \"${{f%.jsonl}}\" \"$1\" \"$2\" \"$t\"\ndone\nexit 0\n",
            shellQuote(&dir)
        );
        let out = runSh(self, hostId, &script, Duration::from_secs(20), 256 * 1024).await?;
        let items = out
            .stdoutText()
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(4, '\t');
                let sessionId = parts.next()?.to_owned();
                let size = parts.next()?.trim().parse().ok()?;
                let modifiedAt = parts.next()?.trim().parse::<u64>().ok()? * 1000;
                let title = cleanTitle(parts.next().unwrap_or_default());
                validSessionId(&sessionId).then_some(CcHistoryItem { sessionId, title, modifiedAt, size })
            })
            .collect();
        Ok(CcHistory { items })
    }

    /// 远端最近的 `agy` 会话（`$HOME/.gemini/antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl`，绝不触碰凭据）。
    /// 取首行 JSON 在本机解出 `<USER_REQUEST>` 第一行作标题。
    async fn agyHistory(&self, hostId: &str) -> Result<CcHistory, RemoteError> {
        self.hosts.get(hostId).await?;
        let script = format!(
            "A=\"$HOME/.gemini/antigravity-cli/brain\"\n\
[ -d \"$A\" ] || exit 0\n\
tab=$(printf '\\t')\n\
find \"$A\" -maxdepth 4 -path '*/.system_generated/logs/transcript.jsonl' -type f 2>/dev/null | while IFS= read -r f; do\n\
  sm=$(stat -c '%Y %s' \"$f\" 2>/dev/null || stat -f '%m %z' \"$f\" 2>/dev/null) || continue\n\
  set -- $sm\n\
  printf '%s\\t%s\\t%s\\n' \"$1\" \"$2\" \"$f\"\n\
done | sort -rn | head -n {historyMax} | while IFS=\"$tab\" read -r mt sz f; do\n\
  id=${{f#\"$A/\"}}\n\
  id=${{id%%/*}}\n\
  first=$(head -n 1 \"$f\" 2>/dev/null | head -c 4096 | tr '\\r\\n' '  ')\n\
  printf '%s\\t%s\\t%s\\t%s\\n' \"$id\" \"$sz\" \"$mt\" \"$first\"\n\
done\n\
exit 0\n"
        );
        let out = runSh(self, hostId, &script, Duration::from_secs(20), 256 * 1024).await?;
        let items = out
            .stdoutText()
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(4, '\t');
                let sessionId = parts.next()?.trim().to_owned();
                let size = parts.next()?.trim().parse().ok()?;
                let modifiedAt = parts.next()?.trim().parse::<u64>().ok()? * 1000;
                let rawFirst = parts.next().unwrap_or_default();
                let title = serde_json::from_str::<serde_json::Value>(rawFirst)
                    .ok()
                    .and_then(|v| v.get("content").and_then(serde_json::Value::as_str).and_then(agyTitleFromContent))
                    .map(|t| cleanTitle(&t))
                    .unwrap_or_default();
                validSessionId(&sessionId).then_some(CcHistoryItem { sessionId, title, modifiedAt, size })
            })
            .collect();
        Ok(CcHistory { items })
    }
}

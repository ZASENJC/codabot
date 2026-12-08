//! `vpsTerminalSend`（设计 §5.4–§5.6）：发送前检查 `planSend` 与消息流水线 `agentSend`。
//! 所有写入经 [`Terminal::writeAsHarness`]：每一步校验控制权凭据，真人收回时立即停下，不再回车，已进入输入框的文字保留。

use super::adapter::{Observation, observe};
use super::agentApi::{SendAction, SendGrant, SendOutcome, SendPlan, semanticKeys};
use super::convApi::{ComposeOutcome, ComposeRequest};
use super::api::{Adapter, AgentState, ControlView, UploadRequest};
use super::liveRegion::{dialogView, footerMode};
use super::keys::{guardLeading, isNavKey, keyBytes, repeatMax, sanitize, splitSegments, squash, tailKey};
use super::terminal::{ControlLease, Terminal, reclaimedError};
use super::tracker::transcriptFor;
use super::transcript::{TranscriptRef, fileSize, readUsers};
use super::uploads::pasteWord;
use super::{RemoteError, RemoteHub};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 提交前的等待：让粘贴被输入框吸收，避免回车并入粘贴。
const submitDelay: Duration = Duration::from_millis(150);
/// 会话记录里没出现新用户消息时重按回车的间隔与最多次数。
const repressGap: Duration = Duration::from_secs(3);
const repressMax: usize = 4;
/// 会话记录的轮询间隔。
const transcriptPoll: Duration = Duration::from_millis(600);
/// 对话框按键前要求选项已稳定显示的时长，及等待它稳定的上限。
const dialogStable: Duration = Duration::from_millis(300);
const dialogStableWait: Duration = Duration::from_secs(5);
/// 回显确认：基准时长与每 64 KiB 的增量。
const echoBase: Duration = Duration::from_secs(10);
/// 排队等待空闲的上限。
const queueWaitMax: Duration = Duration::from_secs(300);
/// 图片占位的确认等待。
const imageWait: Duration = Duration::from_secs(5);
/// 一次最多附加的文件数。
const filesMax: usize = 20;
const imageExts: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp"];

/// 已校验的单个动作。
enum Act {
    Message { text: String, queue: bool },
    Files(Vec<String>),
    Command(String),
    Text(String),
    Key { name: String, repeat: u32 },
}

fn invalid(message: &str) -> RemoteError {
    RemoteError::bad(message.to_owned())
}

/// `message`、`files`、`command`、`text`、`key` 恰好一个有值；`repeat` 只配 `key`，`queue` 只配 `message`。
fn parseAction(a: &SendAction) -> Result<Act, RemoteError> {
    let given = [a.message.is_some(), a.files.is_some(), a.command.is_some(), a.text.is_some(), a.key.is_some()].iter().filter(|b| **b).count();
    if given != 1 {
        return Err(invalid("每个动作须恰好指定 message、files、command、text、key 之一"));
    }
    if a.repeat.is_some() && a.key.is_none() {
        return Err(invalid("repeat 只能与 key 搭配"));
    }
    if a.queue.is_some() && a.message.is_none() {
        return Err(invalid("queue 只能与 message 搭配"));
    }
    if let Some(text) = &a.message {
        return Ok(Act::Message { text: text.clone(), queue: a.queue == Some(true) });
    }
    if let Some(files) = &a.files {
        if files.is_empty() || files.len() > filesMax {
            return Err(invalid("files 须包含 1–20 个本机路径"));
        }
        return Ok(Act::Files(files.clone()));
    }
    if let Some(command) = &a.command {
        return parseCommand(command);
    }
    if let Some(text) = &a.text {
        return Ok(Act::Text(sanitize(text)));
    }
    let name = a.key.clone().unwrap_or_default();
    if !semanticKeys.contains(&name.as_str()) {
        return Err(invalid("未知的语义按键"));
    }
    Ok(Act::Key { name, repeat: a.repeat.unwrap_or(1).clamp(1, repeatMax) })
}

fn parseCommand(command: &str) -> Result<Act, RemoteError> {
    let clean = sanitize(command);
    let line = clean.trim();
    if !line.starts_with('/') || line.contains('\n') {
        return Err(invalid("command 必须是以 / 开头的单行斜杠命令"));
    }
    Ok(Act::Command(line.to_owned()))
}

fn parseAll(actions: &[SendAction]) -> Result<Vec<Act>, RemoteError> {
    if actions.is_empty() {
        return Err(invalid("actions 不能为空"));
    }
    actions.iter().map(parseAction).collect()
}

/// 确认类：除方向键、翻页、`Tab`、`Escape`、`Ctrl+C` 之外的一切输入（设计 §5.6）。
fn isConfirm(act: &Act) -> bool {
    match act {
        Act::Key { name, .. } => !isNavKey(name),
        _ => true,
    }
}

fn freshObs(term: &Terminal) -> Observation {
    observe(term.agentView().adapter, &term.screenNow().contents)
}

fn endedError() -> RemoteError {
    RemoteError::conflict("TERMINAL_ENDED", "终端已结束")
}

/// 动作中途真人收回控制权。
fn isReclaimed(error: &RemoteError) -> bool {
    error.code == Some("CONTROL_RECLAIMED")
}

impl RemoteHub {
    /// 发送前检查（不写入）：本回合是否持有接管、动作是否会在须主人作答的对话框上按确认类按键。
    pub async fn planSend(&self, terminalId: &str, runId: &str, actions: &[SendAction]) -> Result<SendPlan, RemoteError> {
        let acts = parseAll(actions)?;
        let term = self.terminals.get(terminalId)?;
        if term.status() == super::api::TerminalStatus::Ended {
            return Err(endedError());
        }
        if term.controllingRun().is_some_and(|held| held != runId) {
            return Err(RemoteError::conflict("CONTROL_BUSY", "该终端正由另一个对话回合接管"));
        }
        let holds = matches!(term.controlView(), ControlView::Harness { borrowed: false, .. }) && term.controllingRun().as_deref() == Some(runId);
        let dialog = freshObs(&term).dialog.filter(|d| d.kind.needsOwner() && acts.iter().any(isConfirm));
        Ok(SendPlan { terminal: self.terminalSummary(terminalId).await?, needsBorrow: !holds, dialog })
    }

    /// `vpsTerminalSend`：按 §5.4 流水线执行动作；真人中途收回时返回 `reclaimed: true` 与已执行数。
    pub async fn agentSend(&self, terminalId: &str, runId: &str, actions: Vec<SendAction>, grant: SendGrant) -> Result<SendOutcome, RemoteError> {
        let acts = parseAll(&actions)?;
        let term = self.terminals.get(terminalId)?;
        if term.status() == super::api::TerminalStatus::Ended {
            return Err(endedError());
        }
        let (lease, borrowed) = acquire(&term, runId, &grant)?;
        let mut flow = Flow { hub: self, term: &term, lease: &lease, grant: &grant, offset: None, applied: 0, human: false };
        // 用户停在 tmux 回滚模式时先退出，后面的对话框防护与读屏才是程序当前的画面
        let result = match term.leaveScrollbackAsHarness(&lease).await {
            Ok(()) => flow.runAll(&acts).await,
            Err(error) => Err(error),
        };
        if borrowed {
            term.endBorrow(&lease);
        }
        let reclaimed = match result {
            Ok(()) => false,
            Err(e) if isReclaimed(&e) => true,
            Err(e) => return Err(withProgress(e, flow.applied)),
        };
        Ok(flow.outcome(reclaimed).await)
    }
}

/// 清空输入框的轮数上限（每轮 `Ctrl+U` 加若干退格，TV0 实测；不用 `Escape`：工作中会打断）。
const clearRounds: usize = 12;
const clearBackspaces: usize = 64;
const clearWait: Duration = Duration::from_millis(600);
/// 切权限模式时 `Shift+Tab` 最多按几次（一圈至多 5 种模式）与每次等页脚变化的时长。
const modePressMax: usize = 6;
/// 中栏发消息前等屏幕状态认得出的时长。
const stateSettleWait: Duration = Duration::from_millis(1200);
const modeWait: Duration = Duration::from_millis(1500);
const modes: &[&str] = &["default", "acceptEdits", "plan", "auto", "bypassPermissions"];
/// 模型选择器里移动高亮最多按几次方向键、每次等高亮变化的时长、按 `s` 后等选择器关闭的时长。
const pickMovesMax: usize = 16;
const pickWait: Duration = Duration::from_millis(1000);
const pickCloseWait: Duration = Duration::from_secs(3);

/// 中栏一次发送的动作：恰好一种。
enum ComposeAct {
    Message { text: String, files: Vec<String>, uploaded: Vec<String> },
    Command(String),
    Key(String),
    Digit(char),
    Mode(String),
    ModelPick(usize),
}

fn parseCompose(req: &ComposeRequest) -> Result<ComposeAct, RemoteError> {
    let hasMessage = req.message.as_deref().is_some_and(|m| !m.trim().is_empty()) || !req.files.is_empty() || !req.uploaded.is_empty();
    let given = [hasMessage, req.command.is_some(), req.key.is_some(), req.mode.is_some(), req.modelPick.is_some()].iter().filter(|b| **b).count();
    if given != 1 {
        return Err(invalid("须恰好指定消息（可带附件）、command、key、mode、modelPick 之一"));
    }
    if let Some(mode) = &req.mode {
        if !modes.contains(&mode.as_str()) {
            return Err(invalid("未知的权限模式"));
        }
        return Ok(ComposeAct::Mode(mode.clone()));
    }
    if let Some(index) = req.modelPick {
        if req.dialogFingerprint.is_none() {
            return Err(invalid("modelPick 须带模型选择器的 dialogFingerprint"));
        }
        return Ok(ComposeAct::ModelPick(index));
    }
    if req.files.len() + req.uploaded.len() > filesMax {
        return Err(invalid("附件至多 20 个"));
    }
    if let Some(command) = &req.command {
        let Act::Command(line) = parseCommand(command)? else { unreachable!() };
        return Ok(ComposeAct::Command(line));
    }
    if let Some(key) = &req.key {
        let mut chars = key.chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && c.is_ascii_digit()
        {
            return Ok(ComposeAct::Digit(c));
        }
        if !semanticKeys.contains(&key.as_str()) {
            return Err(invalid("未知的语义按键"));
        }
        return Ok(ComposeAct::Key(key.clone()));
    }
    if req.uploaded.iter().any(|p| !p.starts_with('/') || p.contains(['\n', '\r', '\0'])) {
        return Err(invalid("已上传附件须是远端绝对路径"));
    }
    Ok(ComposeAct::Message { text: req.message.clone().unwrap_or_default(), files: req.files.clone(), uploaded: req.uploaded.clone() })
}

impl RemoteHub {
    /// `POST /terminals/:terminalId/compose`：中栏输入，按真人输入写入终端（设计 harnessTermViewDesign §6.4）。
    /// Harness 接管中先收回；工作中发送消息按 CC 自己的排队（回车即排队）；终端输入框已有半句时返回 `PROMPT_NOT_EMPTY`，
    /// 带 `clearPrompt` 则先清空再发；回答对话框（确认类按键）须带屏幕给出的指纹，画面变了返回 `DIALOG_CHANGED`。
    pub async fn compose(self: &Arc<Self>, terminalId: &str, req: ComposeRequest) -> Result<ComposeOutcome, RemoteError> {
        let act = parseCompose(&req)?;
        let term = self.terminals.get(terminalId)?;
        if term.status() == super::api::TerminalStatus::Ended {
            return Err(endedError());
        }
        let (lease, tookControl) = term.humanLease();
        let grant = SendGrant { borrowed: false, dialogApproved: req.dialogFingerprint.clone() };
        let mut flow = Flow { hub: self, term: &term, lease: &lease, grant: &grant, offset: None, applied: 0, human: true };
        term.leaveScrollbackAsHarness(&lease).await?;
        let mut queued = false;
        let mut mode = None;
        match &act {
            ComposeAct::Message { text, files, uploaded } => {
                queued = flow.composeMessage(text, files, uploaded, req.queue, req.clearPrompt).await?;
            }
            ComposeAct::Command(command) => {
                if req.clearPrompt {
                    flow.clearPrompt().await?;
                }
                flow.guardDialog(&Act::Command(command.clone()))?;
                flow.command(command).await?;
            }
            ComposeAct::Key(name) => {
                if let Some(fingerprint) = req.dialogFingerprint.as_deref() {
                    flow.expectDialog(fingerprint).await?;
                }
                let probe = Act::Key { name: name.clone(), repeat: 1 };
                flow.guardDialog(&probe)?;
                flow.key(name, 1).await?;
            }
            ComposeAct::Digit(c) => {
                if let Some(fingerprint) = req.dialogFingerprint.as_deref() {
                    flow.expectDialog(fingerprint).await?;
                }
                flow.guardDialog(&Act::Text(c.to_string()))?;
                flow.settleDialog().await?;
                flow.write(c.to_string().as_bytes()).await?;
            }
            ComposeAct::Mode(target) => mode = Some(flow.switchMode(target).await?),
            ComposeAct::ModelPick(index) => flow.pickModel(*index, req.dialogFingerprint.as_deref().unwrap_or_default()).await?,
        }
        let agent = freshObs(&term).view;
        Ok(ComposeOutcome { tookControl, queued, transcriptOffset: flow.offset, agent, mode })
    }
}

/// 取得控制权凭据：本回合已接管则沿用，否则须已获借用授权；接管不会因此恢复，真人收回后返回 403。
fn acquire(term: &Arc<Terminal>, runId: &str, grant: &SendGrant) -> Result<(ControlLease, bool), RemoteError> {
    if let Some(lease) = term.heldLease(runId) {
        return Ok((lease, false));
    }
    if term.controllingRun().is_some_and(|held| held != runId) {
        return Err(RemoteError::conflict("CONTROL_BUSY", "该终端正由另一个对话回合接管"));
    }
    if grant.borrowed {
        return Ok((term.takeControl(runId, "借用发送", true)?, true));
    }
    Err(RemoteError::new(403, Some("CONTROL_REQUIRED"), "本回合未持有该终端的控制权，发送须先接管或获借用授权"))
}

/// 失败时在说明里带上已完整执行的动作数。
fn withProgress(mut error: RemoteError, applied: u32) -> RemoteError {
    if applied > 0 {
        error.message = format!("{}（此前已完整执行 {applied} 个动作）", error.message);
    }
    error
}

struct Flow<'a> {
    hub: &'a RemoteHub,
    term: &'a Arc<Terminal>,
    lease: &'a ControlLease,
    grant: &'a SendGrant,
    /// 最近一条已核对的用户消息之后的会话记录偏移。
    offset: Option<u64>,
    applied: u32,
    /// 中栏以真人身份发送：核对时认排队消息、不因别的用户消息报 `MESSAGE_MANGLED`。
    human: bool,
}

impl Flow<'_> {
    fn adapter(&self) -> Adapter {
        self.term.agentView().adapter
    }

    async fn runAll(&mut self, acts: &[Act]) -> Result<(), RemoteError> {
        for act in acts {
            self.checkOpen()?;
            self.guardDialog(act)?;
            self.run(act).await?;
            self.applied += 1;
        }
        Ok(())
    }

    fn checkOpen(&self) -> Result<(), RemoteError> {
        if !self.lease.valid() {
            return Err(reclaimedError());
        }
        if self.term.status() == super::api::TerminalStatus::Ended {
            return Err(endedError());
        }
        Ok(())
    }

    /// 对话框防护：确认类输入遇到须主人作答的对话框，指纹与授权的不一致即停（设计 §5.6）。
    fn guardDialog(&self, act: &Act) -> Result<(), RemoteError> {
        if !isConfirm(act) {
            return Ok(());
        }
        match freshObs(self.term).dialog {
            Some(d) if d.kind.needsOwner() && self.grant.dialogApproved.as_deref() != Some(d.fingerprint.as_str()) => {
                Err(RemoteError::conflict("DIALOG_CHANGED", "屏幕上的对话框与已授权的不一致，已停止发送"))
            }
            _ => Ok(()),
        }
    }

    async fn run(&mut self, act: &Act) -> Result<(), RemoteError> {
        match act {
            Act::Message { text, queue } => self.message(text, *queue).await,
            Act::Files(paths) => self.files(paths).await,
            Act::Command(command) => self.command(command).await,
            Act::Text(text) => {
                self.settleDialog().await?;
                self.write(text.as_bytes()).await
            }
            Act::Key { name, repeat } => self.key(name, *repeat).await,
        }
    }

    // ---- 基础 ----

    async fn write(&self, bytes: &[u8]) -> Result<(), RemoteError> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.term.writeAsHarness(self.lease, bytes).await
    }

    /// 等待一段时间；控制权失效即以收回错误返回。
    async fn pause(&self, span: Duration) -> Result<(), RemoteError> {
        tokio::select! {
            () = tokio::time::sleep(span) => self.checkOpen(),
            () = self.lease.lost() => Err(reclaimedError()),
        }
    }

    /// 等到 `check` 给出结果；画面变化即复查，超时返回 `None`，控制权失效返回收回错误。
    async fn waitFor<T>(&self, timeout: Duration, mut check: impl FnMut() -> Option<T>) -> Result<Option<T>, RemoteError> {
        let mut frames = self.term.frameWatch();
        let deadline = Instant::now() + timeout;
        loop {
            self.checkOpen()?;
            if let Some(found) = check() {
                return Ok(Some(found));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            tokio::select! {
                _ = frames.changed() => {}
                () = self.lease.lost() => return Err(reclaimedError()),
                () = tokio::time::sleep(left.min(Duration::from_millis(250))) => {}
            }
        }
    }

    /// 按键前若屏幕上有对话框，等选项稳定绘制 ≥ 300ms（刚绘制时按下的键可能丢失）。
    async fn settleDialog(&self) -> Result<(), RemoteError> {
        let term = self.term;
        let stable = self.waitFor(dialogStableWait, || {
            let Some(d) = freshObs(term).dialog else { return Some(()) };
            let published = term.ctx().observation().and_then(|o| o.dialog);
            let steady = term.ctx().dialogStableFor().is_some_and(|t| t >= dialogStable) && published.is_some_and(|p| p.fingerprint == d.fingerprint);
            steady.then_some(())
        });
        stable.await.map(|_| ())
    }

    // ---- 动作 ----

    async fn key(&self, name: &str, repeat: u32) -> Result<(), RemoteError> {
        self.settleDialog().await?;
        let one = keyBytes(name, self.term.applicationCursor()).ok_or_else(|| invalid("未知的语义按键"))?;
        self.write(&one.repeat(repeat as usize)).await
    }

    async fn command(&self, command: &str) -> Result<(), RemoteError> {
        let adapter = self.adapter();
        if adapter != Adapter::Generic {
            self.requireEmptyPrompt()?;
        }
        let base = self.promptBase();
        self.write(command.as_bytes()).await?;
        if adapter != Adapter::Generic {
            self.confirmEcho(&tailKey(command), base, echoBase).await?;
        }
        self.pause(submitDelay).await?;
        self.write(b"\r").await
    }

    async fn files(&mut self, paths: &[String]) -> Result<(), RemoteError> {
        let request = UploadRequest { paths: paths.to_vec(), paste: Some(false), ..UploadRequest::default() };
        let uploaded = self.hub.upload(self.term.terminalId(), request).await?;
        self.checkOpen()?;
        let words: Vec<String> = uploaded.files.iter().map(|f| pasteWord(&f.remotePath)).collect();
        let base = self.promptBase();
        self.paste(&words.join(" ")).await?;
        let imageSent = uploaded.files.iter().any(|f| imageExts.iter().any(|e| f.remotePath.to_lowercase().ends_with(e)));
        if imageSent && self.adapter() == Adapter::ClaudeCode {
            // 图片路径被识别为附件后输入框出现编号更大的 `[Image #n]`；未确认时保留文字路径
            let before = base.map_or(0, |b| b.imageMax);
            let term = self.term;
            let _ = self.waitFor(imageWait, || freshObs(term).prompt.filter(|p| p.imageMax > before)).await?;
        }
        Ok(())
    }

    /// 以 bracketed paste 写入一段文字（远端未开启时：多行文字对非 `generic` 适配器拒绝，避免换行被当作回车）。
    async fn paste(&self, text: &str) -> Result<(), RemoteError> {
        let bracketed = self.term.bracketedPaste();
        if !bracketed && text.contains('\n') && self.adapter() != Adapter::Generic {
            return Err(RemoteError::conflict("MESSAGE_NOT_SHOWN", "远端程序未开启 bracketed paste，无法安全发送多行文字"));
        }
        let mut bytes = Vec::with_capacity(text.len() + 12);
        if bracketed {
            bytes.extend_from_slice(b"\x1b[200~");
        }
        bytes.extend_from_slice(text.as_bytes());
        if bracketed {
            bytes.extend_from_slice(b"\x1b[201~");
        }
        self.write(&bytes).await
    }

    // ---- 中栏（真人） ----

    /// 切权限模式（§6.6）：按 `Shift+Tab` 循环，每按一次等页脚变化，直到页脚显示目标模式；转一圈没出现则转回原来的模式并返回
    /// `MODE_UNAVAILABLE`。屏幕上有对话框时不按（`Shift+Tab` 在权限菜单里另有含义）。
    async fn switchMode(&self, target: &str) -> Result<String, RemoteError> {
        let adapter = self.adapter();
        if adapter != Adapter::ClaudeCode {
            return Err(RemoteError::conflict("MODE_UNKNOWN", "只有 Claude Code 终端能切权限模式"));
        }
        let original = footerMode(adapter, &self.term.screenNow().contents).ok_or_else(|| RemoteError::conflict("MODE_UNKNOWN", "终端页脚上没认出权限模式"))?;
        if self.cycleMode(target).await? {
            return Ok(target.to_owned());
        }
        let _ = self.cycleMode(original).await?;
        Err(RemoteError::conflict("MODE_UNAVAILABLE", "按 Shift+Tab 转了一圈没有出现这个权限模式（可能未启用），已转回原来的模式"))
    }

    /// 按 `Shift+Tab` 直到页脚显示 `target`（至多 [`modePressMax`] 次）；没出现返回 `false`。
    async fn cycleMode(&self, target: &str) -> Result<bool, RemoteError> {
        let term = self.term;
        let adapter = self.adapter();
        let current = || footerMode(adapter, &term.screenNow().contents);
        for _ in 0..modePressMax {
            if freshObs(term).dialog.is_some() {
                return Err(RemoteError::conflict("AWAITING_HUMAN", "终端上有对话框，先作答再切权限模式"));
            }
            let now = current().ok_or_else(|| RemoteError::conflict("MODE_UNKNOWN", "终端页脚上没认出权限模式"))?;
            if now == target {
                return Ok(true);
            }
            self.write(b"\x1b[Z").await?;
            let _ = self.waitFor(modeWait, || current().filter(|m| *m != now)).await?;
        }
        Ok(current() == Some(target))
    }

    /// 中栏卡片作答前核对屏幕上的对话框仍是卡片上那个（任何种类；须主人授权的种类另由 `guardDialog` 核对）。
    /// 重画中途的半帧可能认不出对话框，等一小会儿指纹一致的那一帧。
    async fn expectDialog(&self, fingerprint: &str) -> Result<(), RemoteError> {
        let term = self.term;
        match self.waitFor(pickWait, || freshObs(term).dialog.filter(|d| d.fingerprint == fingerprint)).await? {
            Some(_) => Ok(()),
            None => Err(RemoteError::conflict("DIALOG_CHANGED", "屏幕上的对话框与卡片上的不一致，未作答")),
        }
    }

    /// 在 `/model` 打开的选择器里选第 `index` 项：指纹须与卡片上的一致，方向键把高亮移过去、核对后按 `s`（只改本会话）。
    /// 绝不按回车：回车会把所选模型存成新会话的默认值。
    async fn pickModel(&self, index: usize, fingerprint: &str) -> Result<(), RemoteError> {
        let term = self.term;
        let adapter = self.adapter();
        let picker = || dialogView(adapter, &term.screenNow().contents).filter(|d| d.picker.as_deref() == Some("model"));
        let changed = || RemoteError::conflict("DIALOG_CHANGED", "模型选择器已关闭或画面变了，未切换");
        // 重画中途的半帧可能认不出选择器：等一小会儿指纹一致的那一帧，等不到才算画面变了
        let same = || picker().filter(|d| d.fingerprint == fingerprint && d.selected.is_some());
        let opened = self.waitFor(pickWait, same).await?.ok_or_else(changed)?;
        if index >= opened.options.len() {
            return Err(invalid("选择器里没有这一项"));
        }
        self.settleDialog().await?;
        for _ in 0..pickMovesMax {
            let now = self.waitFor(pickWait, same).await?.ok_or_else(changed)?;
            let selected = now.selected.ok_or_else(changed)?;
            if selected == index {
                self.write(b"s").await?;
                return match self.waitFor(pickCloseWait, || picker().is_none().then_some(())).await? {
                    Some(()) => Ok(()),
                    None => Err(RemoteError::conflict("PICK_NOT_APPLIED", "按 s 后模型选择器没有关闭，请在终端里确认")),
                };
            }
            let key = if selected < index { "Down" } else { "Up" };
            let bytes = keyBytes(key, term.applicationCursor()).ok_or_else(|| invalid("未知的语义按键"))?;
            self.write(bytes).await?;
            let _ = self.waitFor(pickWait, || same().and_then(|d| d.selected).filter(|s| *s != selected)).await?;
        }
        Err(RemoteError::conflict("PICK_NOT_APPLIED", "没能把高亮移到所选模型上，未切换"))
    }

    /// 输入框里有内容时清空：每轮 `Ctrl+U` 加退格，直到输入框为空；清不掉返回 `PROMPT_NOT_EMPTY`。
    async fn clearPrompt(&self) -> Result<(), RemoteError> {
        let term = self.term;
        let empty = || freshObs(term).prompt.is_some_and(|p| p.empty).then_some(());
        for _ in 0..clearRounds {
            if empty().is_some() {
                return Ok(());
            }
            let mut bytes = vec![0x15u8];
            bytes.extend(std::iter::repeat_n(0x7fu8, clearBackspaces));
            self.write(&bytes).await?;
            if self.waitFor(clearWait, empty).await?.is_some() {
                return Ok(());
            }
        }
        Err(RemoteError::conflict("PROMPT_NOT_EMPTY", "终端输入框没能清空，未发送"))
    }

    /// 中栏消息：空闲时直接发；工作中且 `queue` 时按 CC 原生排队（回车即排队，会话记录写 `queue-operation`）。
    /// 返回是否排队。附件先上传并把路径写进输入框，图片等到 `[Image #n]` 出现。
    async fn composeMessage(&mut self, text: &str, files: &[String], uploaded: &[String], queue: bool, clear: bool) -> Result<bool, RemoteError> {
        // 重画中途的半帧可能认不出状态：先等一小会儿认得出的那一帧
        let term = self.term;
        let known = || Some(freshObs(term).view.state).filter(|s| matches!(s, AgentState::Idle | AgentState::Working | AgentState::AwaitingHuman));
        let state = match self.waitFor(stateSettleWait, known).await? {
            Some(state) => state,
            None => freshObs(term).view.state,
        };
        let queued = match state {
            AgentState::Idle => false,
            AgentState::Working if queue => true,
            AgentState::AwaitingHuman => return Err(RemoteError::conflict("AWAITING_HUMAN", "远端正在等你在终端里作答，未发送")),
            other => return Err(RemoteError::conflict("AGENT_BUSY", format!("远端 CLI 当前不是空闲状态（{other:?}），未发送"))),
        };
        if clear {
            self.clearPrompt().await?;
        }
        self.requireEmptyPrompt()?;
        let baseline = self.baseline().await;
        if !files.is_empty() {
            self.files(files).await?;
        }
        if !uploaded.is_empty() {
            let words: Vec<String> = uploaded.iter().map(|p| pasteWord(p)).collect();
            self.paste(&words.join(" ")).await?;
        }
        let sent = guardLeading(sanitize(text));
        for segment in splitSegments(&sent).into_iter().filter(|s| !s.is_empty()) {
            let base = self.promptBase();
            self.paste(&segment).await?;
            let timeout = echoBase + Duration::from_secs(segment.len() as u64 / 65_536);
            self.confirmEcho(&tailKey(&segment), base, timeout).await?;
        }
        self.submit(&sent, baseline).await?;
        Ok(queued)
    }

    // ---- message ----

    async fn message(&mut self, text: &str, queue: bool) -> Result<(), RemoteError> {
        let sent = guardLeading(sanitize(text));
        if squash(&sent).is_empty() {
            return Err(invalid("消息内容为空"));
        }
        let adapter = self.adapter();
        if adapter != Adapter::Generic {
            self.requireIdle(queue).await?;
            self.requireEmptyPrompt()?;
        }
        let baseline = self.baseline().await;
        for segment in splitSegments(&sent) {
            let base = self.promptBase();
            self.paste(&segment).await?;
            if adapter != Adapter::Generic {
                let timeout = echoBase + Duration::from_secs(segment.len() as u64 / 65_536);
                self.confirmEcho(&tailKey(&segment), base, timeout).await?;
            }
        }
        self.submit(&sent, baseline).await
    }

    /// 消息须在适配器空闲时发送：忙碌时默认拒绝，`queue` 时在控制权有效期内等待空闲。
    async fn requireIdle(&self, queue: bool) -> Result<(), RemoteError> {
        let term = self.term;
        let idle = || (freshObs(term).view.state == AgentState::Idle).then_some(());
        if idle().is_some() {
            return Ok(());
        }
        let busy = |state: AgentState| RemoteError::conflict("AGENT_BUSY", format!("远端 CLI 当前不是空闲状态（{state:?}），未发送"));
        if !queue {
            return Err(busy(freshObs(term).view.state));
        }
        match self.waitFor(queueWaitMax, idle).await? {
            Some(()) => Ok(()),
            None => Err(busy(freshObs(term).view.state)),
        }
    }

    fn requireEmptyPrompt(&self) -> Result<(), RemoteError> {
        match freshObs(self.term).prompt {
            Some(p) if !p.empty => Err(RemoteError::conflict("PROMPT_NOT_EMPTY", "输入框里已有内容（可能是真人的草稿），未发送")),
            Some(_) => Ok(()),
            None => Err(RemoteError::conflict("AGENT_BUSY", "未能识别输入框，未发送")),
        }
    }

    /// 写入前的输入框基线：（去空白后的字符数，折叠占位编号）。
    fn promptBase(&self) -> Option<PromptBase> {
        freshObs(self.term).prompt.map(|p| PromptBase { len: if p.empty { 0 } else { squash(&p.text).chars().count() }, pasted: p.pastedMax, imageMax: p.imageMax })
    }

    /// 回显确认：输入框里出现末尾文字（且内容变长）或编号更大的 `[Pasted text #n]`；超时 `MESSAGE_NOT_SHOWN`。
    async fn confirmEcho(&self, tail: &str, base: Option<PromptBase>, timeout: Duration) -> Result<(), RemoteError> {
        if tail.is_empty() {
            return Ok(());
        }
        let base = base.unwrap_or_default();
        let term = self.term;
        let shown = self
            .waitFor(timeout, || {
                let p = freshObs(term).prompt?;
                let flat = squash(&p.text);
                ((flat.contains(tail) && flat.chars().count() > base.len) || p.pastedMax > base.pasted).then_some(())
            })
            .await?;
        shown.ok_or_else(|| RemoteError::conflict("MESSAGE_NOT_SHOWN", "输入框里没有出现发送的文字，已停止（不会回车）"))
    }

    // ---- 提交与核对 ----

    /// 发送前的会话记录基线：（文件，当前大小）；文件尚不存在时为 `None`。
    async fn baseline(&self) -> Option<(TranscriptRef, u64)> {
        let tr = transcriptFor(self.hub, self.term).await?;
        let size = fileSize(self.hub, self.term.hostId(), &tr.path).await?;
        Some((tr, size))
    }

    /// 150ms 后回车；有会话记录的适配器核对新的用户消息，没出现则每 3 秒重按，最多 4 次。
    async fn submit(&mut self, sent: &str, baseline: Option<(TranscriptRef, u64)>) -> Result<(), RemoteError> {
        self.pause(submitDelay).await?;
        self.write(b"\r").await?;
        if self.adapter() == Adapter::Generic {
            return Ok(());
        }
        let from = baseline.as_ref().map(|b| b.1);
        match self.verifySubmit(sent, baseline).await {
            // 回车已经送出：真人收回只打断核对，这条消息按已执行计，回复从发送前的位置读起
            Err(e) if isReclaimed(&e) => {
                self.offset = from;
                Ok(())
            }
            other => other,
        }
    }

    /// 提交后核对会话记录；消息仍留在输入框（回车被吞）时有限次重按回车。
    async fn verifySubmit(&mut self, sent: &str, baseline: Option<(TranscriptRef, u64)>) -> Result<(), RemoteError> {
        let mut watch = SubmitWatch { sent: squash(sent), tr: baseline.as_ref().map(|b| b.0.clone()), from: baseline.map_or(0, |b| b.1), emptied: false };
        for attempt in 0..=repressMax {
            let windowEnd = Instant::now() + repressGap;
            loop {
                if let Some(after) = self.poll(&mut watch).await? {
                    self.offset = Some(after);
                    return Ok(());
                }
                if Instant::now() >= windowEnd {
                    break;
                }
                self.pause(transcriptPoll).await?;
            }
            if attempt < repressMax && self.canRepress() {
                self.write(b"\r").await?;
            }
        }
        if watch.tr.is_none() && watch.emptied {
            return Ok(());
        }
        Err(RemoteError::conflict("MESSAGE_NOT_SHOWN", "消息没有出现在远端会话记录里，请读屏确认"))
    }

    /// 重按回车只在消息仍留在输入框、且没有对话框时进行（回车绝不能落在对话框上）。
    fn canRepress(&self) -> bool {
        let obs = freshObs(self.term);
        obs.dialog.is_none() && obs.prompt.is_some_and(|p| !p.empty)
    }

    /// 查一次会话记录：出现与所发文字相符的用户消息返回其后偏移；不符返回 `MESSAGE_MANGLED`。
    async fn poll(&self, watch: &mut SubmitWatch) -> Result<Option<u64>, RemoteError> {
        if watch.tr.is_none() {
            watch.tr = transcriptFor(self.hub, self.term).await;
        }
        let obs = freshObs(self.term);
        watch.emptied |= obs.dialog.is_none() && obs.prompt.is_some_and(|p| p.empty);
        let Some(tr) = &watch.tr else { return Ok(None) };
        let (users, next) = readUsers(self.hub, self.term.hostId(), tr, watch.from, self.human).await?;
        if let Some((_, after)) = users.iter().find(|(text, _)| squash(text).contains(&watch.sent)) {
            return Ok(Some(*after));
        }
        if !users.is_empty() && !self.human {
            return Err(RemoteError::conflict("MESSAGE_MANGLED", "会话记录里的用户消息与所发内容不一致（可能被改动或截断）"));
        }
        watch.from = next;
        Ok(None)
    }

    async fn outcome(&mut self, reclaimed: bool) -> SendOutcome {
        let transcriptOffset = match self.offset {
            Some(o) => Some(o),
            None => match self.term.ctx().transcript() {
                Some(tr) => fileSize(self.hub, self.term.hostId(), &tr.path).await,
                None => None,
            },
        };
        if let Some(tr) = self.term.ctx().transcript() {
            match (self.offset, transcriptOffset) {
                (Some(after), _) => self.term.ctx().markDelivered(&tr.path, after, false),
                (None, Some(now)) => self.term.ctx().markDelivered(&tr.path, now, true),
                (None, None) => {}
            }
        }
        let agent = freshObs(self.term).view;
        SendOutcome { applied: self.applied, reclaimed, frameSeq: self.term.screenNow().frameSeq, transcriptOffset, agent }
    }
}

#[derive(Clone, Copy, Default)]
struct PromptBase {
    len: usize,
    pasted: u32,
    imageMax: u32,
}

/// 提交后核对会话记录的状态。
struct SubmitWatch {
    sent: String,
    tr: Option<TranscriptRef>,
    from: u64,
    /// 提交后输入框已清空（会话记录始终无法定位时的兜底依据）。
    emptied: bool,
}

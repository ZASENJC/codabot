//! `vpsTerminalSend`（设计 §5.4–§5.6）：发送前检查 `planSend` 与消息流水线 `agentSend`。
//! 所有写入经 [`Terminal::writeAsHarness`]：每一步校验控制权凭据，真人收回时立即停下，不再回车，已进入输入框的文字保留。

use super::adapter::Observation;
use super::agentApi::{SendAction, SendGrant, SendOutcome, SendPlan, semanticKeys};
use super::convApi::{ComposeOutcome, ComposeRequest, ModelSwitch};
use super::api::{Adapter, AgentState, ControlView, UploadRequest};
use super::liveRegion::{queuedNow, dialogViewFrom, footerMode, pickerEffort, pickerEffortLevels};
use super::ptyChannel::claudeEfforts;
use super::keys::{encodeClaudeInline, guardLeading, isNavKey, keyBytes, repeatMax, sanitize, shouldUseClaudeInline, splitSegments, squash, tailKey};
use super::terminal::{ControlLease, Terminal, reclaimedError};
use super::tracker::transcriptFor;
use super::transcript::{TranscriptRef, fileSize, readUsers, verifyChunk};
use super::uploads::pasteWord;
use super::{RemoteError, RemoteHub};
use crate::quota::{ClaudeUsageScreenState, inspectClaudeUsageScreen};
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
/// 往面板里打字一次最多多少字。
const inputMax: usize = 2000;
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
    term.observe(term.agentView().adapter)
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
/// 直接切换模型：发 `/model` 后等选择器出现的上限。
const pickerOpenWait: Duration = Duration::from_secs(6);
/// 查询 Claude Code 额度：发 `/usage` 后等面板打开、加载与关闭的上限。
const usageOpenWait: Duration = Duration::from_secs(6);
const usageLoadWait: Duration = Duration::from_secs(12);
const usageCloseWait: Duration = Duration::from_secs(3);
/// 调思考强度时 `←` / `→` 至多按几次。
const effortPressMax: usize = 8;

/// 中栏一次发送的动作：恰好一种。
enum ComposeAct {
    Message { text: String, files: Vec<String>, uploaded: Vec<String> },
    Command(String),
    Key(String),
    Digit(char),
    Mode(String),
    ModelPick(usize),
    SwitchModel(ModelSwitch),
    /// 往面板当前的输入位置打字。
    Input(String),
    /// 单行 `!` 命令：直接在远端目录执行。
    Shell(String),
    Recall,
    Background,
}

fn parseCompose(req: &ComposeRequest) -> Result<ComposeAct, RemoteError> {
    let hasMessage = req.message.as_deref().is_some_and(|m| !m.trim().is_empty()) || !req.files.is_empty() || !req.uploaded.is_empty();
    let given = [hasMessage, req.command.is_some(), req.key.is_some(), req.mode.is_some(), req.modelPick.is_some(), req.switchModel.is_some(), req.input.is_some(), req.recall].iter().filter(|b| **b).count();
    if given != 1 {
        return Err(invalid("须恰好指定消息（可带附件）、command、key、mode、modelPick、switchModel、input、recall 之一"));
    }
    if req.recall {
        return Ok(ComposeAct::Recall);
    }
    if let Some(input) = &req.input {
        let line = sanitize(input).replace(['\n', '\t'], " ");
        if req.dialogFingerprint.is_none() || line.is_empty() || line.chars().count() > inputMax {
            return Err(invalid("input 须带 dialogFingerprint，且为 1–2000 字的单行文字"));
        }
        return Ok(ComposeAct::Input(line));
    }
    if let Some(switch) = &req.switchModel {
        let model = switch.model.as_deref().map(str::trim).filter(|m| !m.is_empty());
        let effort = switch.effort.as_deref().map(str::trim).filter(|e| !e.is_empty());
        if model.is_none() && effort.is_none() {
            return Err(invalid("switchModel 须给出模型或思考强度"));
        }
        if model.is_some_and(|m| m.chars().count() > 80 || m.chars().any(char::is_control)) {
            return Err(invalid("模型名无效"));
        }
        if effort.is_some_and(|e| !claudeEfforts.contains(&e)) {
            return Err(invalid("未知的思考强度"));
        }
        return Ok(ComposeAct::SwitchModel(ModelSwitch { model: model.map(str::to_owned), effort: effort.map(str::to_owned) }));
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
        match key.as_str() {
            // 面板上的单字母按键（如 `x to stop`）只对着看到的那个面板按
            "Space" if req.dialogFingerprint.is_some() => return Ok(ComposeAct::Digit(' ')),
            single if single.len() == 1 && req.dialogFingerprint.is_some() && single.chars().all(|c| c.is_ascii_graphic()) => {
                return Ok(ComposeAct::Digit(single.chars().next().unwrap_or(' ')));
            }
            "Ctrl+B" => return Ok(ComposeAct::Background),
            _ => {}
        }
        if !semanticKeys.contains(&key.as_str()) {
            return Err(invalid("未知的语义按键"));
        }
        return Ok(ComposeAct::Key(key.clone()));
    }
    if req.uploaded.iter().any(|p| !p.starts_with('/') || p.contains(['\n', '\r', '\0'])) {
        return Err(invalid("已上传附件须是远端绝对路径"));
    }
    if let Some(shell) = req.message.as_deref().map(str::trim).and_then(|m| m.strip_prefix('!'))
        && req.files.is_empty()
        && req.uploaded.is_empty()
    {
        let line = sanitize(shell);
        let line = line.trim();
        if !line.is_empty() && !line.contains('\n') {
            return Ok(ComposeAct::Shell(line.to_owned()));
        }
    }
    Ok(ComposeAct::Message { text: req.message.clone().unwrap_or_default(), files: req.files.clone(), uploaded: req.uploaded.clone() })
}

fn isImagePath(path: &str) -> bool {
    let lower = path.to_lowercase();
    imageExts.iter().any(|ext| lower.ends_with(ext))
}

/// 非图片附件每个一行放在正文之前。带「附件：」前缀，避免消息以 `/` 开头被当作命令，也不会与正文连成一个路径。
fn withDocuments(documents: &[&String], text: &str) -> String {
    let mut lines: Vec<String> = documents.iter().map(|p| format!("附件：{}", pasteWord(p))).collect();
    if lines.is_empty() || !text.trim().is_empty() {
        lines.push(text.to_owned());
    }
    lines.join("\n")
}

/// 直接切换后的选择器状态。
struct ModelSwitched {
    model: String,
    effort: Option<String>,
    models: Vec<String>,
    effortLevels: Option<Vec<String>>,
}

/// 选项行的名称部分：`Sonnet 5.5   Most efficient…` → `Sonnet 5.5`（两个以上空格分隔说明，去掉当前项的 `✔`）。
fn optionLabel(line: &str) -> String {
    let name = line.split("  ").next().unwrap_or(line);
    name.trim().trim_end_matches('✔').trim().to_owned()
}

/// 比较用：只留字母数字、小写。
fn modelKey(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).flat_map(char::to_lowercase).collect()
}

/// 在选择器的选项里找目标模型：名称完全一致优先，其次按名称开头匹配（别名 `opus` 对 `Opus 5.5`、`default` 对 `Default (recommended)`），
/// 最后按名称里含有它。同时兼容 `claude-opus-5-5-20261001` 与 `agy` 的 `gemini-4-neon-high` / `gemini-pro-orchestrator-neon`。
fn matchModel(options: &[String], target: &str) -> Option<usize> {
    let trimmed = target.trim();
    let trimmed = trimmed.rsplit_once('-').filter(|(_, tail)| tail.len() == 8 && tail.chars().all(|c| c.is_ascii_digit())).map_or(trimmed, |(head, _)| head);
    let noEffort = trimmed.rsplit_once('-').filter(|(_, tail)| claudeEfforts.contains(tail)).map_or(trimmed, |(head, _)| head);
    let mut candidates = vec![modelKey(noEffort)];
    if let Some(rest) = noEffort.strip_prefix("claude-") {
        candidates.push(modelKey(rest));
    }
    if noEffort.to_ascii_lowercase().contains("orchestrator") {
        candidates.push("orchestrator".to_owned());
    }
    candidates.retain(|c| !c.is_empty());
    let labels: Vec<String> = options.iter().map(|o| modelKey(&optionLabel(o))).collect();
    for want in &candidates {
        if let Some(i) = labels.iter().position(|l| l == want) {
            return Some(i);
        }
    }
    for want in &candidates {
        if let Some(i) = labels.iter().position(|l| l.starts_with(want)) {
            return Some(i);
        }
    }
    for want in &candidates {
        if let Some(i) = labels.iter().position(|l| l.contains(want)) {
            return Some(i);
        }
    }
    None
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
        let adapter = term.agentView().adapter;
        let owner = self.ccSessionOfTerminal(terminalId);
        if adapter == Adapter::Generic || owner.as_ref().is_some_and(|s| s.adapter != adapter) {
            return Err(RemoteError::conflict("AGENT_BUSY", "终端中的程序已切换，请重新接入会话"));
        }
        let codexThread = if adapter == Adapter::Codex || req.expectedSessionId.is_some() {
            let Some(session) = owner.filter(|s| Some(&s.sessionId) == req.expectedSessionId.as_ref() && s.adapter == Adapter::Codex) else {
                return Err(RemoteError::conflict("AGENT_BUSY", "终端会话已切换，请核对后重发"));
            };
            // 全新线程在输入框就绪后才显示 UUID。仅在本地索引仍是占位号时短暂等待首帧。
            if session.lastSessionId.is_none() && session.hasHistory == Some(false) && term.agentSession().is_none() {
                let mut frames = term.frameWatch();
                let _ = tokio::time::timeout(Duration::from_secs(5), async {
                    while super::tracker::codexScreenId(&term).is_none() && term.agentSession().is_none() {
                        if frames.changed().await.is_err() { break; }
                    }
                }).await;
            }
            let actual = super::tracker::codexScreenId(&term).or_else(|| term.agentSession());
            let expected = session.lastSessionId.or_else(|| (session.hasHistory != Some(false)).then_some(session.sessionId));
            if expected.is_some() && actual.is_some() && expected != actual {
                return Err(RemoteError::conflict("AGENT_BUSY", "Codex 正在切换线程，请核对后重发"));
            }
            Some(expected.or(actual).ok_or_else(|| RemoteError::conflict("AGENT_BUSY", "等待 Codex 线程号，请在右栏确认终端状态"))?)
        } else { None };
        let (mut lease, tookControl) = term.humanLease();
        lease.codexThread = codexThread;
        let grant = SendGrant { borrowed: false, dialogApproved: req.dialogFingerprint.clone() };
        let mut flow = Flow { hub: self, term: &term, lease: &lease, grant: &grant, offset: None, applied: 0, human: true };
        term.leaveScrollbackAsHarness(&lease).await?;
        let mut queued = false;
        let mut mode = None;
        let mut switched = None;
        match &act {
            ComposeAct::Message { text, files, uploaded } => {
                queued = flow.composeMessage(text, files, uploaded, req.queue, req.clearPrompt).await?;
            }
            // 只有 Claude Code 核对过 `!` 的画面，其他 CLI 仍按普通文字发
            ComposeAct::Shell(line) if adapter != Adapter::ClaudeCode => {
                queued = flow.composeMessage(&format!("!{line}"), &[], &[], req.queue, req.clearPrompt).await?;
            }
            ComposeAct::Shell(line) => {
                if req.clearPrompt {
                    flow.clearPrompt().await?;
                }
                flow.guardDialog(&Act::Text(line.clone()))?;
                flow.shell(line).await?;
            }
            ComposeAct::Input(line) => {
                flow.expectDialog(req.dialogFingerprint.as_deref().unwrap_or_default()).await?;
                flow.guardDialog(&Act::Text(line.clone()))?;
                flow.settleDialog().await?;
                flow.write(line.as_bytes()).await?;
            }
            ComposeAct::Recall => flow.recall().await?,
            ComposeAct::Background => flow.background().await?,
            ComposeAct::Command(command) => {
                if req.clearPrompt {
                    flow.clearPrompt().await?;
                }
                flow.guardDialog(&Act::Command(command.clone()))?;
                flow.command(command).await?;
            }
            ComposeAct::Key(name) => {
                if let Some(fingerprint) = req.dialogFingerprint.as_deref() {
                    flow.expectPanelKey(name, fingerprint).await?;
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
            ComposeAct::SwitchModel(target) => switched = Some(flow.switchModel(target, req.clearPrompt).await?),
        }
        let agent = freshObs(&term).view;
        let (model, effort, models, effortLevels) = switched.map_or((None, None, Vec::new(), None), |s| (Some(s.model), s.effort, s.models, s.effortLevels));
        Ok(ComposeOutcome { tookControl, queued, transcriptOffset: flow.offset, agent, mode, model, effort, models, effortLevels })
    }

    /// 在空闲的远端 Claude Code 终端里按需执行 `/usage`、等待面板加载并抓取屏幕文字，随后发送 `Esc` 关闭面板。
    /// 绝不抢占 Harness 接管中的终端，也不清空真人在输入框里的草稿。
    pub(super) async fn queryClaudeUsage(self: &Arc<Self>, terminalId: &str) -> Result<String, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        if term.status() == super::api::TerminalStatus::Ended {
            return Err(endedError());
        }
        if term.agentView().adapter != Adapter::ClaudeCode {
            return Err(RemoteError::conflict("USAGE_UNSUPPORTED", "该终端不是 Claude Code 会话"));
        }
        if !matches!(term.controlView(), ControlView::Human) {
            return Err(RemoteError::conflict("AGENT_BUSY", "该终端正由 Harness 接管中，暂不能读取 /usage"));
        }
        let (lease, _) = term.humanLease();
        let grant = SendGrant { borrowed: false, dialogApproved: None };
        let flow = Flow { hub: self, term: &term, lease: &lease, grant: &grant, offset: None, applied: 0, human: true };
        term.leaveScrollbackAsHarness(&lease).await?;

        let known = || Some(freshObs(&term).view.state).filter(|s| matches!(s, AgentState::Idle | AgentState::Working | AgentState::AwaitingHuman));
        match flow.waitFor(stateSettleWait, known).await?.unwrap_or(freshObs(&term).view.state) {
            AgentState::Idle => {}
            AgentState::AwaitingHuman => {
                return Err(RemoteError::conflict("AWAITING_HUMAN", "远端终端正等待对话框确认，处理后再刷新额度"));
            }
            _ => {
                return Err(RemoteError::conflict("AGENT_BUSY", "Claude Code 正在执行中，待回合空闲后再刷新额度"));
            }
        }
        flow.requireEmptyPrompt()?;

        let humanBefore = term.lastHumanInput();
        flow.command("/usage").await?;

        let mut openState = flow
            .waitFor(Duration::from_secs(2), || {
                let st = inspectClaudeUsageScreen(&term.screenNow().contents);
                (st != ClaudeUsageScreenState::Closed).then_some(st)
            })
            .await?;

        // 部分版本首次回车仅选中斜杠命令补全项；若 `/usage` 仍留在输入框且面板未打开，再补发一次回车。
        if openState.is_none()
            && term.lastHumanInput() == humanBefore
            && freshObs(&term)
                .prompt
                .is_some_and(|p| p.text.trim().eq_ignore_ascii_case("/usage"))
        {
            let _ = flow.write(b"\r").await;
            openState = flow
                .waitFor(usageOpenWait, || {
                    let st = inspectClaudeUsageScreen(&term.screenNow().contents);
                    (st != ClaudeUsageScreenState::Closed).then_some(st)
                })
                .await?;
        } else if openState.is_none() {
            openState = flow
                .waitFor(usageOpenWait.saturating_sub(Duration::from_secs(2)), || {
                    let st = inspectClaudeUsageScreen(&term.screenNow().contents);
                    (st != ClaudeUsageScreenState::Closed).then_some(st)
                })
                .await?;
        }

        let result = match openState {
            None => {
                if term.lastHumanInput() == humanBefore
                    && freshObs(&term)
                        .prompt
                        .is_some_and(|p| p.text.trim().eq_ignore_ascii_case("/usage"))
                {
                    let _ = flow.clearPrompt().await;
                }
                Err(RemoteError::conflict("USAGE_PANEL_NOT_SHOWN", "发出 /usage 后未等到额度面板，请在终端里查看"))
            }
            Some(ClaudeUsageScreenState::Ready) => {
                let _ = flow.pause(Duration::from_millis(350)).await;
                Ok(term.screenNow().contents)
            }
            Some(ClaudeUsageScreenState::Loading) => {
                let ready = flow
                    .waitFor(usageLoadWait, || {
                        let st = inspectClaudeUsageScreen(&term.screenNow().contents);
                        (st == ClaudeUsageScreenState::Ready).then_some(())
                    })
                    .await?;
                if ready.is_some() {
                    let _ = flow.pause(Duration::from_millis(350)).await;
                }
                Ok(term.screenNow().contents)
            }
            Some(ClaudeUsageScreenState::Closed) => {
                Err(RemoteError::conflict("USAGE_PANEL_NOT_SHOWN", "发出 /usage 后未等到额度面板，请在终端里查看"))
            }
        };

        // 只要真人在期间没有自己操作该终端，就发送 Esc 关掉 /usage 浮窗，保持终端干净。
        if term.lastHumanInput() == humanBefore
            && lease.valid()
            && term.status() != super::api::TerminalStatus::Ended
            && inspectClaudeUsageScreen(&term.screenNow().contents) != ClaudeUsageScreenState::Closed
        {
            let _ = flow.write(b"\x1b").await;
            let closed = flow
                .waitFor(usageCloseWait, || {
                    (inspectClaudeUsageScreen(&term.screenNow().contents) == ClaudeUsageScreenState::Closed).then_some(())
                })
                .await
                .ok()
                .flatten()
                .is_some();
            if !closed && term.lastHumanInput() == humanBefore {
                let _ = flow.write(b"\x1b").await;
                let _ = flow
                    .waitFor(Duration::from_secs(1), || {
                        (inspectClaudeUsageScreen(&term.screenNow().contents) == ClaudeUsageScreenState::Closed).then_some(())
                    })
                    .await;
            }
        }

        result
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
        if self.human && self.adapter() == Adapter::Generic {
            return Err(RemoteError::conflict("AGENT_BUSY", "终端已返回 Shell，输入已停止"));
        }
        // 状态栏不可见时不使用旧索引猜测，逐次核对实际持有记录的进程。
        if let Some(expected) = self.lease.codexThread.as_deref()
            && super::tracker::codexScreenId(self.term).is_none()
            && super::tracker::codexProcessThread(self.hub, self.term).await.as_deref() != Some(expected)
        {
            return Err(RemoteError::conflict("AGENT_BUSY", "无法确认 Codex 当前线程，请在右栏终端继续操作"));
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
        self.write(b"\r").await?;
        if super::transcriptTail::isSwitchCommand(command) {
            self.term.noteSessionSwitch();
        }
        Ok(())
    }

    async fn files(&mut self, paths: &[String]) -> Result<(), RemoteError> {
        let request = UploadRequest { paths: paths.to_vec(), paste: Some(false), ..UploadRequest::default() };
        let uploaded = self.hub.upload(self.term.terminalId(), request).await?;
        self.checkOpen()?;
        let words: Vec<String> = uploaded.files.iter().map(|f| pasteWord(&f.remotePath)).collect();
        let base = self.promptBase();
        self.paste(&words.join(" ")).await?;
        let imageSent = uploaded.files.iter().any(|f| isImagePath(&f.remotePath));
        if imageSent && matches!(self.adapter(), Adapter::ClaudeCode | Adapter::Agy) {
            // 图片路径被识别为附件后出现编号更大的 `[Image #n]`（CC）或输入框上方 `N media attached`（agy）；未确认时保留文字路径
            let before = base.map_or(0, |b| b.imageMax);
            let term = self.term;
            let _ = self.waitFor(imageWait, || freshObs(term).prompt.filter(|p| p.imageMax > before)).await?;
        }
        Ok(())
    }

    /// 向输入框写入消息正文：Claude Code 开启 bracketed paste 且篇幅在常规手输范围内时，
    /// 按行拆成不超 600 UTF-16 单元的短粘贴并以 `Ctrl+J`（`0x0a`）换行，
    /// 避免触发 CC 的 4 行 / 800 字折叠占位与 `<pasted_content>` 外部粘贴标记；
    /// 超大文本与其余适配器维持整段 bracketed paste。
    async fn pasteMessage(&self, text: &str) -> Result<(), RemoteError> {
        if self.adapter() == Adapter::ClaudeCode && self.term.bracketedPaste() && shouldUseClaudeInline(text) {
            return self.write(&encodeClaudeInline(text)).await;
        }
        self.paste(text).await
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
        if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy) {
            return Err(RemoteError::conflict("MODE_UNKNOWN", "只有 Claude Code 与 Antigravity 终端能切权限模式"));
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

    /// 面板里的方向键、翻页、`Esc`：内容会自己刷新（如 `/usage` 正在统计），只要面板还开着就能按；其余一律核对指纹。
    async fn expectPanelKey(&self, name: &str, fingerprint: &str) -> Result<(), RemoteError> {
        if isNavKey(name) {
            let term = self.term;
            let panel = || freshObs(term).dialog.and_then(dialogViewFrom).filter(|d| !d.screen.is_empty() || d.fingerprint == fingerprint);
            if self.waitFor(pickWait, panel).await?.is_some() {
                return Ok(());
            }
        }
        self.expectDialog(fingerprint).await
    }

    /// `!` 命令：`!` 单独按下才会进入 Claude Code 的命令模式，随后写命令并回车。
    async fn shell(&self, line: &str) -> Result<(), RemoteError> {
        if freshObs(self.term).view.state != AgentState::Idle {
            return Err(RemoteError::conflict("AGENT_BUSY", "等这一轮结束后才能直接执行命令"));
        }
        self.requireEmptyPrompt()?;
        self.write(b"!").await?;
        self.pause(submitDelay).await?;
        let base = self.promptBase();
        self.write(line.as_bytes()).await?;
        self.confirmEcho(&tailKey(line), base, echoBase).await?;
        self.pause(submitDelay).await?;
        self.write(b"\r").await
    }

    /// 撤回排队中的消息：空输入框里按 `↑`，CLI 把全部排队消息放回输入框，再清空。
    async fn recall(&self) -> Result<(), RemoteError> {
        let term = self.term;
        let queued = || queuedNow(term);
        if self.adapter() != Adapter::ClaudeCode || queued().is_empty() {
            return Err(RemoteError::conflict("NOTHING_QUEUED", "没有还在排队的消息，可能已经送达"));
        }
        self.requireEmptyPrompt()?;
        let up = keyBytes("Up", term.applicationCursor()).ok_or_else(|| invalid("未知的语义按键"))?;
        self.write(up).await?;
        let back = self.waitFor(pickCloseWait, || (queued().is_empty() && freshObs(term).prompt.is_some_and(|p| !p.empty)).then_some(())).await?;
        if back.is_none() {
            return Err(RemoteError::conflict("NOTHING_QUEUED", "没能撤回排队的消息，可能已经送达"));
        }
        self.clearPrompt().await
    }

    /// 把运行中的命令转到后台。Claude Code 在 tmux 里要按两次 `Ctrl+B`（第一次留给 tmux 前缀）。
    async fn background(&self) -> Result<(), RemoteError> {
        if self.adapter() != Adapter::ClaudeCode || freshObs(self.term).view.state != AgentState::Working {
            return Err(RemoteError::conflict("AGENT_BUSY", "现在没有可以转到后台的命令"));
        }
        self.write(b"\x02").await?;
        self.pause(Duration::from_millis(120)).await?;
        self.write(b"\x02").await
    }

    /// 在 `/model` 打开的选择器里选第 `index` 项：指纹须与卡片上的一致，方向键把高亮移过去、核对后确认
    /// （CC 按 `s` 只改本会话、绝不回车；`agy` 选择器只有 `Enter` 确认）。
    async fn pickModel(&self, index: usize, fingerprint: &str) -> Result<(), RemoteError> {
        let term = self.term;
        let adapter = self.adapter();
        let confirmBytes: &[u8] = if adapter == Adapter::Agy { b"\r" } else { b"s" };
        let confirmName = if adapter == Adapter::Agy { "回车" } else { "s" };
        let picker = || freshObs(term).dialog.and_then(dialogViewFrom).filter(|d| d.picker.as_deref() == Some("model"));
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
                self.write(confirmBytes).await?;
                return match self.waitFor(pickCloseWait, || picker().is_none().then_some(())).await? {
                    Some(()) => Ok(()),
                    None => Err(RemoteError::conflict("PICK_NOT_APPLIED", format!("按 {confirmName} 后模型选择器没有关闭，请在终端里确认"))),
                };
            }
            let key = if selected < index { "Down" } else { "Up" };
            let bytes = keyBytes(key, term.applicationCursor()).ok_or_else(|| invalid("未知的语义按键"))?;
            self.write(bytes).await?;
            let _ = self.waitFor(pickWait, || same().and_then(|d| d.selected).filter(|s| *s != selected)).await?;
        }
        Err(RemoteError::conflict("PICK_NOT_APPLIED", "没能把高亮移到所选模型上，未切换"))
    }

    /// 直接切换模型与思考强度（§6.6）：空闲时发 `/model`，等选择器出现；按名称找到目标、方向键移过去，再按 `←` / `→`
    /// 把思考强度调到目标，核对后确认（CC 按 `s` 只改本会话、绝不回车；`agy` 按回车确认）。中途出错按 `Esc` 关掉选择器。
    async fn switchModel(&self, target: &ModelSwitch, clear: bool) -> Result<ModelSwitched, RemoteError> {
        let adapter = self.adapter();
        if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy) {
            return Err(RemoteError::conflict("MODEL_SWITCH_UNSUPPORTED", "只有 Claude Code 与 Antigravity 终端能切换模型"));
        }
        let term = self.term;
        let known = || Some(freshObs(term).view.state).filter(|s| matches!(s, AgentState::Idle | AgentState::Working | AgentState::AwaitingHuman));
        match self.waitFor(stateSettleWait, known).await?.unwrap_or(freshObs(term).view.state) {
            AgentState::Idle => {}
            AgentState::AwaitingHuman => return Err(RemoteError::conflict("AWAITING_HUMAN", "终端上有对话框，先作答再切换模型")),
            _ => {
                let name = if adapter == Adapter::Agy { "Antigravity" } else { "Claude Code" };
                return Err(RemoteError::conflict("AGENT_BUSY", format!("{name} 正在工作，回合结束后再切换模型")));
            }
        }
        if clear {
            self.clearPrompt().await?;
        }
        self.command("/model").await?;
        let picker = || freshObs(term).dialog.and_then(dialogViewFrom).filter(|d| d.picker.as_deref() == Some("model") && d.selected.is_some());
        let Some(opened) = self.waitFor(pickerOpenWait, picker).await? else {
            return Err(RemoteError::conflict("PICKER_NOT_SHOWN", "发出 /model 后没有等到模型选择器，请在终端里查看"));
        };
        match self.adjustPicker(opened.options, target).await {
            Ok(done) => Ok(done),
            Err(error) => {
                self.closePicker().await;
                Err(error)
            }
        }
    }

    async fn adjustPicker(&self, models: Vec<String>, target: &ModelSwitch) -> Result<ModelSwitched, RemoteError> {
        let term = self.term;
        let adapter = self.adapter();
        let confirmBytes: &[u8] = if adapter == Adapter::Agy { b"\r" } else { b"s" };
        let confirmName = if adapter == Adapter::Agy { "回车" } else { "s" };
        let picker = || freshObs(term).dialog.and_then(dialogViewFrom).filter(|d| d.picker.as_deref() == Some("model") && d.selected.is_some());
        let gone = || RemoteError::conflict("DIALOG_CHANGED", "模型选择器已关闭或画面变了，未切换");
        self.settleDialog().await?;
        if let Some(name) = target.model.as_deref() {
            let index = matchModel(&models, name).ok_or_else(|| RemoteError::conflict("MODEL_NOT_FOUND", format!("模型选择器里没有「{name}」")))?;
            self.movePicker(index).await?;
        }
        if let Some(effort) = target.effort.as_deref() {
            self.adjustEffort(effort).await?;
        }
        let now = self.waitFor(pickWait, picker).await?.ok_or_else(gone)?;
        let model = now.selected.and_then(|i| now.options.get(i)).map(|line| optionLabel(line)).unwrap_or_default();
        let screenNow = term.screenNow().contents;
        let effort = pickerEffort(&screenNow);
        let effortLevels = pickerEffortLevels(&screenNow);
        self.write(confirmBytes).await?;
        match self.waitFor(pickCloseWait, || picker().is_none().then_some(())).await? {
            Some(()) => Ok(ModelSwitched { model, effort, models, effortLevels }),
            None => Err(RemoteError::conflict("PICK_NOT_APPLIED", format!("按 {confirmName} 后模型选择器没有关闭，请在终端里确认"))),
        }
    }

    /// 把选择器的高亮移到第 `index` 项（每按一次方向键等高亮变化）。
    async fn movePicker(&self, index: usize) -> Result<(), RemoteError> {
        let term = self.term;
        let picker = || freshObs(term).dialog.and_then(dialogViewFrom).filter(|d| d.picker.as_deref() == Some("model") && d.selected.is_some());
        let gone = || RemoteError::conflict("DIALOG_CHANGED", "模型选择器已关闭或画面变了，未切换");
        for _ in 0..pickMovesMax {
            let now = self.waitFor(pickWait, picker).await?.ok_or_else(gone)?;
            let selected = now.selected.ok_or_else(gone)?;
            if selected == index {
                return Ok(());
            }
            let key = if selected < index { "Down" } else { "Up" };
            self.write(keyBytes(key, term.applicationCursor()).ok_or_else(|| invalid("未知的语义按键"))?).await?;
            let _ = self.waitFor(pickWait, || picker().and_then(|d| d.selected).filter(|s| *s != selected)).await?;
        }
        Err(RemoteError::conflict("PICK_NOT_APPLIED", "没能把高亮移到所选模型上，未切换"))
    }

    /// 按 `←` / `→` 把选择器里的思考强度调到 `target`；所选模型不支持调节或调不到时返回 `EFFORT_UNAVAILABLE`。
    async fn adjustEffort(&self, target: &str) -> Result<(), RemoteError> {
        let term = self.term;
        let unavailable = || RemoteError::conflict("EFFORT_UNAVAILABLE", format!("所选模型不支持「{target}」思考强度"));
        let want = claudeEfforts.iter().position(|e| *e == target).ok_or_else(|| invalid("未知的思考强度"))?;
        if let Some(supported) = pickerEffortLevels(&term.screenNow().contents)
            && !supported.iter().any(|e| e == target)
        {
            return Err(unavailable());
        }
        let current = || pickerEffort(&term.screenNow().contents);
        for _ in 0..effortPressMax {
            let now = self.waitFor(pickWait, current).await?.ok_or_else(unavailable)?;
            if now == target {
                return Ok(());
            }
            let key = match claudeEfforts.iter().position(|e| *e == now) {
                Some(at) if at > want => "Left",
                _ => "Right",
            };
            self.write(keyBytes(key, term.applicationCursor()).ok_or_else(|| invalid("未知的语义按键"))?).await?;
            if self.waitFor(pickWait, || current().filter(|e| *e != now)).await?.is_none() {
                return Err(unavailable());
            }
        }
        Err(unavailable())
    }

    /// 出错后关掉自己打开的模型选择器（`Esc` 保留原模型）；关不掉也不再报错，终端里照常可见。
    async fn closePicker(&self) {
        let term = self.term;
        let open = || freshObs(term).dialog.and_then(dialogViewFrom).is_some_and(|d| d.picker.as_deref() == Some("model"));
        if !open() || !self.lease.valid() {
            return;
        }
        if self.write(b"\x1b").await.is_ok() {
            let _ = self.waitFor(pickCloseWait, || (!open()).then_some(())).await;
        }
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
        // 图片单独粘贴路径，由 CLI 识别为附件；其他文件逐行写在正文最前，随正文一起核对回显与会话记录
        let (images, documents): (Vec<&String>, Vec<&String>) = uploaded.iter().partition(|p| isImagePath(p));
        if !images.is_empty() {
            let words: Vec<String> = images.iter().map(|p| pasteWord(p)).collect();
            self.paste(&words.join(" ")).await?;
        }
        let mut sent = guardLeading(sanitize(&withDocuments(&documents, text)));
        if !images.is_empty() && !documents.is_empty() {
            // 图片没被识别时会保留为文字路径，换行避免与文档行连成一个路径
            sent.insert(0, '\n');
        }
        for segment in splitSegments(&sent).into_iter().filter(|s| !s.is_empty()) {
            let base = self.promptBase();
            self.pasteMessage(&segment).await?;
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
            self.pasteMessage(&segment).await?;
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

    /// 写入前的输入框基线：（去空白后的字符数，折叠占位编号，是否已滚动）。
    fn promptBase(&self) -> Option<PromptBase> {
        freshObs(self.term).prompt.map(|p| PromptBase {
            len: if p.empty { 0 } else { squash(&p.text).chars().count() },
            pasted: p.pastedMax,
            imageMax: p.imageMax,
            scrolled: p.scrolled,
        })
    }

    /// 回显确认：输入框里出现末尾文字（且内容变长或输入框进入滚动态）或编号更大的 `[Pasted text #n]`；超时 `MESSAGE_NOT_SHOWN`。
    async fn confirmEcho(&self, tail: &str, base: Option<PromptBase>, timeout: Duration) -> Result<(), RemoteError> {
        if tail.is_empty() {
            return Ok(());
        }
        let base = base.unwrap_or_default();
        let term = self.term;
        let shown = self
            .waitFor(timeout, || {
                let p = freshObs(term).prompt?;
                if p.empty {
                    return None;
                }
                let flat = squash(&p.text);
                ((flat.contains(tail) && (flat.chars().count() > base.len || (p.scrolled && !base.scrolled))) || p.pastedMax > base.pasted).then_some(())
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
        let mut watch = SubmitWatch { sent: squash(sent), base: baseline.as_ref().map(|b| b.1), tr: baseline.as_ref().map(|b| b.0.clone()), from: baseline.map_or(0, |b| b.1), emptied: false, switched: false };
        match self.verifySubmit(&mut watch).await {
            // 回车已经送出：真人收回只打断核对，这条消息按已执行计，回复从发送前的位置读起（核对中换过会话时按新文件计）
            Err(e) if isReclaimed(&e) => {
                self.offset = watch.base;
                Ok(())
            }
            other => other,
        }
    }

    /// 提交后核对会话记录；消息仍留在输入框（回车被吞）时有限次重按回车。
    async fn verifySubmit(&mut self, watch: &mut SubmitWatch) -> Result<(), RemoteError> {
        for attempt in 0..=repressMax {
            let windowEnd = Instant::now() + repressGap;
            loop {
                if let Some(after) = self.poll(watch).await? {
                    self.offset = Some(after);
                    return Ok(());
                }
                if Instant::now() >= windowEnd {
                    break;
                }
                self.pause(transcriptPoll).await?;
            }
            if attempt == 0
                && let Some(after) = self.followSwitch(watch).await?
            {
                self.offset = Some(after);
                return Ok(());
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

    /// 首个窗口没等到消息：可能刚换过会话（`/clear`、`/new`、`/resume`，含真人在终端里换的），基线仍是旧文件。
    /// 按进程登记复核一次；换了就只认新文件里最后一条用户消息（消息须已离开输入框且与所发相符），不往前翻：
    /// `/resume` 续写原会话文件，历史里同文的旧消息不能当成这一条。没认到就从新文件末尾接着核对。
    async fn followSwitch(&self, watch: &mut SubmitWatch) -> Result<Option<u64>, RemoteError> {
        super::tracker::relocateClaudeIfSwitched(self.hub, self.term).await;
        let Some(current) = self.term.ctx().transcript() else { return Ok(None) };
        if watch.tr.as_ref().is_some_and(|t| t.path == current.path) {
            return Ok(None);
        }
        let Some(size) = fileSize(self.hub, self.term.hostId(), &current.path).await else { return Ok(None) };
        let (users, next) = readUsers(self.hub, self.term.hostId(), &current, size.saturating_sub(verifyChunk as u64), self.human).await?;
        watch.tr = Some(current);
        watch.from = next;
        watch.base = Some(next);
        watch.switched = true;
        Ok(users.last().filter(|(text, _)| watch.emptied && squash(text).contains(&watch.sent)).map(|(_, after)| *after))
    }

    /// 重按回车只在消息仍留在输入框、且没有对话框时进行（回车绝不能落在对话框上）。
    fn canRepress(&self) -> bool {
        let obs = freshObs(self.term);
        if self.adapter() == Adapter::Codex && obs.view.state != AgentState::Idle {
            return false;
        }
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
        if !users.is_empty() && !self.human && !watch.switched {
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
    scrolled: bool,
}

/// 提交后核对会话记录的状态。
struct SubmitWatch {
    sent: String,
    /// 真人收回时回复的起读位置（`tr` 所指文件里的偏移）。
    base: Option<u64>,
    tr: Option<TranscriptRef>,
    from: u64,
    /// 提交后输入框已清空（会话记录始终无法定位时的兜底依据）。
    emptied: bool,
    /// 核对中途换到了新会话记录（此后不再报 `MESSAGE_MANGLED`，未认到只会超时报 `MESSAGE_NOT_SHOWN`）。
    switched: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modelMatching() {
        let options: Vec<String> = [
            "Default (recommended)  Opus 5.5 · Best for everyday tasks",
            "Opus 5.5 ✔             For complex work",
            "Opus 5.5 (1M context)  For long sessions",
            "Haiku 5.5              Fastest for quick answers",
        ]
        .map(str::to_owned)
        .to_vec();
        assert_eq!(optionLabel(&options[1]), "Opus 5.5");
        assert_eq!(matchModel(&options, "default"), Some(0));
        assert_eq!(matchModel(&options, "opus"), Some(1));
        assert_eq!(matchModel(&options, "Opus 5.5 (1M context)"), Some(2));
        assert_eq!(matchModel(&options, "claude-haiku-5-5-20261001"), Some(3));
        assert_eq!(matchModel(&options, "haiku"), Some(3));
        assert_eq!(matchModel(&options, "sonnet"), None);
        assert_eq!(matchModel(&["Fake Opus  For complex work".to_owned()], "opus"), Some(0));
    }
}

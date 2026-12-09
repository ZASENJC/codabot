//! 中栏会话记录跟读（设计 harnessTermViewDesign §4.3）：有事件流订阅某终端的中栏会话时，为它开一条
//! `tail -c +<偏移> -F` 长时流（`StreamClass::Tail`，每主机至多 4 条），按完整行映射成条目推送 `term.transcript`；
//! 配额用尽或远端 `tail` 不可用时退回按偏移轮询（工作中 500 ms、空闲 2 s）。
//! `/clear`、`/resume` 之后 CLI 换文件：按进程登记的会话（`sessions/<pid>.json`）重新定位，从新文件开头读起并带 `reset`。

use super::api::{Adapter, AgentState, Event, TerminalStatus};
use super::convApi::{ConvBody, ConvMeta};
use super::execStream::{ExecStream, StreamClass, StreamItem};
use super::procTree;
use super::remoteShell::shellQuote;
use super::terminal::Terminal;
use super::tracker;
use super::transcript::{self, Format, TranscriptRef};
use super::transcriptView::{Limits, mapChunk};
use super::RemoteHub;
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 没人订阅后再保留多久（页面切换、重订阅的空窗）。
const unwantedGrace: Duration = Duration::from_secs(5);
const tick: Duration = Duration::from_millis(250);
const pollWorking: Duration = Duration::from_millis(500);
const pollIdle: Duration = Duration::from_secs(2);
/// 按进程登记核对会话文件是否换了的间隔：空闲与稳态拉长，降低后台短命令抢占；
/// 看到真人输入或 `/clear`、`/resume` 记录时短延迟主动核对，保证换文件检测不延迟。
const relocateWorking: Duration = Duration::from_secs(10);
const relocateIdle: Duration = Duration::from_secs(20);
const relocateSoon: Duration = Duration::from_millis(800);
const relocateInputFirst: Duration = Duration::from_millis(1500);
const relocateInputSecond: Duration = Duration::from_secs(4);
/// 轮询一次读取的上限。
const pollChunk: usize = 1024 * 1024;
/// 没有换行的单行积压上限：超过就跳过这一行（只可能是巨大的工具输出）。
const lineMax: usize = 16 * 1024 * 1024;
/// 定位不到会话记录时的重试间隔。
const locateRetry: Duration = Duration::from_millis(1500);
/// 订阅之后才出现的会话记录（新会话的首条消息才建文件）不超过这么大时从开头读起，免得漏掉首条消息；
/// 更大的从末尾接上，由前端按偏移缺口补页。
const freshMax: u64 = 1024 * 1024;

/// 会话记录只认 CLI 自己的项目目录（§8）：定位结果都在 `<配置目录>/projects/` 下，这里再挡一道。
pub(crate) fn safePath(path: &str) -> bool {
    path.starts_with('/') && path.contains("/projects/") && path.ends_with(".jsonl") && !path.contains("/../") && !path.chars().any(char::is_control)
}

/// 中栏可读的会话记录：Claude Code 格式、路径在项目目录下。
pub(crate) async fn conversationRef(hub: &RemoteHub, term: &Terminal) -> Option<TranscriptRef> {
    tracker::transcriptFor(hub, term).await.filter(|tr| tr.format == Format::Claude && safePath(&tr.path))
}

#[derive(Default)]
pub(crate) struct ConvTails {
    active: Mutex<HashSet<String>>,
}

impl ConvTails {
    /// 确保该终端有跟读任务（已在跑则无操作）。
    pub(crate) fn ensure(&self, hub: &Arc<RemoteHub>, terminalId: &str) {
        if !self.active.lock().insert(terminalId.to_owned()) {
            return;
        }
        let hub = hub.clone();
        let id = terminalId.to_owned();
        tokio::spawn(async move {
            loop {
                // 结构层（会话记录跟读）与实时层（屏幕）并行，都在没人订阅一段时间后退出
                tokio::join!(run(&hub, &id), super::liveRegion::run(&hub, &id));
                // 退出与新订阅之间的空窗：持锁再核对一次，仍有人要就重新跑
                let mut active = hub.convTails.active.lock();
                if hub.streams.wantsConversation(&id) && hub.terminals.find(&id).is_some() {
                    continue;
                }
                active.remove(&id);
                break;
            }
        });
    }
}

struct Wanted {
    since: Option<Instant>,
}

impl Wanted {
    fn check(&mut self, hub: &RemoteHub, terminalId: &str) -> bool {
        if hub.streams.wantsConversation(terminalId) {
            self.since = None;
            return true;
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        since.elapsed() < unwantedGrace
    }
}

async fn run(hub: &Arc<RemoteHub>, terminalId: &str) {
    let mut wanted = Wanted { since: None };
    let mut lastPath: Option<String> = None;
    let mut missed = false;
    loop {
        let Some(term) = hub.terminals.find(terminalId) else { return };
        if !wanted.check(hub, terminalId) {
            return;
        }
        let Some(tr) = conversationRef(hub, &term).await else {
            missed |= lastPath.is_none();
            tokio::time::sleep(locateRetry).await;
            continue;
        };
        // 换了文件就从新文件开头读，并让前端插入分界线；首次跟读从当前末尾接上（之前的由分页读取），
        // 订阅后才出现的小文件从开头读（前端按偏移去重）
        let switched = lastPath.as_deref().is_some_and(|p| p != tr.path);
        let start = if switched {
            0
        } else {
            let size = transcript::fileSize(hub, term.hostId(), &tr.path).await.unwrap_or(0);
            if lastPath.is_none() && missed && size <= freshMax { 0 } else { size }
        };
        lastPath = Some(tr.path.clone());
        Follow { hub, term: &term, tr: &tr, offset: start, buf: Vec::new(), pid: None, needRelocate: false }.run(switched, &mut wanted).await;
    }
}

struct Follow<'a> {
    hub: &'a Arc<RemoteHub>,
    term: &'a Arc<Terminal>,
    tr: &'a TranscriptRef,
    offset: u64,
    buf: Vec<u8>,
    pid: Option<u32>,
    /// 在刚读到的记录里看到 `/clear` 或 `/resume` 命令时置位，尽快核对是否已切换会话文件。
    needRelocate: bool,
}

enum Next {
    Stdout(bytes::Bytes),
    Ended,
    Tick,
}

impl Follow<'_> {
    async fn run(mut self, reset: bool, wanted: &mut Wanted) {
        if reset {
            self.emit(self.offset, Vec::new(), None, true);
        }
        let mut stream = self.openTail().await;
        let mut lastPoll = Instant::now() - pollIdle;
        let mut lastRelocate = Instant::now();
        let mut lastInputSeen = self.term.lastHumanInput();
        let mut inputCheckStage = 0u8;
        loop {
            let next = match stream.as_mut() {
                Some(s) => tokio::select! {
                    item = s.items.recv() => match item {
                        Some(StreamItem::Stdout(bytes)) => Next::Stdout(bytes),
                        Some(StreamItem::Stderr) => Next::Tick,
                        Some(StreamItem::Exit(_)) | None => Next::Ended,
                    },
                    _ = tokio::time::sleep(tick) => Next::Tick,
                },
                None => {
                    tokio::time::sleep(tick).await;
                    Next::Tick
                }
            };
            match next {
                Next::Stdout(bytes) => {
                    self.buf.extend_from_slice(&bytes);
                    self.drain();
                    continue;
                }
                Next::Ended => stream = None,
                Next::Tick => {}
            }
            if !wanted.check(self.hub, self.term.terminalId()) || self.hub.terminals.find(self.term.terminalId()).is_none() {
                return;
            }
            // 跟踪器换了会话记录（适配器切换、重新定位）：交回外层按新文件重来
            if self.term.ctx().transcript().map(|t| t.path) != Some(self.tr.path.clone()) {
                return;
            }
            if stream.is_none() {
                let gap = if self.term.agentView().state == AgentState::Working { pollWorking } else { pollIdle };
                if lastPoll.elapsed() >= gap {
                    lastPoll = Instant::now();
                    if !self.poll().await {
                        return;
                    }
                }
            }
            if self.term.status() == TerminalStatus::Running {
                let latestInput = self.term.lastHumanInput();
                if latestInput != lastInputSeen {
                    lastInputSeen = latestInput;
                    inputCheckStage = 1;
                }
                let inputDue = match (inputCheckStage, lastInputSeen) {
                    (1, Some(at)) if at.elapsed() >= relocateInputFirst => {
                        inputCheckStage = 2;
                        true
                    }
                    (2, Some(at)) if at.elapsed() >= relocateInputSecond => {
                        inputCheckStage = 0;
                        true
                    }
                    _ => false,
                };
                let periodicGap = if self.term.agentView().state == AgentState::Working { relocateWorking } else { relocateIdle };
                let due = (self.needRelocate && lastRelocate.elapsed() >= relocateSoon) || inputDue || lastRelocate.elapsed() >= periodicGap;
                if due {
                    self.needRelocate = false;
                    lastRelocate = Instant::now();
                    if let Some(found) = self.relocate().await {
                        self.term.ctx().setTranscript(Some(found));
                        return;
                    }
                }
            }
        }
    }

    /// `tail -F` 不读标准输入：BusyBox 或较旧 coreutils 的 `tail` 在通道关闭后不会自行退出，会一直占着远端会话名额。
    /// 同 `sync/remoteWatch.rs` 的 `inotifywait`：放到后台，前台 `cat` 等标准输入关闭后由 EXIT 陷阱杀掉 `tail` 与看门狗；
    /// 看门狗确认 `tail` 仍在，`tail` 自己退出时让外层 shell 随之结束，调用方照常看到流结束。
    async fn openTail(&self) -> Option<ExecStream> {
        let script = format!(
            "tail -c +{} -F {} 2>/dev/null &\nP=$!\n(while kill -0 $P 2>/dev/null; do sleep 1; done; kill $$ 2>/dev/null) >/dev/null 2>&1 </dev/null &\nW=$!\ntrap 'kill $P $W 2>/dev/null' EXIT\ncat >/dev/null 2>&1\n",
            self.offset + 1,
            shellQuote(&self.tr.path)
        );
        self.hub.connections.openStream(self.term.hostId(), &script, StreamClass::Tail, Duration::from_millis(1)).await.ok()
    }

    /// 轮询一次；文件变短（被截断或替换）返回 `false`，交回外层重新开始。
    async fn poll(&mut self) -> bool {
        let at = self.offset + self.buf.len() as u64;
        match transcript::readRaw(self.hub, self.term.hostId(), &self.tr.path, at, pollChunk).await {
            Ok((size, _)) if size < at => false,
            Ok((_, data)) => {
                self.buf.extend_from_slice(&data);
                self.drain();
                true
            }
            Err(_) => true,
        }
    }

    /// 把缓冲里的完整行映射并推送；超长的无换行积压整段跳过。
    fn drain(&mut self) {
        let mut meta = ConvMeta::default();
        let (entries, consumed) = mapChunk(&self.buf, self.offset, Limits::view, &mut meta);
        if consumed > 0 {
            if entries.iter().any(|entry| matches!(&entry.body, ConvBody::Command { name, .. } if isSwitchCommand(name))) {
                self.needRelocate = true;
            }
            let from = self.offset;
            self.buf.drain(..consumed);
            self.offset += consumed as u64;
            self.emit(from, entries, (!meta.isEmpty()).then_some(meta), false);
        } else if self.buf.len() > lineMax {
            let from = self.offset;
            self.offset += self.buf.len() as u64;
            self.buf.clear();
            self.emit(from, Vec::new(), None, false);
        }
    }

    fn emit(&self, fromOffset: u64, entries: Vec<super::convApi::ConvEntry>, meta: Option<ConvMeta>, reset: bool) {
        let event = Event::TermTranscript {
            terminalId: self.term.terminalId().to_owned(),
            path: self.tr.path.clone(),
            fromOffset,
            nextOffset: self.offset,
            entries,
            meta,
            reset,
        };
        self.hub.streams.sendConversation(self.term.terminalId(), &event);
    }

    /// 按进程登记的会话核对是否换了文件（`/clear`、`/resume`）；换了返回新文件。
    async fn relocate(&mut self) -> Option<TranscriptRef> {
        if self.term.agentView().adapter != Adapter::ClaudeCode {
            return None;
        }
        let hostId = self.term.hostId();
        if self.pid.is_none() {
            let snap = procTree::snapshot(self.hub, self.term).await.ok()?;
            let (adapter, proc) = snap.findAgent()?;
            if adapter != Adapter::ClaudeCode {
                return None;
            }
            self.pid = Some(proc.pid);
        }
        let Some(sid) = transcript::claudeSessionOfPid(self.hub, hostId, self.pid?).await else {
            // 进程没了或还没登记：下次重新找进程
            self.pid = None;
            return None;
        };
        if self.tr.path.ends_with(&format!("/{sid}.jsonl")) {
            return None;
        }
        let view = self.term.view();
        let cwd = view.workDir.as_deref().or(view.cwd.as_deref());
        transcript::locateClaudeBySessionHint(self.hub, hostId, &sid, cwd).await.filter(|found| safePath(&found.path))
    }
}

fn isSwitchCommand(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "/clear" || lower.starts_with("/clear ") || lower == "/resume" || lower.starts_with("/resume ")
}

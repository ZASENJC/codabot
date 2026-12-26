//! 中栏会话记录跟读（设计 harnessTermViewDesign §4.3）：有事件流订阅某终端的中栏会话时，为它开一条
//! `tail -c +<偏移> -F` 长时流（`StreamClass::Tail`，每主机至多 4 条），按完整行映射成条目推送 `term.transcript`；
//! 配额用尽或远端 `tail` 不可用时退回按偏移轮询（工作中 500 ms、空闲 2 s）。
//! `/clear`、`/resume` 之后 CLI 换文件：按进程登记的会话（`sessions/<pid>.json`）重新定位，从新文件开头读起并带 `reset`。

use super::api::{Adapter, AgentState, Event, TerminalStatus};
use super::convApi::{ConvBody, ConvEntry, ConvMeta, ConvPage};
use super::execStream::{ExecStream, StreamClass, StreamItem};
use super::hubConversation::{pageCut, sessionIdOf};
use super::procTree;
use super::remoteShell::shellQuote;
use super::terminal::{Terminal, TitleSource};
use super::tracker;
use super::transcript::{self, Format, TranscriptRef};
use super::transcriptView::{Limits, mapChunkFor, provisionalUserTitle};
use super::RemoteHub;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 没人订阅后再保留多久（页面切换、会话来回切换、重订阅的空窗；`liveRegion` 共用此时长）。
pub(super) const unwantedGrace: Duration = Duration::from_secs(20);
/// 内存热缓存上界（只在进程内存里保留、绝不落本机磁盘，遵循 TV-D7）。
const cacheTerminalsMax: usize = 16;
const cacheEntriesMax: usize = 300;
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

/// 会话记录只认 CLI 自己的受管目录（§8）：Claude Code 在 `<配置目录>/projects/*.jsonl`，
/// Antigravity（`agy`）在 `$HOME/.gemini/antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl`（绝不触碰凭据文件）。
pub(crate) fn safePath(path: &str) -> bool {
    if !path.starts_with('/') || path.contains("/../") || path.chars().any(char::is_control) {
        return false;
    }
    transcript::codexSessionIdOf(path).is_some()
        || (path.contains("/projects/") && path.ends_with(".jsonl"))
        || (path.contains("/.gemini/antigravity-cli/brain/") && path.ends_with("/.system_generated/logs/transcript.jsonl"))
}

/// 中栏只读各 CLI 受管目录内的会话记录，Codex 还要核对日期目录和 rollout 文件名。
pub(crate) async fn conversationRef(hub: &RemoteHub, term: &Terminal) -> Option<TranscriptRef> {
    tracker::transcriptFor(hub, term)
        .await
        .filter(|tr| safePath(&tr.path) && (tr.format != Format::Codex || transcript::codexSessionIdOf(&tr.path).is_some()))
}

struct CachedConv {
    path: String,
    startOffset: u64,
    endOffset: u64,
    hasMore: bool,
    entries: Vec<ConvEntry>,
    meta: ConvMeta,
    /// 仅当当前有活跃 `tail -F` 实时跟读同一文件且无偏移缺口时为真。
    live: bool,
    lastUsed: Instant,
}

impl CachedConv {
    fn lastPage(&self, limit: usize) -> Option<ConvPage> {
        if self.entries.len() < limit && self.hasMore {
            return None;
        }
        let cut = pageCut(&self.entries, limit);
        let start = if self.entries.len() > limit {
            self.entries.get(cut)?.offset
        } else {
            self.startOffset
        };
        Some(self.pageFrom(start, cut))
    }

    fn pageFrom(&self, startOffset: u64, first: usize) -> ConvPage {
        ConvPage {
            sessionId: sessionIdOf(&self.path),
            path: self.path.clone(),
            startOffset,
            endOffset: self.endOffset,
            hasMore: startOffset > 0,
            entries: self.entries[first..].to_vec(),
            meta: self.meta.clone(),
            cachedAt: None,
        }
    }
}

struct FollowMark {
    path: String,
    startedAt: u64,
}

#[derive(Default)]
struct CacheState {
    cache: HashMap<String, CachedConv>,
    follows: HashMap<String, FollowMark>,
}

#[derive(Default)]
pub(crate) struct ConvTails {
    active: Mutex<HashSet<String>>,
    state: Mutex<CacheState>,
    /// 各终端最近一次推送的实时层：跟读任务已在跑时，后来的订阅者（手机接力）据此先拿到当前画面。
    live: Mutex<HashMap<String, Option<super::convApi::LiveView>>>,
}

fn mergeNewerMeta(base: &ConvMeta, newer: &ConvMeta) -> ConvMeta {
    let mut merged = newer.clone();
    merged.fillFrom(base.clone());
    merged
}

fn trimCache(cache: &mut HashMap<String, CachedConv>) {
    while cache.len() > cacheTerminalsMax {
        let victim = cache
            .iter()
            .min_by_key(|(_, entry)| (entry.live, entry.lastUsed))
            .map(|(id, _)| id.clone());
        match victim {
            Some(id) => {
                cache.remove(&id);
            }
            None => break,
        }
    }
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

    /// 终端结束或被移除时立刻释放该终端的内存热缓存。
    pub(crate) fn forget(&self, terminalId: &str) {
        let mut st = self.state.lock();
        st.follows.remove(terminalId);
        st.cache.remove(terminalId);
        self.live.lock().remove(terminalId);
    }

    pub(crate) fn rememberLive(&self, terminalId: &str, live: Option<super::convApi::LiveView>) {
        self.live.lock().insert(terminalId.to_owned(), live);
    }

    /// 实时层推送任务退出（宽限期内无人订阅）后画面不再跟着刷新，丢掉缓存，免得接力快照拿到过期的对话框。
    pub(crate) fn forgetLive(&self, terminalId: &str) {
        self.live.lock().remove(terminalId);
    }

    /// 最近一次推送的实时层；跟读任务没在跑（还没人订阅过）时为 `None`。
    pub(crate) fn lastLive(&self, terminalId: &str) -> Option<super::convApi::LiveView> {
        self.live.lock().get(terminalId).cloned().flatten()
    }

    /// 若 `tail -F` 正紧跟该终端的同一文件且缓存覆盖 `limit`（或已到文件开头），直接从内存返回末页（0 次 SSH）。
    pub(crate) fn cachedPage(&self, terminalId: &str, path: &str, limit: usize) -> Option<ConvPage> {
        let mut st = self.state.lock();
        let entry = st.cache.get_mut(terminalId)?;
        if !entry.live || entry.path != path {
            return None;
        }
        let page = entry.lastPage(limit)?;
        entry.lastUsed = Instant::now();
        Some(page)
    }

    /// 若 `tail -F` 正紧跟该文件：
    /// - `after` 落在缓存 `[startOffset, endOffset]` 内：直接从内存切片返回增量（0 次 SSH）；
    /// - `after < startOffset`（离开期间更新超过缓存上限）：直接返回缓存末页（`startOffset > after`），免去 SSH 往返。
    pub(crate) fn cachedAfter(&self, terminalId: &str, path: &str, after: u64, limit: usize) -> Option<ConvPage> {
        let mut st = self.state.lock();
        let entry = st.cache.get_mut(terminalId)?;
        if !entry.live || entry.path != path {
            return None;
        }
        entry.lastUsed = Instant::now();
        if after < entry.startOffset {
            return entry.lastPage(limit);
        }
        if after > entry.endOffset {
            return None;
        }
        // 缓存按文件偏移顺序追加，相同偏移的多条记录一起返回。
        let first = entry.entries.partition_point(|e| e.offset < after);
        Some(entry.pageFrom(after, first))
    }

    /// 首次拉末页完成后填充内存热缓存；若已有活跃 `tail -F` 覆盖到该偏移且已先推了新条目，保留新条目并标为 `live`。
    pub(crate) fn seedPage(&self, terminalId: &str, page: &ConvPage) {
        let mut st = self.state.lock();
        let followCovers = st
            .follows
            .get(terminalId)
            .is_some_and(|mark| mark.path == page.path && mark.startedAt <= page.endOffset);
        let now = Instant::now();
        let merged = match st.cache.get(terminalId) {
            Some(existing) if existing.path == page.path && existing.endOffset >= page.endOffset && existing.startOffset <= page.endOffset => {
                let first = existing.entries.partition_point(|e| e.offset < page.endOffset);
                let newer = &existing.entries[first..];
                let trimmed = page.entries.len() + newer.len() > cacheEntriesMax;
                let retain = cacheEntriesMax.saturating_sub(newer.len());
                let older = &page.entries[pageCut(&page.entries, retain)..];
                let mut kept = Vec::with_capacity(older.len() + newer.len());
                kept.extend_from_slice(older);
                kept.extend_from_slice(newer);
                // 只保留了本页与其后的缓存条目，覆盖范围从本页起点算，不能沿用更早的缓存起点（否则 `cachedAfter` 会漏掉中间条目）。
                let startOffset = if trimmed { kept[0].offset } else { page.startOffset };
                CachedConv {
                    path: page.path.clone(),
                    startOffset,
                    endOffset: existing.endOffset,
                    hasMore: startOffset > 0,
                    entries: kept,
                    meta: mergeNewerMeta(&page.meta, &existing.meta),
                    live: existing.live || followCovers,
                    lastUsed: now,
                }
            }
            _ => {
                let trimmed = page.entries.len() > cacheEntriesMax;
                let kept = page.entries[pageCut(&page.entries, cacheEntriesMax)..].to_vec();
                let startOffset = if trimmed { kept[0].offset } else { page.startOffset };
                CachedConv {
                    path: page.path.clone(),
                    startOffset,
                    endOffset: page.endOffset,
                    hasMore: startOffset > 0,
                    entries: kept,
                    meta: page.meta.clone(),
                    live: followCovers,
                    lastUsed: now,
                }
            }
        };
        st.cache.insert(terminalId.to_owned(), merged);
        trimCache(&mut st.cache);
    }

    /// `tail -F`、轮询或远端 `?after=` 拿到增量后推进内存热缓存；偏移有缺口时清掉缓存避免提供断裂视图。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn appendDelta(
        &self,
        terminalId: &str,
        path: &str,
        fromOffset: u64,
        nextOffset: u64,
        entries: &[ConvEntry],
        meta: Option<&ConvMeta>,
        reset: bool,
        liveStream: bool,
    ) {
        let mut st = self.state.lock();
        let now = Instant::now();
        let sameFile = st.cache.get(terminalId).is_some_and(|entry| entry.path == path);
        if reset || (!sameFile && fromOffset == 0) {
            let trimmed = entries.len() > cacheEntriesMax;
            let kept = entries[pageCut(entries, cacheEntriesMax)..].to_vec();
            let startOffset = if trimmed { kept[0].offset } else { 0 };
            st.cache.insert(
                terminalId.to_owned(),
                CachedConv {
                    path: path.to_owned(),
                    startOffset,
                    endOffset: nextOffset,
                    hasMore: startOffset > 0,
                    entries: kept,
                    meta: meta.cloned().unwrap_or_default(),
                    live: liveStream,
                    lastUsed: now,
                },
            );
            trimCache(&mut st.cache);
            return;
        }
        let Some(existing) = st.cache.get_mut(terminalId).filter(|entry| entry.path == path) else {
            return;
        };
        if fromOffset > existing.endOffset {
            st.cache.remove(terminalId);
            return;
        }
        let first = entries.partition_point(|entry| entry.offset < existing.endOffset);
        let fresh = &entries[first..];
        if !fresh.is_empty() {
            let trimmed = existing.entries.len() + fresh.len() > cacheEntriesMax;
            // 先淘汰旧条目，再追加，避免缓存满后每次都重新分配整页。
            let retain = cacheEntriesMax.saturating_sub(fresh.len());
            let cut = pageCut(&existing.entries, retain);
            if cut > 0 {
                existing.entries.drain(..cut);
            }
            let start = pageCut(fresh, cacheEntriesMax);
            existing.entries.extend_from_slice(&fresh[start..]);
            if trimmed {
                existing.startOffset = existing.entries[0].offset;
                existing.hasMore = existing.startOffset > 0;
            }
        }
        existing.endOffset = existing.endOffset.max(nextOffset);
        if let Some(newer) = meta {
            existing.meta = mergeNewerMeta(&existing.meta, newer);
        }
        existing.live |= liveStream;
        existing.lastUsed = now;
    }

    /// 活跃 `tail -F` 流已成功打开并从 `startOffset` 开始跟读：若已有同文件且偏移对齐的缓存，立刻标为 `live`。
    fn markStreamLive(&self, terminalId: &str, path: &str, startOffset: u64) {
        let mut st = self.state.lock();
        st.follows.insert(terminalId.to_owned(), FollowMark { path: path.to_owned(), startedAt: startOffset });
        match st.cache.get_mut(terminalId) {
            Some(c) if c.path == path && c.endOffset == startOffset => {
                c.live = true;
                c.lastUsed = Instant::now();
            }
            Some(c) if c.path != path || c.endOffset < startOffset => {
                st.cache.remove(terminalId);
            }
            _ => {}
        }
    }

    /// `tail -F` 流断开或跟读任务退出：取消 `live` 标记（缓存条目保留供增量核对）。
    fn endFollow(&self, terminalId: &str) {
        let mut st = self.state.lock();
        st.follows.remove(terminalId);
        if let Some(c) = st.cache.get_mut(terminalId) {
            c.live = false;
        }
    }
}

struct FollowGuard<'a> {
    hub: &'a RemoteHub,
    terminalId: String,
}

impl Drop for FollowGuard<'_> {
    fn drop(&mut self) {
        self.hub.convTails.endFollow(&self.terminalId);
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
        Follow {
            hub,
            term: &term,
            tr: &tr,
            offset: start,
            buf: Vec::new(),
            pid: None,
            needRelocate: false,
            agyTitle: None,
            agyTitleDue: (tr.format == Format::Agy).then(|| Instant::now() + Duration::from_secs(2)),
            agyTitleTries: 0,
            claudeAuthTitle: None,
            claudeProvisionalTitle: None,
            claudeTitleDue: (tr.format == Format::Claude).then(|| Instant::now() + Duration::from_secs(3)),
            claudeTitleTries: 0,
        }
        .run(switched, &mut wanted)
        .await;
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
    /// `agy` 最近一次从 `conversation_summaries.db` 读到的 AI 生成会话标题（不落 `transcript.jsonl`）。
    agyTitle: Option<String>,
    /// 下次轮询 `conversation_summaries.db` 标题的时刻。
    agyTitleDue: Option<Instant>,
    /// 连续未查到 `agy` DB 标题时的退避计数。
    agyTitleTries: u8,
    /// Claude Code 已收到的权威会话标题（`custom-title` / `ai-title`）。
    claudeAuthTitle: Option<String>,
    /// Claude Code 新会话尚未出现权威标题前由首条用户输入派生的临时标题。
    claudeProvisionalTitle: Option<String>,
    /// 下次补查 Claude Code 远端完整会话标题的时刻。
    claudeTitleDue: Option<Instant>,
    claudeTitleTries: u8,
}

enum Next {
    Stdout(bytes::Bytes),
    Ended,
    Tick,
}

impl Follow<'_> {
    async fn run(mut self, reset: bool, wanted: &mut Wanted) {
        let _guard = FollowGuard { hub: self.hub, terminalId: self.term.terminalId().to_owned() };
        let mut stream = self.openTail().await;
        let mut liveStream = stream.is_some();
        if liveStream {
            self.hub.convTails.markStreamLive(self.term.terminalId(), &self.tr.path, self.offset);
        }
        if reset {
            self.emit(self.offset, Vec::new(), None, true, liveStream);
        }
        let mut lastPoll = Instant::now() - pollIdle;
        let mut lastRelocate = Instant::now();
        let mut lastInputSeen = self.term.lastHumanInput();
        let mut inputCheckStage = 0u8;
        let mut lastAgentState = self.term.agentView().state;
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
            if self.tr.format == Format::Codex &&
                (self.term.agentView().adapter != Adapter::Codex ||
                self.term.agentSession().as_deref() != transcript::codexSessionIdOf(&self.tr.path)) {
                return;
            }
            match next {
                Next::Stdout(bytes) => {
                    self.buf.extend_from_slice(&bytes);
                    self.drain(liveStream);
                    continue;
                }
                Next::Ended => {
                    stream = None;
                    liveStream = false;
                    self.hub.convTails.endFollow(self.term.terminalId());
                }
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
                let currentState = self.term.agentView().state;
                if self.tr.format == Format::Agy {
                    if lastAgentState == AgentState::Working && currentState == AgentState::Idle && self.agyTitle.is_none() {
                        self.agyTitleDue = Some(Instant::now() + Duration::from_secs(1));
                        self.agyTitleTries = 0;
                    }
                    if self.agyTitleDue.is_some_and(|at| Instant::now() >= at) {
                        self.agyTitleDue = None;
                        self.refreshAgyTitle(liveStream).await;
                    }
                } else if self.tr.format == Format::Claude {
                    if lastAgentState == AgentState::Working && currentState == AgentState::Idle && self.claudeAuthTitle.is_none() {
                        self.claudeTitleDue = Some(Instant::now() + Duration::from_secs(2));
                        self.claudeTitleTries = 0;
                    }
                    if self.claudeTitleDue.is_some_and(|at| Instant::now() >= at) {
                        self.claudeTitleDue = None;
                        self.refreshClaudeTitle(liveStream).await;
                    }
                }
                // 面板刚关掉（如在 `/resume` 里选了别的会话）：从会话视图按键不算终端输入，这里补一次核对
                if matches!(lastAgentState, AgentState::AwaitingHuman | AgentState::Unknown) && currentState == AgentState::Idle {
                    self.needRelocate = true;
                }
                lastAgentState = currentState;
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
                let periodicGap = if currentState == AgentState::Working { relocateWorking } else { relocateIdle };
                let due = (self.needRelocate && lastRelocate.elapsed() >= relocateSoon) || inputDue || lastRelocate.elapsed() >= periodicGap;
                if due {
                    self.needRelocate = false;
                    lastRelocate = Instant::now();
                    if let Some(found) = self.relocate().await {
                        let _guard = self.term.ctx().locateLock.lock().await;
                        if found.format == Format::Codex && tracker::codexScreenId(self.term).is_some_and(|id| transcript::codexSessionIdOf(&found.path) != Some(&id)) {
                            return;
                        }
                        tracker::adoptTranscript(self.hub, self.term, Some(found));
                        self.term.resetSessionTitle();
                        return;
                    }
                    if self.tr.format == Format::Agy && self.agyTitle.is_none() && self.agyTitleDue.is_none() {
                        self.refreshAgyTitle(liveStream).await;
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
                self.drain(false);
                true
            }
            Err(_) => true,
        }
    }

    /// 把缓冲里的完整行映射并推送；超长的无换行积压整段跳过。
    fn drain(&mut self, liveStream: bool) {
        let mut meta = ConvMeta::default();
        let (entries, consumed) = mapChunkFor(self.tr.format, &self.buf, self.offset, Limits::view, &mut meta);
        if consumed > 0 {
            if entries.iter().any(|entry| matches!(&entry.body, ConvBody::Command { name, .. } if isSwitchCommand(name))) {
                self.needRelocate = true;
            }
            if let Some(model) = meta.model.as_deref()
                && self.tr.format == Format::Claude
                && let Some(session) = self.hub.ccSessionOfTerminal(self.term.terminalId())
            {
                self.hub.ccLearnModel(&session.sessionId, model);
            }
            if let Some(title) = meta.title.as_deref() {
                if self.tr.format == Format::Claude {
                    self.claudeAuthTitle = Some(title.to_owned());
                    self.claudeTitleDue = None;
                }
                self.term.setSessionTitle(title);
            } else if matches!(self.tr.format, Format::Claude | Format::Codex)
                && self.claudeAuthTitle.is_none()
                && self.claudeProvisionalTitle.is_none()
                && let Some(fallback) = provisionalUserTitle(&entries)
            {
                self.claudeProvisionalTitle = Some(fallback.clone());
                self.term.setSessionTitleWith(&fallback, TitleSource::Fallback);
                meta.title = Some(fallback);
            }
            if self.tr.format == Format::Agy && self.agyTitle.is_none() && self.agyTitleDue.is_none() {
                self.agyTitleDue = Some(Instant::now() + Duration::from_secs(2));
                self.agyTitleTries = 0;
            } else if self.tr.format == Format::Claude && self.claudeAuthTitle.is_none() && self.claudeTitleDue.is_none() {
                self.claudeTitleDue = Some(Instant::now() + Duration::from_secs(3));
                self.claudeTitleTries = 0;
            }
            let from = self.offset;
            self.buf.drain(..consumed);
            self.offset += consumed as u64;
            self.emit(from, entries, (!meta.isEmpty()).then_some(meta), false, liveStream);
        } else if self.buf.len() > lineMax {
            let from = self.offset;
            self.offset += self.buf.len() as u64;
            self.buf.clear();
            self.emit(from, Vec::new(), None, false, liveStream);
        }
    }

    /// 查远端 Claude Code 会话文件的完整标题（`custom-title` > `ai-title` > 首条用户消息），用于补齐订阅前已写入或异步延迟落盘的标题。
    async fn refreshClaudeTitle(&mut self, liveStream: bool) {
        if let Some(title) = transcript::readClaudeTitle(self.hub, self.term.hostId(), &self.tr.path).await {
            let sameAsProvisional = self.claudeProvisionalTitle.as_deref() == Some(title.as_str());
            if !sameAsProvisional && self.claudeAuthTitle.as_deref() != Some(title.as_str()) {
                self.claudeAuthTitle = Some(title.clone());
                self.term.setSessionTitle(&title);
                let meta = ConvMeta { title: Some(title), ..ConvMeta::default() };
                self.emit(self.offset, Vec::new(), Some(meta), false, liveStream);
                return;
            }
            if self.claudeProvisionalTitle.is_none() {
                self.claudeProvisionalTitle = Some(title.clone());
                self.term.setSessionTitleWith(&title, TitleSource::Fallback);
                let meta = ConvMeta { title: Some(title), ..ConvMeta::default() };
                self.emit(self.offset, Vec::new(), Some(meta), false, liveStream);
            }
            if !sameAsProvisional {
                return;
            }
        }
        if self.claudeAuthTitle.is_none() && self.claudeTitleTries < 2 {
            let delay = 4u64 << self.claudeTitleTries;
            self.claudeTitleTries += 1;
            self.claudeTitleDue = Some(Instant::now() + Duration::from_secs(delay));
        }
    }

    /// 查远端 `conversation_summaries.db` 获取 `agy` 异步生成的真实会话标题；有新标题时以纯元数据增量推送给中栏与终端标签。
    async fn refreshAgyTitle(&mut self, liveStream: bool) {
        let Some(sid) = transcript::agySessionIdOf(&self.tr.path) else {
            return;
        };
        let found = transcript::readAgyTitle(self.hub, self.term.hostId(), sid).await;
        if let Some(title) = found.title {
            if self.agyTitle.as_deref() != Some(title.as_str()) {
                self.agyTitle = Some(title.clone());
                self.term.setSessionTitle(&title);
                let meta = ConvMeta { title: Some(title), ..ConvMeta::default() };
                self.emit(self.offset, Vec::new(), Some(meta), false, liveStream);
            }
            return;
        }
        if self.agyTitle.is_none() && self.agyTitleTries < 3 {
            let delay = 4u64 << self.agyTitleTries;
            self.agyTitleTries += 1;
            self.agyTitleDue = Some(Instant::now() + Duration::from_secs(delay));
        }
    }

    fn emit(&self, fromOffset: u64, entries: Vec<ConvEntry>, meta: Option<ConvMeta>, reset: bool, liveStream: bool) {
        self.hub.convTails.appendDelta(self.term.terminalId(), &self.tr.path, fromOffset, self.offset, &entries, meta.as_ref(), reset, liveStream);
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

    /// 按进程登记的会话核对是否换了文件（`/clear`、`/resume`、`/new`）；换了返回新文件。
    async fn relocate(&mut self) -> Option<TranscriptRef> {
        let adapter = self.term.agentView().adapter;
        if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy | Adapter::Codex) {
            return None;
        }
        let hostId = self.term.hostId();
        if adapter == Adapter::Codex && tracker::codexScreenId(self.term).is_some() {
            // 跟踪器按状态栏线程号即时切换，无须再按 PID 轮询。
            return None;
        }
        if self.pid.is_none() {
            let snap = procTree::snapshot(self.hub, self.term).await.ok()?;
            let (found, proc) = snap.findAgent()?;
            if found != adapter {
                return None;
            }
            self.pid = Some(proc.pid);
        }
        match adapter {
            Adapter::ClaudeCode => {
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
            Adapter::Codex => {
                let found = transcript::codexOfPid(self.hub,hostId,self.pid?).await;
                if found.is_none() { self.pid = None; }
                found.filter(|tr| tr.path != self.tr.path && safePath(&tr.path))
            }
            Adapter::Agy => {
                let Some(sid) = transcript::agySessionOfPid(self.hub, hostId, self.pid?).await else {
                    self.pid = None;
                    return None;
                };
                if transcript::agySessionIdOf(&self.tr.path) == Some(sid.as_str()) {
                    return None;
                }
                transcript::locateAgyBySessionId(self.hub, hostId, &sid).await.filter(|found| safePath(&found.path))
            }
            _ => None,
        }
    }
}

pub(crate) fn isSwitchCommand(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "/clear" || lower.starts_with("/clear ") || lower == "/resume" || lower.starts_with("/resume ") || lower == "/new" || lower.starts_with("/new ")
}

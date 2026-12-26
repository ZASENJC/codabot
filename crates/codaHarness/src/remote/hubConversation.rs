//! [`RemoteHub`] 的中栏会话方法（设计 harnessTermViewDesign §4.4）：按字节倒读会话记录末尾一页、按偏移取单条全文。
//! 增量推送见 [`super::transcriptTail`]。本机索引里的中栏会话另由 [`super::convCache`] 缓存展示级条目，
//! 主机未连接或远端记录读不到时据此只读翻页（`TV-D20`）；其余会话内容只在内存里经过。

use super::api::Adapter;
use super::convApi::{ConvEntry, ConvMeta, ConvPage, ConvSubagent, HistoryLookup};
use super::procTree::runSh;
use super::remoteShell::shellQuote;
use super::transcript::{self, Format, TranscriptRef, transcriptUnavailable};
use super::transcriptTail::{conversationRef, safePath};
use super::transcriptView::{Limits, foldMetaFor, mapChunkFor, mapLineFor, mapSubagentRecordFor};
use super::{RemoteError, RemoteHub};
use std::sync::Arc;
use std::time::Duration;

/// 一页条目数的缺省与范围。
const pageDefault: usize = 60;
const pageMin: usize = 20;
const pageMax: usize = 1000;
/// 倒读：首块大小（512 KiB 经 gzip 约 60–100 KiB，常规首屏 1 次往返即可读齐）、单块上限与一次请求读的总量上限。
const backFirst: u64 = 512 * 1024;
const backChunkMax: u64 = 8 * 1024 * 1024;
const backTotalMax: u64 = 16 * 1024 * 1024;
/// 增量追平（`?after=`）单次正向读取上限：超出则自动回退返回最新末页，避免阻塞解析数 MB 缺口。
const deltaReadMax: usize = 2 * 1024 * 1024;
/// 单条全文的读取上限。
const itemMax: usize = 32 * 1024 * 1024;
/// 子代理会话记录只读末尾这么多字节。
const subagentMax: u64 = 4 * 1024 * 1024;
/// 子代理记录最多返回的条目数。
const subagentEntriesMax: usize = 400;

/// 倒读会话记录的游标（`end` 总是行首或文件末尾）：每块从 `end` 往前读 `chunk` 字节；块里没有完整的行就把块加倍，
/// 加到上限仍没有（单行超过块上限，如巨大的工具输出）就跳过这一行。
struct BackScan {
    end: u64,
    chunk: u64,
    total: u64,
}

impl BackScan {
    fn new(end: u64) -> Self {
        Self { end, chunk: backFirst, total: 0 }
    }

    /// 下一块的起点；读到文件开头或读够一次请求的总量时为 `None`。
    fn next(&self) -> Option<u64> {
        (self.end > 0 && self.total < backTotalMax).then(|| self.end.saturating_sub(self.chunk))
    }

    /// 读到 `[from, end)` 后：返回块里第一个完整行在块内的起点；没有完整行时调整块大小或跳过，返回 `None` 再读。
    fn feed(&mut self, from: u64, data: &[u8]) -> Option<usize> {
        self.total += data.len() as u64;
        if from == 0 {
            return Some(0);
        }
        // 第一行可能从中间截断，跳到第一个换行之后。唯一的换行是末字节时块里只有某一行的尾部（贴图、读图结果等超大单行），
        // 同样算没有完整行：否则起点落在 `end` 上，游标原地不动
        match data.iter().position(|b| *b == b'\n') {
            Some(nl) if nl + 1 < data.len() => Some(nl + 1),
            _ if self.chunk < backChunkMax => {
                self.chunk *= 2;
                None
            }
            _ => {
                self.end = from;
                None
            }
        }
    }

    /// 块里从 `lineStart` 起的行已映射完，下一块从它往前读，并自适应加倍块长减少长会话串行往返次数。
    fn advance(&mut self, lineStart: u64) {
        self.end = lineStart;
        self.chunk = self.chunk.saturating_mul(2).clamp(backFirst, backChunkMax);
    }
}

fn notConnected() -> RemoteError {
    RemoteError::conflict("NOT_CONNECTED", "主机尚未连接")
}

fn validAgentId(agentId: &str) -> bool {
    !agentId.is_empty() && agentId.len() <= 64 && agentId.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 主会话记录 `<dir>/<sessionId>.jsonl` 旁边子代理的记录：`<dir>/<sessionId>/subagents/agent-<agentId>.jsonl`。
fn subagentPath(transcript: &str, agentId: &str) -> Option<String> {
    let base = transcript.strip_suffix(".jsonl")?;
    Some(format!("{base}/subagents/agent-{agentId}.jsonl"))
}

/// `agy` 子代理自己的会话记录：同处 `/.gemini/antigravity-cli/brain/` 下、按子代理 UUID 定位。
fn agySubagentPath(transcript: &str, agentId: &str) -> Option<String> {
    if !transcript::validSessionId(agentId) {
        return None;
    }
    let (head, _) = transcript.split_once("/.gemini/antigravity-cli/brain/")?;
    let path = format!("{head}/.gemini/antigravity-cli/brain/{agentId}/.system_generated/logs/transcript.jsonl");
    safePath(&path).then_some(path)
}

/// `agy` 的 `transcript.jsonl` 某行带 `truncated_fields` 时，按相同行号从同级 `transcript_full.jsonl` 取未截断原行并核对 `step_index`。
async fn readAgyFullLine(hub: &RemoteHub, hostId: &str, compactPath: &str, offset: u64, stepIndex: u64) -> Option<String> {
    let fullPath = format!("{}transcript_full.jsonl", compactPath.strip_suffix("transcript.jsonl")?);
    let script = format!(
        "c={}\nf={}\n[ -f \"$f\" ] || exit 0\nn=$(head -c {offset} \"$c\" 2>/dev/null | wc -l | tr -d '[:space:]')\n[ -n \"$n\" ] || exit 0\nsed -n \"$((n + 1))p\" \"$f\" 2>/dev/null | head -c {itemMax}\nexit 0\n",
        shellQuote(compactPath),
        shellQuote(&fullPath),
    );
    let out = runSh(hub, hostId, &script, Duration::from_secs(15), itemMax + 64).await.ok()?;
    let line = out.stdoutText();
    let trimmed = line.trim_end_matches(['\r', '\n']);
    let rec: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    (rec.get("step_index").and_then(serde_json::Value::as_u64) == Some(stepIndex)).then(|| trimmed.to_owned())
}

impl ConvMeta {
    /// 用更早的记录补上还没有的字段（倒读时新的优先）。
    pub(super) fn fillFrom(&mut self, older: ConvMeta) {
        let fill = |slot: &mut Option<String>, value: Option<String>| {
            if slot.is_none() {
                *slot = value;
            }
        };
        fill(&mut self.model, older.model);
        fill(&mut self.permissionMode, older.permissionMode);
        fill(&mut self.effort, older.effort);
        fill(&mut self.title, older.title);
        fill(&mut self.cwd, older.cwd);
        fill(&mut self.gitBranch, older.gitBranch);
        if self.contextTokens.is_none() {
            self.contextTokens = older.contextTokens;
        }
    }
}

/// 最后一页的起点对齐到行首，同一条 JSONL 记录映射出的条目不拆开。
pub(super) fn pageCut(entries: &[ConvEntry], limit: usize) -> usize {
    let mut cut = entries.len().saturating_sub(limit);
    while cut > 0 && cut < entries.len() && entries[cut - 1].offset == entries[cut].offset {
        cut -= 1;
    }
    cut
}

pub(super) fn keepLast(mut entries: Vec<ConvEntry>, limit: usize) -> Vec<ConvEntry> {
    let cut = pageCut(&entries, limit);
    if cut == 0 { entries } else { entries.split_off(cut) }
}

pub(super) fn sessionIdOf(path: &str) -> String {
    if let Some(id) = transcript::agySessionIdOf(path).or_else(|| transcript::codexSessionIdOf(path)) {
        return id.to_owned();
    }
    path.rsplit('/').next().and_then(|name| name.strip_suffix(".jsonl")).unwrap_or_default().to_owned()
}

impl RemoteHub {
    /// 终端当前的实时层（最近一次推送的内容）；还没人订阅过该终端的中栏会话时为 `None`，订阅后随事件补上。
    pub fn liveNow(&self, terminalId: &str) -> Option<super::convApi::LiveView> {
        self.convTails.lastLive(terminalId)
    }

    /// `GET /terminals/:terminalId/conversation[?before=&limit=]`：`before` 之前（缺省为文件末尾）最近的一页条目。
    pub async fn conversationPage(self: &Arc<Self>, terminalId: &str, before: Option<u64>, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let tr = conversationRef(self, &term).await.ok_or_else(transcriptUnavailable)?;
        let clamped = limit.unwrap_or(pageDefault).clamp(pageMin, pageMax);
        if before.is_none()
            && let Some(cached) = self.convTails.cachedPage(terminalId, &tr.path, clamped)
        {
            return Ok(cached);
        }
        let page = self.pageAt(term.hostId(), tr.format, tr.path, before, Some(clamped)).await?;
        if before.is_none() {
            self.convTails.seedPage(terminalId, &page);
            if let Some(session) = self.ccSessionOfTerminal(terminalId) {
                self.spawnConvCacheSync(&session.sessionId);
            }
        }
        Ok(page)
    }

    /// `GET /terminals/:terminalId/conversation?after=<offset>[&limit=]`：增量追平 `after` 之后的新条目；
    /// 活跃跟读流命中内存热缓存时 0 次 SSH 直接返回；文件变短或增量过大时自动回退返回最新末页。
    pub async fn conversationAfter(self: &Arc<Self>, terminalId: &str, after: u64, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let tr = conversationRef(self, &term).await.ok_or_else(transcriptUnavailable)?;
        let clamped = limit.unwrap_or(pageDefault).clamp(pageMin, pageMax);
        if let Some(cached) = self.convTails.cachedAfter(terminalId, &tr.path, after, clamped) {
            return Ok(cached);
        }
        let page = self.deltaAt(term.hostId(), tr.format, tr.path, after, Some(clamped)).await?;
        if page.startOffset == after && page.endOffset >= after {
            let meta = (!page.meta.isEmpty()).then_some(&page.meta);
            self.convTails.appendDelta(terminalId, &page.path, after, page.endOffset, &page.entries, meta, false, false);
        } else {
            self.convTails.seedPage(terminalId, &page);
        }
        Ok(page)
    }

    pub(super) async fn locateIndexedTranscript(&self, adapter: Adapter, hostId: &str, id: &str, cwd: Option<&str>) -> Option<TranscriptRef> {
        match adapter {
            Adapter::ClaudeCode => transcript::locateClaudeBySessionHint(self, hostId, id, cwd).await.filter(|tr| safePath(&tr.path)),
            Adapter::Codex => transcript::locateCodexBySession(self, hostId, id, cwd).await.filter(|tr| safePath(&tr.path)),
            Adapter::Agy => transcript::locateAgyBySessionId(self, hostId, id).await.filter(|tr| safePath(&tr.path)),
            _ => None,
        }
    }

    async fn resolveTranscriptTarget(
        &self,
        sessionId: &str,
        lookup: Option<HistoryLookup>,
    ) -> Result<(String, Adapter, String, Option<String>), RemoteError> {
        if let Ok(session) = self.ccSession(sessionId) {
            let id = session.lastSessionId.unwrap_or(session.sessionId);
            return Ok((session.hostId, session.adapter, id, Some(session.cwd)));
        }
        let Some(lookup) = lookup else {
            return Err(RemoteError::notFound("CC_SESSION_NOT_FOUND", "中栏会话不存在"));
        };
        if !transcript::validSessionId(sessionId) {
            return Err(RemoteError::bad("会话标识无效"));
        }
        if !matches!(lookup.adapter, Adapter::ClaudeCode | Adapter::Agy | Adapter::Codex) {
            return Err(RemoteError::bad("中栏历史会话只支持 Claude Code、Codex 与 Antigravity"));
        }
        let cwd = match lookup.cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(c) if super::ccSessions::validCwd(c) => Some(c.to_owned()),
            Some(_) => return Err(RemoteError::bad("远端目录须是绝对路径")),
            None => None,
        };
        self.hosts.get(&lookup.hostId).await?;
        Ok((lookup.hostId, lookup.adapter, sessionId.to_owned(), cwd))
    }

    /// `GET /cc/sessions/:sessionId/conversation[?before=&limit=]`：终端已结束的中栏会话按索引里的主机与会话 id
    /// （`/clear` 后取最新的）在远端定位会话记录，读法同 [`Self::conversationPage`]；只读，不开终端。
    pub async fn ccConversationPage(self: &Arc<Self>, sessionId: &str, before: Option<u64>, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        self.ccConversationPageWithLookup(sessionId, before, limit, None).await
    }

    /// 支持未入本机索引的远端历史会话（由 `lookup` 指定主机、适配器与可选目录）直接只读翻页。
    pub async fn ccConversationPageWithLookup(
        self: &Arc<Self>,
        sessionId: &str,
        before: Option<u64>,
        limit: Option<usize>,
        lookup: Option<HistoryLookup>,
    ) -> Result<ConvPage, RemoteError> {
        let (hostId, adapter, id, cwd) = self.resolveTranscriptTarget(sessionId, lookup).await?;
        if self.connections.epoch(&hostId).is_none() {
            return self.cachedConversation(&hostId, &id, before, None, limit, notConnected()).await;
        }
        let cwdRef = cwd.as_deref();
        let remote = async {
            let hadCache = self.cachedTranscriptPath(&hostId, &id).is_some();
            let tr = self
                .locateIndexedTranscript(adapter, &hostId, &id, cwdRef)
                .await
                .ok_or_else(transcriptUnavailable)?;
            match self.pageAt(&hostId, tr.format, tr.path, before, limit).await {
                Err(err) if hadCache && err.code == Some("TRANSCRIPT_UNAVAILABLE") => {
                    // 缓存路径失效（远端移动或删除）：清缓存并重新定位一次
                    self.forgetTranscriptPath(&hostId, &id);
                    let fresh = self
                        .locateIndexedTranscript(adapter, &hostId, &id, cwdRef)
                        .await
                        .ok_or_else(transcriptUnavailable)?;
                    self.pageAt(&hostId, fresh.format, fresh.path, before, limit).await
                }
                other => other,
            }
        };
        match remote.await {
            Ok(page) => {
                if before.is_none() {
                    self.spawnConvCacheSync(sessionId);
                }
                Ok(page)
            }
            // 远端记录读不到（被删、主机重装等）：有本机缓存就只读显示缓存
            Err(err) => self.cachedConversation(&hostId, &id, before, None, limit, err).await,
        }
    }

    /// `GET /cc/sessions/:sessionId/conversation?after=<offset>[&limit=]`：已结束会话的增量追平。
    pub async fn ccConversationAfter(self: &Arc<Self>, sessionId: &str, after: u64, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        self.ccConversationAfterWithLookup(sessionId, after, limit, None).await
    }

    /// 支持未入本机索引的远端历史会话增量追平。
    pub async fn ccConversationAfterWithLookup(
        self: &Arc<Self>,
        sessionId: &str,
        after: u64,
        limit: Option<usize>,
        lookup: Option<HistoryLookup>,
    ) -> Result<ConvPage, RemoteError> {
        let (hostId, adapter, id, cwd) = self.resolveTranscriptTarget(sessionId, lookup).await?;
        if self.connections.epoch(&hostId).is_none() {
            return self.cachedConversation(&hostId, &id, None, Some(after), limit, notConnected()).await;
        }
        let cwdRef = cwd.as_deref();
        let remote = async {
            let hadCache = self.cachedTranscriptPath(&hostId, &id).is_some();
            let tr = self
                .locateIndexedTranscript(adapter, &hostId, &id, cwdRef)
                .await
                .ok_or_else(transcriptUnavailable)?;
            match self.deltaAt(&hostId, tr.format, tr.path, after, limit).await {
                Err(err) if hadCache && err.code == Some("TRANSCRIPT_UNAVAILABLE") => {
                    self.forgetTranscriptPath(&hostId, &id);
                    let fresh = self
                        .locateIndexedTranscript(adapter, &hostId, &id, cwdRef)
                        .await
                        .ok_or_else(transcriptUnavailable)?;
                    self.deltaAt(&hostId, fresh.format, fresh.path, after, limit).await
                }
                other => other,
            }
        };
        match remote.await {
            Ok(page) => {
                self.spawnConvCacheSync(sessionId);
                Ok(page)
            }
            Err(err) => self.cachedConversation(&hostId, &id, None, Some(after), limit, err).await,
        }
    }

    /// 从 `after` 正向压缩读取增量；文件变短或积压超出上限时自动回退到末尾分页。
    async fn deltaAt(self: &Arc<Self>, hostId: &str, format: Format, path: String, after: u64, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        let (size, data) = transcript::readRaw(self, hostId, &path, after, deltaReadMax).await?;
        if size < after || after.saturating_add(data.len() as u64) < size {
            return self.pageAt(hostId, format, path, None, limit).await;
        }
        if data.is_empty() {
            return Ok(ConvPage {
                sessionId: sessionIdOf(&path),
                path,
                startOffset: after,
                endOffset: after,
                hasMore: after > 0,
                entries: Vec::new(),
                meta: ConvMeta::default(),
                cachedAt: None,
            });
        }
        let mut meta = ConvMeta::default();
        let (entries, consumed) = mapChunkFor(format, &data, after, Limits::view, &mut meta);
        Ok(ConvPage {
            sessionId: sessionIdOf(&path),
            path,
            startOffset: after,
            endOffset: after + consumed as u64,
            hasMore: after > 0,
            entries,
            meta,
            cachedAt: None,
        })
    }

    async fn pageAt(self: &Arc<Self>, hostId: &str, format: Format, path: String, before: Option<u64>, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        let limit = limit.unwrap_or(pageDefault).clamp(pageMin, pageMax);
        let mut endOffset: Option<u64> = None;
        let (mut entries, mut meta) = (Vec::new(), ConvMeta::default());

        // 首次拉末页（`before` 缺省）：合并 `wc -c` + `tail` + `gzip -1` 进一次往返，消灭单独的 `fileSize` RTT；
        // `agy` 并行查 `conversation_summaries.db` 取真实会话标题（不增加额外往返耗时）。
        let mut agyDbTitle = transcript::AgyDbTitle::default();
        let mut scan = match before {
            None => {
                let (size, from, data) = if format == Format::Agy {
                    let sid = sessionIdOf(&path);
                    let (tailRes, dbTitle) = tokio::join!(
                        transcript::readTail(self, hostId, &path, backFirst as usize),
                        transcript::readAgyTitle(self, hostId, &sid),
                    );
                    agyDbTitle = dbTitle;
                    tailRes?
                } else {
                    transcript::readTail(self, hostId, &path, backFirst as usize).await?
                };
                let mut scan = BackScan::new(size);
                if let Some(skip) = scan.feed(from, &data) {
                    let lineStart = from + skip as u64;
                    let mut older = ConvMeta::default();
                    let (got, consumed) = mapChunkFor(format, &data[skip..], lineStart, Limits::view, &mut older);
                    endOffset = Some(lineStart + consumed as u64);
                    meta.fillFrom(older);
                    entries = got;
                    scan.advance(lineStart);
                }
                scan
            }
            Some(bound) => BackScan::new(bound),
        };

        while entries.len() < limit
            && let Some(from) = scan.next()
        {
            let (size, data) = transcript::readRaw(self, hostId, &path, from, (scan.end - from) as usize).await?;
            // 往前翻页时文件被截断变短：重定游标到最新文件尾，不额外跑前置 `fileSize`
            if scan.end > size {
                scan = BackScan::new(size);
                continue;
            }
            let Some(skip) = scan.feed(from, &data) else { continue };
            let lineStart = from + skip as u64;
            let mut older = ConvMeta::default();
            let (mut got, consumed) = mapChunkFor(format, &data[skip..], lineStart, Limits::view, &mut older);
            endOffset.get_or_insert(lineStart + consumed as u64);
            meta.fillFrom(older);
            got.extend(entries);
            entries = got;
            scan.advance(lineStart);
        }
        if before.is_none() {
            match format {
                Format::Agy => {
                    if let Some(title) = agyDbTitle.title {
                        meta.title = Some(title);
                    } else if meta.title.is_none()
                        && let Some(preview) = agyDbTitle.preview
                    {
                        meta.title = Some(preview);
                    }
                }
                Format::Codex if meta.title.is_none() && scan.end == 0 => {
                    meta.title = super::transcriptView::provisionalUserTitle(&entries);
                }
                Format::Claude if meta.title.is_none() => {
                    meta.title = transcript::readClaudeTitle(self, hostId, &path).await;
                }
                _ => {}
            }
        }
        let end = scan.end;
        let trimmed = entries.len() > limit;
        let entries = keepLast(entries, limit);
        // 截掉了更早的条目时从保留的第一条接着翻；否则从读到的最早行首接着翻
        let startOffset = if trimmed { entries[0].offset } else { end };
        Ok(ConvPage {
            sessionId: sessionIdOf(&path),
            path,
            startOffset,
            endOffset: endOffset.unwrap_or(end),
            hasMore: startOffset > 0,
            entries,
            meta,
            cachedAt: None,
        })
    }

    /// `GET /terminals/:terminalId/conversation/subagent?agentId=`：子代理（CC `Task`/`Agent` 或 `agy` `invoke_subagent`）自己的会话记录（TV5），
    /// 只读末尾 4 MiB、至多 400 条（单次往返压缩读取）。
    pub async fn conversationSubagent(self: &Arc<Self>, terminalId: &str, agentId: &str) -> Result<ConvSubagent, RemoteError> {
        if !validAgentId(agentId) {
            return Err(RemoteError::bad("agentId 只能含字母、数字、`-` 与 `_`".to_owned()));
        }
        let term = self.terminals.get(terminalId)?;
        let tr = conversationRef(self, &term).await.ok_or_else(transcriptUnavailable)?;
        let path = match tr.format {
            Format::Claude => subagentPath(&tr.path, agentId),
            Format::Agy => agySubagentPath(&tr.path, agentId),
            _ => None,
        }
        .ok_or_else(transcriptUnavailable)?;
        let hostId = term.hostId();
        let (_, from, data) = transcript::readTail(self, hostId, &path, subagentMax as usize)
            .await
            .map_err(|_| RemoteError::notFound("SUBAGENT_NOT_FOUND", "没有找到这个子代理的会话记录"))?;
        let skip = if from == 0 { 0 } else { data.iter().position(|b| *b == b'\n').map_or(data.len(), |nl| nl + 1) };
        let mut entries = Vec::new();
        let mut meta = ConvMeta::default();
        let mut at = from + skip as u64;
        for line in data[skip..].split_inclusive(|b| *b == b'\n') {
            if line.ends_with(b"\n")
                && let Ok(rec) = serde_json::from_slice::<serde_json::Value>(line)
            {
                foldMetaFor(tr.format, &rec, &mut meta);
                entries.extend(mapSubagentRecordFor(tr.format, &rec, at, Limits::view));
            }
            at += line.len() as u64;
        }
        let truncated = from > 0 || entries.len() > subagentEntriesMax;
        Ok(ConvSubagent {
            agentId: agentId.to_owned(),
            entries: keepLast(entries, subagentEntriesMax),
            truncated,
            meta: (!meta.isEmpty()).then_some(meta),
        })
    }

    /// `GET /terminals/:terminalId/conversation/item?offset=&index=`：按偏移取当前会话文件里某一行的某条全文（不截断）。
    pub async fn conversationItem(self: &Arc<Self>, terminalId: &str, offset: u64, index: usize) -> Result<ConvEntry, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let tr = conversationRef(self, &term).await.ok_or_else(transcriptUnavailable)?;
        let (size, data) = transcript::readRaw(self, term.hostId(), &tr.path, offset, itemMax).await?;
        if offset >= size {
            return Err(RemoteError::notFound("ITEM_NOT_FOUND", "会话记录里没有这一条"));
        }
        let end = data.iter().position(|b| *b == b'\n').ok_or_else(|| RemoteError::notFound("ITEM_NOT_FOUND", "这一条过长或尚未写完"))?;
        let compact = String::from_utf8_lossy(&data[..end]);
        let fullLine = if tr.format == Format::Agy
            && let Ok(rec) = serde_json::from_str::<serde_json::Value>(&compact)
            && rec.get("truncated_fields").and_then(serde_json::Value::as_array).is_some_and(|a| !a.is_empty())
            && let Some(step) = rec.get("step_index").and_then(serde_json::Value::as_u64)
        {
            readAgyFullLine(self, term.hostId(), &tr.path, offset, step).await
        } else {
            None
        };
        let line = fullLine.as_deref().unwrap_or(compact.as_ref());
        mapLineFor(tr.format, line, offset, Limits::full)
            .into_iter()
            .nth(index)
            .ok_or_else(|| RemoteError::notFound("ITEM_NOT_FOUND", "会话记录里没有这一条"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::convApi::ConvBody;

    fn entry(offset: u64, index: usize) -> ConvEntry {
        ConvEntry { id: format!("{offset}:{index}"), offset, at: None, parent: None, body: ConvBody::Interrupted {} }
    }

    #[test]
    fn keepLastAlignsToLineStart() {
        let entries = vec![entry(0, 0), entry(10, 0), entry(10, 1), entry(20, 0)];
        let kept = keepLast(entries.clone(), 2);
        assert_eq!(kept.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["10:0", "10:1", "20:0"]);
        assert_eq!(keepLast(entries, 10).len(), 4);
    }

    /// 按 [`BackScan`] 倒读内存里的文件一次（同一次分页请求），返回读到的完整行的起点（从早到晚）、下次接着翻的位置与读取次数。
    fn scanPage(file: &[u8], end: u64) -> (Vec<u64>, u64, usize) {
        let mut scan = BackScan::new(end);
        let (mut starts, mut reads) = (Vec::new(), 0);
        while let Some(from) = scan.next() {
            reads += 1;
            let data = &file[from as usize..scan.end as usize];
            let Some(skip) = scan.feed(from, data) else { continue };
            let lineStart = from + skip as u64;
            let mut got = Vec::new();
            let mut at = lineStart;
            for line in data[skip..].split_inclusive(|b| *b == b'\n') {
                if line.ends_with(b"\n") {
                    got.push(at);
                }
                at += line.len() as u64;
            }
            got.extend(starts);
            starts = got;
            scan.advance(lineStart);
        }
        (starts, scan.end, reads)
    }

    /// 像前端「载入更早的消息」一样一页页往前翻到文件开头，返回全部行起点与每页的读取次数。
    fn scanLines(file: &[u8], end: u64) -> (Vec<u64>, Vec<usize>) {
        let (mut all, mut reads, mut end) = (Vec::new(), Vec::new(), end);
        while end > 0 && reads.len() < 10 {
            let (mut got, next, n) = scanPage(file, end);
            got.extend(all);
            all = got;
            reads.push(n);
            end = next;
        }
        assert_eq!(end, 0, "没有翻到文件开头");
        (all, reads)
    }

    fn file(lines: &[usize]) -> (Vec<u8>, Vec<u64>) {
        let (mut data, mut starts) = (Vec::new(), Vec::new());
        for (i, len) in lines.iter().enumerate() {
            starts.push(data.len() as u64);
            data.extend(std::iter::repeat_n(b'a' + (i % 26) as u8, *len));
            data.push(b'\n');
        }
        (data, starts)
    }

    #[test]
    fn backScanReadsPastHugeLine() {
        // 50 行小记录 + 一行 600 KiB（如贴图）+ 10 行：原先首页只拿到末尾 10 行，往前翻永远为空
        let mut lens = vec![200; 50];
        lens.push(600 * 1024);
        lens.extend([200; 10]);
        let (data, starts) = file(&lens);
        let (got, reads) = scanLines(&data, data.len() as u64);
        assert_eq!(got, starts);
        assert_eq!(reads.len(), 1, "一页就该读完：{reads:?}");
        assert!(reads[0] < 8, "读了 {reads:?} 次");
    }

    #[test]
    fn backScanSkipsLineOverChunkMax() {
        let mut lens = vec![100; 5];
        lens.push(backChunkMax as usize + 1024);
        lens.extend([100; 3]);
        let (data, starts) = file(&lens);
        let (got, _) = scanLines(&data, data.len() as u64);
        let mut expected = starts.clone();
        expected.remove(5);
        assert_eq!(got, expected);
    }

    #[test]
    fn backScanFromMiddleAndIncompleteTail() {
        let (mut data, starts) = file(&[10, 20, 30]);
        data.extend_from_slice(b"partial");
        let (got, _) = scanLines(&data, data.len() as u64);
        assert_eq!(got, starts);
        let (got, _) = scanLines(&data, starts[2]);
        assert_eq!(got, starts[..2]);
    }

    #[test]
    fn metaPrefersNewer() {
        let mut newer = ConvMeta { title: Some("new".into()), ..ConvMeta::default() };
        newer.fillFrom(ConvMeta { title: Some("old".into()), model: Some("m".into()), ..ConvMeta::default() });
        assert_eq!(newer.title.as_deref(), Some("new"));
        assert_eq!(newer.model.as_deref(), Some("m"));
        assert_eq!(sessionIdOf("/h/.claude/projects/-x/abc-1.jsonl"), "abc-1");
    }
}

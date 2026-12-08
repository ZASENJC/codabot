//! [`RemoteHub`] 的中栏会话方法（设计 harnessTermViewDesign §4.4）：按字节倒读会话记录末尾一页、按偏移取单条全文。
//! 增量推送见 [`super::transcriptTail`]。会话内容只在内存里经过，不写本机磁盘（§8）。

use super::convApi::{ConvEntry, ConvMeta, ConvPage, ConvSubagent};
use super::transcript::{self, transcriptUnavailable};
use super::transcriptTail::{conversationRef, safePath};
use super::transcriptView::{Limits, mapChunk, mapLine, mapSubagentLine};
use super::{RemoteError, RemoteHub};
use std::sync::Arc;

/// 一页条目数的缺省与范围。
const pageDefault: usize = 200;
const pageMin: usize = 20;
const pageMax: usize = 1000;
/// 倒读：首块大小、单块上限与一次请求读的总量上限。
const backFirst: u64 = 256 * 1024;
const backChunkMax: u64 = 8 * 1024 * 1024;
const backTotalMax: u64 = 16 * 1024 * 1024;
/// 单条全文的读取上限。
const itemMax: usize = 32 * 1024 * 1024;
/// 子代理会话记录只读末尾这么多字节。
const subagentMax: u64 = 4 * 1024 * 1024;
/// 子代理记录最多返回的条目数。
const subagentEntriesMax: usize = 400;

fn validAgentId(agentId: &str) -> bool {
    !agentId.is_empty() && agentId.len() <= 64 && agentId.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 主会话记录 `<dir>/<sessionId>.jsonl` 旁边子代理的记录：`<dir>/<sessionId>/subagents/agent-<agentId>.jsonl`。
fn subagentPath(transcript: &str, agentId: &str) -> Option<String> {
    let base = transcript.strip_suffix(".jsonl")?;
    Some(format!("{base}/subagents/agent-{agentId}.jsonl"))
}

impl ConvMeta {
    /// 用更早的记录补上还没有的字段（倒读时新的优先）。
    fn fillFrom(&mut self, older: ConvMeta) {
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

/// 截到最后 `limit` 条，切点对齐到行首（同一行的条目不拆开）。
fn keepLast(mut entries: Vec<ConvEntry>, limit: usize) -> Vec<ConvEntry> {
    if entries.len() <= limit {
        return entries;
    }
    let mut cut = entries.len() - limit;
    let offset = entries[cut].offset;
    while cut > 0 && entries[cut - 1].offset == offset {
        cut -= 1;
    }
    entries.split_off(cut)
}

fn sessionIdOf(path: &str) -> String {
    path.rsplit('/').next().and_then(|name| name.strip_suffix(".jsonl")).unwrap_or_default().to_owned()
}

impl RemoteHub {
    /// `GET /terminals/:terminalId/conversation[?before=&limit=]`：`before` 之前（缺省为文件末尾）最近的一页条目。
    pub async fn conversationPage(self: &Arc<Self>, terminalId: &str, before: Option<u64>, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let tr = conversationRef(self, &term).await.ok_or_else(transcriptUnavailable)?;
        self.pageAt(term.hostId(), tr.path, before, limit).await
    }

    /// `GET /cc/sessions/:sessionId/conversation[?before=&limit=]`：终端已结束的中栏会话按索引里的主机与会话 id
    /// （`/clear` 后取最新的）在远端定位会话记录，读法同 [`Self::conversationPage`]；只读，不开终端。
    pub async fn ccConversationPage(self: &Arc<Self>, sessionId: &str, before: Option<u64>, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        let session = self.ccSession(sessionId)?;
        let id = session.lastSessionId.as_deref().unwrap_or(&session.sessionId);
        let tr = transcript::locateClaudeBySession(self, &session.hostId, id).await.filter(|tr| safePath(&tr.path)).ok_or_else(transcriptUnavailable)?;
        self.pageAt(&session.hostId, tr.path, before, limit).await
    }

    async fn pageAt(self: &Arc<Self>, hostId: &str, path: String, before: Option<u64>, limit: Option<usize>) -> Result<ConvPage, RemoteError> {
        let size = transcript::fileSize(self, hostId, &path).await.ok_or_else(transcriptUnavailable)?;
        let limit = limit.unwrap_or(pageDefault).clamp(pageMin, pageMax);
        let mut end = before.map_or(size, |b| b.min(size));
        let mut endOffset: Option<u64> = None;
        let (mut entries, mut meta) = (Vec::new(), ConvMeta::default());
        let (mut chunk, mut total) = (backFirst, 0u64);
        while end > 0 && entries.len() < limit && total < backTotalMax {
            let from = end.saturating_sub(chunk);
            let (_, data) = transcript::readRaw(self, hostId, &path, from, (end - from) as usize).await?;
            total += data.len() as u64;
            // 第一行可能从中间截断：不从文件开头读时跳到第一个换行之后
            let skip = if from == 0 {
                0
            } else if let Some(nl) = data.iter().position(|b| *b == b'\n') {
                nl + 1
            } else if chunk < backChunkMax {
                chunk *= 2;
                continue;
            } else {
                // 单行超过块上限（巨大的工具输出）：跳过它
                end = from;
                continue;
            };
            let lineStart = from + skip as u64;
            let mut older = ConvMeta::default();
            let (mut got, consumed) = mapChunk(&data[skip..], lineStart, Limits::view, &mut older);
            endOffset.get_or_insert(lineStart + consumed as u64);
            meta.fillFrom(older);
            got.extend(entries);
            entries = got;
            end = lineStart;
            chunk = backFirst.max(chunk);
        }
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
        })
    }

    /// `GET /terminals/:terminalId/conversation/subagent?agentId=`：子代理（`Task` / `Agent` 工具）自己的会话记录（TV5），
    /// 只读末尾 4 MiB、至多 400 条。
    pub async fn conversationSubagent(self: &Arc<Self>, terminalId: &str, agentId: &str) -> Result<ConvSubagent, RemoteError> {
        if !validAgentId(agentId) {
            return Err(RemoteError::bad("agentId 只能含字母、数字、`-` 与 `_`".to_owned()));
        }
        let term = self.terminals.get(terminalId)?;
        let tr = conversationRef(self, &term).await.ok_or_else(transcriptUnavailable)?;
        let path = subagentPath(&tr.path, agentId).ok_or_else(transcriptUnavailable)?;
        let hostId = term.hostId();
        let size = transcript::fileSize(self, hostId, &path).await.ok_or_else(|| RemoteError::notFound("SUBAGENT_NOT_FOUND", "没有找到这个子代理的会话记录"))?;
        let from = size.saturating_sub(subagentMax);
        let (_, data) = transcript::readRaw(self, hostId, &path, from, (size - from) as usize).await?;
        let skip = if from == 0 { 0 } else { data.iter().position(|b| *b == b'\n').map_or(data.len(), |nl| nl + 1) };
        let mut entries = Vec::new();
        let mut at = from + skip as u64;
        for line in data[skip..].split_inclusive(|b| *b == b'\n') {
            if line.ends_with(b"\n") {
                entries.extend(mapSubagentLine(&String::from_utf8_lossy(line), at, Limits::view));
            }
            at += line.len() as u64;
        }
        let truncated = from > 0 || entries.len() > subagentEntriesMax;
        Ok(ConvSubagent { agentId: agentId.to_owned(), entries: keepLast(entries, subagentEntriesMax), truncated })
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
        mapLine(&String::from_utf8_lossy(&data[..end]), offset, Limits::full)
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
        ConvEntry { id: format!("{offset}:{index}"), offset, at: None, body: ConvBody::Interrupted {} }
    }

    #[test]
    fn keepLastAlignsToLineStart() {
        let entries = vec![entry(0, 0), entry(10, 0), entry(10, 1), entry(20, 0)];
        let kept = keepLast(entries.clone(), 2);
        assert_eq!(kept.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["10:0", "10:1", "20:0"]);
        assert_eq!(keepLast(entries, 10).len(), 4);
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

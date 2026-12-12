//! 群聊唯一持久化写者 `RoomLogWriter`（`botGroupChatDesign` §4.1 / §4.3）。
//!
//! - 每个 `GroupRoom` 内仅有一个串行 `RoomLogWriter`（独占 `History` + `WriteGuard(Owner)`）；
//! - 临界区内单调分配 `seq`、严格线性串联 `parentId = current_leaf`（永不分叉）；
//! - 严格提交序：先 `History::appendHostFast` 落盘成功 → 更新内存缓存与 `latestSeq` → 释放写锁 → 再广播与派发；
//! - 空闲 30s 自动释放 `WriteGuard(Owner)`；`evictIfIdle()` 供 `DELETE /api/bot/remove` 同步卸载。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::history::{
    History, HistoryDirectory,
    roomMessage::{
        RoomMsgKind, RoomMsgValue, RoomSummaryRecord, RoomUserMeta, encodeGroupMsgRow,
        encodeGroupSummaryRow, encodeGroupUserRow, encodeUserMessageRow, extractUserRowText,
        parseGroupMsg, parseGroupSummary, parseGroupUserMeta, truncatePreview,
    },
};
use anyhow::{Context, Result};
use coda_core::lease::Leases;
use parking_lot::Mutex;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

pub const idleCloseTimeout: Duration = Duration::from_secs(30);
const leaseRenewInterval: Duration = Duration::from_secs(30);
/// 锚定上下文窗口默认保留条数与触发前移阈值（§4.3.2：20–30 条锚定，超 40 条整体前移一档保护缓存）。
pub const defaultWindowSize: usize = 25;
pub const windowShiftThreshold: usize = 40;

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum RoomEntryBody {
    Owner {
        content: String,
        meta: RoomUserMeta,
    },
    Member(RoomMsgValue),
}

#[derive(Clone, Debug)]
pub struct RoomEntry {
    pub id: String,
    pub seq: u64,
    pub at: String,
    pub body: RoomEntryBody,
}

impl RoomEntry {
    pub fn speakerName(&self) -> &str {
        match &self.body {
            RoomEntryBody::Owner { meta, .. } => meta.senderName.as_deref().unwrap_or("主人"),
            RoomEntryBody::Member(msg) => msg.speaker.name.as_str(),
        }
    }

    pub fn speakerFile(&self) -> Option<&str> {
        match &self.body {
            RoomEntryBody::Owner { .. } => None,
            RoomEntryBody::Member(msg) => Some(msg.speaker.file.as_str()),
        }
    }

    pub fn previewText(&self) -> String {
        match &self.body {
            RoomEntryBody::Owner { content, .. } => truncatePreview(content, 100),
            RoomEntryBody::Member(msg) => truncatePreview(&msg.content, 100),
        }
    }

    pub fn isTainted(&self) -> bool {
        match &self.body {
            RoomEntryBody::Owner { .. } => false,
            RoomEntryBody::Member(msg) => msg.tainted,
        }
    }
}

struct OpenLog {
    history: History,
    lastUsed: Instant,
    lastClaimed: Instant,
    latestSeq: u64,
    entries: Vec<RoomEntry>,
    seqToIdx: HashMap<u64, usize>,
    idToIdx: HashMap<String, usize>,
    latestSummary: Option<RoomSummaryRecord>,
    /// 锚定窗口起点索引（保护 Prompt Cache，仅当超出 `windowShiftThreshold` 才整体前移一档）。
    windowAnchorIdx: usize,
}

impl OpenLog {
    fn rebuildIndex(&mut self) {
        self.seqToIdx.clear();
        self.idToIdx.clear();
        for (i, entry) in self.entries.iter().enumerate() {
            self.seqToIdx.insert(entry.seq, i);
            self.idToIdx.insert(entry.id.clone(), i);
        }
        if self.entries.len().saturating_sub(self.windowAnchorIdx) > windowShiftThreshold {
            self.windowAnchorIdx = self.entries.len().saturating_sub(defaultWindowSize);
        }
    }

    fn pushEntry(&mut self, entry: RoomEntry) {
        let idx = self.entries.len();
        self.latestSeq = self.latestSeq.max(entry.seq);
        self.seqToIdx.insert(entry.seq, idx);
        self.idToIdx.insert(entry.id.clone(), idx);
        self.entries.push(entry);
        if self.entries.len().saturating_sub(self.windowAnchorIdx) > windowShiftThreshold {
            self.windowAnchorIdx = self.entries.len().saturating_sub(defaultWindowSize);
        }
    }

    fn loadFromHistory(history: History) -> Result<Self> {
        let work = history.work().map_err(|e| anyhow::anyhow!(e.0))?;
        let branch = work
            .branch(history.leaf())
            .map_err(|e| anyhow::anyhow!(e.0))?;

        let mut userMetas: HashMap<String, RoomUserMeta> = HashMap::new();
        let mut latestSummary: Option<RoomSummaryRecord> = None;
        for row in &branch {
            if let Some(meta) = parseGroupUserMeta(row) {
                userMetas.insert(meta.messageId.clone(), meta);
            } else if let Some(summary) = parseGroupSummary(row) {
                latestSummary = Some(summary);
            }
        }

        let mut entries = Vec::new();
        let mut maxSeq: u64 = 0;

        for row in &branch {
            let id = row
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let at = row
                .get("timestamp")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if let Some((_, msg)) = parseGroupMsg(row) {
                maxSeq = maxSeq.max(msg.seq);
                entries.push(RoomEntry {
                    id,
                    seq: msg.seq,
                    at: msg.at.clone().unwrap_or(at),
                    body: RoomEntryBody::Member(msg),
                });
            } else if row.get("type").and_then(Value::as_str) == Some("message")
                && row
                    .get("message")
                    .and_then(|m| m.get("role"))
                    .and_then(Value::as_str)
                    == Some("user")
            {
                let content = extractUserRowText(row);
                let meta = userMetas.remove(&id).unwrap_or_else(|| {
                    maxSeq += 1;
                    RoomUserMeta {
                        messageId: id.clone(),
                        seq: maxSeq,
                        clientRequestId: None,
                        senderName: Some("主人".into()),
                        timer: None,
                        attachments: None,
                        mentions: None,
                    }
                });
                maxSeq = maxSeq.max(meta.seq);
                entries.push(RoomEntry {
                    id,
                    seq: meta.seq,
                    at,
                    body: RoomEntryBody::Owner { content, meta },
                });
            }
        }

        let windowAnchorIdx = entries.len().saturating_sub(defaultWindowSize);
        let now = Instant::now();
        let mut open = Self {
            history,
            lastUsed: now,
            lastClaimed: now,
            latestSeq: maxSeq,
            entries,
            seqToIdx: HashMap::new(),
            idToIdx: HashMap::new(),
            latestSummary,
            windowAnchorIdx,
        };
        open.rebuildIndex();
        Ok(open)
    }
}

/// `roomSync` 增量读取结果：`(latestSeq, 新消息, 全量存活 ID, 悬空未终结的 memberAck runId)`。
pub type RoomSyncRead = (u64, Vec<RoomEntry>, HashSet<String>, HashSet<String>);

#[derive(Default)]
struct WriterState {
    log: Option<OpenLog>,
    retired: bool,
}

/// 每个 `GroupRoom` 唯一的单写者日志管理器。
pub struct RoomLogWriter {
    botsHome: PathBuf,
    groupFile: String,
    sessionClient: String,
    open: Mutex<WriterState>,
    /// 本进程内分配过的最大 `seq`：关闭或删消息后重新打开时不回退，避免删尾后重用 seq 导致客户端按 `sinceSeq` 漏消息。
    seqHighWater: AtomicU64,
}

impl RoomLogWriter {
    pub fn new(botsHome: PathBuf, groupFile: String, sessionClient: String) -> Self {
        Self {
            botsHome,
            groupFile,
            sessionClient,
            open: Mutex::default(),
            seqHighWater: AtomicU64::new(0),
        }
    }

    /// 关闭当前打开的日志，先记下已分配到的最大 `seq`。
    fn closeOpen(&self, guard: &mut WriterState) {
        if let Some(open) = guard.log.take() {
            self.seqHighWater.fetch_max(open.latestSeq, Ordering::SeqCst);
        }
    }

    fn claimLease(&self) -> Result<()> {
        Leases::open(&self.botsHome, &self.sessionClient)
            .and_then(|lease| lease.claim())
            .map_err(|e| anyhow::anyhow!("无法获取群聊工作区租约：{e}"))?;
        Ok(())
    }

    fn ensureOpen<'a>(&self, guard: &'a mut WriterState) -> Result<&'a mut OpenLog> {
        anyhow::ensure!(!guard.retired, "群聊已关闭");
        if guard.log.is_none() {
            let dirStr = self
                .botsHome
                .to_str()
                .context("群聊工作区路径无效")?;
            self.claimLease()?;
            let dir = HistoryDirectory::open(dirStr, ".agent/sessions", &self.sessionClient)
                .map_err(|e| anyhow::anyhow!("无法打开群聊会话目录：{}", e.0))?;
            let history = dir
                .take(&self.groupFile, crate::history::Selection::Last)
                .map_err(|e| anyhow::anyhow!("无法独占打开群聊日志：{}", e.0))?;
            let mut loaded = OpenLog::loadFromHistory(history)?;
            // 删掉的尾部消息不在文件里了：按本进程分配过的最大 seq 与滚动纪要覆盖到的 seq 取高，继续单调递增。
            let summarized = loaded.latestSummary.as_ref().map_or(0, |s| s.upToSeq);
            loaded.latestSeq = loaded
                .latestSeq
                .max(summarized)
                .max(self.seqHighWater.load(Ordering::SeqCst));
            guard.log = Some(loaded);
        }
        let open = guard.log.as_mut().context("群聊日志未打开")?;
        if open.lastClaimed.elapsed() >= leaseRenewInterval {
            self.claimLease()?;
            open.lastClaimed = Instant::now();
        }
        open.lastUsed = Instant::now();
        Ok(open)
    }

    /// 超过空闲阈值（30s）自动关闭底层 `History`，释放 `WriteGuard(Owner)`。
    pub fn closeIfIdle(&self, isRoomBusy: bool) -> bool {
        if isRoomBusy {
            return false;
        }
        let mut guard = self.open.lock();
        if guard
            .log
            .as_ref()
            .is_some_and(|open| open.lastUsed.elapsed() >= idleCloseTimeout)
        {
            self.closeOpen(&mut guard);
            return true;
        }
        false
    }

    /// 停服或删除群聊后永久关闭，防止迟到的任务重新获取写锁。
    pub(super) fn retire(&self) {
        let mut guard = self.open.lock();
        guard.retired = true;
        self.closeOpen(&mut guard);
    }

    /// 历史变更时临时释放写锁，下次正常访问可以重新打开。
    pub fn forceClose(&self) {
        self.closeOpen(&mut self.open.lock());
    }

    /// 供 `DELETE /api/agent/message` 删除消息后重新从磁盘对齐内存缓存。
    pub fn reloadFromDisk(&self) {
        self.closeOpen(&mut self.open.lock());
    }

    pub fn latestSeq(&self) -> Result<u64> {
        let mut guard = self.open.lock();
        Ok(self.ensureOpen(&mut guard)?.latestSeq)
    }

    /// 写入主人消息（标准 `user` 行 + `codaGroupUser` 行），提交成功后返回 `(messageId, seq, entry)`。
    pub fn appendOwnerMessage(
        &self,
        content: &str,
        clientRequestId: Option<String>,
        senderName: Option<String>,
        timer: Option<crate::history::roomMessage::RoomTimerMeta>,
        attachments: Option<Vec<Value>>,
        mentions: Option<Vec<Value>>,
    ) -> Result<RoomEntry> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        let seq = open.latestSeq + 1;
        let userId = open
            .history
            .appendHostFast(encodeUserMessageRow(content))
            .map_err(|e| anyhow::anyhow!("写入群聊主人消息失败：{}", e.0))?;
        let meta = RoomUserMeta {
            messageId: userId.clone(),
            seq,
            clientRequestId,
            senderName,
            timer,
            attachments,
            mentions,
        };
        open.history
            .appendHostFast(encodeGroupUserRow(&meta))
            .map_err(|e| anyhow::anyhow!("写入群聊主人消息元信息失败：{}", e.0))?;
        let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let entry = RoomEntry {
            id: userId,
            seq,
            at,
            body: RoomEntryBody::Owner {
                content: content.to_owned(),
                meta,
            },
        };
        open.pushEntry(entry.clone());
        Ok(entry)
    }

    /// 写入一条成员群聊消息（`codaGroupMsg`），单调分配 `seq`，提交成功后返回 `(entryId, fullValue)`。
    pub fn appendGroupMsg(&self, mut msg: RoomMsgValue) -> Result<(String, RoomMsgValue)> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        let seq = open.latestSeq + 1;
        msg.seq = seq;
        if msg.at.is_none() {
            msg.at = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        }
        let id = open
            .history
            .appendHostFast(encodeGroupMsgRow(&msg))
            .map_err(|e| anyhow::anyhow!("写入群成员消息失败：{}", e.0))?;
        let entry = RoomEntry {
            id: id.clone(),
            seq,
            at: msg.at.clone().unwrap_or_default(),
            body: RoomEntryBody::Member(msg.clone()),
        };
        open.pushEntry(entry);
        Ok((id, msg))
    }

    /// 写入滚动群纪要（`codaGroupSummary`）。
    pub fn appendSummary(&self, record: RoomSummaryRecord) -> Result<()> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        open.history
            .appendHostFast(encodeGroupSummaryRow(&record))
            .map_err(|e| anyhow::anyhow!("写入群纪要失败：{}", e.0))?;
        open.latestSummary = Some(record);
        Ok(())
    }

    /// 增量读取 `(afterSeq + 1 ..= latestSeq)` 之间的群消息（工具边界实时注入与 `sinceSeq` 追平共用）。
    pub fn readSince(&self, afterSeq: u64) -> Result<(u64, Vec<RoomEntry>)> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        let items = open
            .entries
            .iter()
            .filter(|e| e.seq > afterSeq)
            .cloned()
            .collect();
        Ok((open.latestSeq, items))
    }

    /// 供 `roomSync` 使用：增量读取群消息，同时返回全量存活 ID 集合与悬空未终结的 `memberAck` runId 集合（§5 / #10）。
    pub fn readSinceWithMeta(&self, afterSeq: u64) -> Result<RoomSyncRead> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        let liveIds: HashSet<String> = open.idToIdx.keys().cloned().collect();
        let mut ackRuns: HashSet<String> = HashSet::new();
        let mut terminalRuns: HashSet<String> = HashSet::new();
        for e in &open.entries {
            if let RoomEntryBody::Member(m) = &e.body {
                if m.kind == RoomMsgKind::MemberAck {
                    ackRuns.insert(m.runId.clone());
                } else if m.kind.isTerminal() {
                    terminalRuns.insert(m.runId.clone());
                }
            }
        }
        let danglingAckRuns: HashSet<String> = ackRuns.difference(&terminalRuns).cloned().collect();
        let items = open
            .entries
            .iter()
            .filter(|e| e.seq > afterSeq)
            .cloned()
            .collect();
        Ok((open.latestSeq, items, liveIds, danglingAckRuns))
    }

    /// 判断指定 `entryId` 当前是否仍存在于群聊日志中（未删除）。
    pub fn entryExists(&self, entryId: &str) -> bool {
        let mut guard = self.open.lock();
        self.ensureOpen(&mut guard)
            .is_ok_and(|open| open.idToIdx.contains_key(entryId))
    }

    /// 按 `seq` 查询群内现存消息（用于校验 `replyInGroup(replyToSeq)`）。
    pub fn getBySeq(&self, seq: u64) -> Result<Option<RoomEntry>> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        Ok(open
            .seqToIdx
            .get(&seq)
            .and_then(|&idx| open.entries.get(idx))
            .cloned())
    }

    /// 获取锚定窗口上下文与最新滚动纪要（保护 Prompt Cache，§4.3.2）。
    pub fn anchoredWindow(&self) -> Result<(u64, Option<RoomSummaryRecord>, Vec<RoomEntry>)> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        let slice = if open.windowAnchorIdx < open.entries.len() {
            open.entries[open.windowAnchorIdx..].to_vec()
        } else {
            Vec::new()
        };
        Ok((open.latestSeq, open.latestSummary.clone(), slice))
    }

    /// 统计自上次 `codaGroupSummary` 以来新增的非污点可见消息数，供空闲滚动纪要判定。
    pub fn unsummarizedVisibleEntries(&self) -> Result<(u64, Option<RoomSummaryRecord>, Vec<RoomEntry>)> {
        let mut guard = self.open.lock();
        let open = self.ensureOpen(&mut guard)?;
        let afterSeq = open.latestSummary.as_ref().map_or(0, |s| s.upToSeq);
        let items = open
            .entries
            .iter()
            .filter(|e| {
                e.seq > afterSeq
                    && !e.isTainted()
                    && match &e.body {
                        RoomEntryBody::Owner { content, .. } => !content.trim().is_empty(),
                        RoomEntryBody::Member(m) => {
                            matches!(
                                m.kind,
                                RoomMsgKind::MemberAck
                                    | RoomMsgKind::MemberMidReply
                                    | RoomMsgKind::MemberReply
                            ) && !m.content.trim().is_empty()
                        }
                    }
            })
            .cloned()
            .collect();
        Ok((open.latestSeq, open.latestSummary.clone(), items))
    }
}

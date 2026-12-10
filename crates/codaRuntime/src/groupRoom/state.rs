//! 群聊房间内存状态机、两段式防抖（2s/15s）、成员 FIFO 队列（上限 16）与原子级联护栏（4 层 / 48 条）。
//!
//! 锁序铁律：本模块所有方法仅在短临界区内操作内存结构，绝不持锁跨 `.await`！
#![allow(non_snake_case, non_upper_case_globals)]

use super::mention::RosterMember;
use crate::{
    dispatch::RequestSource,
    history::roomMessage::{RoomReplyTo, RoomSpeaker},
};
use coda_kernel::embedded::CancellationToken;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use uuid::Uuid;

pub const maxCascadeDepth: u8 = 4;
pub const maxCascadeTotalReplies: usize = 48;
pub const maxMemberQueueLen: usize = 16;
pub const debounceQuietWindow: Duration = Duration::from_millis(2000);
pub const debounceMaxWindow: Duration = Duration::from_millis(6000);
pub const uncommittedMergeWindow: Duration = Duration::from_secs(15);
pub const maxBurstRecomputes: u8 = 2;
const maxIdempotencyEntries: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CascadeLimitReason {
    DepthLimit,
    TotalReplyLimit,
}

#[derive(Clone, Debug)]
pub struct PreemptInfo {
    pub interruptSeq: u64,
    pub byName: String,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub enum TriggerSource {
    Owner {
        attachments: Vec<Value>,
        mentions: Vec<Value>,
    },
    MemberMention {
        fromFile: String,
        fromName: String,
    },
    Timer {
        timerId: String,
        title: String,
        monitor: bool,
    },
    MemberInterrupt {
        byFile: String,
        byName: String,
        reason: String,
        interruptSeq: u64,
    },
    /// V2 C2 异步后台任务回调预留缝隙（§6）。
    #[allow(dead_code)]
    TaskCallback {
        taskId: String,
        status: String,
    },
}

impl TriggerSource {
    pub fn isOwnerBroadcast(&self, addressed: bool) -> bool {
        !addressed && matches!(self, Self::Owner { .. })
    }

    pub fn isMemberCascade(&self) -> bool {
        matches!(self, Self::MemberMention { .. })
    }
}

/// 触发回合的权限来源。主人消息与例行任务是级联的根；成员间 `@`、打断与任务回调一律原样继承根触发，
/// 不能借级联把接力设备、受限例行任务升级成本机完整权限，也不能给没有提问通道的例行任务补出提问卡。
#[derive(Clone, Debug)]
pub struct TriggerAuthority {
    pub origin: RequestSource,
    pub localClient: bool,
    pub hasQuestion: bool,
    /// 受限设备保存的例行任务：成员按受限设备身份运行。
    pub restricted: bool,
}

impl TriggerAuthority {
    pub fn owner(origin: RequestSource, localClient: bool) -> Self {
        Self {
            origin,
            localClient,
            hasQuestion: true,
            restricted: false,
        }
    }

    pub fn timer(localClient: bool, restricted: bool) -> Self {
        Self {
            origin: RequestSource::Local,
            localClient,
            hasQuestion: false,
            restricted,
        }
    }

    /// 合并多条主人消息时取最低权限：任一条来自接力或非本机客户端，整批都按该条运行。
    fn weakest(items: &[BurstItem]) -> Self {
        let pick = items
            .iter()
            .find(|i| !matches!(i.origin, RequestSource::Local))
            .or_else(|| items.last())
            .expect("burst non-empty");
        Self::owner(pick.origin.clone(), items.iter().all(|i| i.localClient))
    }
}

#[derive(Clone, Debug)]
pub struct QueuedTrigger {
    pub id: String,
    pub source: TriggerSource,
    pub authority: TriggerAuthority,
    pub addressed: bool,
    pub replyTo: RoomReplyTo,
    pub prompt: String,
    pub ownerWords: Vec<String>,
    pub tainted: bool,
    pub cascadeRootId: String,
    pub cascadeDepth: u8,
    pub preempted: bool,
    pub preemptedBy: Option<PreemptInfo>,
    /// 属于同一批主人消息（供未提交态 15s 合并与 `allSkipped` 统计使用）。
    pub burstId: Option<String>,
    pub burstStartedAt: Option<Instant>,
    pub burstRecomputeCount: u8,
    /// 保留本批次完整主人消息项，避免 15s 二次合并丢失前序 `batchSeqs` 与 `cascadeRootId`。
    pub burstItems: Vec<BurstItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MemberPhase {
    Idle,
    Queued,
    Thinking,
    Streaming,
    RunningTool,
    WaitingAskUser,
    WaitingPermission,
}

pub struct ActiveMemberRun {
    pub runId: String,
    pub segmentId: String,
    pub trigger: QueuedTrigger,
    pub committed: bool,
    pub ackWritten: bool,
    pub phase: MemberPhase,
    pub streamText: String,
    pub stepDraftText: String,
    pub activeTools: Vec<Value>,
    pub cancel: CancellationToken,
    pub interruptedBy: Option<RoomSpeaker>,
    pub mergedResend: bool,
    /// 粘滞终态信号：`MemberRunCleanup::drop` 触发 `cancel()`，杜绝 `Notify` 漏唤醒。
    pub settled: CancellationToken,
}

#[derive(Default)]
pub struct MemberSlot {
    pub queue: VecDeque<QueuedTrigger>,
    pub active: Option<ActiveMemberRun>,
    pub workerRunning: bool,
    pub prevTurnLastSeenSeq: u64,
    /// 最近已通过 `replyInGroup` 回应过的目标 `seq` 集合（用于零耦合出队去重，§4.4.3）。
    pub midRepliedSeqs: HashSet<u64>,
}

#[derive(Clone, Debug)]
pub struct BurstItem {
    pub messageId: String,
    pub seq: u64,
    pub content: String,
    pub attachments: Vec<Value>,
    pub mentions: Vec<Value>,
    pub origin: RequestSource,
    pub localClient: bool,
}

pub struct PendingBurst {
    pub burstId: String,
    pub startedAt: Instant,
    pub items: Vec<BurstItem>,
    pub timerCancel: CancellationToken,
}

#[derive(Default)]
pub struct CascadeQuota {
    pub reserved: usize,
    pub active: usize,
}

#[derive(Default)]
pub struct BroadcastOutcome {
    pub expectedTargets: usize,
    pub skippedCount: usize,
    pub failedCount: usize,
    pub repliedCount: usize,
    pub replyToSeq: u64,
    /// 本批里第一个没写进群的失败（未 `@` 的成员失败时不单独报错），全员都没回复时用它给主人一条可见错误。
    pub firstFailure: Option<BroadcastFailure>,
}

#[derive(Clone, Debug)]
pub struct BroadcastFailure {
    pub speaker: RoomSpeaker,
    pub runId: String,
    pub message: String,
}

/// 一条未 `@` 群发里某位成员的结局。
pub enum BroadcastMark {
    Skipped,
    Replied,
    Failed(Option<BroadcastFailure>),
}

/// 一条未 `@` 群发全部成员都有结局、且没有任何人回复时的收尾。
pub enum BroadcastDone {
    AllSkipped { burstId: String, replyToSeq: u64 },
    NoReply(BroadcastFailure),
}

#[derive(Clone, Debug)]
pub struct IdempotentReceipt {
    pub clientRequestId: String,
    /// 落盘完成前为 `None`（已占位、正在写）。
    pub written: Option<(String, u64)>,
}

pub struct RoomState {
    pub roster: Vec<RosterMember>,
    pub rosterVersion: u64,
    pub members: HashMap<String, MemberSlot>,
    pub pendingBurst: Option<PendingBurst>,
    pub cascadeQuotas: HashMap<String, CascadeQuota>,
    pub broadcastOutcomes: HashMap<String, BroadcastOutcome>,
    pub idempotency: VecDeque<IdempotentReceipt>,
}

impl RoomState {
    pub fn new(roster: Vec<RosterMember>) -> Self {
        Self {
            roster,
            rosterVersion: 1,
            members: HashMap::new(),
            pendingBurst: None,
            cascadeQuotas: HashMap::new(),
            broadcastOutcomes: HashMap::new(),
            idempotency: VecDeque::new(),
        }
    }

    pub fn updateRoster(&mut self, next: Vec<RosterMember>) -> bool {
        if self.roster == next {
            return false;
        }
        self.roster = next;
        self.rosterVersion += 1;
        true
    }

    /// `Some(None)` 表示同一个 id 已占位、还在落盘。
    pub fn lookupIdempotent(&self, clientRequestId: &str) -> Option<Option<(String, u64)>> {
        self.idempotency
            .iter()
            .find(|r| r.clientRequestId == clientRequestId)
            .map(|r| r.written.clone())
    }

    /// 落盘前先占位，与查重在同一把锁里完成。
    pub fn claimIdempotent(&mut self, clientRequestId: String) {
        if self.idempotency.len() >= maxIdempotencyEntries {
            self.idempotency.pop_front();
        }
        self.idempotency.push_back(IdempotentReceipt {
            clientRequestId,
            written: None,
        });
    }

    pub fn completeIdempotent(&mut self, clientRequestId: &str, messageId: String, seq: u64) {
        if let Some(receipt) = self
            .idempotency
            .iter_mut()
            .find(|r| r.clientRequestId == clientRequestId)
        {
            receipt.written = Some((messageId, seq));
        }
    }

    pub fn abandonIdempotent(&mut self, clientRequestId: &str) {
        self.idempotency
            .retain(|r| r.clientRequestId != clientRequestId || r.written.is_some());
    }

    /// 原子校验并扣减级联配额（D3：深度 `<= 4`、单次主人消息总自动回复 `<= 48`）。
    pub fn tryReserveCascade(
        &mut self,
        rootId: &str,
        depth: u8,
        count: usize,
    ) -> Result<(), CascadeLimitReason> {
        if depth > maxCascadeDepth {
            return Err(CascadeLimitReason::DepthLimit);
        }
        let quota = self.cascadeQuotas.entry(rootId.to_owned()).or_default();
        if quota.reserved.saturating_add(count) > maxCascadeTotalReplies {
            return Err(CascadeLimitReason::TotalReplyLimit);
        }
        quota.reserved += count;
        quota.active += count;
        Ok(())
    }

    /// 在 `[NO_REPLY]` 跳过、消息删除或队列淘汰时退还额度。
    pub fn refundCascade(&mut self, rootId: &str, count: usize) {
        if let Some(quota) = self.cascadeQuotas.get_mut(rootId) {
            quota.reserved = quota.reserved.saturating_sub(count);
            quota.active = quota.active.saturating_sub(count);
            if quota.active == 0 {
                self.cascadeQuotas.remove(rootId);
            }
        }
    }

    /// 回合完成（实际发言/失败/取消）时减少 `active` 计数，但不退还 `reserved` 总额度；`active == 0` 时回收条目。
    pub fn finishCascadeActive(&mut self, rootId: &str) {
        if let Some(quota) = self.cascadeQuotas.get_mut(rootId) {
            quota.active = quota.active.saturating_sub(1);
            if quota.active == 0 {
                self.cascadeQuotas.remove(rootId);
            }
        }
    }

    /// 记一位成员在未 `@` 群发里的结局；全部成员都有结局且无人回复时返回收尾动作。
    pub fn markBroadcast(&mut self, burstId: &str, mark: BroadcastMark) -> Option<BroadcastDone> {
        let outcome = self.broadcastOutcomes.get_mut(burstId)?;
        match mark {
            BroadcastMark::Skipped => outcome.skippedCount += 1,
            BroadcastMark::Replied => outcome.repliedCount += 1,
            BroadcastMark::Failed(failure) => {
                outcome.failedCount += 1;
                if outcome.firstFailure.is_none() {
                    outcome.firstFailure = failure;
                }
            }
        }
        let done = outcome.skippedCount + outcome.failedCount + outcome.repliedCount;
        if done < outcome.expectedTargets {
            return None;
        }
        let outcome = self.broadcastOutcomes.remove(burstId)?;
        if outcome.repliedCount > 0 {
            return None;
        }
        if outcome.failedCount == 0 {
            return Some(BroadcastDone::AllSkipped {
                burstId: burstId.to_owned(),
                replyToSeq: outcome.replyToSeq,
            });
        }
        outcome.firstFailure.map(BroadcastDone::NoReply)
    }

    /// 预检查目标成员队列是否还能接收新项（不会触发 `QUEUE_FULL`）。
    pub fn canAcceptEnqueue(&self, memberFile: &str) -> bool {
        let Some(slot) = self.members.get(memberFile) else {
            return true;
        };
        if slot.queue.len() < maxMemberQueueLen {
            return true;
        }
        slot.queue
            .iter()
            .any(|q| q.source.isOwnerBroadcast(q.addressed) || q.source.isMemberCascade())
    }

    /// 记录成员在多步工具间隙用 `replyInGroup` 顺手回复过的 `seq`，并限制集合体积防无限增长。
    pub fn recordMidRepliedSeq(&mut self, memberFile: &str, seq: u64) {
        let slot = self.members.entry(memberFile.to_owned()).or_default();
        if slot.midRepliedSeqs.len() >= 256 {
            let minKeep = seq.saturating_sub(128);
            slot.midRepliedSeqs.retain(|&s| s >= minKeep);
        }
        slot.midRepliedSeqs.insert(seq);
    }

    /// 向成员队列入队（上限 16 条），超限时按 §4.8.3 顺序淘汰：
    /// 1) 最旧非 `@` 广播 → 2) 最旧成员级联 `@` → 3) 全为主人显式消息返回 `Err("QUEUE_FULL")`。
    pub fn enqueueMember(
        &mut self,
        memberFile: &str,
        trigger: QueuedTrigger,
    ) -> Result<Option<QueuedTrigger>, &'static str> {
        let slot = self.members.entry(memberFile.to_owned()).or_default();
        let mut evicted = None;
        if slot.queue.len() >= maxMemberQueueLen {
            if let Some(pos) = slot
                .queue
                .iter()
                .position(|q| q.source.isOwnerBroadcast(q.addressed))
            {
                evicted = slot.queue.remove(pos);
            } else if let Some(pos) = slot.queue.iter().position(|q| q.source.isMemberCascade()) {
                evicted = slot.queue.remove(pos);
            } else {
                return Err("QUEUE_FULL");
            }
        }
        slot.queue.push_back(trigger);
        if let Some(ref dropped) = evicted {
            self.refundCascade(&dropped.cascadeRootId, 1);
        }
        Ok(evicted)
    }

    /// 删除指定消息 ID 时，联动清理防抖批次与各成员排队项（§4.2.1 / §5）。
    pub fn removeDeletedMessages(&mut self, deletedIds: &HashSet<String>) {
        if deletedIds.is_empty() {
            return;
        }
        if let Some(burst) = &mut self.pendingBurst {
            burst.items.retain(|i| !deletedIds.contains(&i.messageId));
            if burst.items.is_empty() {
                burst.timerCancel.cancel();
                self.pendingBurst = None;
            }
        }
        let mut refunded: Vec<String> = Vec::new();
        for slot in self.members.values_mut() {
            slot.queue.retain(|q| {
                let keep = !deletedIds.contains(&q.replyTo.id);
                if !keep {
                    refunded.push(q.cascadeRootId.clone());
                }
                keep
            });
        }
        for rootId in refunded {
            self.refundCascade(&rootId, 1);
        }
    }

    pub fn isAnyMemberActive(&self) -> bool {
        self.pendingBurst.is_some()
            || self
                .members
                .values()
                .any(|s| s.active.is_some() || !s.queue.is_empty() || s.workerRunning)
    }

    pub fn isMemberActive(&self, memberFile: &str) -> bool {
        self.members
            .get(memberFile)
            .is_some_and(|s| s.active.is_some() || !s.queue.is_empty() || s.workerRunning)
    }

    /// 拍摄全量 `roomSync` 快照中的实时成员状态段（含 V2 预留 `backgroundTasks: []`）。
    pub fn memberStatesSnapshot(&self) -> Value {
        let list: Vec<Value> = self
            .roster
            .iter()
            .map(|m| {
                let slot = self.members.get(&m.file);
                let queueLen = slot.map_or(0, |s| s.queue.len());
                let (phase, runId, segmentId, replyTo, streamText, stepDraftText, tools) =
                    match slot.and_then(|s| s.active.as_ref()) {
                        Some(act) => (
                            act.phase,
                            Some(act.runId.as_str()),
                            Some(act.segmentId.as_str()),
                            Some(&act.trigger.replyTo),
                            act.streamText.as_str(),
                            act.stepDraftText.as_str(),
                            act.activeTools.clone(),
                        ),
                        None => (
                            if queueLen > 0 {
                                MemberPhase::Queued
                            } else {
                                MemberPhase::Idle
                            },
                            None,
                            None,
                            None,
                            "",
                            "",
                            Vec::new(),
                        ),
                    };
                json!({
                    "memberFile": m.file,
                    "name": m.name,
                    "storeId": m.storeId,
                    "phase": phase,
                    "queueLen": queueLen,
                    "runId": runId,
                    "segmentId": segmentId,
                    "replyTo": replyTo,
                    "streamText": streamText,
                    "stepDraftText": stepDraftText,
                    "tools": tools,
                    "backgroundTasks": [],
                })
            })
            .collect();
        Value::Array(list)
    }
}

/// 合并多条主人连发消息为单个 `QueuedTrigger` 骨架。
pub fn buildMergedOwnerTrigger(
    items: &[BurstItem],
    addressed: bool,
    burstId: String,
    startedAt: Instant,
    recomputeCount: u8,
) -> QueuedTrigger {
    let last = items.last().expect("burst non-empty");
    let combinedPrompt = items
        .iter()
        .map(|i| i.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let ownerWords: Vec<String> = items
        .iter()
        .map(|i| i.content.clone())
        .filter(|s| !s.is_empty())
        .collect();
    let attachments: Vec<Value> = items
        .iter()
        .flat_map(|i| i.attachments.iter().cloned())
        .collect();
    let mentions: Vec<Value> = items
        .iter()
        .flat_map(|i| i.mentions.iter().cloned())
        .collect();
    let batchSeqs = if items.len() > 1 {
        Some(items.iter().map(|i| i.seq).collect())
    } else {
        None
    };
    let replyTo = RoomReplyTo {
        id: last.messageId.clone(),
        seq: last.seq,
        speakerName: "主人".into(),
        preview: crate::history::roomMessage::truncatePreview(&last.content, 100),
        batchSeqs,
    };
    QueuedTrigger {
        id: Uuid::new_v4().to_string(),
        source: TriggerSource::Owner {
            attachments,
            mentions,
        },
        authority: TriggerAuthority::weakest(items),
        addressed,
        replyTo,
        prompt: combinedPrompt,
        ownerWords,
        tainted: false,
        cascadeRootId: items[0].messageId.clone(),
        cascadeDepth: 0,
        preempted: false,
        preemptedBy: None,
        burstId: Some(burstId),
        burstStartedAt: Some(startedAt),
        burstRecomputeCount: recomputeCount,
        burstItems: items.to_vec(),
    }
}

//! 无主持实时共享群聊运行时（`GroupRoom` 与 `GroupRoomHub`，`botGroupChatDesign` §4–§5）。
//!
//! 职责：
//! - 管理每个群聊会话唯一的 `RoomLogWriter`、`SnapshotBus`、`RoomState` 与共享 `LocalFingerprints`；
//! - 实现两段式防抖（2s 请求前滑窗 / 6s 封顶 + 15s 未提交态掐断合并，每批最多重算 2 次）；
//! - 实现显式 `@` 零延迟直达、未 `@` 全员并行自决、4 层 / 48 条原子级联护栏与明确中断原因广播；
//! - 提供 3 条原生 HTTP 端点（`send` / `events` / `stop`）、群例行任务直投、成员变更/改名/删除联动及停服回收。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod gate;
pub mod mention;
pub mod state;
pub mod tools;
pub mod writer;

use crate::{
    approval::LocalFingerprints,
    desktop::DesktopHost,
    dispatch::RequestSource,
    events::{SnapshotBus, openSnapshotStream},
    history::roomMessage::{
        RoomMsgKind, RoomMsgValue, RoomReplyTo, RoomSpeaker, RoomSummaryRecord, RoomTimerMeta,
        projectGroupMsgForUi, truncatePreview,
    },
    turn::{TurnError, shutdown::Shutdown},
};
use axum::{http::StatusCode, response::Response};
use coda_kernel::embedded::CancellationToken;
use mention::{MentionParseResult, RosterMember, parseMentions};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use state::{
    BroadcastDone, BroadcastFailure, BroadcastMark, BroadcastOutcome, BurstItem,
    CascadeLimitReason, PendingBurst, QueuedTrigger, RoomState, TriggerAuthority, TriggerSource,
    buildMergedOwnerTrigger, debounceMaxWindow, debounceQuietWindow,
    maxBurstRecomputes, maxCascadeDepth, maxCascadeTotalReplies, uncommittedMergeWindow,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use uuid::Uuid;
use worker::spawnMemberWorkerIfNeeded;
use writer::{RoomEntry, RoomEntryBody, RoomLogWriter};

pub mod worker;

const stopWaitTimeout: Duration = Duration::from_secs(5);
const summaryMinUnsummarizedEntries: usize = 30;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSendRequest {
    pub sessionFile: String,
    pub prompt: String,
    #[serde(default)]
    pub attachments: Vec<Value>,
    #[serde(default)]
    pub mentions: Vec<Value>,
    #[serde(default)]
    pub clientRequestId: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupStopRequest {
    pub sessionFile: String,
    #[serde(default)]
    pub memberFile: Option<String>,
}

pub struct GroupRoom {
    pub host: DesktopHost,
    pub botsHome: PathBuf,
    pub groupFile: String,
    pub writer: RoomLogWriter,
    pub state: Mutex<RoomState>,
    pub bus: Arc<SnapshotBus>,
    pub sharedFingerprints: Arc<Mutex<LocalFingerprints>>,
    pub shutdown: CancellationToken,
    summaryRunning: AtomicBool,
}

pub(crate) fn originLabel(origin: &RequestSource) -> &'static str {
    match origin {
        RequestSource::Local => "local",
        RequestSource::Relay(_) => "relay",
        RequestSource::Paired(_) => "paired",
    }
}

impl GroupRoom {
    fn new(
        host: DesktopHost,
        groupFile: String,
        roster: Vec<RosterMember>,
        shutdown: CancellationToken,
    ) -> Arc<Self> {
        let botsHome = coda_core::path::canonicalizePath(host.botsDir())
            .unwrap_or_else(|_| host.botsDir().to_path_buf());
        let sessionClient = host.sessionClient().to_owned();
        let room = Arc::new(Self {
            host,
            botsHome: botsHome.clone(),
            groupFile: groupFile.clone(),
            writer: RoomLogWriter::new(botsHome, groupFile, sessionClient),
            state: Mutex::new(RoomState::new(roster)),
            bus: Arc::new(SnapshotBus::new()),
            sharedFingerprints: Arc::new(Mutex::new(LocalFingerprints::default())),
            shutdown,
            summaryRunning: AtomicBool::new(false),
        });
        // 空闲 30s 自动释放底层 `WriteGuard(Owner)`（§4.1）。
        let weak = Arc::downgrade(&room);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(10));
            loop {
                ticker.tick().await;
                let Some(room) = weak.upgrade() else {
                    break;
                };
                if room.shutdown.is_cancelled() {
                    break;
                }
                let busy = room.state.lock().isAnyMemberActive();
                room.writer.closeIfIdle(busy);
            }
        });
        room
    }

    pub fn memberSessionId(&self, memberFile: &str, runId: &str) -> String {
        format!("group:{}:{memberFile}:{runId}", self.groupFile)
    }

    pub fn groupDisplayName(&self) -> String {
        let ctx = crate::dispatch::RequestContext::local(
            None,
            Arc::new(crate::desktop::Language),
        );
        self.host
            .botName(&self.groupFile, &ctx)
            .unwrap_or_else(|_| "群聊".into())
    }

    pub fn refreshRoster(&self) {
        if let Ok(next) = self.host.loadGroupRoster(&self.groupFile) {
            let changed = self.state.lock().updateRoster(next.clone());
            if changed {
                self.bus.publish(
                    json!({
                        "type": "roomRosterUpdated",
                        "members": next.iter().map(|m| json!({
                            "file": m.file,
                            "name": m.name,
                            "storeId": m.storeId,
                        })).collect::<Vec<_>>(),
                    }),
                    false,
                );
            }
        }
    }

    pub fn parseMentionsForMember(&self, text: &str, selfFile: &str) -> MentionParseResult {
        let st = self.state.lock();
        parseMentions(text, &st.roster, Some(selfFile))
    }

    pub fn broadcastMemberStates(&self) {
        let members = self.state.lock().memberStatesSnapshot();
        self.bus.publish(
            json!({
                "type": "memberStates",
                "members": members,
            }),
            false,
        );
    }

    pub fn broadcastPersistedGroupMsg(&self, entryId: &str, msg: &RoomMsgValue) {
        let mut liveIds = HashSet::from([entryId.to_owned()]);
        if self.writer.entryExists(&msg.replyTo.id) {
            liveIds.insert(msg.replyTo.id.clone());
        }
        let ui = projectGroupMsgForUi(entryId, msg, &liveIds, &HashSet::new());
        self.bus.publish(
            json!({
                "type": "roomMessage",
                "seq": msg.seq,
                "message": ui,
            }),
            false,
        );
    }

    pub fn broadcastCascadeInterrupted(
        &self,
        rootId: &str,
        reason: CascadeLimitReason,
        droppedMembers: Vec<String>,
    ) {
        let limit = match reason {
            CascadeLimitReason::DepthLimit => maxCascadeDepth as usize,
            CascadeLimitReason::TotalReplyLimit => maxCascadeTotalReplies,
        };
        self.bus.publish(
            json!({
                "type": "groupCascadeInterrupted",
                "rootId": rootId,
                "reason": reason,
                "limit": limit,
                "droppedMembers": droppedMembers,
            }),
            false,
        );
    }

    /// 成员发言中的 `@同伴` 派发（仅触发被显式 `@` 的同伴，不广播，走原子级联护栏 D3）。
    pub fn dispatchMemberMentions(
        self: &Arc<Self>,
        sourceEntryId: &str,
        sourceMsg: &RoomMsgValue,
        targetFiles: &[String],
        authority: &TriggerAuthority,
    ) {
        let nextDepth = sourceMsg.cascadeDepth.saturating_add(1);
        let replyTo = RoomReplyTo {
            id: sourceEntryId.to_owned(),
            seq: sourceMsg.seq,
            speakerName: sourceMsg.speaker.name.clone(),
            preview: truncatePreview(&sourceMsg.content, 100),
            batchSeqs: None,
        };

        let mut toSpawn = Vec::new();
        {
            let mut st = self.state.lock();
            if let Err(limitReason) =
                st.tryReserveCascade(&sourceMsg.cascadeRootId, nextDepth, targetFiles.len())
            {
                let droppedNames: Vec<String> = targetFiles
                    .iter()
                    .filter_map(|f| st.roster.iter().find(|m| &m.file == f).map(|m| m.name.clone()))
                    .collect();
                drop(st);
                self.broadcastCascadeInterrupted(
                    &sourceMsg.cascadeRootId,
                    limitReason,
                    droppedNames,
                );
                return;
            }
            for targetFile in targetFiles {
                if !st.roster.iter().any(|m| &m.file == targetFile) {
                    st.refundCascade(&sourceMsg.cascadeRootId, 1);
                    continue;
                }
                let trigger = QueuedTrigger {
                    id: Uuid::new_v4().to_string(),
                    source: TriggerSource::MemberMention {
                        fromFile: sourceMsg.speaker.file.clone(),
                        fromName: sourceMsg.speaker.name.clone(),
                    },
                    authority: authority.clone(),
                    addressed: true,
                    replyTo: replyTo.clone(),
                    prompt: sourceMsg.content.clone(),
                    ownerWords: Vec::new(),
                    tainted: sourceMsg.tainted,
                    cascadeRootId: sourceMsg.cascadeRootId.clone(),
                    cascadeDepth: nextDepth,
                    preempted: false,
                    preemptedBy: None,
                    burstId: None,
                    burstStartedAt: None,
                    burstRecomputeCount: 0,
                    burstItems: Vec::new(),
                };
                if st.enqueueMember(targetFile, trigger).is_ok() {
                    toSpawn.push(targetFile.clone());
                } else {
                    st.refundCascade(&sourceMsg.cascadeRootId, 1);
                }
            }
        }
        for file in toSpawn {
            spawnMemberWorkerIfNeeded(self.clone(), file);
        }
        self.broadcastMemberStates();
    }

    pub fn recordBroadcastSkip(&self, trigger: &QueuedTrigger, _memberFile: &str) {
        let done = {
            let mut st = self.state.lock();
            st.refundCascade(&trigger.cascadeRootId, 1);
            trigger
                .burstId
                .as_deref()
                .and_then(|id| st.markBroadcast(id, BroadcastMark::Skipped))
        };
        self.finishBroadcast(trigger, done);
    }

    pub fn recordBroadcastReplied(
        &self,
        trigger: &QueuedTrigger,
        memberFile: &str,
        lastSeenSeq: u64,
    ) {
        let mut st = self.state.lock();
        st.finishCascadeActive(&trigger.cascadeRootId);
        if let Some(slot) = st.members.get_mut(memberFile) {
            slot.prevTurnLastSeenSeq = slot.prevTurnLastSeenSeq.max(lastSeenSeq);
        }
        if let Some(id) = trigger.burstId.as_deref() {
            st.markBroadcast(id, BroadcastMark::Replied);
        }
    }

    /// `failure` 为没有写进群里的失败（未 `@` 群发时成员出错不单独发言）；取消与已写过错误的传 `None`。
    pub fn recordBroadcastFailed(&self, trigger: &QueuedTrigger, failure: Option<BroadcastFailure>) {
        let done = {
            let mut st = self.state.lock();
            st.finishCascadeActive(&trigger.cascadeRootId);
            trigger
                .burstId
                .as_deref()
                .and_then(|id| st.markBroadcast(id, BroadcastMark::Failed(failure)))
        };
        self.finishBroadcast(trigger, done);
    }

    fn finishBroadcast(&self, trigger: &QueuedTrigger, done: Option<BroadcastDone>) {
        match done {
            Some(BroadcastDone::AllSkipped { burstId, replyToSeq }) => {
                tracing::debug!(
                    group = self.groupFile.as_str(),
                    burstId = burstId.as_str(),
                    replyToSeq,
                    "群聊未 @ 广播全部成员跳过（allSkipped）"
                );
                self.bus.publish(
                    json!({
                        "type": "allSkipped",
                        "burstId": burstId,
                        "replyToSeq": replyToSeq,
                    }),
                    false,
                );
            }
            // 全员都没回复且有人出错：把第一个错误写进群里，不让主人对着一条没人理的消息干等。
            Some(BroadcastDone::NoReply(failure)) => {
                tracing::warn!(
                    group = self.groupFile.as_str(),
                    member = failure.speaker.file.as_str(),
                    runId = failure.runId.as_str(),
                    error = failure.message.as_str(),
                    "群聊未 @ 广播无人回复且存在失败，写入首条错误"
                );
                self.writeMemberError(trigger, failure.speaker, &failure.runId, failure.message);
            }
            None => {}
        }
    }

    /// 落盘并广播一条成员错误终态（`MemberError`）。
    pub fn writeMemberError(
        &self,
        trigger: &QueuedTrigger,
        speaker: RoomSpeaker,
        runId: &str,
        message: String,
    ) {
        let msg = RoomMsgValue {
            seq: 0,
            kind: RoomMsgKind::MemberError,
            runId: runId.to_owned(),
            segmentId: format!("{runId}:0"),
            speaker,
            target: None,
            interruptedBy: None,
            replyTo: trigger.replyTo.clone(),
            mentions: Vec::new(),
            content: message,
            tainted: trigger.tainted,
            cascadeRootId: trigger.cascadeRootId.clone(),
            cascadeDepth: trigger.cascadeDepth,
            modelFallback: None,
            at: None,
            tools: None,
        };
        match self.writer.appendGroupMsg(msg) {
            Ok((entryId, written)) => self.broadcastPersistedGroupMsg(&entryId, &written),
            Err(err) => tracing::warn!("群成员错误落盘失败：{err}"),
        }
    }

    /// 主人发消息入口（`POST /api/bot/group/send`，D5/D9/§4.2）：
    /// 幂等去重 → 立即落盘 Room Log 并广播（0 延迟上屏）→ 进入两段式防抖或 0ms `@` 直达。
    pub fn sendOwnerMessage(
        self: &Arc<Self>,
        req: GroupSendRequest,
        origin: RequestSource,
        localClient: bool,
    ) -> Result<(String, u64), TurnError> {
        let _entry = self.host.shutdownEnter().ok_or_else(Shutdown::error)?;
        if self.shutdown.is_cancelled() {
            return Err(Shutdown::error());
        }
        let prompt = req.prompt.trim().to_owned();
        if prompt.is_empty() && req.attachments.is_empty() {
            return Err(TurnError::bad("请输入消息内容"));
        }
        self.refreshRoster();

        // 1. 幂等去重（进入防抖前完成）：查重与占位在同一把锁里，同一个 id 并发重发时只有一个请求能落盘。
        // 1.5 同锁内预检查显式 `@` 目标队列容量：防止消息落盘后因 `QUEUE_FULL` 返 429 留下孤儿记录（#5）。
        let clientReqId = req
            .clientRequestId
            .clone()
            .filter(|id| !id.trim().is_empty());
        {
            let mut st = self.state.lock();
            if let Some(id) = &clientReqId {
                match st.lookupIdempotent(id) {
                    Some(Some(existing)) => return Ok(existing),
                    Some(None) => {
                        return Err(TurnError::new(
                            StatusCode::CONFLICT,
                            "这条消息正在发送，请稍候",
                        ));
                    }
                    None => {}
                }
            }
            let mentionRes = parseMentions(&prompt, &st.roster, None);
            if !mentionRes.targetFiles.is_empty()
                && mentionRes
                    .targetFiles
                    .iter()
                    .any(|f| !st.canAcceptEnqueue(f))
            {
                return Err(TurnError {
                    status: StatusCode::TOO_MANY_REQUESTS,
                    message: "成员消息队列已满（16 条显式消息待处理），请稍后再发或先停止当前任务".into(),
                    code: Some("QUEUE_FULL".into()),
                });
            }
            if let Some(id) = &clientReqId {
                st.claimIdempotent(id.clone());
            }
        }

        // 2. 立即落盘 Room Log（先写盘、释放写锁、再广播）；写盘失败撤销占位，让客户端可以重试。
        let entry = match self.writer.appendOwnerMessage(
            &prompt,
            req.clientRequestId.clone(),
            Some("主人".into()),
            None,
            (!req.attachments.is_empty()).then_some(req.attachments.clone()),
            (!req.mentions.is_empty()).then_some(req.mentions.clone()),
        ) {
            Ok(entry) => entry,
            Err(e) => {
                if let Some(id) = &clientReqId {
                    self.state.lock().abandonIdempotent(id);
                }
                return Err(TurnError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    e.to_string(),
                ));
            }
        };

        if let Some(id) = clientReqId {
            self.state
                .lock()
                .completeIdempotent(&id, entry.id.clone(), entry.seq);
        }

        // 广播主人消息上屏（前端按 `clientRequestId` 合并乐观气泡并按 `seq` 排序）。
        self.bus.publish(
            json!({
                "type": "roomMessage",
                "seq": entry.seq,
                "message": ownerEntryToUi(&entry),
            }),
            false,
        );

        let item = BurstItem {
            messageId: entry.id.clone(),
            seq: entry.seq,
            content: prompt,
            attachments: req.attachments,
            mentions: req.mentions,
            origin,
            localClient,
        };

        // 3. 进入两段式防抖与 `@` 派发。
        self.scheduleOwnerItem(item)?;
        Ok((entry.id, entry.seq))
    }

    fn scheduleOwnerItem(self: &Arc<Self>, item: BurstItem) -> Result<(), TurnError> {
        type ImmediateBatch = (Vec<BurstItem>, Vec<String>, bool, String, Instant, u8);
        let mut immediateDispatches: Vec<ImmediateBatch> = Vec::new();
        let mut cancelToStop: Vec<CancellationToken> = Vec::new();
        let mut startDebounceTimer: Option<(String, CancellationToken, Duration)> = None;

        {
            let mut st = self.state.lock();
            if st.roster.is_empty() {
                return Ok(());
            }
            let mentionRes = parseMentions(&item.content, &st.roster, None);
            let hasExplicitMention = !mentionRes.targetFiles.is_empty();

            // 检查是否已有待决第一段防抖批次（PendingBurst）。
            if let Some(mut burst) = st.pendingBurst.take() {
                burst.timerCancel.cancel();
                burst.items.push(item);
                if hasExplicitMention {
                    // 窗口内新消息含显式 `@` → 立刻提前结束防抖，整批合并后仅派发给被 `@` 成员（§4.2.1）。
                    immediateDispatches.push((
                        burst.items,
                        mentionRes.targetFiles,
                        true,
                        burst.burstId,
                        burst.startedAt,
                        0,
                    ));
                } else {
                    let elapsed = burst.startedAt.elapsed();
                    if elapsed >= debounceMaxWindow {
                        let allTargets = st.roster.iter().map(|m| m.file.clone()).collect();
                        immediateDispatches.push((
                            burst.items,
                            allTargets,
                            false,
                            burst.burstId,
                            burst.startedAt,
                            0,
                        ));
                    } else {
                        let remainingCap = debounceMaxWindow.saturating_sub(elapsed);
                        let wait = debounceQuietWindow.min(remainingCap);
                        let timerCancel = self.shutdown.child_token();
                        let burstId = burst.burstId.clone();
                        burst.timerCancel = timerCancel.clone();
                        st.pendingBurst = Some(burst);
                        startDebounceTimer = Some((burstId, timerCancel, wait));
                    }
                }
            } else {
                // 检查第二段：选取最近一个 15s 内处于 `uncommitted` 态的同 `burstId` 活跃主人批次（recomputeCount < 2）（§4.2.2 / #5）。
                let mut candidates: Vec<(String, Instant, u8, String, QueuedTrigger)> = st
                    .members
                    .iter()
                    .filter_map(|(file, slot)| {
                        let act = slot.active.as_ref()?;
                        let burstId = act.trigger.burstId.as_ref()?;
                        let started = act.trigger.burstStartedAt?;
                        if !act.committed
                            && !act.mergedResend
                            && matches!(act.trigger.source, TriggerSource::Owner { .. })
                            && started.elapsed() <= uncommittedMergeWindow
                            && act.trigger.burstRecomputeCount < maxBurstRecomputes
                        {
                            Some((
                                file.clone(),
                                started,
                                act.trigger.burstRecomputeCount,
                                burstId.clone(),
                                act.trigger.clone(),
                            ))
                        } else {
                            None
                        }
                    })
                    .collect();

                let newestBurstId = candidates
                    .iter()
                    .max_by_key(|(_, started, _, _, _)| *started)
                    .map(|(_, _, _, id, _)| id.clone());

                if let Some(targetBurstId) = newestBurstId {
                    candidates.retain(|(_, _, _, id, _)| id == &targetBurstId);
                    let (_, startedAt, prevRecompute, burstId, sampleTrigger) =
                        candidates[0].clone();
                    // 优先从完整 `burstItems` 还原前序批次项，保留全部 `batchSeqs` 与原始 `cascadeRootId`。
                    let mut mergedItems = if !sampleTrigger.burstItems.is_empty() {
                        sampleTrigger.burstItems.clone()
                    } else {
                        vec![BurstItem {
                            messageId: sampleTrigger.replyTo.id.clone(),
                            seq: sampleTrigger.replyTo.seq,
                            content: sampleTrigger.prompt.clone(),
                            attachments: match &sampleTrigger.source {
                                TriggerSource::Owner { attachments, .. } => attachments.clone(),
                                _ => vec![],
                            },
                            mentions: match &sampleTrigger.source {
                                TriggerSource::Owner { mentions, .. } => mentions.clone(),
                                _ => vec![],
                            },
                            origin: item.origin.clone(),
                            localClient: item.localClient,
                        }]
                    };
                    mergedItems.push(item.clone());

                    let nextRecompute = prevRecompute + 1;
                    // 清理旧批次未决 `broadcastOutcomes`，防止 Case A/B 切换泄漏。
                    st.broadcastOutcomes.remove(&burstId);

                    let mut uncommittedSet = HashSet::new();
                    for (file, _, _, _, _) in &candidates {
                        uncommittedSet.insert(file.clone());
                        if let Some(act) = st
                            .members
                            .get_mut(file)
                            .and_then(|s| s.active.as_mut())
                        {
                            act.mergedResend = true;
                            cancelToStop.push(act.cancel.clone());
                        }
                    }

                    if hasExplicitMention {
                        // Case B：新消息带显式 `@`，被点名成员用合并批次，其余未提交成员回空闲。
                        immediateDispatches.push((
                            mergedItems,
                            mentionRes.targetFiles,
                            true,
                            burstId,
                            startedAt,
                            nextRecompute,
                        ));
                    } else {
                        // Case A：未提交成员合并重算；已提交/未参与旧批次的成员只收到新增的 `item`，绝不重复回答旧消息。
                        let uncommittedTargets: Vec<String> = candidates
                            .iter()
                            .map(|(file, _, _, _, _)| file.clone())
                            .collect();
                        let otherTargets: Vec<String> = st
                            .roster
                            .iter()
                            .filter(|m| !uncommittedSet.contains(&m.file))
                            .map(|m| m.file.clone())
                            .collect();
                        if !uncommittedTargets.is_empty() {
                            immediateDispatches.push((
                                mergedItems,
                                uncommittedTargets,
                                false,
                                burstId,
                                startedAt,
                                nextRecompute,
                            ));
                        }
                        if !otherTargets.is_empty() {
                            immediateDispatches.push((
                                vec![item],
                                otherTargets,
                                false,
                                Uuid::new_v4().to_string(),
                                Instant::now(),
                                0,
                            ));
                        }
                    }
                } else if hasExplicitMention {
                    // 显式 `@` 且无待决批次 → 0ms 立即派发给被 `@` 成员（§4.2.1）。
                    immediateDispatches.push((
                        vec![item],
                        mentionRes.targetFiles,
                        true,
                        Uuid::new_v4().to_string(),
                        Instant::now(),
                        0,
                    ));
                } else {
                    // 未 `@` → 开启第一段 2.0s 静默滑窗（封顶 6.0s）。
                    let burstId = Uuid::new_v4().to_string();
                    let timerCancel = self.shutdown.child_token();
                    st.pendingBurst = Some(PendingBurst {
                        burstId: burstId.clone(),
                        startedAt: Instant::now(),
                        items: vec![item],
                        timerCancel: timerCancel.clone(),
                    });
                    startDebounceTimer = Some((burstId, timerCancel, debounceQuietWindow));
                }
            }
        }

        for token in cancelToStop {
            token.cancel();
        }

        for (items, targets, addressed, burstId, startedAt, recomputeCount) in immediateDispatches {
            self.enqueueOwnerBatch(
                &items,
                &targets,
                addressed,
                burstId,
                startedAt,
                recomputeCount,
            )?;
        }

        if let Some((burstId, timerCancel, delay)) = startDebounceTimer {
            let room = self.clone();
            tokio::spawn(async move {
                tokio::select! {
                    biased;
                    _ = timerCancel.cancelled() => return,
                    _ = tokio::time::sleep(delay) => {}
                }
                let ready = {
                    let mut st = room.state.lock();
                    if st
                        .pendingBurst
                        .as_ref()
                        .is_some_and(|b| b.burstId == burstId)
                    {
                        let burst = st.pendingBurst.take().unwrap();
                        let targets = st.roster.iter().map(|m| m.file.clone()).collect::<Vec<_>>();
                        Some((burst.items, targets, burst.burstId, burst.startedAt))
                    } else {
                        None
                    }
                };
                if let Some((items, targets, bId, startedAt)) = ready {
                    let _ = room.enqueueOwnerBatch(&items, &targets, false, bId, startedAt, 0);
                }
            });
        }

        Ok(())
    }

    fn enqueueOwnerBatch(
        self: &Arc<Self>,
        items: &[BurstItem],
        targets: &[String],
        addressed: bool,
        burstId: String,
        startedAt: Instant,
        recomputeCount: u8,
    ) -> Result<(), TurnError> {
        if items.is_empty() || targets.is_empty() {
            return Ok(());
        }
        let template =
            buildMergedOwnerTrigger(items, addressed, burstId.clone(), startedAt, recomputeCount);
        let mut toSpawn = Vec::new();
        let mut queueFullErr = false;
        {
            let mut st = self.state.lock();
            if let Err(limitReason) =
                st.tryReserveCascade(&template.cascadeRootId, 0, targets.len())
            {
                let droppedNames: Vec<String> = targets
                    .iter()
                    .filter_map(|f| st.roster.iter().find(|m| &m.file == f).map(|m| m.name.clone()))
                    .collect();
                drop(st);
                self.broadcastCascadeInterrupted(
                    &template.cascadeRootId,
                    limitReason,
                    droppedNames,
                );
                return Ok(());
            }

            let mut acceptedCount = 0usize;
            for memberFile in targets {
                let mut t = template.clone();
                t.id = Uuid::new_v4().to_string();
                match st.enqueueMember(memberFile, t) {
                    Ok(_) => {
                        acceptedCount += 1;
                        toSpawn.push(memberFile.clone());
                    }
                    Err("QUEUE_FULL") => {
                        st.refundCascade(&template.cascadeRootId, 1);
                        queueFullErr = true;
                    }
                    Err(_) => {
                        st.refundCascade(&template.cascadeRootId, 1);
                    }
                }
            }

            if !addressed && acceptedCount > 0 {
                st.broadcastOutcomes.insert(
                    burstId,
                    BroadcastOutcome {
                        expectedTargets: acceptedCount,
                        skippedCount: 0,
                        failedCount: 0,
                        repliedCount: 0,
                        replyToSeq: template.replyTo.seq,
                        firstFailure: None,
                    },
                );
            }
        }
        // 即使个别成员遇并发 `QUEUE_FULL`，也必须唤醒所有已成功入队的成员，杜绝孤儿排队项（#5）。
        for file in toSpawn {
            spawnMemberWorkerIfNeeded(self.clone(), file);
        }
        self.broadcastMemberStates();
        if queueFullErr && addressed {
            return Err(TurnError {
                status: StatusCode::TOO_MANY_REQUESTS,
                message: "部分被 @ 成员消息队列已满（16 条显式消息待处理），请稍后再发或先停止当前任务".into(),
                code: Some("QUEUE_FULL".into()),
            });
        }
        Ok(())
    }

    /// 群聊例行任务投递（D8）：绕过防抖，按 `@` 直达或全员自决，`hasQuestion = false`。
    pub fn deliverTimer(
        self: &Arc<Self>,
        timerId: String,
        title: String,
        monitor: bool,
        prompt: String,
        authority: TriggerAuthority,
    ) -> Result<(String, u64), TurnError> {
        let _entry = self.host.shutdownEnter().ok_or_else(Shutdown::error)?;
        if self.shutdown.is_cancelled() {
            return Err(Shutdown::error());
        }
        self.refreshRoster();
        let entry = self
            .writer
            .appendOwnerMessage(
                &prompt,
                None,
                Some(format!("例行任务「{title}」")),
                Some(RoomTimerMeta {
                    id: timerId.clone(),
                    title: title.clone(),
                    monitor,
                }),
                None,
                None,
            )
            .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

        self.bus.publish(
            json!({
                "type": "roomMessage",
                "seq": entry.seq,
                "message": ownerEntryToUi(&entry),
            }),
            false,
        );

        let replyTo = RoomReplyTo {
            id: entry.id.clone(),
            seq: entry.seq,
            speakerName: format!("例行任务「{title}」"),
            preview: truncatePreview(&prompt, 100),
            batchSeqs: None,
        };

        let mut toSpawn = Vec::new();
        {
            let mut st = self.state.lock();
            let mentionRes = parseMentions(&prompt, &st.roster, None);
            let (targets, addressed) = if !mentionRes.targetFiles.is_empty() {
                (mentionRes.targetFiles, true)
            } else {
                (st.roster.iter().map(|m| m.file.clone()).collect(), false)
            };
            if targets.is_empty() {
                return Ok((entry.id, entry.seq));
            }
            if st.tryReserveCascade(&entry.id, 0, targets.len()).is_ok() {
                for memberFile in targets {
                    let trigger = QueuedTrigger {
                        id: Uuid::new_v4().to_string(),
                        source: TriggerSource::Timer {
                            timerId: timerId.clone(),
                            title: title.clone(),
                            monitor,
                        },
                        authority: authority.clone(),
                        addressed,
                        replyTo: replyTo.clone(),
                        prompt: prompt.clone(),
                        ownerWords: Vec::new(),
                        tainted: false,
                        cascadeRootId: entry.id.clone(),
                        cascadeDepth: 0,
                        preempted: false,
                        preemptedBy: None,
                        burstId: None,
                        burstStartedAt: None,
                        burstRecomputeCount: 0,
                        burstItems: Vec::new(),
                    };
                    if st.enqueueMember(&memberFile, trigger).is_ok() {
                        toSpawn.push(memberFile);
                    } else {
                        st.refundCascade(&entry.id, 1);
                    }
                }
            }
        }
        for file in toSpawn {
            spawnMemberWorkerIfNeeded(self.clone(), file);
        }
        self.broadcastMemberStates();
        Ok((entry.id, entry.seq))
    }

    /// `GET /api/bot/group/events?file=<groupFile>&sinceSeq=<S>`（基于通用 `SnapshotStream`，§5）。
    pub fn openEventStream(
        self: &Arc<Self>,
        sinceSeq: Option<u64>,
        origin: RequestSource,
    ) -> Response {
        self.refreshRoster();
        let room = self.clone();
        let shutdown = self.shutdown.clone();
        openSnapshotStream(
            self.bus.clone(),
            move || room.takeRoomSyncSnapshot(sinceSeq, &origin),
            shutdown,
            || {},
        )
    }

    fn takeRoomSyncSnapshot(&self, sinceSeq: Option<u64>, _origin: &RequestSource) -> (u64, Value) {
        // 先持 `state.lock()` 同步拍下成员态、活跃 runId 与 `eventId`（#11 杜绝重连流式重复拼接）；
        // 待答卡出锁后再查：`Interactions` 发卡时持自己的锁回调成员状态锁，持 `state` 锁查卡会与之锁序相反而死锁。
        let (eventId, rosterJson, membersState, activeRunIds, activeRuns) = {
            let st = self.state.lock();
            let eventId = self.bus.currentEventId();
            let rosterJson: Vec<Value> = st
                .roster
                .iter()
                .map(|m| {
                    json!({
                        "file": m.file,
                        "name": m.name,
                        "storeId": m.storeId,
                    })
                })
                .collect();
            let membersState = st.memberStatesSnapshot();
            let mut activeRunIds = HashSet::new();
            let mut activeRuns = Vec::new();
            for (mFile, slot) in &st.members {
                if let Some(act) = &slot.active {
                    activeRunIds.insert(act.runId.clone());
                    let memberName = st
                        .roster
                        .iter()
                        .find(|m| &m.file == mFile)
                        .map(|m| m.name.clone())
                        .unwrap_or_else(|| mFile.clone());
                    activeRuns.push((
                        mFile.clone(),
                        memberName,
                        act.runId.clone(),
                        act.trigger.replyTo.clone(),
                    ));
                }
            }
            (eventId, rosterJson, membersState, activeRunIds, activeRuns)
        };

        let mut pendingCards = Vec::new();
        for (mFile, memberName, runId, replyTo) in activeRuns {
            let sid = self.memberSessionId(&mFile, &runId);
            let memberCards = self
                .host
                .interactions()
                .cardsForSessionWithOrigin(&self.botsHome, &sid);
            for (mut c, cardOrigin, deadlineMs) in memberCards {
                if let Some(obj) = c.as_object_mut() {
                    obj.insert("memberFile".into(), json!(mFile));
                    obj.insert("memberName".into(), json!(memberName));
                    obj.insert("runId".into(), json!(runId));
                    obj.insert("replyTo".into(), json!(replyTo));
                    obj.insert("origin".into(), json!(originLabel(&cardOrigin)));
                    if let Some(dl) = deadlineMs {
                        obj.insert("deadlineMs".into(), json!(dl));
                    }
                }
                pendingCards.push(c);
            }
        }

        let (latestSeq, deltaMessages) = match self.writer.readSinceWithMeta(sinceSeq.unwrap_or(0)) {
            Ok((latest, entries, liveIds, mut danglingAckRuns)) => {
                // 当前仍在运行中的成员 `memberAck` 不标为已中断，仅对真正遗留未终结的标 `interrupted: true`（#10）。
                for activeRun in &activeRunIds {
                    danglingAckRuns.remove(activeRun);
                }
                let msgs: Vec<Value> = entries
                    .iter()
                    .map(|e| match &e.body {
                        RoomEntryBody::Owner { .. } => ownerEntryToUi(e),
                        RoomEntryBody::Member(m) => {
                            projectGroupMsgForUi(&e.id, m, &liveIds, &danglingAckRuns)
                        }
                    })
                    .collect();
                (latest, msgs)
            }
            Err(_) => (0, Vec::new()),
        };

        let snapshot = json!({
            "type": "roomSync",
            "eventId": eventId,
            "groupFile": self.groupFile,
            "latestSeq": latestSeq,
            "messages": deltaMessages,
            "roster": rosterJson,
            "members": membersState,
            "pendingCards": pendingCards,
        });
        (eventId, snapshot)
    }

    /// `POST /api/bot/group/stop`：支持单成员或全群停止（清防抖、清队列、限时等待在途 worker 收束）。
    pub async fn stop(&self, memberFile: Option<&str>) -> bool {
        let mut cancels = Vec::new();
        let mut settledTokens = Vec::new();
        {
            let mut st = self.state.lock();
            if memberFile.is_none()
                && let Some(burst) = st.pendingBurst.take()
            {
                burst.timerCancel.cancel();
            }
            let keys: Vec<String> = match memberFile {
                Some(f) => vec![f.to_owned()],
                None => st.members.keys().cloned().collect(),
            };
            let mut refunded = Vec::new();
            for key in keys {
                if let Some(slot) = st.members.get_mut(&key) {
                    for q in slot.queue.drain(..) {
                        refunded.push(q.cascadeRootId);
                    }
                    if let Some(act) = &slot.active {
                        cancels.push(act.cancel.clone());
                        settledTokens.push(act.settled.clone());
                    }
                }
            }
            for rootId in refunded {
                st.refundCascade(&rootId, 1);
            }
        }

        for token in cancels {
            token.cancel();
        }

        // `settled` 为粘滞 `CancellationToken`：即便某成员先退出，`.cancelled().await` 也会立即返回（#2）。
        let waitAll = async {
            for settled in settledTokens {
                settled.cancelled().await;
            }
        };
        let settled = tokio::time::timeout(stopWaitTimeout, waitAll).await.is_ok();
        self.broadcastMemberStates();
        settled
    }

    /// 房间进入空闲后，若累积足够多非污点可见消息，在后台按冷却生成 `codaGroupSummary` 滚动纪要（§4.3.2 / §5）。
    pub fn maybeScheduleIdleSummary(self: &Arc<Self>) {
        if self.shutdown.is_cancelled() {
            return;
        }
        if self.state.lock().isAnyMemberActive() {
            return;
        }
        let Some(guard) = self.host.shutdownEnter() else {
            return;
        };
        if self.summaryRunning.swap(true, Ordering::AcqRel) {
            return;
        }
        let room = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let _reset = ResetFlag(&room.summaryRunning);
            let Ok((latestSeq, prevSummary, entries)) = room.writer.unsummarizedVisibleEntries()
            else {
                return;
            };
            if entries.len() < summaryMinUnsummarizedEntries {
                return;
            }
            let transcript = entries
                .iter()
                .map(|e| format!("[#{} {}]: {}", e.seq, e.speakerName(), e.previewText()))
                .collect::<Vec<_>>()
                .join("\n");
            let mut merged = String::new();
            if let Some(prev) = prevSummary
                && !prev.summary.trim().is_empty()
            {
                merged.push_str(prev.summary.trim());
                merged.push('\n');
            }
            // 本地确定性滚动摘要（零额外模型阻塞）：新记录接在旧纪要后面，超长时丢最早的部分，保留最新的结论与议题脉络。
            merged.push_str(&keepTail(&transcript, 1500));
            let record = RoomSummaryRecord {
                upToSeq: latestSeq,
                summary: keepTail(&merged, 2000),
                updatedAt: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            };
            let _ = room.writer.appendSummary(record);
        });
    }
}

/// 只保留末尾 `maxChars` 个字符，被截掉的开头用省略号标出。
fn keepTail(text: &str, maxChars: usize) -> String {
    let total = text.chars().count();
    if total <= maxChars {
        return text.to_owned();
    }
    let tail: String = text.chars().skip(total - maxChars + 1).collect();
    format!("…{tail}")
}

struct ResetFlag<'a>(&'a AtomicBool);
impl Drop for ResetFlag<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn ownerEntryToUi(entry: &RoomEntry) -> Value {
    let RoomEntryBody::Owner { content, meta } = &entry.body else {
        return Value::Null;
    };
    let mut out = json!({
        "id": entry.id,
        "entryId": entry.id,
        "role": "user",
        "content": content,
        "at": entry.at,
        "groupMessage": {
            "seq": entry.seq,
            "kind": "owner",
            "clientRequestId": meta.clientRequestId,
        },
    });
    if let Some(atts) = &meta.attachments {
        out["attachments"] = json!(atts);
    }
    if let Some(mentions) = &meta.mentions {
        out["mentions"] = json!(mentions);
    }
    if let Some(timer) = &meta.timer {
        out["relay"] = json!({
            "kind": "timer",
            "name": timer.title,
        });
    }
    out
}

/// 每个 NativeDispatch 惰性持有一份。DesktopHost 只通过弱引用访问分派器。
pub struct GroupRoomHub {
    host: DesktopHost,
    stopped: CancellationToken,
    rooms: Mutex<HashMap<String, Arc<GroupRoom>>>,
}

impl GroupRoomHub {
    pub(crate) fn new(host: DesktopHost, stopped: CancellationToken) -> Arc<Self> {
        Arc::new(Self {
            host,
            stopped,
            rooms: Mutex::new(HashMap::new()),
        })
    }

    pub(crate) fn existing(&self, groupFile: &str) -> Option<Arc<GroupRoom>> {
        self.rooms.lock().get(groupFile).cloned()
    }

    pub(crate) fn getOrOpen(&self, groupFile: &str) -> Result<Arc<GroupRoom>, TurnError> {
        if self.stopped.is_cancelled() {
            return Err(Shutdown::error());
        }
        if let Some(existing) = self.existing(groupFile) {
            return Ok(existing);
        }
        let roster = self
            .host
            .loadGroupRoster(groupFile)
            .map_err(|e| TurnError::bad(&e.to_string()))?;
        let mut rooms = self.rooms.lock();
        // 读名册期间可能已开始停服。关停快照和插入新房间受同一把锁保护。
        if self.stopped.is_cancelled() {
            return Err(Shutdown::error());
        }
        if let Some(existing) = rooms.get(groupFile).cloned() {
            return Ok(existing);
        }
        let room = GroupRoom::new(
            self.host.clone(),
            groupFile.to_owned(),
            roster,
            self.stopped.child_token(),
        );
        rooms.insert(groupFile.to_owned(), room.clone());
        Ok(room)
    }

    pub fn isGroupActive(&self, groupFile: &str) -> bool {
        self.rooms
            .lock()
            .get(groupFile)
            .is_some_and(|r| r.state.lock().isAnyMemberActive())
    }

    pub fn isMemberActiveAnywhere(&self, memberFile: &str) -> bool {
        self.rooms
            .lock()
            .values()
            .any(|r| r.state.lock().isMemberActive(memberFile))
    }

    /// 供 `DELETE /api/bot/remove` 在删除群聊或成员前调用：若空闲同步释放 `WriteGuard(Owner)` 并卸载，活跃返回 409。
    pub fn evictIfIdle(&self, file: &str) -> Result<(), TurnError> {
        // 1. 如果是群聊本身
        let maybeRoom = self.rooms.lock().get(file).cloned();
        if let Some(room) = maybeRoom {
            if room.state.lock().isAnyMemberActive() {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "群聊正在回复中，请先停止后再删除",
                ));
            }
            room.shutdown.cancel();
            room.writer.retire();
            self.rooms.lock().remove(file);
            return Ok(());
        }
        // 2. 如果是单个成员，检查它是否在任意群聊中运行或排队
        if self.isMemberActiveAnywhere(file) {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "该 Coda 正在群聊中回复或排队，请先停止群聊后再删除",
            ));
        }
        // 刷新包含该成员的群聊名表
        let allRooms: Vec<Arc<GroupRoom>> = self.rooms.lock().values().cloned().collect();
        for room in allRooms {
            room.refreshRoster();
        }
        Ok(())
    }

    /// 成员新增/移除/改名/工作区保存时同步刷新受影响群聊的名表（§4.8.3）。
    pub fn notifyRosterOrConfigChanged(&self, affectedFile: &str) {
        let rooms: Vec<Arc<GroupRoom>> = self.rooms.lock().values().cloned().collect();
        for room in rooms {
            if room.groupFile == affectedFile
                || room
                    .state
                    .lock()
                    .roster
                    .iter()
                    .any(|m| m.file == affectedFile)
            {
                room.refreshRoster();
            }
        }
    }

    /// 改名、删消息或归档前临时释放 `RoomLogWriter` 的独占写锁，避免与 `WorkAction::{Rename,Message,Archive}` 冲突。
    /// 群聊还有成员在回复、排队或防抖等待时返回 409，不强关写者（否则成员落盘失败、已流式显示的回复凭空消失）。
    pub fn releaseWriterForMutation(&self, groupFile: &str) -> Result<(), TurnError> {
        let room = self.rooms.lock().get(groupFile).cloned();
        if let Some(room) = room {
            if room.state.lock().isAnyMemberActive() {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "群聊正在回复中，请先停止后再改名、删除消息或归档",
                ));
            }
            room.writer.forceClose();
        }
        Ok(())
    }

    /// `DELETE /api/agent/message` 删除群消息后同步剔除防抖批次与队列并重载缓存（§5）。
    pub fn onMessagesDeleted(&self, groupFile: &str, deletedIds: &[String]) {
        if let Some(room) = self.rooms.lock().get(groupFile).cloned() {
            let set: HashSet<String> = deletedIds.iter().cloned().collect();
            room.state.lock().removeDeletedMessages(&set);
            room.writer.reloadFromDisk();
            room.bus.publish(
                json!({
                    "type": "roomMessagesDeleted",
                    "deletedIds": deletedIds,
                }),
                false,
            );
            room.broadcastMemberStates();
        }
    }

    /// 停服时停止所有活跃群聊并等待在途成员 worker 收束（§4.8.3）。
    pub(crate) async fn shutdown(&self) -> Result<(), TurnError> {
        // 关准入时各房间的子令牌已同步取消；给在途成员保留最后的结算窗口。
        // 已准入的历史操作仍需查询这些房间的活动状态，排空后再由分派器释放。
        let rooms: Vec<_> = self.rooms.lock().values().cloned().collect();
        let mut settled = true;
        for room in rooms {
            settled &= room.stop(None).await;
            room.writer.retire();
        }
        if !settled {
            return Err(TurnError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "群聊停止时等待成员结算超时",
            ));
        }
        Ok(())
    }
}

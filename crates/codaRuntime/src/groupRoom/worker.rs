//! 群聊单成员串行 Worker（`MemberWorker`）与内存回合执行器（`botGroupChatDesign` §4.3–§4.6）。
//!
//! 核心不变量：
//! - 每位成员最多同时运行一个 `MemberWorker` 异步任务，按 FIFO 严格逐条消费其 `MemberQueue`；
//! - 旧回合退出并写完唯一终态（受 `terminalWritten` 守卫）、关闭浏览器（RAII Drop 守卫）、
//!   释放 `ActivityRegistry` 租约并发出 `memberStreamEnd` 后，才出队执行下一项（永不并发双回合）；
//! - 每个成员使用自己卡片的模型、思考强度、上下文/输出上限、人设、工作区、插件/技能绑定与记忆（G-4）；
//! - 工具边界实时注入 `<group_live_updates>`（与变更后的 `<group_members>`），过滤 `ownEntryIds`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    GroupRoom,
    gate::{GateOutput, NoReplyGate},
    mention::{buildGroupPeerEntries, formatGroupMembersBlock},
    state::{ActiveMemberRun, BroadcastFailure, MemberPhase, QueuedTrigger, TriggerSource},
    tools::{
        GroupRoomToolContext, GroupRoomToolExecutor, interruptGroupMemberDescriptor,
        replyInGroupDescriptor,
    },
    writer::RoomEntryBody,
};
use crate::{
    activity::{ActivityHolder, ActivityKind},
    approval::{InitialTurnGuard, TurnApproval},
    context::projection::{ProjectionHost, ProjectionOptions},
    desktop::catalog,
    dispatch::{RequestContext, RequestSource},
    driver::{Driver, DriverConfig, DriverHistory, DriverHost},
    events::{EventTarget, ThinkingStreamFilter},
    files::FileGrant,
    history::{
        History, HistoryDirectory,
        roomMessage::{RoomModelFallback, RoomMsgKind, RoomMsgValue, RoomSpeaker},
    },
    interactions::{CardSink, Owner, PageInteractions, QuestionChannel},
    memory::MemoryContext,
    model::BoundModel,
    policy::{BotIdentity, BotPlugins, BotPolicy, PinnedMemory},
    profile::{BotChannel, BotSeat, Device, Entry as ProfileEntry, Platform, Profile},
    steering::Steering,
    tools::RunTarget,
};
use anyhow::{Context, Result, anyhow, ensure};
use async_trait::async_trait;
use coda_contracts::RunOptions;
use coda_core::{
    lease::Leases,
    storage::{FileKind, ScopedFiles},
};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    num::NonZeroU16,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

const askUserGroupTimeout: Duration = Duration::from_secs(180);
const maxGroupTurnRequests: u16 = 30;
const defaultThinkingFallback: Option<&str> = None;

/// 确保目标成员有一个活跃的 `MemberWorker` 正在消费其队列（幂等、并发安全）。
pub fn spawnMemberWorkerIfNeeded(room: Arc<GroupRoom>, memberFile: String) {
    let shouldSpawn = {
        let mut st = room.state.lock();
        let slot = st.members.entry(memberFile.clone()).or_default();
        if slot.workerRunning || slot.queue.is_empty() {
            false
        } else {
            slot.workerRunning = true;
            true
        }
    };
    if !shouldSpawn {
        return;
    }

    tokio::spawn(async move {
        let _shutdownGuard = room.host.shutdownEnter();
        // 回合 panic 时循环被展开跳出，靠这个守卫复位 `workerRunning` 并接着消费剩余队列；正常退出前在锁内解除。
        let mut running = WorkerRunningGuard {
            room: room.clone(),
            memberFile: memberFile.clone(),
            armed: true,
        };
        loop {
            let nextTrigger = {
                let mut st = room.state.lock();
                if room.shutdown.is_cancelled() {
                    if let Some(slot) = st.members.get_mut(&memberFile) {
                        slot.workerRunning = false;
                    }
                    running.armed = false;
                    break;
                }
                let Some(slot) = st.members.get_mut(&memberFile) else {
                    running.armed = false;
                    break;
                };
                match slot.queue.pop_front() {
                    Some(trigger) => {
                        // 极简去重（§4.4.3）：本成员已用 `replyInGroup` 回应过这条还没轮到的主人消息，直接跳过并结算配额与广播计数。
                        // 只对主人消息去重；同伴 `@`、打断与例行任务带的是新指令，不能因 seq 相同被吞掉。
                        if matches!(trigger.source, TriggerSource::Owner { .. })
                            && slot.midRepliedSeqs.remove(&trigger.replyTo.seq)
                        {
                            drop(st);
                            room.recordBroadcastSkip(&trigger, &memberFile);
                            continue;
                        }
                        trigger
                    }
                    None => {
                        slot.workerRunning = false;
                        running.armed = false;
                        break;
                    }
                }
            };

            runOneMemberTurn(room.clone(), memberFile.clone(), nextTrigger).await;
            room.broadcastMemberStates();
        }
        room.broadcastMemberStates();
        room.maybeScheduleIdleSummary();
    });
}

struct WorkerRunningGuard {
    room: Arc<GroupRoom>,
    memberFile: String,
    armed: bool,
}

impl Drop for WorkerRunningGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(slot) = self.room.state.lock().members.get_mut(&self.memberFile) {
            slot.workerRunning = false;
        }
        spawnMemberWorkerIfNeeded(self.room.clone(), self.memberFile.clone());
        self.room.broadcastMemberStates();
    }
}

struct GroupCardSink {
    room: Arc<GroupRoom>,
    memberFile: String,
    memberName: String,
    runId: String,
    replyTo: crate::history::roomMessage::RoomReplyTo,
    origin: RequestSource,
}

impl CardSink for GroupCardSink {
    fn send(&self, mut event: Value) -> Result<(), String> {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if let Some(obj) = event.as_object_mut() {
            obj.insert("memberFile".into(), json!(self.memberFile));
            obj.insert("memberName".into(), json!(self.memberName));
            obj.insert("runId".into(), json!(self.runId));
            obj.insert("replyTo".into(), json!(self.replyTo));
            obj.insert("origin".into(), json!(super::originLabel(&self.origin)));
            if kind == "question"
                && obj.get("permission") != Some(&Value::Bool(true))
                && obj.get("answered") != Some(&Value::Bool(true))
            {
                let deadlineMs = chrono::Utc::now().timestamp_millis()
                    + i64::try_from(askUserGroupTimeout.as_millis()).unwrap_or(180_000);
                obj.insert("deadlineMs".into(), json!(deadlineMs));
            }
        }
        // 更新成员实时等待阶段（`waitingPermission` / `waitingAskUser`），供 `interruptGroupMember` 与 UI 使用。
        if kind == "question" {
            let isPerm = event.get("permission") == Some(&Value::Bool(true));
            let answered = event.get("answered") == Some(&Value::Bool(true));
            if !answered {
                let mut st = self.room.state.lock();
                if let Some(act) = st
                    .members
                    .get_mut(&self.memberFile)
                    .and_then(|s| s.active.as_mut())
                    && act.runId == self.runId
                {
                    act.phase = if isPerm {
                        MemberPhase::WaitingPermission
                    } else {
                        MemberPhase::WaitingAskUser
                    };
                }
            }
        } else if kind == "questionSettled" {
            let mut st = self.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.runId
                && matches!(
                    act.phase,
                    MemberPhase::WaitingPermission | MemberPhase::WaitingAskUser
                )
            {
                act.phase = MemberPhase::RunningTool;
            }
        }
        self.room.bus.publish(event, false);
        Ok(())
    }
}

/// RAII 守卫：无论成员回合正常结束、报错、取消还是 panic，必关闭本回合专属浏览器、广播 `memberStreamEnd`，并在异常展开时补记失败终态避免房间配额与广播统计泄漏。
struct MemberRunCleanup {
    room: Arc<GroupRoom>,
    memberFile: String,
    speaker: RoomSpeaker,
    trigger: QueuedTrigger,
    runId: String,
    browserOwnerSessionId: String,
    workspaceId: String,
    settled: CancellationToken,
    outcomeRecorded: bool,
}

impl Drop for MemberRunCleanup {
    fn drop(&mut self) {
        let mergedResend = {
            let mut st = self.room.state.lock();
            let merged = st
                .members
                .get(&self.memberFile)
                .and_then(|s| s.active.as_ref())
                .is_some_and(|a| a.runId == self.runId && a.mergedResend);
            if let Some(slot) = st.members.get_mut(&self.memberFile)
                && slot.active.as_ref().is_some_and(|a| a.runId == self.runId)
            {
                slot.active = None;
            }
            merged
        };
        if !self.outcomeRecorded {
            if mergedResend {
                self.room
                    .state
                    .lock()
                    .refundCascade(&self.trigger.cascadeRootId, 1);
            } else {
                let message = "成员执行异常中止，请查看诊断日志".to_owned();
                if self.trigger.addressed {
                    self.room.writeMemberError(
                        &self.trigger,
                        self.speaker.clone(),
                        &self.runId,
                        message,
                    );
                    self.room.recordBroadcastFailed(&self.trigger, None);
                } else {
                    self.room.recordBroadcastFailed(
                        &self.trigger,
                        Some(BroadcastFailure {
                            speaker: self.speaker.clone(),
                            runId: self.runId.clone(),
                            message,
                        }),
                    );
                }
            }
        }
        self.room.bus.publish(
            json!({
                "type": "memberStreamEnd",
                "memberFile": self.memberFile,
                "runId": self.runId,
            }),
            false,
        );
        self.settled.cancel();

        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(browser) = self.room.host.browserBridge() {
            let owner = crate::executors::browser::BrowserOwner {
                workspaceId: Some(self.workspaceId.clone()),
                ownerSessionId: self.browserOwnerSessionId.clone(),
            };
            tokio::spawn(async move {
                browser.closeOwner(&owner).await;
            });
        }
    }
}

fn mergeToolEvent(existing: &mut Value, incoming: &Value) {
    if let (Some(cur), Some(inc)) = (existing.as_object_mut(), incoming.as_object()) {
        for (k, v) in inc {
            cur.insert(k.clone(), v.clone());
        }
    } else {
        *existing = incoming.clone();
    }
}

struct StepState {
    stepIndex: usize,
    /// 当前正在接收的 `EventMapper` 模型消息索引（按 `blockId` 前缀解析），用于精准识别新模型步切换（#1）。
    currentMessageIndex: Option<usize>,
    thinkingFilter: ThinkingStreamFilter,
    gate: NoReplyGate,
    stepVisibleText: String,
    streamStarted: bool,
    stepHadToolCall: bool,
    anyToolCalled: bool,
    ackWritten: bool,
    terminalWritten: bool,
    skippedNoReply: bool,
    activeTools: Vec<Value>,
}

struct GroupMemberDriverHost {
    room: Arc<GroupRoom>,
    memberFile: String,
    memberName: String,
    memberStoreId: String,
    runId: String,
    trigger: QueuedTrigger,
    files: ScopedFiles,
    vision: bool,
    modelFallback: Option<RoomModelFallback>,
    ownEntryIds: Arc<Mutex<HashSet<String>>>,
    midReplyCount: Arc<AtomicUsize>,
    lastSeenSeq: AtomicU64,
    lastRosterVersion: AtomicU64,
    step: Mutex<StepState>,
    steering: OnceLock<Arc<Steering>>,
    approval: OnceLock<Arc<TurnApproval>>,
    hadVisibleReply: AtomicBool,
    mappedError: Mutex<Option<String>>,
}

impl GroupMemberDriverHost {
    fn currentSegmentId(&self, stepIndex: usize) -> String {
        format!("{}:{stepIndex}", self.runId)
    }

    fn markCommitted(&self) {
        let mut st = self.room.state.lock();
        if let Some(act) = st
            .members
            .get_mut(&self.memberFile)
            .and_then(|s| s.active.as_mut())
            && act.runId == self.runId
        {
            act.committed = true;
        }
    }

    fn persistAndBroadcastMsg(
        &self,
        kind: RoomMsgKind,
        segmentId: String,
        content: String,
        tools: Option<Vec<Value>>,
        interruptedBy: Option<RoomSpeaker>,
    ) -> Option<(String, RoomMsgValue)> {
        let tainted = self
            .approval
            .get()
            .is_some_and(|a| a.isTainted())
            || self.trigger.tainted;
        let mentions = if kind == RoomMsgKind::MemberReply {
            self.room
                .parseMentionsForMember(&content, &self.memberFile)
                .targetFiles
        } else {
            Vec::new()
        };
        let msg = RoomMsgValue {
            seq: 0,
            kind,
            runId: self.runId.clone(),
            segmentId,
            speaker: RoomSpeaker {
                file: self.memberFile.clone(),
                name: self.memberName.clone(),
                storeId: Some(self.memberStoreId.clone()),
            },
            target: None,
            interruptedBy,
            replyTo: self.trigger.replyTo.clone(),
            mentions: mentions.clone(),
            content,
            tainted,
            cascadeRootId: self.trigger.cascadeRootId.clone(),
            cascadeDepth: self.trigger.cascadeDepth,
            modelFallback: self.modelFallback.clone(),
            at: None,
            tools,
        };
        match self.room.writer.appendGroupMsg(msg) {
            Ok((entryId, written)) => {
                self.ownEntryIds.lock().insert(entryId.clone());
                self.lastSeenSeq.fetch_max(written.seq, Ordering::SeqCst);
                self.room.broadcastPersistedGroupMsg(&entryId, &written);
                if kind == RoomMsgKind::MemberReply && !mentions.is_empty() {
                    self.room.dispatchMemberMentions(
                        &entryId,
                        &written,
                        &mentions,
                        &self.trigger.authority,
                    );
                }
                Some((entryId, written))
            }
            Err(err) => {
                tracing::warn!("群成员落盘消息失败：{err}");
                None
            }
        }
    }

    fn handleVisibleTextDelta(&self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let toEmit: Option<(bool, String, String, &'static str)>;
        {
            let mut step = self.step.lock();
            let filtered = step.thinkingFilter.push(delta);
            if filtered.is_empty() {
                return;
            }
            match step.gate.push(&filtered) {
                GateOutput::Buffered | GateOutput::MatchedNoReply => return,
                GateOutput::Release(visible) => {
                    if visible.is_empty() {
                        return;
                    }
                    let needStart = !step.streamStarted;
                    step.streamStarted = true;
                    step.stepVisibleText.push_str(&visible);
                    let segId = self.currentSegmentId(step.stepIndex);
                    let phase = if step.stepIndex == 0 && !step.anyToolCalled {
                        "ack"
                    } else {
                        "stepDraft"
                    };
                    toEmit = Some((needStart, segId, visible, phase));
                }
            }
        }

        if let Some((needStart, segId, visible, phase)) = toEmit {
            self.markCommitted();
            self.hadVisibleReply.store(true, Ordering::Release);
            // #11：在持有 `state.lock()` 期间同步更新 `streamText`/`stepDraftText` 与 `bus.publish`，
            // 与 `takeRoomSyncSnapshot` 在同锁内读取 `bus.currentEventId()` 配对，彻底消除重连/滞后恢复重复拼接。
            let mut st = self.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.runId
            {
                act.segmentId = segId.clone();
                act.phase = MemberPhase::Streaming;
                if phase == "ack" {
                    act.streamText.push_str(&visible);
                } else {
                    act.stepDraftText.push_str(&visible);
                }
            }
            if needStart {
                tracing::debug!(
                    group = self.room.groupFile.as_str(),
                    member = self.memberFile.as_str(),
                    runId = self.runId.as_str(),
                    segmentId = segId.as_str(),
                    phase,
                    "群成员开始流式输出"
                );
                self.room.bus.publish(
                    json!({
                        "type": "memberStreamStart",
                        "memberFile": self.memberFile,
                        "memberName": self.memberName,
                        "runId": self.runId,
                        "segmentId": segId,
                        "replyTo": self.trigger.replyTo,
                        "modelFallback": self.modelFallback,
                    }),
                    false,
                );
            }
            self.room.bus.publish(
                json!({
                    "type": "memberStreamDelta",
                    "memberFile": self.memberFile,
                    "runId": self.runId,
                    "segmentId": segId,
                    "phase": phase,
                    "delta": visible,
                }),
                true,
            );
        }
    }

    fn onToolEvent(&self, toolVal: &Value) {
        let mut needPlaceholderAck = false;
        let mut ackTextToWrite: Option<(String, String)> = None;
        {
            let mut step = self.step.lock();
            step.stepHadToolCall = true;
            step.anyToolCalled = true;
            // 调工具即永久关闭 `[NO_REPLY]` 门控。
            if let Some(flushed) = step.gate.disable() {
                step.stepVisibleText.push_str(&flushed);
            }
            let toolId = toolVal.get("id").and_then(Value::as_str).unwrap_or("");
            if let Some(existing) = step
                .activeTools
                .iter_mut()
                .find(|t| t.get("id").and_then(Value::as_str) == Some(toolId))
            {
                mergeToolEvent(existing, toolVal);
            } else {
                step.activeTools.push(toolVal.clone());
            }
            if !step.ackWritten {
                step.ackWritten = true;
                let segId = self.currentSegmentId(0);
                let text = step.stepVisibleText.trim().to_owned();
                step.stepVisibleText.clear();
                if text.is_empty() {
                    needPlaceholderAck = true;
                } else {
                    ackTextToWrite = Some((segId, text));
                }
            }
        }

        self.markCommitted();
        let seg0 = self.currentSegmentId(0);
        if let Some((segId, text)) = ackTextToWrite {
            self.persistAndBroadcastMsg(RoomMsgKind::MemberAck, segId, text, None, None);
            let mut st = self.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.runId
            {
                act.ackWritten = true;
            }
        } else if needPlaceholderAck {
            // 若模型未说话直接调工具 → 宿主立刻建带 `replyTo` 与实时工具动作的占位 `memberAck`（§4.4.2）。
            let toolName = toolVal
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("工具");
            let placeholder = format!("正在处理（调用 {toolName}）…");
            self.persistAndBroadcastMsg(RoomMsgKind::MemberAck, seg0.clone(), placeholder, None, None);
            let mut st = self.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.runId
            {
                act.ackWritten = true;
            }
        }

        {
            let mut st = self.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.runId
            {
                act.phase = MemberPhase::RunningTool;
                let toolId = toolVal.get("id").and_then(Value::as_str).unwrap_or("");
                if let Some(existing) = act
                    .activeTools
                    .iter_mut()
                    .find(|t| t.get("id").and_then(Value::as_str) == Some(toolId))
                {
                    mergeToolEvent(existing, toolVal);
                } else {
                    act.activeTools.push(toolVal.clone());
                }
            }
        }

        self.room.bus.publish(
            json!({
                "type": "memberTool",
                "memberFile": self.memberFile,
                "memberName": self.memberName,
                "runId": self.runId,
                "segmentId": seg0,
                "tool": toolVal,
            }),
            false,
        );
    }

    /// 按 `EventMapper` 事件的 `blockId` 前缀（`"{messageIndex}:{blockIndex}"`）精准检测模型步切换（#1）：
    /// 即使上一个工具步没有任何前置正文（因此 `EventMapper` 不会发出 `text { done: true }`），
    /// 只要新一步的 `messageIndex` 增长，立即推进 `stepIndex`、清空上一步草稿并重置 `stepHadToolCall`，
    /// 绝不会把上一步的 `stepHadToolCall` 泄漏到最终回复步从而清空最终正文。
    fn observeMessageBoundary(&self, event: &Value) {
        let Some(msgIdx) = event
            .get("blockId")
            .and_then(Value::as_str)
            .and_then(|id| id.split_once(':'))
            .and_then(|(m, _)| m.parse::<usize>().ok())
        else {
            return;
        };
        let transitioned = {
            let mut step = self.step.lock();
            match step.currentMessageIndex {
                None => {
                    step.currentMessageIndex = Some(msgIdx);
                    false
                }
                Some(prev) if prev == msgIdx => false,
                Some(prev) => {
                    let clearedChars = step.stepVisibleText.chars().count();
                    step.currentMessageIndex = Some(msgIdx);
                    step.stepIndex += 1;
                    step.stepVisibleText.clear();
                    step.stepHadToolCall = false;
                    step.thinkingFilter.reset();
                    tracing::debug!(
                        group = self.room.groupFile.as_str(),
                        member = self.memberFile.as_str(),
                        runId = self.runId.as_str(),
                        prevMsgIdx = prev,
                        nextMsgIdx = msgIdx,
                        newStepIndex = step.stepIndex,
                        clearedChars,
                        "群成员消息步边界切换"
                    );
                    true
                }
            }
        };
        if transitioned {
            let mut st = self.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.runId
            {
                act.stepDraftText.clear();
            }
        }
    }

    fn flushTextBlockDone(&self) {
        let mut step = self.step.lock();
        let tail = step.thinkingFilter.finish();
        if !tail.is_empty()
            && let GateOutput::Release(v) = step.gate.push(&tail)
        {
            step.stepVisibleText.push_str(&v);
        }
        match step.gate.finish() {
            GateOutput::MatchedNoReply if !step.ackWritten && !step.anyToolCalled => {
                step.skippedNoReply = true;
                step.stepVisibleText.clear();
            }
            GateOutput::Release(v) => {
                step.stepVisibleText.push_str(&v);
            }
            _ => {}
        }
    }

    fn finalizeAfterDriver(&self, runErr: Option<&str>, cancelled: bool) {
        let (
            ackWritten,
            alreadyTerminal,
            skippedNoReply,
            finalText,
            segmentId,
            toolsSnapshot,
            interruptedBy,
            mergedResend,
        ) = {
            let mut step = self.step.lock();
            let tail = step.thinkingFilter.finish();
            if !tail.is_empty()
                && let GateOutput::Release(v) = step.gate.push(&tail)
            {
                step.stepVisibleText.push_str(&v);
            }
            if !step.ackWritten && !step.anyToolCalled {
                match step.gate.finish() {
                    GateOutput::MatchedNoReply => {
                        step.skippedNoReply = true;
                        step.stepVisibleText.clear();
                    }
                    GateOutput::Release(v) => step.stepVisibleText.push_str(&v),
                    _ => {}
                }
            } else if let Some(rest) = step.gate.disable() {
                step.stepVisibleText.push_str(&rest);
            }
            let wasTerminal = step.terminalWritten;
            step.terminalWritten = true;
            let (interruptedBy, mergedResend) = {
                let st = self.room.state.lock();
                let act = st.members.get(&self.memberFile).and_then(|s| s.active.as_ref());
                (
                    act.and_then(|a| a.interruptedBy.clone()),
                    act.is_some_and(|a| a.mergedResend),
                )
            };
            let tools = (!step.activeTools.is_empty()).then(|| {
                step.activeTools
                    .iter()
                    .map(|t| json!({ "type": "tool", "tool": t }))
                    .collect()
            });
            (
                step.ackWritten,
                wasTerminal,
                step.skippedNoReply,
                step.stepVisibleText.trim().to_owned(),
                self.currentSegmentId(step.stepIndex),
                tools,
                interruptedBy,
                mergedResend,
            )
        };

        if alreadyTerminal {
            return;
        }

        tracing::debug!(
            group = self.room.groupFile.as_str(),
            member = self.memberFile.as_str(),
            runId = self.runId.as_str(),
            addressed = self.trigger.addressed,
            ackWritten,
            skippedNoReply,
            finalTextChars = finalText.chars().count(),
            hadVisibleReply = self.hadVisibleReply.load(Ordering::Acquire),
            cancelled,
            mergedResend,
            interrupted = interruptedBy.is_some(),
            hasErr = runErr.is_some(),
            err = runErr.unwrap_or(""),
            "群成员回合结算"
        );

        // 1. 未提交态 15s 合并掐断：静默丢弃本次旧请求，由新合并批次重跑，不写终态。
        if mergedResend && !ackWritten {
            self.room
                .state
                .lock()
                .refundCascade(&self.trigger.cascadeRootId, 1);
            return;
        }

        // 2. 明确匹配 `[NO_REPLY]`（且未落盘 `memberAck`、未报错、未取消）
        if skippedNoReply && runErr.is_none() && !cancelled {
            self.room.recordBroadcastSkip(&self.trigger, &self.memberFile);
            return;
        }

        // 3. 正常完成（绝不因正文为空滑落到 `MemberError`，#1）
        if runErr.is_none() && !cancelled {
            if !finalText.is_empty() {
                self.persistAndBroadcastMsg(
                    RoomMsgKind::MemberReply,
                    segmentId,
                    finalText,
                    toolsSnapshot,
                    None,
                );
                self.room.recordBroadcastReplied(
                    &self.trigger,
                    &self.memberFile,
                    self.lastSeenSeq.load(Ordering::SeqCst),
                );
                return;
            }
            if !ackWritten {
                // 模型未返回任何可见内容且未写 ack -> 视作静默跳过。
                self.room.recordBroadcastSkip(&self.trigger, &self.memberFile);
                return;
            }
            // 已写过 `memberAck`（例如已通过工具或 `replyInGroup` 完成）且正常结束但末步无额外文本：
            // 落盘干净终态 `MemberReply` 收口（避免重启后被 `danglingAckRuns` 误判为已中断，也绝不误报错误）。
            let closing = if self.midReplyCount.load(Ordering::SeqCst) > 0 {
                "已同步处理完毕。".to_owned()
            } else {
                "已完成。".to_owned()
            };
            self.persistAndBroadcastMsg(
                RoomMsgKind::MemberReply,
                segmentId,
                closing,
                toolsSnapshot,
                None,
            );
            self.room.recordBroadcastReplied(
                &self.trigger,
                &self.memberFile,
                self.lastSeenSeq.load(Ordering::SeqCst),
            );
            return;
        }

        // 4. 取消 / 被同伴打断
        if cancelled || interruptedBy.is_some() {
            if ackWritten || interruptedBy.is_some() {
                let text = match &interruptedBy {
                    Some(by) => format!("已被 {} 打断并重定向", by.name),
                    None => "已停止本次回复".into(),
                };
                self.persistAndBroadcastMsg(
                    RoomMsgKind::MemberAborted,
                    segmentId,
                    text,
                    toolsSnapshot,
                    interruptedBy,
                );
            }
            self.room.recordBroadcastFailed(&self.trigger, None);
            return;
        }

        // 5. 运行错误：已在群里露面或被 `@` 时直接报错；未 `@` 群发交给整批收尾，全员都没回复才写出第一个错误。
        let errText = runErr.unwrap_or("成员回复失败").to_owned();
        if ackWritten || self.trigger.addressed {
            self.persistAndBroadcastMsg(
                RoomMsgKind::MemberError,
                segmentId,
                errText,
                toolsSnapshot,
                None,
            );
            self.room.recordBroadcastFailed(&self.trigger, None);
        } else {
            self.room.recordBroadcastFailed(
                &self.trigger,
                Some(BroadcastFailure {
                    speaker: RoomSpeaker {
                        file: self.memberFile.clone(),
                        name: self.memberName.clone(),
                        storeId: Some(self.memberStoreId.clone()),
                    },
                    runId: self.runId.clone(),
                    message: errText,
                }),
            );
        }
    }
}

struct GroupProjection<'a> {
    files: &'a ScopedFiles,
    history: DriverHistory,
}

impl ProjectionHost for GroupProjection<'_> {
    fn files(&self) -> &ScopedFiles {
        self.files
    }

    fn appendCustom(&mut self, kind: &str, data: Value) -> Result<()> {
        self.history
            .append(json!({ "type": "custom", "customType": kind, "data": data }))?;
        Ok(())
    }

    fn snapshotImage(
        &mut self,
        id: &str,
        rel: &str,
        mime: &str,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        ensure!(!cancel.is_cancelled(), "已取消");
        crate::desktop::inputs::snapshotImage(self.files, id, rel, mime)
    }

    fn nextProgressNote(&mut self, _: usize, _: bool, _: i64) -> Result<Option<String>> {
        Ok(None)
    }
}

#[async_trait]
impl DriverHost for GroupMemberDriverHost {
    async fn emit(&self, event: Value) -> Result<()> {
        match event.get("type").and_then(Value::as_str) {
            Some("text") => {
                self.observeMessageBoundary(&event);
                if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                    self.handleVisibleTextDelta(delta);
                }
                if event.get("done") == Some(&Value::Bool(true)) {
                    self.flushTextBlockDone();
                }
            }
            Some("thinking") => {
                // 群聊流式剥离原生 `Event::Thinking`（§3.3），仍需同步推进消息边界避免上一步文本残留。
                self.observeMessageBoundary(&event);
            }
            Some("tool") => {
                self.observeMessageBoundary(&event);
                if let Some(toolVal) = event.get("tool") {
                    self.onToolEvent(toolVal);
                }
            }
            Some("error") => {
                if let Some(msg) = event
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    *self.mappedError.lock() = Some(msg.to_owned());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn projection(
        &self,
        history: DriverHistory,
    ) -> Result<(ProjectionOptions, Box<dyn ProjectionHost + Send + '_>)> {
        Ok((
            ProjectionOptions {
                vision: self.vision,
                prune: true,
                progress: false,
                nowMs: chrono::Utc::now().timestamp_millis(),
            },
            Box::new(GroupProjection {
                files: &self.files,
                history,
            }),
        ))
    }

    async fn beforeToolStart(&self, _toolName: &str, _toolCallId: &str) {
        self.markCommitted();
        let mut step = self.step.lock();
        step.stepHadToolCall = true;
        step.anyToolCalled = true;
        if let Some(flushed) = step.gate.disable() {
            step.stepVisibleText.push_str(&flushed);
        }
    }

    /// 工具边界实时增量注入（§4.3.1）：拉取 `(lastSeenSeq + 1 ..= latestSeq)` 过滤 `ownEntryIds`，
    /// 连同变动后的 `<group_members>` 一起经 `codaGroupLiveUpdate` 写入 `TurnInput`。
    async fn afterToolExecuted(&self, _toolName: &str) {
        let Some(steering) = self.steering.get() else {
            return;
        };
        let prevSeen = self.lastSeenSeq.load(Ordering::SeqCst);
        let Ok((latestSeq, entries)) = self.room.writer.readSince(prevSeen) else {
            return;
        };
        let ownIds = self.ownEntryIds.lock().clone();
        let mut lines = Vec::new();
        let mut ownerWords = Vec::new();
        let mut sawTainted = false;

        for entry in entries {
            if ownIds.contains(&entry.id) {
                continue;
            }
            match &entry.body {
                RoomEntryBody::Owner { content, meta } => {
                    if let Some(timer) = &meta.timer {
                        // 群聊例行任务不是主人实时发言，绝不混入 `ownerWords`（#13a）。
                        lines.push(format!(
                            "[#{} 例行任务「{}」]: {}",
                            entry.seq,
                            timer.title,
                            content.trim()
                        ));
                    } else {
                        lines.push(format!("[#{} 主人]: {}", entry.seq, content.trim()));
                        if !content.trim().is_empty() {
                            ownerWords.push(content.trim().to_owned());
                        }
                    }
                }
                RoomEntryBody::Member(msg) => {
                    if msg.tainted {
                        sawTainted = true;
                    }
                    let label = match msg.kind {
                        RoomMsgKind::MemberAck => format!("{}（处理中）", msg.speaker.name),
                        RoomMsgKind::MemberMidReply => {
                            format!("{}（中途回复 #{}）", msg.speaker.name, msg.replyTo.seq)
                        }
                        RoomMsgKind::MemberReply => {
                            format!("{}（已回复 #{}）", msg.speaker.name, msg.replyTo.seq)
                        }
                        RoomMsgKind::MemberInterrupt => {
                            format!("{}（打断通知）", msg.speaker.name)
                        }
                        RoomMsgKind::MemberError | RoomMsgKind::MemberAborted => continue,
                    };
                    lines.push(format!("[#{} {}]: {}", entry.seq, label, msg.content.trim()));
                }
            }
        }

        // 检查名表是否变化，若有变化一并下发新的 `<group_members>`（§4.3 / §4.7.5）。
        let rosterUpdate = {
            let st = self.room.state.lock();
            let prevVer = self.lastRosterVersion.load(Ordering::SeqCst);
            if st.rosterVersion > prevVer {
                self.lastRosterVersion
                    .store(st.rosterVersion, Ordering::SeqCst);
                Some(formatGroupMembersBlock(&st.roster, &self.memberFile))
            } else {
                None
            }
        };

        self.lastSeenSeq.fetch_max(latestSeq, Ordering::SeqCst);

        if lines.is_empty() && rosterUpdate.is_none() {
            return;
        }
        if sawTainted
            && let Some(approval) = self.approval.get()
        {
            approval.markTainted();
        }

        let mut parts = Vec::new();
        if !lines.is_empty() {
            parts.push(format!(
                "<group_live_updates>\n{}\n</group_live_updates>",
                lines.join("\n")
            ));
        }
        if let Some(block) = rosterUpdate {
            parts.push(block);
        }
        let payloadText = parts.join("\n\n");
        let joinedOwner = (!ownerWords.is_empty()).then(|| ownerWords.join("\n"));
        let _ = steering
            .groupLiveUpdate(
                payloadText,
                json!({ "latestSeq": latestSeq }),
                joinedOwner.as_deref(),
            )
            .await;
    }
}

fn groupTurnErrorMessage(err: anyhow::Error, mappedError: Option<String>) -> String {
    let te = crate::desktop::turnError(err);
    if te.code.as_deref() == Some("REQUEST_LIMIT") {
        return format!(
            "本轮已连续请求模型 {maxGroupTurnRequests} 次仍未做完，先停在这里；发送新消息可接着做"
        );
    }
    if te.code.as_deref().is_some_and(|c| {
        matches!(
            c,
            "COMPACTION_MODEL"
                | "COMPACTION_SUMMARY"
                | "COMPACTION_PREFLIGHT"
                | "C3_INVALID_JSON"
                | "C3_INVALID_CONTENT"
                | "C3_INVALID_IDENTIFIER"
                | "UNSUPPORTED_HOST_PROJECTION"
                | "UNSUPPORTED_IMAGE_REFERENCE"
        )
    }) && let Some(msg) = mappedError
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return msg.to_owned();
    }
    if !te.message.trim().is_empty() {
        return te.message;
    }
    mappedError
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "成员回复失败".to_owned())
}

fn preDriverErrorMessage(err: anyhow::Error) -> String {
    let isTyped = err.downcast_ref::<crate::turn::TurnError>().is_some()
        || err.downcast_ref::<crate::driver::KernelFailure>().is_some()
        || err.downcast_ref::<crate::driver::ToolStopped>().is_some()
        || err.downcast_ref::<coda_kernel::KernelError>().is_some()
        || err
            .downcast_ref::<coda_core::storage::StorageError>()
            .is_some()
        || err.downcast_ref::<coda_core::model::ModelError>().is_some()
        || err
            .downcast_ref::<coda_core::desktopAccount::DesktopAccountError>()
            .is_some()
        || err
            .downcast_ref::<coda_core::offlineProviders::OfflineProviderError>()
            .is_some()
        || coda_kernel::transport::transportFailureKind(&err).is_some()
        || coda_kernel::transport::proxyFailureStatus(&err).is_some();
    if isTyped {
        return groupTurnErrorMessage(err, None);
    }
    let raw = err.to_string();
    if !raw.trim().is_empty() && !raw.is_ascii() {
        raw
    } else {
        groupTurnErrorMessage(err, None)
    }
}

/// 单个成员单次触发回合的完整执行流程。
async fn runOneMemberTurn(room: Arc<GroupRoom>, memberFile: String, trigger: QueuedTrigger) {
    let runId = Uuid::new_v4().to_string();
    let cancel = room.shutdown.child_token();
    let settled = CancellationToken::new();

    let (memberName, memberStoreId, rosterSnapshot, rosterVersion, prevTurnLastSeenSeq) = {
        let st = room.state.lock();
        let Some(member) = st.roster.iter().find(|m| m.file == memberFile).cloned() else {
            // 成员已被移出群聊：静默丢弃并同步更新广播统计与配额（Low #3）。
            drop(st);
            room.recordBroadcastSkip(&trigger, &memberFile);
            return;
        };
        let prevSeen = st
            .members
            .get(&memberFile)
            .map_or(0, |s| s.prevTurnLastSeenSeq);
        (
            member.name,
            member.storeId,
            st.roster.clone(),
            st.rosterVersion,
            prevSeen,
        )
    };

    // 登记活动运行态（在获取 ActivityRegistry 之前登记，以便 stop/interrupt/15s 合并可见）。
    {
        let mut st = room.state.lock();
        let slot = st.members.entry(memberFile.clone()).or_default();
        slot.active = Some(ActiveMemberRun {
            runId: runId.clone(),
            segmentId: format!("{runId}:0"),
            trigger: trigger.clone(),
            committed: false,
            ackWritten: false,
            phase: MemberPhase::Thinking,
            streamText: String::new(),
            stepDraftText: String::new(),
            activeTools: Vec::new(),
            cancel: cancel.clone(),
            interruptedBy: None,
            mergedResend: false,
            settled: settled.clone(),
        });
    }

    let browserOwnerSessionId = room.memberSessionId(&memberFile, &runId);
    let mut cleanup = MemberRunCleanup {
        room: room.clone(),
        memberFile: memberFile.clone(),
        speaker: RoomSpeaker {
            file: memberFile.clone(),
            name: memberName.clone(),
            storeId: Some(memberStoreId.clone()),
        },
        trigger: trigger.clone(),
        runId: runId.clone(),
        browserOwnerSessionId: browserOwnerSessionId.clone(),
        workspaceId: room.botsHome.to_string_lossy().into_owned(),
        settled: settled.clone(),
        outcomeRecorded: false,
    };

    // 通过通用 `ActivityRegistry` 协调成员级轻互斥（D7）。
    let holder = ActivityHolder {
        kind: ActivityKind::GroupRoom {
            groupFile: room.groupFile.clone(),
        },
        ownerId: runId.clone(),
        label: Some(room.groupDisplayName()),
    };
    let _activityLease = match room
        .host
        .activity()
        .acquireOrWait(memberFile.clone(), holder, &cancel)
        .await
    {
        Ok(lease) => lease,
        Err(_) => {
            let mergedResend = room
                .state
                .lock()
                .members
                .get(&memberFile)
                .and_then(|s| s.active.as_ref())
                .is_some_and(|a| a.mergedResend);
            if mergedResend {
                room.state.lock().refundCascade(&trigger.cascadeRootId, 1);
            } else {
                room.recordBroadcastFailed(&trigger, None);
            }
            cleanup.outcomeRecorded = true;
            return;
        }
    };

    room.broadcastMemberStates();

    // 组装成员上下文、模型与驱动并执行。
    let runOutcome = executeMemberDriver(
        room.clone(),
        &memberFile,
        &memberName,
        &memberStoreId,
        &runId,
        &browserOwnerSessionId,
        &trigger,
        &rosterSnapshot,
        rosterVersion,
        prevTurnLastSeenSeq,
        cancel.clone(),
    )
    .await;

    cleanup.outcomeRecorded = true;
    if let Err(err) = runOutcome {
        let mergedResend = room
            .state
            .lock()
            .members
            .get(&memberFile)
            .and_then(|s| s.active.as_ref())
            .is_some_and(|a| a.mergedResend);
        if mergedResend {
            room.state.lock().refundCascade(&trigger.cascadeRootId, 1);
            return;
        }
        let speaker = RoomSpeaker {
            file: memberFile.clone(),
            name: memberName,
            storeId: Some(memberStoreId),
        };
        let message = preDriverErrorMessage(err);
        tracing::warn!(
            group = room.groupFile.as_str(),
            member = memberFile.as_str(),
            runId = runId.as_str(),
            addressed = trigger.addressed,
            cancelled = cancel.is_cancelled(),
            error = message.as_str(),
            "群成员回合前置执行失败"
        );
        if cancel.is_cancelled() {
            room.recordBroadcastFailed(&trigger, None);
        } else if trigger.addressed {
            room.writeMemberError(&trigger, speaker, &runId, message);
            room.recordBroadcastFailed(&trigger, None);
        } else {
            room.recordBroadcastFailed(
                &trigger,
                Some(BroadcastFailure {
                    speaker,
                    runId: runId.clone(),
                    message,
                }),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn executeMemberDriver(
    room: Arc<GroupRoom>,
    memberFile: &str,
    memberName: &str,
    memberStoreId: &str,
    runId: &str,
    memberSessionId: &str,
    trigger: &QueuedTrigger,
    roster: &[super::mention::RosterMember],
    rosterVersion: u64,
    prevTurnLastSeenSeq: u64,
    cancel: CancellationToken,
) -> Result<()> {
    let host = &room.host;
    let botsHome = &room.botsHome;

    // 1. 按根触发的权限来源解析 RequestContext 与 BotChannel::GroupRoom（§4.6）；级联触发原样继承根触发，不在此提权。
    let authority = &trigger.authority;
    let (origin, localClient, hasQuestion) = (
        authority.origin.clone(),
        authority.localClient,
        authority.hasQuestion,
    );
    let device = if authority.restricted {
        Device::Paired
    } else {
        match origin {
            RequestSource::Local => Device::Local,
            RequestSource::Relay(_) => Device::AccountRelay,
            RequestSource::Paired(_) => Device::Paired,
        }
    };

    let ctx = RequestContext::withSource(
        origin.clone(),
        localClient,
        None,
        Arc::new(crate::desktop::Language),
    );

    // 2. 读取成员自己的卡片配置（模型、思考强度、上下文/输出上限、人设、工作区、插件绑定、记忆，G-4）。
    let (memberModelId, memberThinking, memberCtxWindow, memberMaxOutput) =
        readMemberModelConfig(host, memberFile).await?;
    let (boundModel, modelFallback) =
        bindMemberModelWithRelayFallback(host, &ctx, &memberModelId, &cancel).await?;
    let modelDesc = boundModel.description();

    // 3. 构造 `BotChannel::GroupRoom` Profile。
    let conf = host.settings()?;
    let memoryEnabled = crate::memory::parseSettingsConfig(&conf).enabled;
    let workbench = host.workbench()?;
    let science = host.science()?;
    let meta = host.readBotMeta(memberFile)?;
    let seat = if meta["isDefault"] == true {
        BotSeat::Default
    } else {
        BotSeat::Solo
    };
    let profile = Profile::new(
        if host.isMobile() {
            Platform::Phone
        } else {
            Platform::Desktop
        },
        ProfileEntry::Bot {
            channel: BotChannel::GroupRoom {
                device,
                localClient,
                hasQuestion,
            },
            seat,
        },
        workbench,
        memoryEnabled,
    )
    .withScience(science);

    // 4. 成员独立工作区（专属 `cd-<uuid>` 或绑定外部文件夹，G-4）。
    let boundWorkspace = if profile.ownerContext() {
        meta["workspace"]
            .as_str()
            .and_then(|d| host.resolveWorkspace(&ctx, d).ok())
    } else {
        None
    };
    let workDir = boundWorkspace
        .clone()
        .unwrap_or_else(|| botsHome.join(memberStoreId));
    let _ = std::fs::create_dir_all(&workDir);
    let fileGrant = FileGrant {
        workspace: botsHome.clone(),
        clientId: host.workspaceClient(botsHome, &ctx).into(),
        botStoreId: Some(memberStoreId.to_owned()),
        boundWorkspace: boundWorkspace.clone(),
        globalSkills: Some(host.dataDir().join("skills")),
        userHome: host.userHomeDir(),
        restricted: profile.restricted(),
    };
    let botsLease = Leases::open(botsHome, host.workspaceClient(botsHome, &ctx))?;
    botsLease.claim()?;
    let files = botsLease.scope("")?;

    // 5. 共享策略池（Stage 0 无状态预热池）+ 记忆作用域（`owner` + `self` + `room`），放入 `spawn_blocking` 避免阻塞异步线程（#14a）。
    let profileForPolicy = profile.clone();
    let (policy, memAccessOpt) = tokio::task::spawn_blocking(move || -> Result<_> {
        let policy = BotPolicy::shared()?;
        let access = if profileForPolicy.ownerMemory() {
            profileForPolicy.botMemoryAccess(&policy, Cancellation::new())?
        } else {
            None
        };
        Ok((policy, access))
    })
    .await
    .context("初始化策略池失败")??;
    let groupName = room.groupDisplayName();
    let roomsList = vec![(room.groupFile.as_str(), groupName.as_str())];
    let memoryCtx = memAccessOpt.map(|acc| {
        let convert = |scopes: Vec<crate::policy::MemoryScope>| {
            scopes
                .into_iter()
                .map(|s| match s {
                    crate::policy::MemoryScope::Owner => crate::memory::MemoryScope::Owner,
                    crate::policy::MemoryScope::SelfMemory => crate::memory::MemoryScope::Agent,
                    crate::policy::MemoryScope::Room => crate::memory::MemoryScope::Room,
                })
                .collect::<Vec<_>>()
        };
        MemoryContext::forBot(
            crate::memory::BotMemoryBinding {
                botFile: memberFile,
                botName: memberName,
                speaker: "主人",
                isGroup: false,
                rooms: &roomsList,
                externalConnector: false,
                allowPinned: profile.ownerMemory(),
            },
            &convert(acc.read),
            &convert(acc.write),
        )
        .withBotHome(botsHome, memberFile, memberName, false)
    });

    // 6. 读取共享 `owner` + `room` 置顶记忆快照 + 成员 `self` 置顶记忆（受限/禁记忆回合绝不加载，#13b）。
    let pinned = if profile.ownerMemory() {
        let pinnedSelf = host
            .memoryStore()
            .pinnedMemories(&format!("agent:{memberFile}"))
            .unwrap_or_default();
        let pinnedRoom = host
            .memoryStore()
            .pinnedMemories(&format!("room:{}", room.groupFile))
            .unwrap_or_default();
        (!pinnedSelf.is_empty() || !pinnedRoom.is_empty()).then_some(PinnedMemory {
            selfItems: pinnedSelf,
            room: pinnedRoom,
        })
    } else {
        None
    };

    // 7. 构造群成员系统提示词与 `<group_members>` 运行时上下文（§4.7）。
    let groupPeers = buildGroupPeerEntries(roster, memberFile);
    let preemptedNotice = trigger.preemptedBy.as_ref().map(|info| {
        format!(
            "注意：这条排队消息早于成员「{}」在第 #{} 条发起的打断（原因：{}）。请先核对最新群聊进展；若该前提已过时或被推翻，直接简短表态或输出 [NO_REPLY]，绝不按过期前提继续干活。",
            info.byName, info.interruptSeq, info.reason
        )
    });
    let pluginsBinding: Option<BotPlugins> = meta
        .get("plugins")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok());
    // 默认 Coda 未设自定义人设时回退到角色原始设计人设 `cards["persona"]`（#13c）。
    let memberPersona = meta["persona"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| (meta["isDefault"] == true).then(|| host.defaultCodaPersona()).flatten());
    let identity = BotIdentity {
        name: memberName.to_owned(),
        storeId: Some(memberStoreId.to_owned()),
        workspace: boundWorkspace
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| meta["workspace"].as_str().map(str::to_owned)),
        workspaceMissing: Some(meta["workspace"].is_string() && boundWorkspace.is_none()),
        members: None,
        isDefault: meta["isDefault"].as_bool(),
        room: Some(groupName),
        roomMembers: None,
        groupRoomMode: Some(true),
        groupAddressed: Some(trigger.addressed),
        groupPeers: Some(groupPeers),
        groupPreemptedNotice: preemptedNotice,
        preset: meta
            .get("preset")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok()),
        persona: memberPersona,
        plugins: pluginsBinding,
    };
    let (systemPrompt, runtimeContext) = host
        .prompt(
            botsHome,
            &profile,
            Some(identity),
            pinned,
            None,
            &policy,
            true,
        )
        .await?;

    // 8. 构建纯内存历史 `History::newMemory` 并投影锚定窗口（20–30 条 + 滚动群纪要，§4.3.2，放进 `spawn_blocking`）。
    let roomForWindow = room.clone();
    let (latestSeq, summaryOpt, windowEntries) = tokio::task::spawn_blocking(move || {
        roomForWindow.writer.anchoredWindow()
    })
    .await
    .context("读取群聊上下文窗口失败")??;
    let botsHomeStr = botsHome.to_str().context("Bot 目录路径无效")?;
    let memHistory = History::newMemory(botsHomeStr, None)
        .map_err(|e| anyhow!("无法创建群成员内存历史：{}", e.0))?;

    let transcriptText = renderAnchoredTranscript(
        summaryOpt.as_ref().map(|s| s.summary.as_str()),
        &windowEntries,
        modelDesc.vision,
    );
    // 开局带进来的群聊记录里只要有带污点的同伴发言，本回合就按带污点开局（与工具边界实时注入的判断一致）。
    let startTainted = trigger.tainted || windowEntries.iter().any(|e| e.isTainted());

    // 9. 配置 180s 短超时 `QuestionChannel`（Owner.directory = ~/.coda，点取消只影响本成员本次提问，D12）。
    let cardSink = Arc::new(GroupCardSink {
        room: room.clone(),
        memberFile: memberFile.to_owned(),
        memberName: memberName.to_owned(),
        runId: runId.to_owned(),
        replyTo: trigger.replyTo.clone(),
        origin: origin.clone(),
    });
    let questionChannel = hasQuestion.then(|| {
        Arc::new(
            QuestionChannel::new(
                host.interactions().clone(),
                Owner {
                    directory: botsHome.clone(),
                    sessionId: memberSessionId.to_owned(),
                    runId: runId.to_owned(),
                },
                origin.clone(),
                cardSink,
                // 提问通道关闭（`q.close()`）只取消子令牌 `released`，绝不能反向取消成员回合自身的 `cancel`。
                cancel.child_token(),
                cancel.clone(),
            )
            .withTimeout(Some(askUserGroupTimeout))
            .withCancelRunOnCardCancel(false),
        )
    });
    let pages = Arc::new(PageInteractions {
        question: questionChannel.clone(),
        ..Default::default()
    });

    // 10. 装配本回合原生工具目录（含成员自身插件/技能绑定 + `replyInGroup` + `interruptGroupMember` + 共享房间 `LocalFingerprints`）。
    let ownEntryIds = Arc::new(Mutex::new(HashSet::new()));
    let toolCtx = Arc::new(GroupRoomToolContext {
        room: room.clone(),
        memberFile: memberFile.to_owned(),
        memberName: memberName.to_owned(),
        memberStoreId: memberStoreId.to_owned(),
        runId: runId.to_owned(),
        trigger: trigger.clone(),
        ownEntryIds: ownEntryIds.clone(),
        midReplyCount: Arc::new(AtomicUsize::new(0)),
        approval: OnceLock::new(),
    });
    let groupToolExec: Arc<dyn crate::driver::ApprovedExecutor> =
        Arc::new(GroupRoomToolExecutor { ctx: toolCtx.clone() });
    let extraHostTools = vec![
        (replyInGroupDescriptor(), groupToolExec.clone()),
        (interruptGroupMemberDescriptor(), groupToolExec),
    ];

    let target = RunTarget {
        sessionId: memberSessionId.to_owned(),
        runId: runId.to_owned(),
    };
    let resolveDirectory = {
        let host = host.clone();
        let ctx = ctx.clone();
        Arc::new(move |dir: &str| host.resolveWorkspace(&ctx, dir).map_err(|e| e.message))
            as Arc<dyn Fn(&str) -> Result<PathBuf, String> + Send + Sync>
    };
    let checkWorkbench = {
        let host = host.clone();
        Arc::new(move || host.workbench())
            as Arc<dyn Fn() -> Result<crate::profile::Workbench> + Send + Sync>
    };
    let checkScience = {
        let host = host.clone();
        Arc::new(move || host.science())
            as Arc<dyn Fn() -> Result<crate::profile::ScienceState> + Send + Sync>
    };
    let accountScope = if host.plugins().is_some() {
        crate::plugins::currentAccountScope(host.account().map(Arc::as_ref)).await
    } else {
        None
    };

    let openedCatalog = catalog::open(
        catalog::CatalogInput {
            data: host.dataDir().to_path_buf(),
            bots: botsHome.clone(),
            file: Some(memberFile.to_owned()),
            bundleTools: host.bundleTools().cloned(),
            protectedRoots: host.protectedRoots().to_vec(),
            openDocuments: host.openDocuments(),
            profile: profile.clone(),
            target: target.clone(),
            fileGrant,
            memory: memoryCtx.map(|m| (host.memoryStore().clone(), m)),
            model: boundModel.clone(),
            policy: policy.clone(),
            pages,
            canvas: None,
            connectionId: None,
            ownerWords: trigger.ownerWords.clone(),
            loadedGroups: Vec::new(),
            delegation: None,
            allowedTools: None,
            collab: Some(json!({ "file": memberFile, "depth": trigger.cascadeDepth })),
            mcp: host.mcpClients().cloned(),
            plugins: host.plugins().cloned(),
            pageControl: host.pageControl().cloned(),
            resolveDirectory: Some(resolveDirectory),
            checkWorkbench: Some(checkWorkbench),
            checkScience: Some(checkScience),
            pinnedWorkPage: None,
            accountScope,
            host: Some(host.clone()),
            source: origin.clone(),
            lease: None,
            // ACT: 群成员回合暂不接入权限连接器长期授权（群里没有提问通道，需要授权的操作一律拒绝）；以后按触发来源装配 GrantSource。
            standing: None,
            initialGuard: InitialTurnGuard::withSharedFingerprints(
                startTainted,
                room.sharedFingerprints.clone(),
            ),
            goal: None,
            services: None,
            extraHostTools,
        },
        &cancel,
    )
    .await?;

    let _ = toolCtx.approval.set(openedCatalog.approval.clone());

    // 11. 构造 `GroupMemberDriverHost` 与 `NoReplyGate` 跳过条件（§4.4.1 / #12：监控型定时任务显式 `@` 也允许 `[NO_REPLY]`）。
    let canSkip = !trigger.addressed
        || trigger.preempted
        || trigger.replyTo.seq <= prevTurnLastSeenSeq
        || matches!(trigger.source, TriggerSource::Timer { monitor: true, .. });
    let driverHost = Arc::new(GroupMemberDriverHost {
        room: room.clone(),
        memberFile: memberFile.to_owned(),
        memberName: memberName.to_owned(),
        memberStoreId: memberStoreId.to_owned(),
        runId: runId.to_owned(),
        trigger: trigger.clone(),
        files: files.clone(),
        vision: modelDesc.vision,
        modelFallback,
        ownEntryIds,
        midReplyCount: toolCtx.midReplyCount.clone(),
        lastSeenSeq: AtomicU64::new(latestSeq),
        lastRosterVersion: AtomicU64::new(rosterVersion),
        step: Mutex::new(StepState {
            stepIndex: 0,
            currentMessageIndex: None,
            thinkingFilter: ThinkingStreamFilter::new(),
            gate: NoReplyGate::new(canSkip),
            stepVisibleText: String::new(),
            streamStarted: false,
            stepHadToolCall: false,
            anyToolCalled: false,
            ackWritten: false,
            terminalWritten: false,
            skippedNoReply: false,
            activeTools: Vec::new(),
        }),
        steering: OnceLock::new(),
        approval: OnceLock::new(),
        hadVisibleReply: AtomicBool::new(false),
        mappedError: Mutex::new(None),
    });
    let _ = driverHost.approval.set(openedCatalog.approval.clone());

    let driver = Driver::open(
        memHistory,
        boundModel.clone(),
        DriverConfig {
            approval: openedCatalog.approval.clone(),
            runId: runId.to_owned(),
            target: EventTarget::Bot,
            maxRequests: NonZeroU16::new(maxGroupTurnRequests).unwrap(),
            autoCompact: false,
        },
        openedCatalog.tools.clone(),
        driverHost.clone(),
        cancel.clone(),
    )?;
    let handles = driver.handles();
    openedCatalog.attach(handles.clone())?;
    let _ = driverHost.steering.set(handles.steering);

    // 12. 拼装本轮发给模型的用户输入（含锚定群聊上下文 + 当前触发提示 + 运行时 `<system-reminder>`）。
    let runtimeReminder = if runtimeContext.is_empty() {
        String::new()
    } else {
        format!(
            "<system-reminder>\n{}\n</system-reminder>\n\n",
            runtimeContext.join("\n\n")
        )
    };
    let triggerHeader = match &trigger.source {
        TriggerSource::Owner { .. } => {
            if trigger.addressed {
                format!(
                    "主人刚刚在群里 @ 了你（消息 #{}）：\n{}",
                    trigger.replyTo.seq, trigger.prompt
                )
            } else {
                format!(
                    "主人在群里发了消息（#{}，未显式 @ 任何人，请按你的职责严格自决，非职责范围输出 [NO_REPLY]）：\n{}",
                    trigger.replyTo.seq, trigger.prompt
                )
            }
        }
        TriggerSource::MemberMention { fromName, .. } => {
            format!(
                "群成员「{}」在消息 #{} 中 @ 了你：\n{}",
                fromName, trigger.replyTo.seq, trigger.prompt
            )
        }
        TriggerSource::Timer { title, monitor, .. } => {
            if *monitor {
                format!(
                    "群聊监控例行任务「{}」触发（#{}，仅在有新变化时汇报，无变化请输出 [NO_REPLY]）：\n{}",
                    title, trigger.replyTo.seq, trigger.prompt
                )
            } else {
                format!(
                    "群聊例行任务「{}」触发（#{}）：\n{}",
                    title, trigger.replyTo.seq, trigger.prompt
                )
            }
        }
        TriggerSource::MemberInterrupt { .. } | TriggerSource::TaskCallback { .. } => {
            trigger.prompt.clone()
        }
    };
    // 12.5 将主人消息附带的多模态媒体/文件附件透传进 `RunOptions.content`（#8）。
    let mut attachmentNotes: Vec<String> = Vec::new();
    let mut mediaBlocks: Vec<Value> = Vec::new();
    if let TriggerSource::Owner { attachments, .. } = &trigger.source
        && !attachments.is_empty()
    {
        for a in attachments {
            let Some(rawPath) = a.get("path").and_then(Value::as_str) else {
                continue;
            };
            let normPath = rawPath
                .split(['/', '\\'])
                .filter(|p| !p.is_empty() && *p != ".")
                .collect::<Vec<_>>()
                .join("/");
            let Ok(stat) = files.stat(&normPath) else {
                continue;
            };
            if stat.kind != FileKind::File || !(1..=100 * 1024 * 1024).contains(&stat.size) {
                continue;
            }
            let name = a
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&normPath);
            if let Some(kind) = crate::context::projection::mediaAttachmentKind(a) {
                if kind == "image" && !modelDesc.vision {
                    attachmentNotes.push(format!("- [图片附件] {name}（路径：{normPath}，当前模型不支持视觉识别）"));
                } else {
                    mediaBlocks.push(json!({
                        "type": kind,
                        "path": normPath,
                        "mimeType": a["mimeType"],
                        "bytes": stat.size,
                        "name": name,
                    }));
                }
            } else {
                attachmentNotes.push(format!("- [文件附件] {name}（路径：{normPath}）"));
            }
        }
    }
    let attachmentBlock = if attachmentNotes.is_empty() {
        String::new()
    } else {
        format!("\n\n附带文件：\n{}", attachmentNotes.join("\n"))
    };
    let fullUserPrompt = format!(
        "{runtimeReminder}{transcriptText}\n\n---\n{triggerHeader}{attachmentBlock}"
    );
    let mut runContent = vec![json!({ "type": "text", "text": fullUserPrompt })];
    runContent.extend(mediaBlocks);

    let mut modelOption = json!({ "modelId": modelDesc.modelId });
    if let Some((prov, mid)) = modelDesc
        .modelId
        .strip_prefix("custom:")
        .and_then(|s| s.split_once(':'))
    {
        modelOption = json!({ "modelId": mid, "customProviderId": prov });
    }
    let thinkingStr = memberThinking
        .as_deref()
        .or(defaultThinkingFallback)
        .map(|v| match v.trim() {
            "ultra" => "xhigh",
            "none" => "off",
            other => other,
        })
        .filter(|v| v.parse::<coda_contracts::RunOptionsThinkingLevel>().is_ok());
    let runOptions: RunOptions = serde_json::from_value(json!({
        "runId": runId,
        "model": modelOption,
        "systemPrompt": systemPrompt,
        "content": runContent,
        "thinkingLevel": thinkingStr,
        "contextWindow": memberCtxWindow.filter(|&n| n > 0),
        "maxOutputTokens": memberMaxOutput.filter(|&n| n > 0),
    }))?;

    tracing::debug!(
        group = room.groupFile.as_str(),
        member = memberFile,
        runId,
        addressed = trigger.addressed,
        canSkip,
        modelId = modelDesc.modelId.as_str(),
        "群成员开始执行模型回合"
    );
    let runResult = driver.run(runOptions).await;
    if let Some(q) = &questionChannel {
        q.close();
    }
    let _ = driver.finish().await;

    match runResult {
        Ok(()) => {
            driverHost.finalizeAfterDriver(None, cancel.is_cancelled());
        }
        Err(err) => {
            let mapped = driverHost.mappedError.lock().take();
            let errText = groupTurnErrorMessage(err, mapped);
            driverHost.finalizeAfterDriver(Some(&errText), cancel.is_cancelled());
        }
    }

    Ok(())
}

/// 成员模型配置：`(modelId, 思考强度, 上下文窗口, 输出上限)`。
type MemberModelConfig = (String, Option<String>, Option<u64>, Option<u64>);

/// 读取成员主会话记录的自身模型、思考强度、上下文与输出上限（G-4），若未选过则回退设置默认模型。
async fn readMemberModelConfig(
    host: &crate::desktop::DesktopHost,
    memberFile: &str,
) -> Result<MemberModelConfig> {
    let botsHome = host.botsDir().to_path_buf();
    let sessionClient = host.sessionClient().to_owned();
    let file = memberFile.to_owned();
    let parsed = tokio::task::spawn_blocking(
        move || -> Result<Option<MemberModelConfig>> {
            let dirStr = botsHome.to_str().context("Bot 目录路径无效")?;
            let dir = HistoryDirectory::open(dirStr, ".agent/sessions", &sessionClient)
                .map_err(|e| anyhow!("无法打开成员主会话目录：{}", e.0))?;
            if let Ok(view) = dir.read(&file)
                && let Ok((Some(modelId), thinking)) = view.work.lastSelection(view.work.lastLeaf())
                && !modelId.trim().is_empty()
            {
                let branch = view.work.branch(view.work.lastLeaf()).unwrap_or_default();
                let reasoning = branch
                    .iter()
                    .rev()
                    .find(|r| r["customType"] == "codaReasoning")
                    .map(|r| &r["data"]);
                return Ok(Some((
                    modelId,
                    thinking.or_else(|| {
                        reasoning
                            .and_then(|d| d.get("thinkingLevel"))
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    }),
                    reasoning
                        .and_then(|d| d.get("contextWindow"))
                        .and_then(Value::as_u64),
                    reasoning
                        .and_then(|d| d.get("maxOutputTokens"))
                        .and_then(Value::as_u64),
                )));
            }
            Ok(None)
        },
    )
    .await
    .context("读取成员模型配置失败")??;
    if let Some(cfg) = parsed {
        return Ok(cfg);
    }
    let fallback = host.defaultBotModelId().await?;
    Ok((fallback, None, None, None))
}

/// 绑定成员模型；若处于同账号接力模式且成员绑了本机离线自定义模型（`custom:*`），
/// 临时回退该账号默认在线模型并返回温和提示角标（D6）。
async fn bindMemberModelWithRelayFallback(
    host: &crate::desktop::DesktopHost,
    ctx: &RequestContext,
    configuredModelId: &str,
    cancel: &CancellationToken,
) -> Result<(Arc<BoundModel>, Option<RoomModelFallback>)> {
    if matches!(ctx.source, RequestSource::Relay(_)) && configuredModelId.starts_with("custom:") {
        let onlineFallback = host.defaultOnlineAccountModelId().await?;
        let bound = host
            .bindModelWithAccess(ctx, host.botsDir(), &onlineFallback, None, false, cancel)
            .await?;
        let info = RoomModelFallback {
            configuredModelId: configuredModelId.to_owned(),
            effectiveModelId: onlineFallback,
            reason: "接力模式下不可调用本机自定义模型，本次已临时使用账号默认在线模型".into(),
        };
        return Ok((bound, Some(info)));
    }
    match host
        .bindModelWithAccess(ctx, host.botsDir(), configuredModelId, None, false, cancel)
        .await
    {
        Ok(bound) => Ok((bound, None)),
        Err(firstErr) => {
            // 若成员记录的模型已下线，尝试回退默认可用模型并在角标说明。
            if let Ok(defaultModel) = host.defaultBotModelId().await
                && defaultModel != configuredModelId
                && let Ok(bound) = host
                    .bindModelWithAccess(ctx, host.botsDir(), &defaultModel, None, false, cancel)
                    .await
            {
                let info = RoomModelFallback {
                    configuredModelId: configuredModelId.to_owned(),
                    effectiveModelId: defaultModel,
                    reason: format!("原配置模型暂不可用（{firstErr}），已临时回退默认模型"),
                };
                return Ok((bound, Some(info)));
            }
            Err(firstErr)
        }
    }
}

fn renderAnchoredTranscript(
    summary: Option<&str>,
    entries: &[super::writer::RoomEntry],
    supportsVision: bool,
) -> String {
    let mut sections = Vec::new();
    if let Some(s) = summary
        && !s.trim().is_empty()
    {
        sections.push(format!("<group_summary>\n{}\n</group_summary>", s.trim()));
    }
    let mut lines = Vec::new();
    for entry in entries {
        match &entry.body {
            RoomEntryBody::Owner { content, meta } => {
                let mut text = content.trim().to_owned();
                if let Some(atts) = &meta.attachments
                    && !atts.is_empty()
                    && !supportsVision
                {
                    let imgCount = atts
                        .iter()
                        .filter(|a| {
                            a.get("mimeType")
                                .and_then(Value::as_str)
                                .is_some_and(|m| m.starts_with("image/"))
                        })
                        .count();
                    if imgCount > 0 {
                        text.push_str(&format!(
                            "\n[附件包含 {imgCount} 张图片，当前模型不支持视觉识别]"
                        ));
                    }
                }
                lines.push(format!(
                    "[#{} {}]: {}",
                    entry.seq,
                    meta.senderName.as_deref().unwrap_or("主人"),
                    text
                ));
            }
            RoomEntryBody::Member(msg) => {
                if !msg.kind.isVisibleAssistantContent()
                    && msg.kind != RoomMsgKind::MemberInterrupt
                {
                    continue;
                }
                let tag = match msg.kind {
                    RoomMsgKind::MemberAck => format!("{}（处理中，回复 #{}）", msg.speaker.name, msg.replyTo.seq),
                    RoomMsgKind::MemberMidReply => {
                        format!("{}（中途回复 #{}）", msg.speaker.name, msg.replyTo.seq)
                    }
                    RoomMsgKind::MemberReply => {
                        format!("{}（回复 #{}）", msg.speaker.name, msg.replyTo.seq)
                    }
                    RoomMsgKind::MemberInterrupt => {
                        format!("{}（打断）", msg.speaker.name)
                    }
                    _ => msg.speaker.name.clone(),
                };
                lines.push(format!("[#{} {}]: {}", entry.seq, tag, msg.content.trim()));
            }
        }
    }
    if lines.is_empty() {
        sections.push("<group_transcript>\n(暂无更早消息)\n</group_transcript>".into());
    } else {
        sections.push(format!(
            "<group_transcript>\n{}\n</group_transcript>",
            lines.join("\n")
        ));
    }
    sections.join("\n\n")
}

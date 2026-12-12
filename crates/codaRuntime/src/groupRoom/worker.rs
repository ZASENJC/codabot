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
    host::{MemberRequest, SnapshotImage},
    mention::formatGroupMembersBlock,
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
    driver::{ApprovedExecutor, Driver, DriverConfig, DriverHistory, DriverHost},
    events::{EventTarget, ThinkingStreamFilter},
    history::{
        History,
        roomMessage::{RoomModelFallback, RoomMsgKind, RoomMsgValue, RoomSpeaker},
    },
    interactions::{CardSink, Owner, PageInteractions, QuestionChannel},
    request::RequestSource,
    steering::Steering,
};
use anyhow::{Context, Result, anyhow, ensure};
use async_trait::async_trait;
use coda_contracts::{RunOptions, ToolDescriptor};
use coda_core::storage::ScopedFiles;
use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    num::NonZeroU16,
    sync::{
        Arc, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

const askUserGroupTimeout: Duration = Duration::from_secs(180);
const maxGroupTurnRequests: u16 = 30;

/// 确保目标成员有一个活跃的 `MemberWorker` 正在消费其队列（幂等、并发安全）。
pub fn spawnMemberWorkerIfNeeded(room: Arc<GroupRoom>, memberFile: String) {
    let Some(guard) = room.services.adapter.enter() else {
        return;
    };
    {
        let mut st = room.state.lock();
        let slot = st.members.entry(memberFile.clone()).or_default();
        if room.shutdown.is_cancelled() || slot.workerRunning || slot.queue.is_empty() {
            return;
        }
        slot.workerRunning = true;
    }

    tokio::spawn(async move {
        let _shutdownGuard = guard;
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
    sessionId: String,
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

        self.room.services.adapter.releaseMember(&self.room.botsHome, &self.sessionId);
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
    ctx: Arc<GroupRoomToolContext>,
    files: ScopedFiles,
    vision: bool,
    modelFallback: Option<RoomModelFallback>,
    lastSeenSeq: AtomicU64,
    lastRosterVersion: AtomicU64,
    step: Mutex<StepState>,
    // 插话通道持有内核，内核回调会再次访问本事件接收者。
    steering: OnceLock<Weak<Steering>>,
    hadVisibleReply: AtomicBool,
    mappedError: Mutex<Option<String>>,
}

impl GroupMemberDriverHost {
    fn currentSegmentId(&self, stepIndex: usize) -> String {
        format!("{}:{stepIndex}", self.ctx.runId)
    }

    fn markCommitted(&self) {
        let mut st = self.ctx.room.state.lock();
        if let Some(act) = st
            .members
            .get_mut(&self.ctx.memberFile)
            .and_then(|s| s.active.as_mut())
            && act.runId == self.ctx.runId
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
        let tainted = self.ctx.isTainted();
        let mentions = if kind == RoomMsgKind::MemberReply {
            self.ctx.room
                .parseMentionsForMember(&content, &self.ctx.memberFile)
                .targetFiles
        } else {
            Vec::new()
        };
        let msg = RoomMsgValue {
            seq: 0,
            kind,
            runId: self.ctx.runId.clone(),
            segmentId,
            speaker: RoomSpeaker {
                file: self.ctx.memberFile.clone(),
                name: self.ctx.memberName.clone(),
                storeId: Some(self.ctx.memberStoreId.clone()),
            },
            target: None,
            interruptedBy,
            replyTo: self.ctx.trigger.replyTo.clone(),
            mentions: mentions.clone(),
            content,
            tainted,
            cascadeRootId: self.ctx.trigger.cascadeRootId.clone(),
            cascadeDepth: self.ctx.trigger.cascadeDepth,
            modelFallback: self.modelFallback.clone(),
            at: None,
            tools,
        };
        match self.ctx.room.writer.appendGroupMsg(msg) {
            Ok((entryId, written)) => {
                self.ctx.ownEntryIds.lock().insert(entryId.clone());
                self.lastSeenSeq.fetch_max(written.seq, Ordering::SeqCst);
                self.ctx.room.broadcastPersistedGroupMsg(&entryId, &written);
                if kind == RoomMsgKind::MemberReply && !mentions.is_empty() {
                    self.ctx.room.dispatchMemberMentions(
                        &entryId,
                        &written,
                        &mentions,
                        &self.ctx.trigger.authority,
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
            let mut st = self.ctx.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.ctx.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.ctx.runId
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
                    group = self.ctx.room.groupFile.as_str(),
                    member = self.ctx.memberFile.as_str(),
                    runId = self.ctx.runId.as_str(),
                    segmentId = segId.as_str(),
                    phase,
                    "群成员开始流式输出"
                );
                self.ctx.room.bus.publish(
                    json!({
                        "type": "memberStreamStart",
                        "memberFile": self.ctx.memberFile,
                        "memberName": self.ctx.memberName,
                        "runId": self.ctx.runId,
                        "segmentId": segId,
                        "replyTo": self.ctx.trigger.replyTo,
                        "modelFallback": self.modelFallback,
                    }),
                    false,
                );
            }
            self.ctx.room.bus.publish(
                json!({
                    "type": "memberStreamDelta",
                    "memberFile": self.ctx.memberFile,
                    "runId": self.ctx.runId,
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
            let mut st = self.ctx.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.ctx.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.ctx.runId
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
            let mut st = self.ctx.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.ctx.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.ctx.runId
            {
                act.ackWritten = true;
            }
        }

        {
            let mut st = self.ctx.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.ctx.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.ctx.runId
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

        self.ctx.room.bus.publish(
            json!({
                "type": "memberTool",
                "memberFile": self.ctx.memberFile,
                "memberName": self.ctx.memberName,
                "runId": self.ctx.runId,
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
                        group = self.ctx.room.groupFile.as_str(),
                        member = self.ctx.memberFile.as_str(),
                        runId = self.ctx.runId.as_str(),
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
            let mut st = self.ctx.room.state.lock();
            if let Some(act) = st
                .members
                .get_mut(&self.ctx.memberFile)
                .and_then(|s| s.active.as_mut())
                && act.runId == self.ctx.runId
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
                let st = self.ctx.room.state.lock();
                let act = st.members.get(&self.ctx.memberFile).and_then(|s| s.active.as_ref());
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
            group = self.ctx.room.groupFile.as_str(),
            member = self.ctx.memberFile.as_str(),
            runId = self.ctx.runId.as_str(),
            addressed = self.ctx.trigger.addressed,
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
            self.ctx.room
                .state
                .lock()
                .refundCascade(&self.ctx.trigger.cascadeRootId, 1);
            return;
        }

        // 2. 明确匹配 `[NO_REPLY]`（且未落盘 `memberAck`、未报错、未取消）
        if skippedNoReply && runErr.is_none() && !cancelled {
            self.ctx.room.recordBroadcastSkip(&self.ctx.trigger, &self.ctx.memberFile);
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
                self.ctx.room.recordBroadcastReplied(
                    &self.ctx.trigger,
                    &self.ctx.memberFile,
                    self.lastSeenSeq.load(Ordering::SeqCst),
                );
                return;
            }
            if !ackWritten {
                // 模型未返回任何可见内容且未写 ack -> 视作静默跳过。
                self.ctx.room.recordBroadcastSkip(&self.ctx.trigger, &self.ctx.memberFile);
                return;
            }
            // 已写过 `memberAck`（例如已通过工具或 `replyInGroup` 完成）且正常结束但末步无额外文本：
            // 落盘干净终态 `MemberReply` 收口（避免重启后被 `danglingAckRuns` 误判为已中断，也绝不误报错误）。
            let closing = if self.ctx.midReplyCount.load(Ordering::SeqCst) > 0 {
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
            self.ctx.room.recordBroadcastReplied(
                &self.ctx.trigger,
                &self.ctx.memberFile,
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
            self.ctx.room.recordBroadcastFailed(&self.ctx.trigger, None);
            return;
        }

        // 5. 运行错误：已在群里露面或被 `@` 时直接报错；未 `@` 群发交给整批收尾，全员都没回复才写出第一个错误。
        let errText = runErr.unwrap_or("成员回复失败").to_owned();
        if ackWritten || self.ctx.trigger.addressed {
            self.persistAndBroadcastMsg(
                RoomMsgKind::MemberError,
                segmentId,
                errText,
                toolsSnapshot,
                None,
            );
            self.ctx.room.recordBroadcastFailed(&self.ctx.trigger, None);
        } else {
            self.ctx.room.recordBroadcastFailed(
                &self.ctx.trigger,
                Some(BroadcastFailure {
                    speaker: RoomSpeaker {
                        file: self.ctx.memberFile.clone(),
                        name: self.ctx.memberName.clone(),
                        storeId: Some(self.ctx.memberStoreId.clone()),
                    },
                    runId: self.ctx.runId.clone(),
                    message: errText,
                }),
            );
        }
    }
}

struct GroupProjection<'a> {
    snapshotImage: SnapshotImage,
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
        (self.snapshotImage)(self.files, id, rel, mime)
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
                snapshotImage: self.ctx.room.services.snapshotImage,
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
        let Some(steering) = self.steering.get().and_then(Weak::upgrade) else {
            return;
        };
        let prevSeen = self.lastSeenSeq.load(Ordering::SeqCst);
        let Ok((latestSeq, entries)) = self.ctx.room.writer.readSince(prevSeen) else {
            return;
        };
        let ownIds = self.ctx.ownEntryIds.lock().clone();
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
            let st = self.ctx.room.state.lock();
            let prevVer = self.lastRosterVersion.load(Ordering::SeqCst);
            if st.rosterVersion > prevVer {
                self.lastRosterVersion
                    .store(st.rosterVersion, Ordering::SeqCst);
                Some(formatGroupMembersBlock(&st.roster, &self.ctx.memberFile))
            } else {
                None
            }
        };

        self.lastSeenSeq.fetch_max(latestSeq, Ordering::SeqCst);

        if lines.is_empty() && rosterUpdate.is_none() {
            return;
        }
        if sawTainted
            && let Some(approval) = self.ctx.approval.get().and_then(Weak::upgrade)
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
    let te = crate::turnError::turnError(err);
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
    let isTyped = err.downcast_ref::<crate::turnError::TurnError>().is_some()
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

    let (member, rosterSnapshot, rosterVersion, prevTurnLastSeenSeq) = {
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
            member,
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

    let sessionId = room.memberSessionId(&memberFile, &runId);
    let mut cleanup = MemberRunCleanup {
        room: room.clone(),
        memberFile: memberFile.clone(),
        speaker: RoomSpeaker {
            file: memberFile.clone(),
            name: member.name.clone(),
            storeId: Some(member.storeId.clone()),
        },
        trigger: trigger.clone(),
        runId: runId.clone(),
        sessionId: sessionId.clone(),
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
        .services
        .activity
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

    let request = MemberRequest {
        room: &room,
        member: &member,
        trigger: &trigger,
        runId: &runId,
        sessionId: &sessionId,
        cancel: &cancel,
        roster: &rosterSnapshot,
        rosterVersion,
        prevTurnLastSeenSeq,
    };
    let err = match room.services.adapter.prepareMember(request).await {
        Ok(turn) => {
            turn.execute(&cancel).await;
            cleanup.outcomeRecorded = true;
            return;
        }
        Err(err) => err,
    };
    cleanup.outcomeRecorded = true;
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
        name: member.name,
        storeId: Some(member.storeId),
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

/// 宿主只将房间提供的两项原生工具、提问通道与共享指纹合入当次目录。
pub(crate) struct MemberTools {
    pub pages: Arc<PageInteractions>,
    pub initialGuard: InitialTurnGuard,
    pub extraHostTools: Vec<(ToolDescriptor, Arc<dyn ApprovedExecutor>)>,
}

/// 从同一份开局窗口派生提示词、污点和实时追读游标。
pub(crate) struct MemberContext {
    history: History,
    transcriptText: String,
    driverHost: Arc<GroupMemberDriverHost>,
    questionChannel: Option<Arc<QuestionChannel>>,
    canSkip: bool,
}

impl MemberRequest<'_> {
    pub async fn project(
        &self,
        files: ScopedFiles,
        vision: bool,
        modelFallback: Option<RoomModelFallback>,
    ) -> Result<(MemberContext, MemberTools)> {
        let room = self.room;
        let botsHome = &room.botsHome;
        let memberFile = self.member.file.as_str();
        let memberName = self.member.name.as_str();
        let memberStoreId = self.member.storeId.as_str();
        let memberSessionId = self.sessionId;
        let runId = self.runId;
        let trigger = self.trigger;
        let origin = &trigger.authority.origin;
        let hasQuestion = trigger.authority.hasQuestion;
        let cancel = self.cancel;

        let roomForWindow = room.clone();
        let (latestSeq, summaryOpt, windowEntries) = tokio::task::spawn_blocking(move || {
            roomForWindow.writer.anchoredWindow()
        })
        .await
        .context("读取群聊上下文窗口失败")??;
        let botsHomeStr = botsHome.to_str().context("Bot 目录路径无效")?;
        let memHistory = History::newMemory(botsHomeStr, None)
            .map_err(|e| anyhow!("无法创建群成员内存历史：{}", e.0))?;

        let transcriptText = super::input::renderAnchoredTranscript(
            summaryOpt.as_ref().map(|s| s.summary.as_str()),
            &windowEntries,
            vision,
        );
        // 开局带进来的群聊记录里只要有带污点的同伴发言，本回合就按带污点开局（与工具边界实时注入的判断一致）。
        let startTainted = trigger.tainted || windowEntries.iter().any(|e| e.isTainted());

        // 配置 180s 短超时 `QuestionChannel`（Owner.directory = ~/.coda，点取消只影响本成员本次提问，D12）。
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
                    room.services.interactions.clone(),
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

        // 群工具与事件处理共享本轮的消息 ID、回复次数和审批状态。
        let toolCtx = Arc::new(GroupRoomToolContext {
            room: room.clone(),
            memberFile: memberFile.to_owned(),
            memberName: memberName.to_owned(),
            memberStoreId: memberStoreId.to_owned(),
            runId: runId.to_owned(),
            trigger: trigger.clone(),
            ownEntryIds: Mutex::new(HashSet::new()),
            midReplyCount: AtomicUsize::new(0),
            approval: OnceLock::new(),
        });
        let groupToolExec: Arc<dyn ApprovedExecutor> =
            Arc::new(GroupRoomToolExecutor { ctx: toolCtx.clone() });
        let extraHostTools = vec![
            (replyInGroupDescriptor(), groupToolExec.clone()),
            (interruptGroupMemberDescriptor(), groupToolExec),
        ];

        // 构造 `GroupMemberDriverHost` 与 `NoReplyGate` 跳过条件（§4.4.1 / #12：监控型定时任务显式 `@` 也允许 `[NO_REPLY]`）。
        let canSkip = !trigger.addressed
            || trigger.preempted
            || trigger.replyTo.seq <= self.prevTurnLastSeenSeq
            || matches!(trigger.source, TriggerSource::Timer { monitor: true, .. });
        let driverHost = Arc::new(GroupMemberDriverHost {
            ctx: toolCtx,
            files,
            vision,
            modelFallback,
            lastSeenSeq: AtomicU64::new(latestSeq),
            lastRosterVersion: AtomicU64::new(self.rosterVersion),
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
            hadVisibleReply: AtomicBool::new(false),
            mappedError: Mutex::new(None),
        });
        Ok((
            MemberContext {
                history: memHistory,
                transcriptText,
                driverHost,
                questionChannel,
                canSkip,
            },
            MemberTools {
                pages,
                initialGuard: InitialTurnGuard::withSharedFingerprints(
                    startTainted,
                    room.sharedFingerprints.clone(),
                ),
                extraHostTools,
            },
        ))
    }
}

impl MemberContext {
    pub fn content(&self, runtimeContext: &[String]) -> Vec<Value> {
        super::input::content(
            &self.driverHost.ctx.trigger,
            &self.transcriptText,
            runtimeContext,
            &self.driverHost.files,
            self.driverHost.vision,
        )
    }

    /// 房间决定执行预算和事件接收者，宿主绑定模型及工具句柄。
    pub fn bind(
        self,
        approval: Arc<TurnApproval>,
        options: RunOptions,
        open: impl FnOnce(History, DriverConfig, Arc<dyn DriverHost>) -> Result<Driver>,
    ) -> Result<PreparedMember> {
        let driverHost = self.driverHost;
        let _ = driverHost.ctx.approval.set(Arc::downgrade(&approval));
        let config = DriverConfig {
            approval: approval.clone(),
            runId: driverHost.ctx.runId.clone(),
            target: EventTarget::Bot,
            maxRequests: NonZeroU16::new(maxGroupTurnRequests).unwrap(),
            autoCompact: false,
        };
        let driver = open(self.history, config, driverHost.clone())?;
        let _ = driverHost.steering.set(Arc::downgrade(&driver.handles().steering));
        Ok(PreparedMember {
            driver,
            approval,
            options,
            driverHost,
            questionChannel: self.questionChannel,
            canSkip: self.canSkip,
        })
    }
}

/// 驱动只能回到成员的串行 worker 执行与结算。
pub(crate) struct PreparedMember {
    driver: Driver,
    // Driver::finish 会消费驱动。终态落盘仍须读取本回合最终的污点状态。
    approval: Arc<TurnApproval>,
    options: RunOptions,
    driverHost: Arc<GroupMemberDriverHost>,
    questionChannel: Option<Arc<QuestionChannel>>,
    canSkip: bool,
}

impl PreparedMember {
    async fn execute(self, cancel: &CancellationToken) {
        let Self {
            driver,
            approval,
            options: runOptions,
            driverHost,
            questionChannel,
            canSkip,
        } = self;
        tracing::debug!(
            group = driverHost.ctx.room.groupFile.as_str(),
            member = driverHost.ctx.memberFile.as_str(),
            runId = driverHost.ctx.runId.as_str(),
            addressed = driverHost.ctx.trigger.addressed,
            canSkip,
            modelId = runOptions.model.model_id.as_str(),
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
        drop(approval);
    }
}

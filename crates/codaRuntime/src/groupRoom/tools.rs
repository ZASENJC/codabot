//! 群聊成员原生工具：`replyInGroup`（折中 C1 中途回话）与 `interruptGroupMember`（强行打断重定向）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    GroupRoom,
    mention::resolveInterruptTarget,
    state::{MemberPhase, PreemptInfo, QueuedTrigger, TriggerSource},
    worker::spawnMemberWorkerIfNeeded,
};
use crate::{
    approval::{ApprovedCall, TurnApproval},
    driver::{ApprovedExecutor, UpdateSink},
    history::roomMessage::{RoomMsgKind, RoomMsgValue, RoomReplyTo, RoomSpeaker},
};
use anyhow::Result;
use async_trait::async_trait;
use coda_contracts::{
    KernelContent, KernelJson, KernelRecord, KernelToolResult, ToolDescriptor, ToolDescriptorName,
};
use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

const maxMidReplyChars: usize = 500;
const maxMidRepliesPerRun: usize = 6;
const interruptObserveTimeout: Duration = Duration::from_secs(3);

fn schemaRecord(schema: Value) -> KernelRecord {
    let map = schema
        .as_object()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, KernelJson(v)))
        .collect();
    KernelRecord(map)
}

pub fn replyInGroupDescriptor() -> ToolDescriptor {
    ToolDescriptor {
        name: ToolDescriptorName::try_from("replyInGroup").expect("static replyInGroup name"),
        description: "Send a brief mid-task reply in the group chat without interrupting your current multi-step tool chain. Keep content <= 500 chars (at most 6 calls per turn). Optional replyToSeq defaults to the triggering message; must reference an existing, non-deleted message from someone else in this group.".into(),
        parameters: schemaRecord(json!({
            "type": "object",
            "properties": {
                "content": {
                    "type": "string",
                    "description": "Concise message to post in the group (<= 500 chars). Do not prefix with your own name."
                },
                "replyToSeq": {
                    "type": "integer",
                    "description": "Optional group message sequence number (#seq) this reply responds to; defaults to the triggering message."
                }
            },
            "required": ["content"],
            "additionalProperties": false
        })),
    }
}

pub fn interruptGroupMemberDescriptor() -> ToolDescriptor {
    ToolDescriptor {
        name: ToolDescriptorName::try_from("interruptGroupMember")
            .expect("static interruptGroupMember name"),
        description: "Interrupt another member in this group who is currently working on a wrong, stale, or duplicated task and inject a new high-priority instruction at the front of their queue. Use the exact member name or name(cd-<uuid>) from <group_members>. Cannot interrupt yourself or a member waiting for owner permission confirmation.".into(),
        parameters: schemaRecord(json!({
            "type": "object",
            "properties": {
                "member": {
                    "type": "string",
                    "description": "Target peer name, name(cd-<uuid>), or cd-<uuid> from <group_members>."
                },
                "reason": {
                    "type": "string",
                    "description": "Brief reason why the target member's current work should be interrupted."
                },
                "instruction": {
                    "type": "string",
                    "description": "Clear new instruction for the target member to execute immediately after stopping."
                }
            },
            "required": ["member", "reason", "instruction"],
            "additionalProperties": false
        })),
    }
}

pub struct GroupRoomToolContext {
    pub room: Arc<GroupRoom>,
    pub memberFile: String,
    pub memberName: String,
    pub memberStoreId: String,
    pub runId: String,
    pub trigger: QueuedTrigger,
    pub ownEntryIds: Arc<Mutex<HashSet<String>>>,
    pub midReplyCount: Arc<AtomicUsize>,
    pub approval: OnceLock<Arc<TurnApproval>>,
}

pub struct GroupRoomToolExecutor {
    pub ctx: Arc<GroupRoomToolContext>,
}

fn okToolResult(payload: Value) -> KernelToolResult {
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    KernelToolResult {
        content: vec![KernelContent::Text { text }],
        details: KernelJson(payload),
        is_error: None,
    }
}

fn errToolResult(message: impl Into<String>) -> KernelToolResult {
    let message = message.into();
    KernelToolResult {
        content: vec![KernelContent::Text {
            text: message.clone(),
        }],
        details: KernelJson(json!({ "error": message })),
        is_error: Some(true),
    }
}

#[async_trait]
impl ApprovedExecutor for GroupRoomToolExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        _cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        let name = approved.name().to_owned();
        let params = approved.params().clone();
        let result = match name.as_str() {
            "replyInGroup" => self.execReplyInGroup(&params).await,
            "interruptGroupMember" => self.execInterruptGroupMember(&params).await,
            other => errToolResult(format!("未知群聊工具：{other}")),
        };
        Ok(approved.finish(result, false))
    }
}

impl GroupRoomToolExecutor {
    async fn execReplyInGroup(&self, params: &Value) -> KernelToolResult {
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if content.is_empty() {
            return errToolResult("回复正文不能为空");
        }
        if content.chars().count() > maxMidReplyChars {
            return errToolResult(format!("中途回复正文不能超过 {maxMidReplyChars} 字"));
        }
        let used = self.ctx.midReplyCount.fetch_add(1, Ordering::SeqCst) + 1;
        if used > maxMidRepliesPerRun {
            self.ctx.midReplyCount.fetch_sub(1, Ordering::SeqCst);
            return errToolResult(format!("单回合最多使用 {maxMidRepliesPerRun} 次 replyInGroup"));
        }

        let targetSeq = params
            .get("replyToSeq")
            .and_then(Value::as_u64)
            .unwrap_or(self.ctx.trigger.replyTo.seq);

        let entry = match self.ctx.room.writer.getBySeq(targetSeq) {
            Ok(Some(e)) => e,
            Ok(None) => {
                self.ctx.midReplyCount.fetch_sub(1, Ordering::SeqCst);
                return errToolResult(format!(
                    "目标消息 #{targetSeq} 不存在或已被删除，无法引用"
                ));
            }
            Err(err) => {
                self.ctx.midReplyCount.fetch_sub(1, Ordering::SeqCst);
                return errToolResult(format!("读取群消息失败：{err}"));
            }
        };
        if targetSeq != self.ctx.trigger.replyTo.seq
            && entry.speakerFile() == Some(self.ctx.memberFile.as_str())
        {
            self.ctx.midReplyCount.fetch_sub(1, Ordering::SeqCst);
            return errToolResult("replyToSeq 不能指向自己发出的消息");
        }
        let replyTo = if targetSeq == self.ctx.trigger.replyTo.seq {
            self.ctx.trigger.replyTo.clone()
        } else {
            RoomReplyTo {
                id: entry.id.clone(),
                seq: entry.seq,
                speakerName: entry.speakerName().to_owned(),
                preview: entry.previewText(),
                batchSeqs: None,
            }
        };

        let tainted = self
            .ctx
            .approval
            .get()
            .is_some_and(|a| a.isTainted())
            || self.ctx.trigger.tainted;
        let mentions = self
            .ctx
            .room
            .parseMentionsForMember(content, &self.ctx.memberFile);

        let msg = RoomMsgValue {
            seq: 0,
            kind: RoomMsgKind::MemberMidReply,
            runId: self.ctx.runId.clone(),
            segmentId: format!("{}:mid:{used}", self.ctx.runId),
            speaker: RoomSpeaker {
                file: self.ctx.memberFile.clone(),
                name: self.ctx.memberName.clone(),
                storeId: Some(self.ctx.memberStoreId.clone()),
            },
            target: None,
            interruptedBy: None,
            replyTo: replyTo.clone(),
            mentions: mentions.targetFiles.clone(),
            content: content.to_owned(),
            tainted,
            cascadeRootId: self.ctx.trigger.cascadeRootId.clone(),
            cascadeDepth: self.ctx.trigger.cascadeDepth,
            modelFallback: None,
            at: None,
            tools: None,
        };

        let (entryId, written) = match self.ctx.room.writer.appendGroupMsg(msg) {
            Ok(res) => res,
            Err(err) => {
                self.ctx.midReplyCount.fetch_sub(1, Ordering::SeqCst);
                return errToolResult(format!("写入群聊中途回复失败：{err}"));
            }
        };

        self.ctx.ownEntryIds.lock().insert(entryId.clone());
        // 只登记显式回应别的消息（通常是自己队列里还没轮到的主人消息）；回应本轮触发本身不登记，免得同 seq 的新触发被误跳过。
        if targetSeq != self.ctx.trigger.replyTo.seq {
            let mut st = self.ctx.room.state.lock();
            st.recordMidRepliedSeq(&self.ctx.memberFile, replyTo.seq);
        }

        // 先落盘成功、再广播并触发同伴 `@` 级联。
        self.ctx.room.broadcastPersistedGroupMsg(&entryId, &written);
        if !mentions.targetFiles.is_empty() {
            self.ctx.room.dispatchMemberMentions(
                &entryId,
                &written,
                &mentions.targetFiles,
                &self.ctx.trigger.authority,
            );
        }

        okToolResult(json!({
            "status": "sent",
            "entryId": entryId,
            "seq": written.seq,
            "replyToSeq": replyTo.seq,
        }))
    }

    async fn execInterruptGroupMember(&self, params: &Value) -> KernelToolResult {
        let memberArg = params
            .get("member")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let reason = params
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let instruction = params
            .get("instruction")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();

        if memberArg.is_empty() || reason.is_empty() || instruction.is_empty() {
            return errToolResult("member、reason 与 instruction 均不能为空");
        }

        let target = {
            let st = self.ctx.room.state.lock();
            match resolveInterruptTarget(memberArg, &st.roster, &self.ctx.memberFile) {
                Ok(m) => m,
                Err(msg) => return errToolResult(msg),
            }
        };

        let callerTainted = self
            .ctx
            .approval
            .get()
            .is_some_and(|a| a.isTainted())
            || self.ctx.trigger.tainted;
        let nextDepth = self.ctx.trigger.cascadeDepth.saturating_add(1);

        let callerSpeaker = RoomSpeaker {
            file: self.ctx.memberFile.clone(),
            name: self.ctx.memberName.clone(),
            storeId: Some(self.ctx.memberStoreId.clone()),
        };
        let targetSpeaker = RoomSpeaker {
            file: target.file.clone(),
            name: target.name.clone(),
            storeId: Some(target.storeId.clone()),
        };

        // Step 1（同一次状态锁内完成真 CAS 占位 + 级联配额预扣 + 空闲直入队，杜绝并发双杀与锁间隙竞态，#6）
        enum Step1Outcome {
            IdleQueued,
            ActiveClaimed {
                activeRunId: String,
                activeSessionId: String,
                settled: CancellationToken,
            },
            CascadeBlocked(super::state::CascadeLimitReason),
        }

        // 授权卡登记表（`Interactions`）发卡时持自己的锁再回调成员状态锁，这里必须反过来先出锁查卡、再进锁复核，
        // 绝不持 `state` 锁去查 `interactions`（锁序相反会死锁）。进锁后再以 `GroupCardSink` 维护的 `phase` 兜住间隙里新弹的卡。
        let seenRunId = self
            .ctx
            .room
            .state
            .lock()
            .members
            .get(&target.file)
            .and_then(|s| s.active.as_ref())
            .map(|a| a.runId.clone());
        let permPendingRun = seenRunId.filter(|runId| {
            self.ctx
                .room
                .host
                .interactions()
                .hasPermissionPending(&self.ctx.room.memberSessionId(&target.file, runId), runId)
        });

        let step1 = {
            let mut st = self.ctx.room.state.lock();
            let activeCheck = st.members.get(&target.file).and_then(|s| s.active.as_ref()).map(|a| {
                (
                    a.runId.clone(),
                    self.ctx.room.memberSessionId(&target.file, &a.runId),
                    a.interruptedBy.is_some(),
                    a.settled.clone(),
                    a.phase == MemberPhase::WaitingPermission
                        || permPendingRun.as_deref() == Some(a.runId.as_str()),
                )
            });

            match activeCheck {
                None => {
                    // 目标空闲或仅排队：同锁内计入 D3 级联防乒乓配额并高优先级插队头。
                    if let Err(limitReason) =
                        st.tryReserveCascade(&self.ctx.trigger.cascadeRootId, nextDepth, 1)
                    {
                        Step1Outcome::CascadeBlocked(limitReason)
                    } else {
                        let trigger = QueuedTrigger {
                            id: Uuid::new_v4().to_string(),
                            source: TriggerSource::MemberInterrupt {
                                byFile: self.ctx.memberFile.clone(),
                                byName: self.ctx.memberName.clone(),
                                reason: reason.to_owned(),
                                interruptSeq: self.ctx.trigger.replyTo.seq,
                            },
                            authority: self.ctx.trigger.authority.clone(),
                            addressed: true,
                            replyTo: self.ctx.trigger.replyTo.clone(),
                            prompt: format!(
                                "群成员「{}」向你发出高优先级指令（原因：{}）：\n{}",
                                self.ctx.memberName, reason, instruction
                            ),
                            ownerWords: Vec::new(),
                            tainted: callerTainted,
                            cascadeRootId: self.ctx.trigger.cascadeRootId.clone(),
                            cascadeDepth: nextDepth,
                            preempted: false,
                            preemptedBy: None,
                            burstId: None,
                            burstStartedAt: None,
                            burstRecomputeCount: 0,
                            burstItems: Vec::new(),
                        };
                        let slot = st.members.entry(target.file.clone()).or_default();
                        slot.queue.push_front(trigger);
                        Step1Outcome::IdleQueued
                    }
                }
                Some((activeRunId, targetSessionId, alreadyInterrupted, settled, waitingPermission)) => {
                    if waitingPermission {
                        return errToolResult(format!(
                            "成员「{}」正在等待主人确认安全授权卡，不允许被同伴打断",
                            target.name
                        ));
                    }
                    if alreadyInterrupted {
                        return errToolResult(format!(
                            "成员「{}」当前已被其他打断指令接管，正在收束中",
                            target.name
                        ));
                    }
                    if let Err(limitReason) =
                        st.tryReserveCascade(&self.ctx.trigger.cascadeRootId, nextDepth, 1)
                    {
                        Step1Outcome::CascadeBlocked(limitReason)
                    } else {
                        // 在 Step 1 锁内即原子占位 `interruptedBy`，阻止第二个并发调用者通过检查。
                        if let Some(active) = st
                            .members
                            .get_mut(&target.file)
                            .and_then(|s| s.active.as_mut())
                            && active.runId == activeRunId
                        {
                            active.interruptedBy = Some(callerSpeaker.clone());
                        }
                        Step1Outcome::ActiveClaimed {
                            activeRunId,
                            activeSessionId: targetSessionId,
                            settled,
                        }
                    }
                }
            }
        };

        match step1 {
            Step1Outcome::CascadeBlocked(limitReason) => {
                self.ctx.room.broadcastCascadeInterrupted(
                    &self.ctx.trigger.cascadeRootId,
                    limitReason,
                    vec![target.name.clone()],
                );
                errToolResult("触发群聊自动级联上限，未派发重定向指令")
            }
            Step1Outcome::IdleQueued => {
                spawnMemberWorkerIfNeeded(self.ctx.room.clone(), target.file.clone());
                self.ctx.room.broadcastMemberStates();
                okToolResult(json!({
                    "status": "targetIdleQueued",
                    "member": target.name,
                    "memberFile": target.file,
                }))
            }
            Step1Outcome::ActiveClaimed {
                activeRunId,
                activeSessionId,
                settled,
            } => {
                // Step 2：落盘公开 `memberInterrupt` 拿到 `interruptSeq`。
                let interruptMsg = RoomMsgValue {
                    seq: 0,
                    kind: RoomMsgKind::MemberInterrupt,
                    runId: self.ctx.runId.clone(),
                    segmentId: format!("{}:interrupt:{}", self.ctx.runId, Uuid::new_v4()),
                    speaker: callerSpeaker.clone(),
                    target: Some(targetSpeaker.clone()),
                    interruptedBy: Some(callerSpeaker.clone()),
                    replyTo: self.ctx.trigger.replyTo.clone(),
                    mentions: vec![target.file.clone()],
                    content: format!("打断了 @{}（{}）：{}", target.name, reason, instruction),
                    tainted: callerTainted,
                    cascadeRootId: self.ctx.trigger.cascadeRootId.clone(),
                    cascadeDepth: nextDepth,
                    modelFallback: None,
                    at: None,
                    tools: None,
                };
                let (interruptEntryId, writtenInterrupt) =
                    match self.ctx.room.writer.appendGroupMsg(interruptMsg) {
                        Ok(res) => res,
                        Err(err) => {
                            let mut st = self.ctx.room.state.lock();
                            if let Some(active) = st
                                .members
                                .get_mut(&target.file)
                                .and_then(|s| s.active.as_mut())
                                && active.runId == activeRunId
                            {
                                active.interruptedBy = None;
                            }
                            st.refundCascade(&self.ctx.trigger.cascadeRootId, 1);
                            return errToolResult(format!("写入打断记录失败：{err}"));
                        }
                    };
                let interruptSeq = writtenInterrupt.seq;
                self.ctx.ownEntryIds.lock().insert(interruptEntryId.clone());
                self.ctx
                    .room
                    .broadcastPersistedGroupMsg(&interruptEntryId, &writtenInterrupt);

                // 二次 CAS：在锁内复核权限卡未被期间弹出，再标旧队列项 `preempted: true`、`push_front` 新提示并 cancel 旧回合。
                let mut cancelToFire: Option<CancellationToken> = None;
                let mut permAppeared = false;
                let newReplyTo = RoomReplyTo {
                    id: interruptEntryId.clone(),
                    seq: interruptSeq,
                    speakerName: self.ctx.memberName.clone(),
                    preview: crate::history::roomMessage::truncatePreview(instruction, 100),
                    batchSeqs: None,
                };
                let newTrigger = QueuedTrigger {
                    id: Uuid::new_v4().to_string(),
                    source: TriggerSource::MemberInterrupt {
                        byFile: self.ctx.memberFile.clone(),
                        byName: self.ctx.memberName.clone(),
                        reason: reason.to_owned(),
                        interruptSeq,
                    },
                    authority: self.ctx.trigger.authority.clone(),
                    addressed: true,
                    replyTo: newReplyTo,
                    prompt: format!(
                        "群成员「{}」打断了你之前的任务（原因：{}），请按以下新要求处理：\n{}",
                        self.ctx.memberName, reason, instruction
                    ),
                    ownerWords: Vec::new(),
                    tainted: callerTainted,
                    cascadeRootId: self.ctx.trigger.cascadeRootId.clone(),
                    cascadeDepth: nextDepth,
                    preempted: false,
                    preemptedBy: None,
                    burstId: None,
                    burstStartedAt: None,
                    burstRecomputeCount: 0,
                    burstItems: Vec::new(),
                };

                // 同样先出锁查卡，再进锁结合 `phase` 复核。
                let permNow = self
                    .ctx
                    .room
                    .host
                    .interactions()
                    .hasPermissionPending(&activeSessionId, &activeRunId);
                {
                    let mut st = self.ctx.room.state.lock();
                    let slot = st.members.entry(target.file.clone()).or_default();
                    if let Some(active) = slot.active.as_mut()
                        && active.runId == activeRunId
                    {
                        if permNow || active.phase == MemberPhase::WaitingPermission {
                            // 落盘间隙对方恰好弹出了安全授权卡：绝不打断授权卡，回滚占位并将新指令排入队头等授权后执行。
                            active.interruptedBy = None;
                            permAppeared = true;
                        } else {
                            cancelToFire = Some(active.cancel.clone());
                        }
                    }
                    for item in &mut slot.queue {
                        if item.replyTo.seq < interruptSeq {
                            item.preempted = true;
                            item.preemptedBy = Some(PreemptInfo {
                                interruptSeq,
                                byName: self.ctx.memberName.clone(),
                                reason: reason.to_owned(),
                            });
                        }
                    }
                    slot.queue.push_front(newTrigger);
                }

                if permAppeared {
                    return okToolResult(json!({
                        "status": "queuedAfterPermission",
                        "member": target.name,
                        "memberFile": target.file,
                        "interruptSeq": interruptSeq,
                        "note": "目标成员刚刚弹出安全授权卡，未强行中止，新指令已排在队头待其完成后执行",
                    }));
                }

                // 仅在 Step 2 落盘与二次 CAS 均成功后，才关闭目标的 `askUser` 非授权卡并触发 cancel（#6）。
                if let Some(cancel) = cancelToFire {
                    self.ctx
                        .room
                        .host
                        .interactions()
                        .interruptNonPermissionQuestions(
                            &activeSessionId,
                            &activeRunId,
                            &self.ctx.memberName,
                        );
                    cancel.cancel();
                }
                spawnMemberWorkerIfNeeded(self.ctx.room.clone(), target.file.clone());

                // Step 3：无锁最多等待 3s 观察旧回合收束（粘滞 `CancellationToken`，零漏唤醒，#2）。
                let status = match tokio::time::timeout(interruptObserveTimeout, settled.cancelled()).await {
                    Ok(()) => "interruptedAndRestarted",
                    Err(_) => "interruptSentUnwinding",
                };

                okToolResult(json!({
                    "status": status,
                    "member": target.name,
                    "memberFile": target.file,
                    "interruptSeq": interruptSeq,
                }))
            }
        }
    }
}

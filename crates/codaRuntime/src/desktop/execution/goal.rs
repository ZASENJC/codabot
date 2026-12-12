use super::*;
use crate::goal::{
    ActiveGoalRound, GoalActor, GoalEventKind, GoalRecord, GoalRoundMeta, GoalRunner,
    GoalTurnInput, PauseReason, RoundDecision, RoundOutcome, continuationPrompt, encodeGoalRow,
    goalConflictError, goalErrorToTurn, goalEventFrame, maxRequestsPerRound, nowIso,
    prepareGoalTransition, projectGoal, reduceGoal, summarizeRoundFromBranch,
};

struct GoalRunGuard<'a> {
    execution: &'a Execution,
    key: (PathBuf, String),
}

impl Drop for GoalRunGuard<'_> {
    fn drop(&mut self) {
        self.execution.host.runs.lock().remove(&self.key);
        self.execution.goalRunning.store(false, Ordering::Release);
        self.execution.pages.lock().take();
        self.execution.handles.lock().take();
        let mut dh = self.execution.directHistory.lock();
        let mut fv = self.execution.fallbackView.lock();
        *dh = None;
        *fv = None;
    }
}

struct GoalRoundStep {
    decision: RoundDecision,
    done: Option<Value>,
    fatalErrorFrame: Option<Value>,
}

fn errorFrameFromTurnError(err: &TurnError) -> Value {
    let mut frame = json!({"type": "error", "message": err.message});
    if let Some(code) = &err.code {
        frame["code"] = json!(code);
    }
    frame
}

fn leaseLostErrorFrame() -> Value {
    json!({
        "type": "error",
        "code": "leaseLost",
        "message": "工作区占用已被其他客户端接管",
    })
}

fn isLeaseLostError(err: &anyhow::Error) -> bool {
    if matches!(err.downcast_ref::<StorageError>(), Some(StorageError::Lost)) {
        return true;
    }
    if matches!(
        err.downcast_ref::<KernelError>(),
        Some(KernelError("leaseLost" | "LEASE_LOST"))
    ) {
        return true;
    }
    if err
        .downcast_ref::<TurnError>()
        .and_then(|e| e.code.as_deref())
        .is_some_and(|code| matches!(code, "leaseLost" | "LEASE_LOST"))
    {
        return true;
    }
    let text = err.to_string();
    text.contains("leaseLost")
        || text.contains("LEASE_LOST")
        || text.contains("WORKSPACE_LEASE_LOST")
}

fn isRequestLimitError(err: &anyhow::Error) -> bool {
    if err
        .downcast_ref::<crate::driver::KernelFailure>()
        .is_some_and(|e| e.code == "REQUEST_LIMIT")
    {
        return true;
    }
    if err
        .downcast_ref::<KernelError>()
        .is_some_and(|e| e.0 == "REQUEST_LIMIT")
    {
        return true;
    }
    if err
        .downcast_ref::<TurnError>()
        .and_then(|e| e.code.as_deref())
        == Some("REQUEST_LIMIT")
    {
        return true;
    }
    err.to_string().starts_with("REQUEST_LIMIT")
}

fn pauseDecisionFromSignals(
    entry: Entry,
    signals: &TurnSignals,
    fatalErrorFrame: &mut Option<Value>,
) -> Option<RoundDecision> {
    if signals.leaseLost.is_cancelled() {
        *fatalErrorFrame = Some(leaseLostErrorFrame());
        return Some(RoundDecision::Pause {
            reason: PauseReason::TurnError,
            summary: Some("工作区占用已被其他客户端接管".into()),
        });
    }
    if signals.cancelled.is_cancelled() {
        let reason = if entry == Entry::Work && signals.detached.is_cancelled() {
            PauseReason::PageDetached
        } else {
            PauseReason::UserStopped
        };
        return Some(RoundDecision::Pause {
            reason,
            summary: None,
        });
    }
    None
}

async fn forwardGoalEvent(
    event: Value,
    output: &mut TurnOutput,
    roundDone: &mut Option<Value>,
    roundRequestLimitError: &mut Option<Value>,
    roundFatalError: &mut Option<Value>,
) -> Result<(), TurnError> {
    match event["type"].as_str() {
        Some("done") => {
            *roundDone = Some(event);
            Ok(())
        }
        Some("error") => {
            if event["code"].as_str() == Some("REQUEST_LIMIT") {
                *roundRequestLimitError = Some(event);
            } else if roundFatalError.is_none() {
                *roundFatalError = Some(event);
            }
            Ok(())
        }
        _ => output.emit(event).await,
    }
}

impl Execution {
    fn resetRoundTransientState(&self, history: Option<History>, dropHandles: bool) {
        if dropHandles {
            self.handles.lock().take();
        }
        if let Some(hist) = history {
            let mut dh = self.directHistory.lock();
            let mut fv = self.fallbackView.lock();
            let mut tr = self.tracker.lock();
            *dh = Some(Arc::new(Mutex::new(hist)));
            *fv = None;
            *tr = EventTracker::default();
        } else {
            let mut fv = self.fallbackView.lock();
            let mut tr = self.tracker.lock();
            *fv = None;
            *tr = EventTracker::default();
        }
    }

    fn appendGoalRow(
        &self,
        ctx: &RequestContext,
        dir: &HistoryDirectory,
        file: &str,
        row: Value,
    ) -> Result<()> {
        Leases::assertWrite(
            &self.workspace,
            Some(self.host.workspaceClient(&self.workspace, ctx)),
        )?;
        if let Some(slot) = self.directHistory.lock().as_ref() {
            slot.lock().appendHost(row)?;
            return Ok(());
        }
        if let Some(writer) = self.writer() {
            writer.append(row)?;
            return Ok(());
        }
        let mut reopened = dir.take(file, Selection::Last)?;
        reopened.appendHost(row)?;
        *self.directHistory.lock() = Some(Arc::new(Mutex::new(reopened)));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn runOneGoalRound(
        &self,
        request: &TurnRequest,
        signals: &TurnSignals,
        output: &mut TurnOutput,
        modelId: &str,
        goalState: &Arc<Mutex<GoalRecord>>,
        runner: &mut GoalRunner,
        isRoundZero: bool,
        text: String,
        maxRequests: NonZeroU16,
        goalRound: Option<GoalRoundMeta>,
        initialGuard: crate::approval::InitialTurnGuard,
    ) -> Result<GoalRoundStep, TurnError> {
        let startBranchLen = self
            .withDirectHistory(|history| {
                let work = history.work()?;
                let branch = work.branch(history.leaf())?;
                Ok(branch.len())
            })
            .map_err(turnError)?;
        let (tx, mut rx) = mpsc::channel(256);
        self.setSink(tx.clone());
        let roundHandle = ActiveGoalRound::new(goalState.clone(), maxRequests);
        let mut roundDone = None;
        let mut roundRequestLimitError = None;
        let mut roundFatalError = None;
        let (driveOutcome, streamErr) = {
            let future = self.driveWith(
                &request.context,
                signals.clone(),
                HistorySlot::Direct(self),
                modelId,
                request.input.thinkingLevel.as_deref(),
                text,
                None,
                tx,
                DriveOptions {
                    entry: request.entry,
                    request: isRoundZero.then_some(request),
                    maxRequests,
                    goalRound,
                    goalHandle: Some(roundHandle.clone()),
                    initialGuard,
                    manageRegistration: false,
                    skipExtraction: !isRoundZero,
                    contextWindow: request.input.contextWindow,
                    maxOutputTokens: request.input.maxOutputTokens,
                    canvas: request.input.canvas.clone(),
                },
            );
            tokio::pin!(future);
            let mut streamErr = None;
            let outcome = loop {
                tokio::select! {
                    biased;
                    Some(event) = rx.recv() => {
                        if let Err(err) = forwardGoalEvent(
                            event,
                            output,
                            &mut roundDone,
                            &mut roundRequestLimitError,
                            &mut roundFatalError,
                        )
                        .await
                        {
                            streamErr = Some(err);
                            break Err(anyhow!("STREAM_EMIT_FAILED"));
                        }
                    }
                    finished = &mut future => break finished,
                }
            };
            (outcome, streamErr)
        };
        if let Some(err) = streamErr {
            self.resetRoundTransientState(None, true);
            return Err(err);
        }
        while let Ok(event) = rx.try_recv() {
            if let Err(err) = forwardGoalEvent(
                event,
                output,
                &mut roundDone,
                &mut roundRequestLimitError,
                &mut roundFatalError,
            )
            .await
            {
                self.resetRoundTransientState(None, true);
                return Err(err);
            }
        }

        let (roundRes, tainted, ownerDenied) = match driveOutcome {
            Ok(outcome) => {
                self.resetRoundTransientState(outcome.history, false);
                (outcome.result, outcome.tainted, outcome.ownerDenied)
            }
            Err(err) => {
                self.resetRoundTransientState(None, true);
                (Err(err), false, false)
            }
        };
        runner.setGoal(roundHandle.snapshot());
        runner.noteTainted(tainted);

        // 与空转判定共用轮末持锁快照。任何未决调用都优先暂停，不能预扣下一轮额度。
        let progress = self.withDirectHistory(|history| {
            let work = history.work()?;
            let branch = work.branch(history.leaf())?;
            Ok((
                summarizeRoundFromBranch(&branch, startBranchLen, runner.readOnlyTools()),
                !work.recovery(history.leaf())?.is_empty(),
            ))
        });

        let frameLeaseLost = roundFatalError.as_ref().is_some_and(|frame| {
            matches!(
                frame["code"].as_str(),
                Some("leaseLost" | "LEASE_LOST" | "WORKSPACE_LEASE_LOST")
            )
        });
        let leaseLost = signals.leaseLost.is_cancelled()
            || frameLeaseLost
            || roundRes.as_ref().err().is_some_and(isLeaseLostError);
        let cancelled = !leaseLost && signals.cancelled.is_cancelled();
        let pageDetached =
            cancelled && request.entry == Entry::Work && signals.detached.is_cancelled();
        let isRequestLimit = !leaseLost
            && (roundRequestLimitError.is_some()
                || roundRes.as_ref().err().is_some_and(isRequestLimitError));

        let (turnErrorMsg, fatalErrorFrame) = if leaseLost {
            (
                Some("工作区占用已被其他客户端接管".into()),
                Some(leaseLostErrorFrame()),
            )
        } else if cancelled || isRequestLimit {
            (None, None)
        } else if let Err(err) = roundRes {
            let noCharge = roundFatalError
                .as_ref()
                .is_some_and(|frame| frame["noCharge"].as_bool() == Some(true))
                || coda_kernel::transport::proxyFailureDetail(&err).is_some_and(|d| d.noCharge);
            let te = turnError(err);
            let msg = te.message.clone();
            let mut frame = errorFrameFromTurnError(&te);
            if noCharge {
                frame["noCharge"] = json!(true);
            }
            (Some(msg), Some(frame))
        } else if let Some(frame) = roundFatalError {
            let msg = frame["message"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| "服务暂时不可用，请稍后再试".into());
            (Some(msg), Some(frame))
        } else {
            (None, None)
        };

        let decision = runner.afterRound(RoundOutcome {
            hadNonReadOnlySuccess: progress.as_ref().is_ok_and(|(success, _)| *success),
            turnError: turnErrorMsg,
            ownerDenied,
            cancelled,
            pageDetached,
            isRoundZero,
        });
        let decision = match progress {
            Ok((_, true)) if !leaseLost && !runner.goal().status.isTerminal() => {
                RoundDecision::Pause {
                    reason: PauseReason::Interrupted,
                    summary: None,
                }
            }
            Err(err) if matches!(decision, RoundDecision::Continue { .. }) => {
                return Err(turnError(err));
            }
            _ => decision,
        };
        Ok(GoalRoundStep {
            decision,
            done: roundDone,
            fatalErrorFrame,
        })
    }

    pub(super) async fn runGoal(
        &self,
        request: &TurnRequest,
        goalInput: &GoalTurnInput,
        signals: &TurnSignals,
        output: &mut TurnOutput,
    ) -> Result<(), TurnError> {
        self.host.ensureGoalEligible(
            &request.context,
            &self.workspace,
            &self.file,
            request.background.is_some(),
            false,
        )?;
        let modelId = request
            .input
            .modelId
            .as_deref()
            .ok_or_else(|| TurnError::bad("请选择模型"))?;
        let (dir, file) = self.directory(&request.context).map_err(turnError)?;
        let mut history = if request.input.sessionFile.is_none() {
            if !matches!(goalInput, GoalTurnInput::Start { .. }) {
                return Err(goalConflictError("目标状态已变更，请刷新后重试"));
            }
            dir.create(file, None, &[]).map_err(turnError)?
        } else {
            dir.take(file, Selection::Last).map_err(turnError)?
        };
        // 全新 Work/Harness 会话建档后先发幂等 session 帧（早于下面的身份校验与 goalEvent），
        // 校验或 Round 0 初始化失败、提前停止时前端已有 sessionFile，重试沿用该会话而不是再建一个空会话。
        output
            .emit(json!({"type": "session", "file": self.file.rsplit('/').next()}))
            .await?;
        let workView = history.work().map_err(turnError)?;
        if workView.parentSession().is_some() {
            return Err(TurnError::forbidden("子会话不支持会话目标"));
        }
        let policy = BotPolicy::start().map_err(turnError)?;
        let resource = self
            .host
            .resources(
                &request.context,
                &self.workspace,
                &history,
                Some(request),
                &policy,
                false,
            )
            .map_err(turnError)?;
        let validProfile = matches!(
            resource.profile.entry(),
            crate::profile::Entry::Bot {
                channel: crate::profile::BotChannel::Page { .. },
                seat: crate::profile::BotSeat::Default | crate::profile::BotSeat::Solo,
            } | crate::profile::Entry::Work { child: false, .. }
        ) && !resource.profile.restricted()
            && !resource.profile.chatOnly()
            && resource.profile.ownerContext()
            && resource.profile.sender().owner;
        if !validProfile {
            return Err(TurnError::forbidden("会话目标仅支持主人身份的顶层会话"));
        }
        let botFile = (request.entry == Entry::Bot)
            .then(|| request.input.sessionFile.clone())
            .flatten();
        let _ = self.inherited.set((resource, botFile));
        let readOnlyTools = policy
            .botToolPolicy(Cancellation::new())
            .map_err(turnError)?
            .readOnlyTools;

        let branch = workView.branch(history.leaf()).map_err(turnError)?;
        workView.recoveryGate(history.leaf()).map_err(turnError)?;
        let existing = reduceGoal(&branch, workView.rows());
        let (initialEvent, initialGoal) =
            prepareGoalTransition(existing, goalInput, request.input.text(), nowIso())
                .map_err(goalErrorToTurn)?;

        history
            .appendHost(encodeGoalRow(initialEvent, GoalActor::Owner, &initialGoal))
            .map_err(turnError)?;
        *self.directHistory.lock() = Some(Arc::new(Mutex::new(history)));
        let key = (self.workspace.clone(), self.file.clone());
        self.goalRunning.store(true, Ordering::Release);
        if let Some(arc) = self.own.upgrade() {
            self.host.registerRun(key.clone(), arc);
        }
        let _runGuard = GoalRunGuard {
            execution: self,
            key,
        };

        output
            .emit(goalEventFrame(
                initialEvent,
                &projectGoal(&initialGoal, true),
            ))
            .await?;

        let mut runner = GoalRunner::new(initialGoal.clone(), readOnlyTools);
        let goalState = Arc::new(Mutex::new(initialGoal));
        let mut pendingDone: Option<Value> = None;
        let mut fatalErrorFrame: Option<Value> = None;

        let hasRoundZero = !request.input.text().is_empty() || request.input.hasReferences();
        let mut decision = if let Some(paused) =
            pauseDecisionFromSignals(request.entry, signals, &mut fatalErrorFrame)
        {
            paused
        } else if hasRoundZero {
            let step = self
                .runOneGoalRound(
                    request,
                    signals,
                    output,
                    modelId,
                    &goalState,
                    &mut runner,
                    true,
                    request.input.text().into(),
                    NonZeroU16::new(maxRequestsPerRound).unwrap(),
                    None,
                    crate::approval::InitialTurnGuard::default(),
                )
                .await?;
            if let Some(done) = step.done {
                pendingDone = Some(done);
            }
            fatalErrorFrame = step.fatalErrorFrame;
            step.decision
        } else {
            let remaining = runner
                .goal()
                .maxGoalRequests
                .saturating_sub(runner.goal().segmentRequests);
            if remaining == 0 {
                RoundDecision::Pause {
                    reason: PauseReason::RequestBudgetReached,
                    summary: None,
                }
            } else if runner.goal().segmentRounds >= runner.goal().maxGoalRounds {
                RoundDecision::Pause {
                    reason: PauseReason::MaxRoundsReached,
                    summary: None,
                }
            } else {
                RoundDecision::Continue {
                    roundIndex: 1,
                    maxRequests: remaining.min(u32::from(maxRequestsPerRound)) as u16,
                }
            }
        };

        loop {
            match decision {
                RoundDecision::Terminal => {
                    // 工具先写终态，待本轮全部收尾请求完成后只推送一次最终快照。
                    let goal = runner.goal();
                    if let Some(event) = goal.status.terminalEvent() {
                        output
                            .emit(goalEventFrame(event, &projectGoal(goal, false)))
                            .await?;
                    }
                    let terminal = if signals.leaseLost.is_cancelled() {
                        fatalErrorFrame.take().unwrap_or_else(leaseLostErrorFrame)
                    } else if signals.cancelled.is_cancelled() {
                        json!({"type": "done", "cancelled": true})
                    } else if let Some(errFrame) = fatalErrorFrame.take() {
                        errFrame
                    } else {
                        pendingDone.unwrap_or_else(|| json!({"type": "done"}))
                    };
                    output.emit(terminal).await?;
                    return Ok(());
                }
                RoundDecision::Pause { reason, summary } => {
                    let paused = runner.goal().pause(reason, summary, nowIso());
                    let row = encodeGoalRow(GoalEventKind::Paused, GoalActor::Host, &paused);
                    // 应用退出（宿主停服）不写额外状态（G-D10）：磁盘保留 active，读取时投影为「已中断」。
                    let persisted = if signals.shutdown.is_cancelled() {
                        false
                    } else {
                        match self.appendGoalRow(&request.context, &dir, file, row) {
                            Ok(()) => true,
                            Err(err) => {
                                if !matches!(
                                    reason,
                                    PauseReason::TurnError
                                        | PauseReason::PageDetached
                                        | PauseReason::Interrupted
                                ) {
                                    return Err(turnError(err));
                                }
                                tracing::warn!("写入目标暂停状态失败：{err}");
                                false
                            }
                        }
                    };
                    let emittedGoal = if persisted {
                        runner.setGoal(paused.clone());
                        *goalState.lock() = paused.clone();
                        projectGoal(&paused, false)
                    } else {
                        // 停服未写盘或失租等写盘失败时不虚增 revision，按磁盘实际记录投影为非运行暂停态。
                        projectGoal(runner.goal(), false)
                    };
                    output
                        .emit(goalEventFrame(GoalEventKind::Paused, &emittedGoal))
                        .await?;
                    let terminal = if reason == PauseReason::TurnError
                        || (reason == PauseReason::Interrupted && fatalErrorFrame.is_some())
                    {
                        fatalErrorFrame.take().unwrap_or_else(|| {
                            json!({"type": "error", "message": "服务暂时不可用，请稍后再试"})
                        })
                    } else if signals.cancelled.is_cancelled() {
                        json!({"type": "done", "cancelled": true})
                    } else {
                        pendingDone.unwrap_or_else(|| json!({"type": "done"}))
                    };
                    output.emit(terminal).await?;
                    return Ok(());
                }
                RoundDecision::Continue {
                    roundIndex,
                    maxRequests,
                } => {
                    if let Some(paused) =
                        pauseDecisionFromSignals(request.entry, signals, &mut fatalErrorFrame)
                    {
                        decision = paused;
                        continue;
                    }
                    let nextGoal = runner.goal().nextRound(nowIso());
                    let row =
                        encodeGoalRow(GoalEventKind::RoundStarted, GoalActor::Host, &nextGoal);
                    if let Err(err) = self.appendGoalRow(&request.context, &dir, file, row) {
                        if isLeaseLostError(&err) {
                            fatalErrorFrame = Some(leaseLostErrorFrame());
                            decision = RoundDecision::Pause {
                                reason: PauseReason::TurnError,
                                summary: Some("工作区占用已被其他客户端接管".into()),
                            };
                            continue;
                        }
                        return Err(turnError(err));
                    }
                    runner.setGoal(nextGoal.clone());
                    *goalState.lock() = nextGoal.clone();
                    output
                        .emit(goalEventFrame(
                            GoalEventKind::RoundStarted,
                            &projectGoal(&nextGoal, true),
                        ))
                        .await?;

                    let remainingRequests = nextGoal
                        .maxGoalRequests
                        .saturating_sub(nextGoal.segmentRequests);
                    let prompt = continuationPrompt(
                        &nextGoal.goalId,
                        roundIndex,
                        nextGoal.maxGoalRounds,
                        remainingRequests,
                    );
                    let meta = GoalRoundMeta {
                        goalId: nextGoal.goalId.clone(),
                        roundIndex,
                        maxGoalRounds: nextGoal.maxGoalRounds,
                    };
                    let limit =
                        NonZeroU16::new(maxRequests).unwrap_or_else(|| NonZeroU16::new(1).unwrap());
                    let initialGuard =
                        crate::approval::InitialTurnGuard::fromTainted(runner.segmentTainted());
                    let step = self
                        .runOneGoalRound(
                            request,
                            signals,
                            output,
                            modelId,
                            &goalState,
                            &mut runner,
                            false,
                            prompt,
                            limit,
                            Some(meta),
                            initialGuard,
                        )
                        .await?;
                    if let Some(done) = step.done {
                        pendingDone = Some(done);
                    }
                    fatalErrorFrame = step.fatalErrorFrame;
                    decision = step.decision;
                }
            }
        }
    }
}

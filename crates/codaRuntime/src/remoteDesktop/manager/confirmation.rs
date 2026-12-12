//! 本机确认先占用待确认槽位，锁外加载材料，再一次提交替换。
//! 提交之后，审计、通知与启动由独立任务负责，即使 HTTP 请求已经结束也要完成。
use super::*;

struct ReplacedSession {
    sessionId: String,
    worker: Option<Arc<WorkerSession>>,
    startedAt: i64,
    endedAt: i64,
    mediaPath: Option<MediaPath>,
    relayBytes: Option<u64>,
}

struct ApprovedTransition {
    launch: WorkerLaunch,
    replaced: Option<ReplacedSession>,
}

enum ConfirmCommitError {
    Disabled,
    PendingGone,
    InvalidSession,
}

impl ManagerState {
    fn pendingFor(&self, targetId: &str) -> Result<&PendingSlot, ManagerError> {
        let Some(pending) = self.pending.as_ref() else {
            return Err(ManagerError::notFound("没有待确认的远程控制请求"));
        };
        if pending.sessionId != targetId {
            return Err(ManagerError::conflict("待确认请求不匹配或已过期"));
        }
        Ok(pending)
    }

    fn replaceActive(&mut self, targetId: &str) -> Option<ReplacedSession> {
        let now = nowMillis();
        let previous = self.activeSessionId.take().filter(|id| id != targetId)?;
        let session = self.sessions.get_mut(&previous).filter(|s| !s.isClosed())?;
        session.phase = SessionPhase::Closed;
        session.closedAt = Some(now);
        session.offerSdp = None;
        session.notifyClosed();
        let worker = session.worker.take();
        session.pushEvent(
            &json!({
                "type": "closed",
                "sessionId": previous,
                "reason": "replaced_by_new_session",
            }),
            true,
        );
        Some(ReplacedSession {
            sessionId: previous,
            worker,
            startedAt: session.createdAt,
            endedAt: now,
            mediaPath: session.mediaPath,
            relayBytes: session.relayBytes,
        })
    }
}

impl RemoteDesktopManager {
    /// 宿主机本机确认或拒绝待确认会话（`POST /api/remoteDesktop/settings/confirm`）。
    pub async fn hostConfirm(
        self: &Arc<Self>,
        sessionId: &str,
        allow: bool,
        trustDevice: bool,
        modeOverride: Option<SessionMode>,
    ) -> Result<ConfirmSessionResponse, ManagerError> {
        self.expirePendingIfNeeded();

        let targetId = sessionId.trim();
        if targetId.is_empty() {
            return Err(ManagerError::bad("缺少 sessionId 参数"));
        }

        if !allow {
            return self.rejectPending(targetId);
        }

        let pending = self.reserveApproval(targetId)?;
        let mut approvingGuard = ApprovingGuard::new(Arc::clone(self), targetId.to_owned());
        // 锁外仅加载宿主机持久 DTLS 证书材料，在二次锁核对生效前绝不写入设备信任表。
        let hostMaterial = match self.loadHostDtls().await {
            Ok(material) => material,
            Err(err) => {
                self.failApprovingPending(targetId, "host_identity_unavailable", &err);
                approvingGuard.disarm();
                return Err(ManagerError::unavailable(err));
            }
        };

        if !fingerprintsMatch(&hostMaterial.fingerprint, &pending.hostFingerprint) {
            drop(hostMaterial);
            self.failApprovingPending(
                targetId,
                "host_identity_changed",
                "宿主机远程控制证书已发生变化，请重新发起连接",
            );
            approvingGuard.disarm();
            return Err(ManagerError::conflict(
                "宿主机远程控制证书已发生变化，请重新发起连接",
            ));
        }
        let commitResult = self.commitApproval(targetId, modeOverride, &mut approvingGuard);
        let transition = match commitResult {
            Ok(transition) => transition,
            Err(ConfirmCommitError::Disabled) => {
                drop(hostMaterial);
                self.failApprovingPending(targetId, "host_disabled", "宿主机已关闭远程控制");
                approvingGuard.disarm();
                return Err(ManagerError::forbidden("宿主机已关闭远程控制"));
            }
            Err(ConfirmCommitError::PendingGone) => {
                drop(hostMaterial);
                approvingGuard.disarm();
                return Err(ManagerError::conflict("待确认请求已被取消或过期"));
            }
            Err(ConfirmCommitError::InvalidSession) => {
                drop(hostMaterial);
                approvingGuard.disarm();
                return Err(ManagerError::conflict("远控会话状态无效"));
            }
        };

        let (respTx, respRx) = oneshot::channel::<ConfirmSessionResponse>();
        tokio::spawn(Arc::clone(self).finishApproval(
            pending,
            transition,
            trustDevice,
            hostMaterial,
            respTx,
        ));
        respRx
            .await
            .map_err(|_| ManagerError::unavailable("确认流程任务异常中断"))
    }

    fn rejectPending(&self, targetId: &str) -> Result<ConfirmSessionResponse, ManagerError> {
        let rejected = {
            let mut state = self.state.lock();
            let pending = state.pendingFor(targetId)?;
            if pending.approving {
                return Err(ManagerError::conflict(
                    "该远程控制请求正在建立连接，请直接断开",
                ));
            }
            state.pending = None;
            let now = nowMillis();
            let startedAt = if let Some(session) = state.sessions.get_mut(targetId) {
                session.phase = SessionPhase::Closed;
                session.closedAt = Some(now);
                session.offerSdp = None;
                session.notifyClosed();
                session.pushEvent(
                    &json!({
                        "type": "rejected",
                        "sessionId": targetId,
                        "reason": "host_rejected",
                    }),
                    false,
                );
                session.pushEvent(
                    &json!({
                        "type": "closed",
                        "sessionId": targetId,
                        "reason": "host_rejected",
                    }),
                    true,
                );
                session.createdAt
            } else {
                now
            };
            (startedAt, now)
        };

        self.finishAuditAsync(targetId, rejected.0, rejected.1, "rejected", None, None);
        self.broadcastHostEvent(&json!({
            "type": "pendingCleared",
            "sessionId": targetId,
            "reason": "host_rejected",
        }));
        Ok(ConfirmSessionResponse {
            ok: true,
            sessionId: targetId.to_owned(),
            allowed: false,
            trusted: false,
            warning: None,
        })
    }

    fn reserveApproval(&self, targetId: &str) -> Result<PendingSessionSummary, ManagerError> {
        let mut state = self.state.lock();
        let now = nowMillis();
        let pending = state.pendingFor(targetId)?;
        if pending.expiresAt <= now {
            return Err(ManagerError::conflict("该远程控制确认请求已超时"));
        }
        if pending.approving {
            return Err(ManagerError::conflict("该远程控制请求正在确认处理中"));
        }
        let Some(session) = state.sessions.get(targetId) else {
            state.pending = None;
            return Err(ManagerError::notFound("待确认的远程控制会话不存在"));
        };
        let summary = session.pendingSummary();
        if let Some(pending) = state.pending.as_mut() {
            pending.approving = true;
        }
        Ok(summary)
    }

    fn commitApproval(
        &self,
        targetId: &str,
        modeOverride: Option<SessionMode>,
        approvingGuard: &mut ApprovingGuard,
    ) -> Result<ApprovedTransition, ConfirmCommitError> {
        let mut state = self.state.lock();
        if !self.settings.get().enabled {
            return Err(ConfirmCommitError::Disabled);
        }
        if state
            .pending
            .as_ref()
            .is_none_or(|p| p.sessionId != targetId)
        {
            return Err(ConfirmCommitError::PendingGone);
        }
        state.pending = None;
        if state
            .sessions
            .get(targetId)
            .is_none_or(|s| s.isClosed() || s.offerSdp.is_none())
        {
            return Err(ConfirmCommitError::InvalidSession);
        }
        let replaced = state.replaceActive(targetId);
        let session = state
            .sessions
            .get_mut(targetId)
            .expect("validated pending session exists");
        // 本机可以降为仅查看，不能给原本只申请查看的请求追加控制权限。
        let mode = match modeOverride {
            Some(SessionMode::ViewOnly) => SessionMode::ViewOnly,
            _ => session.mode,
        };
        let launch = session.approve(mode, false, None);
        state.activeSessionId = Some(targetId.to_owned());
        approvingGuard.disarm();
        Ok(ApprovedTransition { launch, replaced })
    }

    async fn saveTrust(&self, pending: PendingSessionSummary) -> Option<String> {
        let trustDays = self.settings.get().trustDays;
        let security = Arc::clone(&self.security);
        let result = tokio::task::spawn_blocking(move || {
            security.trustDevice(
                &pending.accountKey,
                &pending.viewerFingerprint,
                &pending.hostFingerprint,
                &pending.selfReportedName,
                trustDays,
            )
        })
        .await;
        let warnMsg = match result {
            Ok(Ok(_)) => return None,
            Ok(Err(err)) => format!("已允许本次连接，但保存已信任设备失败：{err}"),
            Err(_) => "已允许本次连接，但保存已信任设备任务异常".to_owned(),
        };
        tracing::warn!("[remoteDesktop] {warnMsg}");
        self.broadcastHostEvent(&json!({
            "type":"warning",
            "code":"trust_save_failed",
            "sessionId":pending.sessionId,
            "message":warnMsg,
        }));
        Some(warnMsg)
    }

    fn confirmActive(&self, launch: &WorkerLaunch, trusted: bool) -> Option<ActiveSessionSummary> {
        let mut state = self.state.lock();
        if state.activeSessionId.as_ref() != Some(&launch.sessionId) {
            return None;
        }
        let session = state
            .sessions
            .get_mut(&launch.sessionId)
            .filter(|s| !s.isClosed())?;
        session.trusted = trusted;
        session.confirmed(launch.initialMode);
        Some(session.activeSummary())
    }

    async fn finishApproval(
        self: Arc<Self>,
        pending: PendingSessionSummary,
        transition: ApprovedTransition,
        trustDevice: bool,
        hostMaterial: HostDtlsMaterial,
        respTx: oneshot::Sender<ConfirmSessionResponse>,
    ) {
        let launch = transition.launch;
        let sid = launch.sessionId.clone();
        self.broadcastHostEvent(&json!({
            "type": "pendingCleared",
            "sessionId": sid,
            "reason": "approved",
        }));

        // 清理被取代的旧会话（审计、通知、强杀旧 worker）。
        if let Some(old) = transition.replaced {
            self.finishAuditAsync(
                &old.sessionId,
                old.startedAt,
                old.endedAt,
                "replaced",
                old.mediaPath,
                old.relayBytes,
            );
            self.broadcastHostEvent(&json!({
                "type": "sessionClosed",
                "sessionId": old.sessionId,
                "reason": "replaced_by_new_session",
            }));
            if let Some(worker) = old.worker {
                stopWorkerAsync(worker, "replaced_by_new_session").await;
            }
        }
        let warning = if trustDevice {
            self.saveTrust(pending).await
        } else {
            None
        };
        let effectiveTrusted = trustDevice && warning.is_none();
        let response = ConfirmSessionResponse {
            ok: true,
            sessionId: sid.clone(),
            allowed: true,
            trusted: effectiveTrusted,
            warning,
        };

        // 等待持久化和旧进程结束时，主人可能已经主动断开了新会话。
        let Some(activeSummary) = self.confirmActive(&launch, effectiveTrusted) else {
            drop(hostMaterial);
            let _ = respTx.send(response);
            return;
        };

        let approvedMode = launch.initialMode;
        let secAudit = Arc::clone(&self.security);
        let auditId = sid.clone();
        let auditOutcome = if effectiveTrusted {
            "approved_and_trusted"
        } else if trustDevice {
            "approved_trust_save_failed"
        } else {
            "approved"
        };
        tokio::task::spawn_blocking(move || {
            let _ = secAudit.updateAudit(&auditId, |entry| {
                entry.mode = approvedMode;
                entry.outcome = auditOutcome.to_owned();
            });
        });

        self.broadcastHostEvent(&json!({
            "type": "sessionUpdated",
            "activeSession": activeSummary,
        }));
        let _ = respTx.send(response);
        self.launchWorker(hostMaterial, launch).await;
    }
}

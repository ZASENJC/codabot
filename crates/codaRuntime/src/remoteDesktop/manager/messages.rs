//! 按会话和工作进程代号接收事件。锁内只更新记录并截取快照，锁外再通知、写审计及等待进程退出。
use super::*;

struct WorkerMessages<'a> {
    manager: &'a Arc<RemoteDesktopManager>,
    sessionId: &'a str,
    generation: u64,
}

struct PeerMismatch {
    code: &'static str,
    worker: Option<Arc<WorkerSession>>,
    startedAt: i64,
    endedAt: i64,
    relayBytes: Option<u64>,
}

struct ConnectionUpdate {
    summary: ActiveSessionSummary,
    trustedTouch: Option<(String, String, String)>,
    relayUpgrade: Option<(Arc<WorkerSession>, watch::Receiver<bool>)>,
}

impl SessionRecord {
    fn rejectPeer(&mut self, code: &'static str, message: &str) -> PeerMismatch {
        let now = nowMillis();
        self.phase = SessionPhase::Closed;
        self.closedAt = Some(now);
        self.notifyClosed();
        let worker = self.worker.take();
        self.pushEvent(
            &json!({
                "type": "error",
                "sessionId": self.sessionId,
                "code": code,
                "message": message,
            }),
            false,
        );
        self.pushEvent(
            &json!({
                "type": "closed",
                "sessionId": self.sessionId,
                "reason": code,
            }),
            true,
        );
        PeerMismatch {
            code,
            worker,
            startedAt: self.createdAt,
            endedAt: now,
            relayBytes: self.relayBytes,
        }
    }

    // 连接就绪和本次口令确认可以先后到达。两者齐备后才更新可信设备记录和中转状态。
    fn connectionUpdate(&mut self) -> ConnectionUpdate {
        let ready = self.phase == SessionPhase::Connected && self.pinVerified;
        let trustedTouch = (ready && self.trusted).then(|| {
            (
                self.accountKey.clone(),
                self.viewerFingerprint.clone(),
                self.hostFingerprint.clone(),
            )
        });
        let relayUpgrade = if ready
            && self.relaySource == Some(RelaySource::SelfHosted)
            && !self.relayUpgradedToFull
            && let Some(worker) = self.worker.clone()
        {
            self.relayUpgradedToFull = true;
            self.relayRefreshStarted = true;
            Some((worker, self.closeTx.subscribe()))
        } else {
            None
        };
        ConnectionUpdate {
            summary: self.activeSummary(),
            trustedTouch,
            relayUpgrade,
        }
    }
}

impl RemoteDesktopManager {
    pub(super) async fn superviseWorkerEvents(
        self: Arc<Self>,
        sessionId: String,
        generation: u64,
        mut eventRx: mpsc::UnboundedReceiver<WorkerEvent>,
    ) {
        let messages = WorkerMessages {
            manager: &self,
            sessionId: &sessionId,
            generation,
        };
        while let Some(event) = eventRx.recv().await {
            match event {
                WorkerEvent::Message(msg) => {
                    if messages.handleWorkerMessage(msg).await {
                        break;
                    }
                }
                WorkerEvent::Exited {
                    unexpected,
                    exitCode: _,
                } => {
                    self.handleWorkerExited(&sessionId, generation, unexpected)
                        .await;
                    break;
                }
            }
        }
    }
}

impl WorkerMessages<'_> {
    // None 表示旧进程或会话已结束。状态变更和清空活跃槽必须共用一把锁。
    fn update<T>(&self, change: impl FnOnce(&mut SessionRecord) -> T) -> Option<T> {
        let mut state = self.manager.state.lock();
        let session = state.sessions.get_mut(self.sessionId)?;
        if session.isClosed() || session.workerGeneration != self.generation {
            return None;
        }
        let result = change(session);
        if session.isClosed() && state.activeSessionId.as_deref() == Some(self.sessionId) {
            state.activeSessionId = None;
        }
        Some(result)
    }

    fn publish(&self, summary: &ActiveSessionSummary) {
        self.manager
            .broadcastHostEvent(&json!({"type":"sessionUpdated","activeSession":summary}));
    }

    fn recordPath(&self, mediaPath: MediaPath, connected: bool) {
        let security = Arc::clone(&self.manager.security);
        let sid = self.sessionId.to_owned();
        tokio::task::spawn_blocking(move || {
            let _ = security.updateAudit(&sid, |entry| {
                entry.mediaPath = Some(mediaPath);
                if connected {
                    entry.outcome = "connected".to_owned();
                }
            });
        });
    }

    fn applyConnectionUpdate(&self, update: ConnectionUpdate) -> ActiveSessionSummary {
        if let Some((acct, vfp, hfp)) = update.trustedTouch {
            let security = Arc::clone(&self.manager.security);
            tokio::task::spawn_blocking(move || {
                security.touchTrusted(&acct, &vfp, &hfp);
            });
        }
        if let Some((worker, closeRx)) = update.relayUpgrade {
            let manager = Arc::clone(self.manager);
            let sid = self.sessionId.to_owned();
            tokio::spawn(async move {
                manager
                    .upgradeBootstrapRelayAndStartRefresh(sid, worker, closeRx)
                    .await;
            });
        }
        update.summary
    }

    async fn finishMismatch(&self, closed: PeerMismatch) {
        self.manager.finishAuditAsync(
            self.sessionId,
            closed.startedAt,
            closed.endedAt,
            closed.code,
            None,
            closed.relayBytes,
        );
        self.manager.broadcastHostEvent(&json!({
            "type":"sessionClosed","sessionId": self.sessionId,"reason": closed.code,
        }));
        if let Some(worker) = closed.worker {
            stopWorkerAsync(worker, closed.code).await;
        }
    }

    async fn answer(&self, sdp: String, hostFingerprint: String) -> bool {
        let sdpFpResult = extractSdpFingerprint(&sdp);
        let action = self.update(|session| {
            let valid = sdpFpResult
                .as_ref()
                .is_ok_and(|sdpFp| fingerprintsMatch(sdpFp, &session.hostFingerprint))
                && fingerprintsMatch(&hostFingerprint, &session.hostFingerprint);

            if valid {
                session.pushEvent(
                    &json!({
                        "type": "answer",
                        "sessionId": self.sessionId,
                        "sdp": sdp,
                        "hostFingerprint": session.hostFingerprint,
                    }),
                    false,
                );
                None
            } else {
                Some(session.rejectPeer(
                    "host_fingerprint_mismatch",
                    "宿主机应答证书指纹校验失败，已中止会话",
                ))
            }
        });
        match action {
            None => true,
            Some(None) => false,
            Some(Some(rejected)) => {
                self.finishMismatch(rejected).await;
                true
            }
        }
    }

    async fn connected(
        &self,
        remoteFingerprint: String,
        mediaPath: MediaPath,
        encoder: String,
        hardwareEncode: bool,
        captureBackend: String,
    ) -> bool {
        let action = self.update(|session| {
            if !fingerprintsMatch(&remoteFingerprint, &session.viewerFingerprint) {
                return Err(session.rejectPeer(
                    "fingerprint_mismatch",
                    "DTLS 握手查看端证书指纹不匹配，已强制断开",
                ));
            }
            session.phase = SessionPhase::Connected;
            session.mediaPath = Some(mediaPath);
            session.encoder = Some(encoder.clone());
            session.hardwareEncode = Some(hardwareEncode);
            session.captureBackend = Some(captureBackend.clone());
            // 首轮建连完成后清理已消费的 Answer / Candidate 缓冲，防止后续 ICE restart 重开事件流时重放旧 Answer。
            session.eventBuffer.clear();
            session.pushEvent(
                &json!({
                    "type": "state",
                    "sessionId": self.sessionId,
                    "state": "connected",
                    "mediaPath": mediaPath,
                    "encoder": encoder,
                    "hardwareEncode": hardwareEncode,
                    "captureBackend": captureBackend,
                }),
                false,
            );
            Ok(session.connectionUpdate())
        });
        match action {
            None => true,
            Some(Err(rejected)) => {
                self.finishMismatch(rejected).await;
                true
            }
            Some(Ok(update)) => {
                let summary = self.applyConnectionUpdate(update);
                self.recordPath(mediaPath, true);
                self.publish(&summary);
                false
            }
        }
    }

    fn modeChanged(&self, mode: SessionMode, controlAllowed: bool, hostPausedControl: bool) -> bool {
        let Some(summary) = self.update(|session| {
            session.controlAllowed &= controlAllowed;
            session.mode = mode;
            if session.pinVerified {
                session.desiredMode = mode;
            }
            session.hostPausedControl = hostPausedControl;
            session.activeSummary()
        }) else {
            return true;
        };
        if mode == SessionMode::Control {
            let sec = Arc::clone(&self.manager.security);
            let sid = self.sessionId.to_owned();
            tokio::task::spawn_blocking(move || {
                let _ = sec.updateAudit(&sid, |entry| entry.mode = SessionMode::Control);
            });
        }
        self.publish(&summary);
        false
    }

    fn pinVerified(&self) -> bool {
        let Some((update, worker)) = self.update(|session| {
            let requestedMode = if session.controlAllowed && !session.hostPausedControl {
                session.desiredMode
            } else {
                SessionMode::ViewOnly
            };
            session.pinVerified = true;
            session.pinChallengeActive = None;
            session.mode = requestedMode;
            (session.connectionUpdate(), session.worker.clone())
        }) else {
            return true;
        };
        let summary = self.applyConnectionUpdate(update);
        if let Some(worker) = worker {
            let _ = worker.send(HostToWorker::PinAuthResult {
                ok: true,
                mode: summary.mode,
                controlAllowed: summary.controlAllowed,
                message: None,
                nextChallenge: None,
                retryAfterSecs: None,
                remainingAttempts: None,
                closeSession: false,
            });
        }
        self.publish(&summary);
        false
    }

    fn warnPin(&self, code: &str, message: &str) {
        self.manager.broadcastHostEvent(&json!({
            "type":"warning",
            "code":code,
            "sessionId":self.sessionId,
            "message":message,
        }));
    }

    async fn pinProof(&self, proof: String) -> bool {
        let Some(context) = self.update(|session| {
            if session.pinVerified {
                return None;
            }
            let challenge = session.pinChallengeActive.take()?;
            Some((
                challenge,
                session.viewerFingerprint.clone(),
                session.hostFingerprint.clone(),
                session.worker.clone(),
            ))
        }) else {
            return true;
        };
        let Some((challenge, viewerFp, hostFp, worker)) = context else {
            return false;
        };
        let sec = Arc::clone(&self.manager.security);
        let outcome = tokio::task::spawn_blocking(move || {
            sec.verifyUnattendedPinProof(&challenge, &viewerFp, &hostFp, &proof)
        })
        .await
        .unwrap_or_else(|_| Err("校验无人值守密码任务异常".to_owned()));
        let reply = match outcome {
            Ok(PinVerifyOutcome::Verified) => return self.pinVerified(),
            Ok(PinVerifyOutcome::Mismatch {
                remainingAttempts,
                softLocked,
                hardLocked,
                retryAfterSecs,
            }) => self.pinMismatch(remainingAttempts, softLocked, hardLocked, retryAfterSecs),
            Ok(PinVerifyOutcome::SoftLocked { retryAfterSecs }) => {
                let message =
                    "无人值守密码处于 15 分钟锁定状态，请稍后再试或于宿主机解锁".to_owned();
                self.warnPin("pin_locked", &message);
                pinRefusal(message, Some(retryAfterSecs), Some(0))
            }
            Ok(PinVerifyOutcome::HardLocked) => {
                let message = "无人值守密码已停用，请在宿主机本机解锁后再试".to_owned();
                self.warnPin("pin_hard_locked", &message);
                pinRefusal(message, None, Some(0))
            }
            Ok(PinVerifyOutcome::NotConfigured) => pinRefusal(
                "宿主机未配置有效的无人值守密码，会话已断开".to_owned(),
                None,
                None,
            ),
            Err(message) => pinRefusal(message, None, None),
        };
        if let Some(worker) = worker {
            let _ = worker.send(reply);
        }
        false
    }

    fn pinMismatch(
        &self,
        remainingAttempts: u32,
        softLocked: bool,
        hardLocked: bool,
        retryAfterSecs: Option<u64>,
    ) -> HostToWorker {
        let nextChallenge = if !softLocked && !hardLocked {
            generateRandomHex32().ok()
        } else {
            None
        };
        if let Some(ref next) = nextChallenge {
            let _ = self.update(|session| session.pinChallengeActive = Some(next.clone()));
        }
        let (msg, warnCode) = if hardLocked {
            (
                "无人值守密码累计输错已达 10 次并已停用，须在宿主机本机解锁".to_owned(),
                "pin_hard_locked",
            )
        } else if softLocked {
            (
                "无人值守密码连续输错 5 次，已锁定 15 分钟".to_owned(),
                "pin_locked",
            )
        } else {
            (
                format!("无人值守密码错误，还可尝试 {remainingAttempts} 次"),
                "pin_mismatch",
            )
        };

        let secAudit = Arc::clone(&self.manager.security);
        let sid = self.sessionId.to_owned();
        tokio::task::spawn_blocking(move || {
            let _ = secAudit.updateAudit(&sid, |entry| {
                entry.outcome = warnCode.to_owned();
            });
        });
        self.warnPin(warnCode, &msg);
        HostToWorker::PinAuthResult {
            ok: false,
            mode: SessionMode::ViewOnly,
            controlAllowed: false,
            message: Some(msg),
            nextChallenge,
            retryAfterSecs,
            remainingAttempts: Some(remainingAttempts),
            closeSession: softLocked || hardLocked,
        }
    }

    /// 返回 true 表示会话已终止，可退出监听循环。
    async fn handleWorkerMessage(&self, msg: WorkerToHost) -> bool {
        match msg {
            WorkerToHost::Answer {
                sdp,
                hostFingerprint,
            } => self.answer(sdp, hostFingerprint).await,
            WorkerToHost::Candidate {
                candidate,
                sdpMid,
                sdpMLineIndex,
            } => self
                .update(|session| {
                    session.pushEvent(
                        &json!({
                            "type":"candidate","sessionId":self.sessionId,
                            "candidate":candidate,"sdpMid":sdpMid,"sdpMLineIndex":sdpMLineIndex,
                        }),
                        false,
                    );
                })
                .is_none(),
            WorkerToHost::Connected {
                remoteFingerprint,
                mediaPath,
                encoder,
                hardwareEncode,
                captureBackend,
            } => {
                self.connected(
                    remoteFingerprint,
                    mediaPath,
                    encoder,
                    hardwareEncode,
                    captureBackend,
                )
                .await
            }
            WorkerToHost::MediaPathChanged { mediaPath } => {
                let Some(summary) = self.update(|session| {
                    session.mediaPath = Some(mediaPath);
                    session.activeSummary()
                }) else {
                    return true;
                };
                self.recordPath(mediaPath, false);
                self.publish(&summary);
                false
            }
            WorkerToHost::ControlOpen => {
                let Some(summary) = self.update(|session| {
                    session.controlOpen = true;
                    session.activeSummary()
                }) else {
                    return true;
                };
                self.publish(&summary);
                false
            }
            WorkerToHost::PinProof { proof } => self.pinProof(proof).await,
            WorkerToHost::ModeChanged {
                mode,
                controlAllowed,
                hostPausedControl,
            } => self.modeChanged(mode, controlAllowed, hostPausedControl),
            WorkerToHost::Stats {
                fps,
                bitrateBps,
                encodeMs,
                width,
                height,
                framesSent,
                absCaptureTimeEnabled,
                relayBytes,
            } => {
                // 统计帧不改变监听寿命，过时代号直接忽略。
                let _ = self.update(|session| {
                    if let Some(bytes) = relayBytes {
                        session.relayBytes = Some(bytes);
                    }
                    session.lastStats = Some(SessionStatsSnapshot {
                        fps,
                        bitrateBps,
                        encodeMs,
                        width,
                        height,
                        framesSent,
                        absCaptureTimeEnabled,
                        relayBytes: session.relayBytes,
                    });
                });
                false
            }
            WorkerToHost::Error { code, message } => {
                let cleanCode = if code.trim().is_empty() {
                    "worker_error".to_owned()
                } else {
                    code.trim().to_owned()
                };
                let cleanMsg = if message.trim().is_empty() {
                    "宿主机媒体工作进程发生错误，会话已断开".to_owned()
                } else {
                    message.trim().to_owned()
                };
                self.manager
                    .closeSessionFromWorker(
                        self.sessionId,
                        self.generation,
                        &cleanCode,
                        Some((&cleanCode, &cleanMsg)),
                    )
                    .await;
                true
            }
            WorkerToHost::Closed { reason } => {
                let cleanReason = if reason.trim().is_empty() {
                    "worker_closed".to_owned()
                } else {
                    reason.trim().to_owned()
                };
                self.manager
                    .closeSessionFromWorker(self.sessionId, self.generation, &cleanReason, None)
                    .await;
                true
            }
        }
    }
}

fn pinRefusal(
    message: String,
    retryAfterSecs: Option<u64>,
    remainingAttempts: Option<u32>,
) -> HostToWorker {
    HostToWorker::PinAuthResult {
        ok: false,
        mode: SessionMode::ViewOnly,
        controlAllowed: false,
        message: Some(message),
        nextChallenge: None,
        retryAfterSecs,
        remainingAttempts,
        closeSession: true,
    }
}

//! 会话申请。锁外读取设备与平台信息，写入会话表之前再检查可用性。
use super::*;

enum Created {
    Pending(PendingSessionSummary),
    Approved(ActiveSessionSummary, WorkerLaunch),
}

impl ManagerState {
    fn checkPendingSlot(&self, now: i64) -> Result<(), ManagerError> {
        if let Some(pending) = self.pending.as_ref()
            && (pending.approving || pending.expiresAt > now)
        {
            return Err(ManagerError::conflict(
                "宿主机正等待另一台设备确认，请稍后再试",
            ));
        }
        Ok(())
    }
}

impl SessionRecord {
    fn fromOffer(
        response: &CreateSessionResponse,
        accountKey: String,
        selfReportedDeviceName: String,
        display: (Option<String>, Vec<String>),
        viewport: (u32, u32),
        offerSdp: String,
        now: i64,
    ) -> Self {
        let (viewportWidth, viewportHeight) = viewport;
        Self {
            sessionId: response.sessionId.clone(),
            accountKey,
            viewerFingerprint: response.viewerFingerprint.clone(),
            hostFingerprint: response.hostFingerprint.clone(),
            shortCode: response.shortCode.clone(),
            selfReportedDeviceName,
            mode: response.mode,
            desiredMode: response.mode,
            controlAllowed: false,
            hostPausedControl: false,
            pinVerified: true,
            pinChallengeActive: None,
            displayId: display.0,
            videoCodecs: display.1,
            viewportWidth,
            viewportHeight,
            offerSdp: Some(offerSdp),
            phase: SessionPhase::Pending,
            trusted: false,
            willReplaceActive: false,
            createdAt: now,
            expiresAt: Some(response.expiresAt),
            closedAt: None,
            controlOpen: false,
            mediaPath: None,
            relaySource: None,
            relayAcquireCount: 0,
            relayBytes: None,
            relayUpgradedToFull: false,
            relayRefreshStarted: false,
            closeTx: watch::channel(false).0,
            encoder: None,
            hardwareEncode: None,
            captureBackend: None,
            lastStats: None,
            bufferedViewerCandidates: Vec::new(),
            eventBuffer: VecDeque::new(),
            activeStream: None,
            worker: None,
            workerGeneration: 0,
        }
    }

    fn audit(&self, outcome: &str) -> AuditEntry {
        AuditEntry {
            id: self.sessionId.clone(),
            accountKey: self.accountKey.clone(),
            viewerFingerprint: self.viewerFingerprint.clone(),
            selfReportedDeviceName: self.selfReportedDeviceName.clone(),
            startedAt: self.createdAt,
            endedAt: None,
            durationMs: None,
            mediaPath: None,
            relayBytes: None,
            mode: self.mode,
            outcome: outcome.to_owned(),
        }
    }
}

impl RemoteDesktopManager {
    /// 创建远控会话（`POST /api/remoteDesktop/sessions`），立即返回，绝不阻塞等待本机确认。
    pub async fn createSession(
        self: &Arc<Self>,
        accountKey: String,
        request: CreateSessionRequest,
        headerDeviceName: Option<&str>,
    ) -> Result<CreateSessionResponse, ManagerError> {
        if self.shuttingDown.load(Ordering::Acquire) {
            return Err(ManagerError::unavailable(
                "宿主机正在关闭，无法建立远控会话",
            ));
        }

        self.expirePendingIfNeeded();

        let settings = self.settings.get();
        if !settings.enabled {
            return Err(ManagerError::forbidden("宿主机未开启远程控制"));
        }
        let offerSdp = request.offerSdp;
        if offerSdp.trim().is_empty() || offerSdp.len() > maxOfferSdpBytes {
            return Err(ManagerError::bad("SDP Offer 无效或超出长度上限"));
        }
        let viewerFingerprint = extractSdpFingerprint(&offerSdp).map_err(ManagerError::bad)?;

        let viewport = normalizeViewport(request.viewport)?;
        let displayId = normalizeDisplayId(request.displayId)?;
        let deviceName = sanitizeDeviceName(
            request
                .viewerName
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    request
                        .deviceName
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                })
                .or(headerDeviceName)
                .unwrap_or_default(),
        );

        {
            let mut state = self.state.lock();
            checkRateLimit(&mut state.rateLimits, &accountKey)?;
            state.checkPendingSlot(nowMillis())?;
        }

        // 在限频之后复核可变的系统权限，不让过期的探测结果放行新会话。
        if request.videoCodecs.len() > 4 || displayId.as_deref() == Some("virtual") {
            return Err(ManagerError::bad("会话媒体参数无效"));
        }
        let mut videoCodecs = Vec::new();
        if !cfg!(windows) || !request.videoCodecs.is_empty() || displayId.is_some() {
            let probe = self.getProbe(!cfg!(windows) || displayId.is_some()).await;
            if displayId.as_ref().is_some_and(|id| !probe.displays.iter().any(|d| d.id == *id)) {
                return Err(ManagerError::bad("所选显示器已不可用"));
            }
            for (codec, name) in [(VideoCodec::Av1, "av1"), (VideoCodec::Hevc, "hevc")] {
                if request.videoCodecs.contains(&codec) && probe.videoCodecs.contains(&codec) {
                    videoCodecs.push(name.to_owned());
                }
            }
            if !probe.supported || (request.mode == SessionMode::Control && !probe.controlSupported) {
                return Err(ManagerError::unavailable(
                    probe.platformNote.unwrap_or_else(|| "当前桌面不支持请求的远控模式".into()),
                ));
            }
        }

        // 在锁外加载宿主机权威设备标识与持久 DTLS 证书材料。
        let hostDeviceId = self.resolveHostDeviceId().await;
        let hostMaterial = self
            .loadHostDtls()
            .await
            .map_err(ManagerError::unavailable)?;
        let hostFingerprint = hostMaterial.fingerprint.clone();
        let shortCode =
            deriveShortCode(&hostFingerprint, &viewerFingerprint).map_err(ManagerError::bad)?;
        let gate = self
            .initialGate(
                &accountKey,
                &viewerFingerprint,
                &hostFingerprint,
                request.requireHostConfirm,
            )
            .await?;
        let sessionId = Uuid::new_v4().to_string();
        let now = nowMillis();
        let mut response = CreateSessionResponse {
            sessionId,
            state: "pending",
            hostDeviceId,
            hostFingerprint,
            viewerFingerprint,
            shortCode,
            mode: request.mode,
            trusted: false,
            pinRequired: false,
            willReplaceActive: false,
            expiresAt: now.saturating_add(pendingConfirmTimeoutMs),
            iceServers: buildInitialStunIceServers(&settings),
        };
        let record = SessionRecord::fromOffer(
            &response, accountKey, deviceName, (displayId, videoCodecs), viewport, offerSdp, now,
        );
        let hardLocked = matches!(gate, Some(UnattendedGateState::HardLocked));
        match self.registerSession(record, gate, &mut response)? {
            Created::Pending(summary) => {
                drop(hostMaterial);
                self.announcePending(summary, hardLocked);
            }
            Created::Approved(active, launch) => {
                self.broadcastHostEvent(&json!({"type":"sessionUpdated","activeSession":active}));
                tokio::spawn(Arc::clone(self).launchWorker(hostMaterial, launch));
            }
        }
        Ok(response)
    }

    // None 表示必须在本机确认。读取任务未正常结束时同样回到本机确认。
    async fn initialGate(
        &self,
        account: &str,
        viewer: &str,
        host: &str,
        requireHostConfirm: bool,
    ) -> Result<Option<UnattendedGateState>, ManagerError> {
        let security = Arc::clone(&self.security);
        let account = account.to_owned();
        let viewer = viewer.to_owned();
        let host = host.to_owned();
        tokio::task::spawn_blocking(move || {
            if requireHostConfirm || !security.isTrusted(&account, &viewer, &host) {
                return Ok(None);
            }
            security.checkUnattendedPinGate().map(Some)
        })
        .await
        .unwrap_or(Ok(None))
        .map_err(ManagerError::unavailable)
    }

    fn rejectLocked(&self, record: &SessionRecord, retryAfterSecs: u64) -> ManagerError {
        let waitMinutes = retryAfterSecs.div_ceil(60).max(1);
        let rejectMsg = format!(
            "无人值守密码连续输错过多已暂时锁定，请在约 {waitMinutes} 分钟后再试或于宿主机本机解锁"
        );
        let mut entry = record.audit("pin_soft_locked");
        entry.endedAt = Some(record.createdAt);
        entry.durationMs = Some(0);
        self.recordAuditAsync(entry);
        self.broadcastHostEvent(&json!({
            "type": "warning",
            "code": "pin_locked",
            "sessionId": record.sessionId,
            "message": rejectMsg,
        }));
        ManagerError::withCode(StatusCode::LOCKED, "PIN_LOCKED", rejectMsg)
    }

    fn registerSession(
        &self,
        mut record: SessionRecord,
        gate: Option<UnattendedGateState>,
        response: &mut CreateSessionResponse,
    ) -> Result<Created, ManagerError> {
        let (automatic, challenge) = match gate {
            Some(UnattendedGateState::SoftLocked { retryAfterSecs }) => {
                return Err(self.rejectLocked(&record, retryAfterSecs));
            }
            Some(UnattendedGateState::Ready {
                challenge,
                saltHex,
                iterations,
            }) => (
                true,
                Some(PinChallengeSpec {
                    challenge,
                    saltHex,
                    iterations,
                }),
            ),
            Some(UnattendedGateState::NotConfigured) => {
                (record.mode == SessionMode::ViewOnly, None)
            }
            Some(UnattendedGateState::HardLocked) | None => (false, None),
        };
        let now = record.createdAt;
        let sessionId = &response.sessionId;
        let mut state = self.state.lock();
        if !self.settings.get().enabled {
            return Err(ManagerError::forbidden("宿主机未开启远程控制"));
        }
        state.checkPendingSlot(now)?;
        let hasActive = state.activeSessionId.is_some();
        let created = if automatic && !hasActive {
            response.state = "approved";
            response.trusted = true;
            response.pinRequired = challenge.is_some();
            response.expiresAt = 0;
            let launch = record.approve(response.mode, true, challenge);
            record.pushEvent(
                &json!({
                    "type":"state",
                    "sessionId":sessionId,
                    "state":"approved",
                    "hostFingerprint":response.hostFingerprint,
                    "shortCode":response.shortCode,
                    "pinRequired":response.pinRequired,
                    "mode":response.mode,
                }),
                false,
            );
            record.confirmed(response.mode);
            state.activeSessionId = Some(sessionId.clone());
            Created::Approved(record.activeSummary(), launch)
        } else {
            response.willReplaceActive = hasActive;
            record.willReplaceActive = hasActive;
            record.pushEvent(
                &json!({
                    "type":"state",
                    "sessionId":sessionId,
                    "state":"pending",
                    "hostFingerprint":response.hostFingerprint,
                    "shortCode":response.shortCode,
                    "expiresAt":response.expiresAt,
                    "willReplaceActive":hasActive,
                }),
                false,
            );
            state.pending = Some(PendingSlot {
                sessionId: sessionId.clone(),
                expiresAt: response.expiresAt,
                approving: false,
            });
            Created::Pending(record.pendingSummary())
        };
        let audit = record.audit(if response.trusted {
            "approved_trusted"
        } else {
            "pending"
        });
        state.sessions.insert(sessionId.clone(), record);
        state.pruneClosedSessions(now);
        drop(state);
        self.recordAuditAsync(audit);
        Ok(created)
    }

    fn announcePending(self: &Arc<Self>, summary: PendingSessionSummary, hardLocked: bool) {
        let sessionId = &summary.sessionId;
        if hardLocked {
            self.broadcastHostEvent(&json!({
                        "type": "warning",
                        "code": "pin_hard_locked",
                        "sessionId": sessionId,
                        "message": "无人值守密码累计输错已达上限并停用，本次连接已转为本机确认，请在设置中解锁",
                    }));
        }
        self.broadcastHostEvent(&json!({
            "type": "pending",
            "pending": summary,
        }));
        // 唤醒无窗常驻的宿主机窗口以展示确认弹窗。
        (self.activateWindow)();

        // 启动 60 秒确认超时定时器。
        let manager = Arc::clone(self);
        let pendingId = sessionId.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(pendingConfirmTimeoutMs as u64)).await;
            manager.timeoutPendingSession(&pendingId);
        });
    }
}

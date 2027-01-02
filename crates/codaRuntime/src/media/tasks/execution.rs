//! 执行一份已登记的本地任务。提交、恢复和下载始终使用同一后端。
use super::*;

struct LocalRun {
    transport: CompatTransport,
    model: Value,
    request: Value,
    mediaType: String,
    vendor: &'static str,
    musicPolicy: bool,
    upstream: Arc<Mutex<Option<String>>>,
}

async fn verifyAccount(
    account: &DesktopAccountAuthority,
    snapshot: &DesktopAccountSnapshot,
) -> Result<(), MediaFailure> {
    account
        .assertAccountSnapshot(snapshot)
        .await
        .map_err(|_| MediaFailure::conflict("提交任务的账号已切换，请切回原账号后查询"))
}

impl WorkspaceState {
    async fn recordUpstream(&self, requestId: &str, tid: String) {
        if let Some(task) = self.tasks.lock().await.get_mut(requestId) {
            task.upstreamTaskId = Some(tid);
            task.updatedAt = nowMillis();
        }
    }
}

impl ActiveReservation {
    /// 移动原有预留。任务正常返回或在首次轮询前被取消，都会释放原登记。
    pub(super) fn spawn(self, project: DesktopProjectInfo, recovery: bool, allowCustom: bool) {
        tokio::spawn(async move {
            if self.engine.stopped.is_cancelled() {
                return;
            }
            if let Err(err) = self.engine.background.check() {
                let _ = self
                    .engine
                    .finalizeTaskOutcome(
                        &self.dir,
                        &self.requestId,
                        Err(MediaFailure::unavailable(err.message)),
                        &self.token,
                    )
                    .await;
                return;
            }
            let outcome = self.runLocalTask(&project, recovery, allowCustom).await;
            if recovery {
                // 续查本身可能要等一阵，冷却从结束时算。否则一回到待确认又立刻续查，页面一直显示生成中。
                let key = (self.dir.clone(), self.requestId.clone());
                self.engine.autoRecoveryAt.lock().insert(key, Instant::now());
            }
            let _ = self
                .engine
                .finalizeTaskOutcome(&self.dir, &self.requestId, outcome, &self.token)
                .await;
        });
    }

    async fn runLocalTask(
        &self,
        project: &DesktopProjectInfo,
        recovery: bool,
        allowCustom: bool,
    ) -> Result<Value, MediaFailure> {
        if self.token.is_cancelled() {
            return Err(MediaFailure::new(499, "任务已取消"));
        }
        let run = self.prepare(project, recovery, allowCustom).await?;
        let assets = if run.isMusicRequest() {
            match run.music(recovery).await? {
                MusicOutcome::Text {
                    operation,
                    versions,
                } => return Ok(json!({"kind":"text","operation":operation,"versions":versions})),
                MusicOutcome::Media { assets } => assets,
            }
        } else {
            run.media(&self.dir, recovery).await?
        };
        if assets.is_empty() {
            return Err(MediaFailure::bad("模型服务未返回生成结果"));
        }
        let saved = self
            .engine
            .downloadAndSaveAssets(&self.dir, project, &assets, &run)
            .await?;
        Ok(if run.isMusicRequest() {
            json!({"kind":"media","assets":saved})
        } else {
            Value::Array(saved)
        })
    }

    async fn prepare(
        &self,
        project: &DesktopProjectInfo,
        recovery: bool,
        allowCustom: bool,
    ) -> Result<LocalRun, MediaFailure> {
        let ws = self.engine.workspaceState(&self.dir).await?;
        let mut task = ws
            .tasks
            .lock()
            .await
            .get(&self.requestId)
            .cloned()
            .ok_or_else(|| MediaFailure::new(404, "任务不存在"))?;
        let (model, request, backend) = self
            .engine
            .resolveTask(&mut task, project, recovery, allowCustom)
            .await?;
        if recovery
            && task.mediaType == "video"
            && task.upstreamTaskId.is_none()
            && let CompatBackend::Online { account, payer } = &backend
        {
            let id = self
                .recoverVideoId(&task, &model, &request, account, payer)
                .await?;
            ws.recordUpstream(&self.requestId, id.clone()).await;
            self.engine.saveWorkspace(&self.dir).await?;
            task.upstreamTaskId = Some(id);
        }

        let upstream = Arc::new(Mutex::new(task.upstreamTaskId));
        let transport = CompatTransport {
            backend,
            requestId: self.requestId.clone(),
            cancel: self.token.clone(),
            reportTask: Some(self.reportTask(ws, upstream.clone())),
            outputSizeLimit: maxMediaSize,
        };
        let vendor = resolveModelVendor(
            model["modelId"].as_str().unwrap_or_default(),
            &task.mediaType,
            model["protocol"].as_str(),
            model["vendor"].as_str(),
        );
        // 兼容旧版异步音乐记录。结果形态仍由原始请求的 kind 决定。
        let musicPolicy = task.kind.as_deref() == Some("music")
            || (task.mediaType == "audio"
                && vendor != "seedAudio"
                && model["protocol"].as_str() == Some("newApiMusicAsync"));
        Ok(LocalRun {
            transport,
            model,
            request,
            mediaType: task.mediaType,
            vendor,
            musicPolicy,
            upstream,
        })
    }

    async fn recoverVideoId(
        &self,
        task: &LocalDesktopTask,
        runModel: &Value,
        runRequest: &Value,
        authority: &Arc<DesktopAccountAuthority>,
        payer: &GatewayPayer,
    ) -> Result<String, MediaFailure> {
        let linked = LinkedModel::parse(&task.modelId).map_err(accountFailure)?;
        let entry = linked.map_or_else(|| task.modelId.clone(), |model| model.entry);
        if task.kind.as_deref() == Some("music")
            || runRequest.get("kind").is_some()
            || runRequest["modelId"].as_str() != Some(entry.as_str())
            || runModel["modelId"].as_str() != Some(entry.as_str())
            || runModel["type"].as_str() != Some("video")
        {
            return Err(MediaFailure::conflict("原视频任务记录不匹配"));
        }
        let snap = &payer.account;
        verifyAccount(authority, snap).await?;
        let deadline = Instant::now() + videoPendingLimit;
        let abandoned = payer.source.is_some()
            && nowMillis() - task.createdAt > siteSubmitLimit.as_millis() as i64;
        let tid = loop {
            let found = authority.gatewayVideoRequest(payer, &task.requestId, &entry).await;
            if self.token.is_cancelled() {
                return Err(MediaFailure::new(499, "任务已取消"));
            }
            let waiting = match found {
                Ok(Some(tid)) => break tid,
                Ok(None) if abandoned => {
                    let message = "站点没有返回任务编号，请到站点核对任务和账单";
                    return Err(MediaFailure::conflict(message).terminal());
                }
                Ok(None) => MediaFailure::conflict("原视频任务是否已创建尚未确认，请勿重复提交"),
                Err(err) if err.code() == requestPending => accountFailure(err),
                Err(err) => return Err(accountFailure(err)),
            };
            if Instant::now() >= deadline {
                return Err(waiting);
            }
            tokio::select! {
                biased;
                _ = self.token.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                _ = tokio::time::sleep(Duration::from_secs(3)) => {}
            }
        };
        verifyAccount(authority, snap).await?;
        let dirClone = self.dir.clone();
        let refreshedProj =
            tokio::task::spawn_blocking(move || readProjectManifestAllowOffline(&dirClone))
                .await
                .map_err(|_| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))??;
        if refreshedProj.origin == "cloud"
            && (refreshedProj.siteId.asStr() != task.siteId
                || refreshedProj.userId.as_deref() != Some(snap.userId.as_str()))
        {
            return Err(MediaFailure::conflict("工程绑定的账号已切换，请切回原账号"));
        }
        Ok(tid)
    }

    fn reportTask(
        &self,
        reportWorkspace: WorkspaceTaskMap,
        reportUpstream: Arc<Mutex<Option<String>>>,
    ) -> ReportTaskFn {
        let reportEngine = self.engine.clone();
        let reportDir = self.dir.clone();
        let reportReqId = self.requestId.clone();
        Arc::new(move |tid: String| {
            // 收到上游标识时即登记本地提交。等待同工作区前一笔落盘不丢失此次标识。
            let permit = reportEngine.writePermit();
            let ws = reportWorkspace.clone();
            let dir = reportDir.clone();
            let rid = reportReqId.clone();
            let up = reportUpstream.clone();
            Box::pin(async move {
                let permit = permit?;
                *up.lock() = Some(tid.clone());
                ws.recordUpstream(&rid, tid).await;
                MediaTaskEngine::saveSnapshot(dir, ws, permit).await
            })
        })
    }
}

impl LocalRun {
    fn isMusicRequest(&self) -> bool {
        self.request.get("kind").and_then(Value::as_str) == Some("music")
    }

    fn boundMedia(&self) -> bool {
        self.mediaType == "video"
            || (self.mediaType == "audio"
                && self.vendor == "seedAudio"
                && self.upstream.lock().is_some())
    }

    fn endpointStyle(&self) -> Option<&'static str> {
        Some(if self.transport.isGateway() {
            "unified"
        } else {
            "auto"
        })
    }

    async fn music(&self, recovery: bool) -> Result<MusicOutcome, MediaFailure> {
        let endpointStyle = self.endpointStyle();
        let upstream = self.upstream.lock().clone();
        let outcome = if recovery {
            let id = match upstream.as_deref() {
                Some(tid) => MusicRecoverId::TaskId(tid),
                None => MusicRecoverId::RequestId(&self.transport.requestId),
            };
            recoverCompatMusic(&self.transport, &self.model, id, endpointStyle).await?
        } else {
            executeCompatMusic(
                &self.transport,
                &self.model,
                &self.transport.requestId,
                &self.request["input"],
                endpointStyle,
            )
            .await?
        };
        let op = self.request["input"]["op"].as_str().unwrap_or_default();
        let valid = match &outcome {
            MusicOutcome::Text { operation, .. } => {
                matches!(op, "lyrics" | "boost_style") && operation == op
            }
            MusicOutcome::Media { .. } => !matches!(op, "lyrics" | "boost_style"),
        };
        if !valid {
            return Err(MediaFailure::bad("音乐任务返回了错误的结果类型"));
        }
        Ok(outcome)
    }

    async fn media(
        &self,
        directory: &Path,
        recovery: bool,
    ) -> Result<Vec<RawMediaAsset>, MediaFailure> {
        let endpointStyle = self.endpointStyle();
        let upstream = self.upstream.lock().clone();
        let cancel = &self.transport.cancel;
        match self.mediaType.as_str() {
            "image" => {
                let reqMap = self
                    .request
                    .as_object()
                    .ok_or_else(|| MediaFailure::bad("图片请求无效"))?;
                let (images, mask) = readImageRefs(directory, reqMap, cancel).await?;
                executeCompatImage(&self.transport, &self.model, reqMap, &images, mask.as_ref())
                    .await
            }
            "video" => {
                if recovery {
                    let tid = upstream
                        .as_deref()
                        .ok_or_else(|| MediaFailure::conflict("原视频任务标识缺失"))?;
                    recoverCompatVideo(&self.transport, &self.model, tid, endpointStyle).await
                } else {
                    let reqMap = self
                        .request
                        .as_object()
                        .ok_or_else(|| MediaFailure::bad("视频请求无效"))?;
                    let compatReq = readVideoRefs(directory, reqMap, cancel).await?;
                    executeCompatVideo(
                        &self.transport,
                        &self.model,
                        reqMap,
                        &compatReq,
                        endpointStyle,
                    )
                    .await
                }
            }
            "audio" => {
                if recovery {
                    let tid = upstream
                        .as_deref()
                        .ok_or_else(|| MediaFailure::conflict("原音频任务标识缺失"))?;
                    recoverCompatAudio(&self.transport, &self.model, tid, endpointStyle).await
                } else {
                    let reqMap = self
                        .request
                        .as_object()
                        .ok_or_else(|| MediaFailure::bad("音频请求无效"))?;
                    let (images, audios) = readAudioRefs(directory, reqMap, cancel).await?;
                    executeCompatAudio(
                        &self.transport,
                        &self.model,
                        reqMap,
                        &images,
                        &audios,
                        endpointStyle,
                    )
                    .await
                }
            }
            _ => Err(MediaFailure::bad("不支持的媒体类型")),
        }
    }

    async fn fetchAsset(
        &self,
        urlStr: String,
        maxBytes: usize,
    ) -> Result<(Vec<u8>, String), MediaFailure> {
        let (account, payer) = match &self.transport.backend {
            CompatBackend::Custom {
                providers,
                providerId,
            } => {
                return tokio::select! {
                    biased;
                    _ = self.transport.cancel.cancelled() => Err(MediaFailure::new(499, "任务已取消")),
                    res = providers.downloadMediaAsset(providerId, &urlStr, maxBytes) => res.map_err(|err| {
                        let status = err.status();
                        let msg = if status >= 500 {
                            "生成素材下载失败"
                        } else {
                            err.message()
                        };
                        MediaFailure::new(status, msg)
                    }),
                };
            }
            CompatBackend::Online { account, payer } => (account, payer),
        };
        let snapshot = &payer.account;
        verifyAccount(account, snapshot).await?;
        let music = self.musicPolicy;
        if !music && !self.boundMedia() {
            let result = fetchPublicHttpsAsset(&urlStr, maxBytes, &self.transport.cancel).await?;
            verifyAccount(account, snapshot).await?;
            return Ok(result);
        }
        let policy = account
            .gatewayDownloadPolicy(payer, &self.transport.requestId)
            .await
            .map_err(accountFailure)?;
        let expectedType = if music {
            "music"
        } else {
            self.mediaType.as_str()
        };
        let recordedUpstream = self.upstream.lock().clone();
        if policy.mediaType != expectedType
            || recordedUpstream.as_deref() != Some(policy.taskId.as_str())
        {
            return Err(MediaFailure::badGateway("生成素材下载策略与任务不匹配"));
        }
        verifyAccount(account, snapshot).await?;
        let parsedUrl = url::Url::parse(&urlStr)
            .map_err(|_| MediaFailure::bad("生成结果必须使用 HTTPS 地址"))?;
        let urlOrigin = parsedUrl.origin().ascii_serialization();
        if !policy.origins.iter().any(|o| o == &urlOrigin) {
            return Err(MediaFailure::forbidden(
                "生成素材下载来源未获允许，请联系管理员",
            ));
        }
        let host = parsedUrl.host_str().unwrap_or("unknown").to_owned();
        let res = fetchPublicHttpsAsset(&urlStr, maxBytes, &self.transport.cancel)
            .await
            .map_err(|err| {
                if err.status == 409 {
                    return err;
                }
                let st = if err.status == 403 { 403 } else { 503 };
                MediaFailure::new(
                    st,
                    format!(
                        "生成素材下载失败（{host}：{}），请检查网络后查询原任务",
                        err.message
                    ),
                )
            })?;
        verifyAccount(account, snapshot).await?;
        Ok(res)
    }
}

impl MediaTaskEngine {
    async fn resolveTask(
        &self,
        task: &mut LocalDesktopTask,
        project: &DesktopProjectInfo,
        recovery: bool,
        allowCustom: bool,
    ) -> Result<(Value, Value, CompatBackend), MediaFailure> {
        let rawModel = task
            .model
            .take()
            .ok_or_else(|| MediaFailure::conflict("任务缺少模型信息"))?;
        let rawRequest = task
            .request
            .take()
            .ok_or_else(|| MediaFailure::conflict("任务缺少请求信息"))?;
        let customProviderId = task
            .customProviderId
            .take()
            .or_else(|| rawModel["customProviderId"].as_str().map(str::to_owned));
        if customProviderId.is_some() && !allowCustom {
            return Err(
                MediaFailure::forbidden("接力连接仅可使用当前登录账号有权限的模型").terminal(),
            );
        }

        if let Some(providerId) = customProviderId {
            let Some((_, upstreamId, customModel)) = self
                .resolveCustomMediaModel(&task.modelId, &task.mediaType, Some(&providerId))
                .await
            else {
                return Err(MediaFailure::conflict(
                    "原自定义供应商已停用或模型已移除，无法执行该媒体任务",
                )
                .terminal());
            };
            if recovery && task.upstreamTaskId.is_none() {
                return Err(MediaFailure::conflict(
                    "自定义供应商异步任务未记录上游任务标识，结果待确认，请勿重复提交",
                ));
            }
            Ok((
                upstreamModel(customModel, &upstreamId),
                upstreamRequest(rawRequest, &upstreamId),
                CompatBackend::Custom {
                    providers: Arc::clone(&self.providers),
                    providerId,
                },
            ))
        } else {
            if self.onlineMusicOnly {
                let legacyMusic = recovery && task.upstreamTaskId.is_some()
                    && rawRequest.get("kind").is_none()
                    && resolveModelVendor(&task.modelId, "audio", Some("newApiMusicAsync"),
                        rawModel["vendor"].as_str()) != "seedAudio";
                if task.mediaType != "audio" || rawModel["protocol"] != "newApiMusicAsync"
                    || (rawRequest["kind"] != "music" && !legacyMusic)
                {
                    return Err(MediaFailure::forbidden("当前宿主仅支持在线音乐生成"));
                }
            }
            let session = self
                .projectSession(project)
                .await?
                .ok_or_else(|| MediaFailure::new(401, "尚未登录账号"))?;
            let expectedUser = task.userId.as_deref().or(project.userId.as_deref());
            if task.siteId != Tenant::Coda.asStr() && session.tenant == Tenant::Coda {
                return Err(MediaFailure::conflict(
                    "该任务是用站点账号直接登录时提交的，现在不能在这里查询，请到原站点查看结果",
                ));
            }
            if expectedUser.is_none()
                || task.projectId != project.projectId
                || task.siteId != session.tenant.asStr()
                || expectedUser != Some(session.userId.as_str())
            {
                return Err(MediaFailure::conflict(
                    "该任务由其他账号提交，请切回原账号后查询",
                ));
            }
            let authority = self
                .account
                .clone()
                .ok_or_else(|| MediaFailure::unavailable("服务暂时不可用，请稍后再试"))?;
            // 任务归提交它的那条关联，续查和下载都从记录里的编号取同一条。
            let (request, source) = match LinkedModel::parse(&task.modelId).map_err(accountFailure)? {
                Some(linked) => (upstreamRequest(rawRequest, &linked.entry), Some(linked.source)),
                None => (rawRequest, None),
            };
            Ok((
                rawModel,
                request,
                CompatBackend::Online {
                    account: authority,
                    payer: GatewayPayer { account: session, source },
                },
            ))
        }
    }

    async fn downloadAndSaveAssets(
        &self,
        directory: &Path,
        project: &DesktopProjectInfo,
        assets: &[RawMediaAsset],
        run: &LocalRun,
    ) -> Result<Vec<Value>, MediaFailure> {
        let fixedMediaType = (!run.isMusicRequest()).then_some(run.mediaType.as_str());
        let cancel = &run.transport.cancel;
        let fetcher: AssetFetcher<'_> =
            Box::new(move |url, limit| Box::pin(run.fetchAsset(url.to_owned(), limit)));
        let dirClone = directory.to_path_buf();
        let pid = project.projectId.clone();
        let cloud = project.origin == "cloud";
        let bound = project.boundSiteId.map(|t| t.asStr().to_owned());
        // 同一批素材的保存与补偿共享资格。网络等待可撤销，已经启动的磁盘保存必须等到结束。
        let batch = self.writePermit()?;
        let output = Arc::new(AsyncMutex::new(
            Self::writeAdmitted(batch.clone(), move || {
                WorkspaceOutput::prepare(dirClone, pid, cloud, bound)
            })
            .await?,
        ));
        let mut results = Vec::with_capacity(assets.len());
        let checkAccount = || async {
            if let CompatBackend::Online { account, payer } = &run.transport.backend
            {
                tokio::select! {
                    biased;
                    _ = self.stopped.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    result = verifyAccount(account, &payer.account) => result?,
                };
            }
            Ok::<(), MediaFailure>(())
        };
        let saveStep: Result<(), MediaFailure> = async {
            for asset in assets {
                let expectedType = fixedMediaType.unwrap_or_else(|| asset.mediaType());
                let decoded = tokio::select! {
                    biased;
                    _ = self.stopped.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    _ = cancel.cancelled() => return Err(MediaFailure::new(499, "任务已取消")),
                    result = decodeMediaAsset(asset, expectedType, maxMediaSize, &fetcher) => result?,
                };
                checkAccount().await?;
                if self.stopped.is_cancelled() || cancel.is_cancelled() {
                    return Err(MediaFailure::new(499, "任务已取消"));
                }
                let outClone = Arc::clone(&output);
                let saved = Self::writeAdmitted(batch.clone(), move || {
                    let mut guard = outClone.blocking_lock();
                    guard.save(&decoded)
                })
                .await?;
                checkAccount().await?;
                let mut obj = Map::new();
                obj.insert("path".into(), json!(saved.relativePath));
                obj.insert("mimeType".into(), json!(saved.mimeType));
                obj.insert("mediaType".into(), json!(saved.mediaType));
                if let Some(musicMeta) = asset.musicMeta() {
                    obj.insert("music".into(), musicMeta.clone());
                }
                results.push(Value::Object(obj));
            }
            if self.stopped.is_cancelled() || cancel.is_cancelled() {
                return Err(MediaFailure::new(499, "任务已取消"));
            }
            Ok(())
        }
        .await;
        if let Err(err) = saveStep {
            let outClone = Arc::clone(&output);
            let _ = Self::writeAdmitted(batch, move || {
                let mut guard = outClone.blocking_lock();
                guard.rollback();
                Ok(())
            })
            .await;
            return Err(err);
        }
        Ok(results)
    }

    async fn finalizeTaskOutcome(
        &self,
        directory: &Path,
        requestId: &str,
        mut outcome: Result<Value, MediaFailure>,
        cancel: &CancellationToken,
    ) -> Result<(), MediaFailure> {
        // 宿主关闭不是用户撤销，保留最近的队列/上游记录，下次只按原标识查询结果。
        if self.stopped.is_cancelled() {
            return Ok(());
        }
        let ws = self.workspaceState(directory).await?;
        let isMusic;
        let hasUpstream;
        {
            let mut map = ws.tasks.lock().await;
            let Some(task) = map.get_mut(requestId) else {
                return Ok(());
            };
            isMusic = task.kind.as_deref() == Some("music");
            hasUpstream = task.upstreamTaskId.is_some();
            match &mut outcome {
                Ok(payload) => {
                    task.state = "succeeded".into();
                    task.result = Some(envelopeSuccess(payload.take()));
                    task.updatedAt = nowMillis();
                }
                Err(err) => {
                    if cancel.is_cancelled() {
                        task.state = "unknown".into();
                        task.result =
                            Some(envelopeError(499, "任务已取消，结果待确认，请勿重复提交"));
                    } else {
                        let rejected = err.isRejected();
                        task.state = if rejected { "failed" } else { "unknown" }.into();
                        task.result = Some(envelopeError(err.status, err.clientMessage()));
                    }
                    task.updatedAt = nowMillis();
                }
            }
        }

        if isMusic {
            let dirClone = directory.to_path_buf();
            let reqId = requestId.to_owned();
            let recordUpdate = match &outcome {
                Ok(_) => ("succeeded".to_owned(), None),
                Err(_) if cancel.is_cancelled() => ("stopped".to_owned(), None),
                Err(err) => {
                    let rejected = err.isRejected();
                    if rejected && !hasUpstream {
                        (
                            "failed".to_owned(),
                            Some((err.status, err.clientMessage().to_owned())),
                        )
                    } else if rejected {
                        ("failed".to_owned(), None)
                    } else {
                        ("unknown".to_owned(), None)
                    }
                }
            };
            let _ = self
                .writeBlocking(move || {
                    updateMusicRecordSync(&dirClone, &reqId, &recordUpdate.0, recordUpdate.1)
                })
                .await;
        }

        if self.saveWorkspace(directory).await.is_err() {
            let mut map = ws.tasks.lock().await;
            if let Some(task) = map.get_mut(requestId) {
                task.state = "unknown".into();
                task.result = Some(envelopeError(
                    503,
                    "任务结果保存失败，结果待确认，请勿重复提交",
                ));
            }
        }
        Ok(())
    }
}

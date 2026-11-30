//! DSH 全部 21 项业务动作分发（对齐旧 `packages/dshHarness/src/index.ts` 的 `dispatch` 契约）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    env::{
        isCompatibleVersion, resolveCandidatePath, userHomeDir, validateExecutable,
        versionOfBlocking, writeFileAtomic0600,
    },
    protocol::{
        SessionSummaryItem, WorkspaceItem, isCodaProvider, nowMillis, parseTenant,
    },
    runtime::DshRuntime,
};
use crate::turn::TurnError;
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::{
    fs,
    sync::{Arc, atomic::Ordering},
};
use uuid::Uuid;

fn inputStr<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str)
}

fn inputTrimmed(input: &Map<String, Value>, key: &str) -> String {
    inputStr(input, key).map_or_else(String::new, |s| s.trim().to_owned())
}

impl DshRuntime {
    async fn isRunning(&self) -> bool {
        self.running
            .lock()
            .await
            .as_ref()
            .is_some_and(|i| !i.currentUrl.is_empty())
    }

    pub async fn dispatch(
        self: &Arc<Self>,
        action: &str,
        rawInput: Option<Value>,
    ) -> Result<Value, TurnError> {
        let input = rawInput
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        match action {
            "scan" | "inspect" => return self.inspectEnvironment().await,
            "acknowledge" => {
                let env = self.inspectEnvironment().await?;
                let ackVersion = env
                    .get("selected")
                    .and_then(|s| s.get("version"))
                    .and_then(Value::as_str)
                    .or_else(|| env.get("version").and_then(Value::as_str))
                    .map(str::to_owned);
                self.savePersistedPatch(|p| {
                    p.firstOpenAcknowledged = Some(true);
                    p.acknowledgedVersion = ackVersion;
                })?;
                return Ok(json!({ "acknowledged": true }));
            }
            "register" | "locate" => {
                let rawPath = inputStr(&input, "path").unwrap_or("");
                let candidates = resolveCandidatePath(rawPath)?;
                let matched = tokio::task::spawn_blocking(move || -> Result<(String, String), TurnError> {
                    let mut lastErr: Option<TurnError> = None;
                    for cand in candidates {
                        let Ok(meta) = fs::metadata(&cand) else {
                            continue;
                        };
                        if !meta.is_file() {
                            continue;
                        }
                        match versionOfBlocking(&cand) {
                            Ok(ver) if isCompatibleVersion(&ver) => {
                                return Ok((cand.to_string_lossy().into_owned(), ver));
                            }
                            Ok(ver) => {
                                lastErr = Some(TurnError::new(
                                    StatusCode::BAD_REQUEST,
                                    format!("当前只支持 DSH 0.2.x，检测到 {ver}"),
                                ));
                            }
                            Err(err) => {
                                lastErr = Some(err);
                            }
                        }
                    }
                    Err(lastErr.unwrap_or_else(|| {
                        TurnError::bad("在指定位置未找到可用的 DeepSeek Harness (0.2.x) 可执行程序")
                    }))
                })
                .await
                .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "定位任务中止"))??;

                let (executable, version) = matched;
                let updatedPaths = {
                    let mut list = self.customPaths.lock();
                    if !list.contains(&executable) {
                        list.insert(0, executable.clone());
                        Some(list.clone())
                    } else {
                        None
                    }
                };
                if let Some(paths) = updatedPaths
                    && let Ok(bytes) = serde_json::to_vec(&paths)
                {
                    writeFileAtomic0600(&self.installationsFile, &bytes)?;
                }
                let exeForState = executable.clone();
                self.savePersistedPatch(|p| p.selectedExecutable = Some(exeForState))?;
                let shouldStop = self
                    .running
                    .lock()
                    .await
                    .as_ref()
                    .is_some_and(|i| i.installation.executable != executable);
                if shouldStop {
                    self.stop().await;
                }
                let environment = self.inspectEnvironment().await?;
                return Ok(json!({
                    "executable": executable,
                    "version": version,
                    "environment": environment,
                }));
            }
            _ => {}
        }

        if self.disposed.load(Ordering::Acquire) {
            return Err(TurnError::bad("模块已停用"));
        }

        match action {
            "importCredentials" => Err(TurnError::new(
                StatusCode::FORBIDDEN,
                "受管 DSH 仅允许通过 Coda Bot 账号网关访问模型，不支持导入本地凭据",
            )),
            "start" | "ensureRunning" => {
                let site = inputStr(&input, "siteId").map(|s| parseTenant(Some(s), *self.siteId.lock()));
                let exe = inputStr(&input, "executable");
                self.ensureStarted(site, exe).await
            }
            "stop" => {
                self.stop().await;
                Ok(json!({}))
            }
            "status" => {
                let (running, version, executable) = {
                    let guard = self.running.lock().await;
                    let savedExe = self
                        .persisted
                        .lock()
                        .selectedExecutable
                        .clone()
                        .unwrap_or_default();
                    match guard.as_ref() {
                        Some(inst) => (
                            !inst.currentUrl.is_empty(),
                            inst.installation.version.clone(),
                            inst.installation.executable.clone(),
                        ),
                        None => (false, String::new(), savedExe),
                    }
                };
                Ok(json!({
                    "running": running,
                    "identityLost": self.identityLost.load(Ordering::Acquire),
                    "accountModels": self.models.read().len(),
                    "version": version,
                    "executable": executable,
                }))
            }
            "state" => {
                let currentSite = *self.siteId.lock();
                let targetSite = parseTenant(inputStr(&input, "siteId"), currentSite);
                let (isUp, runningSite, hasIdentity) = {
                    let guard = self.running.lock().await;
                    match guard.as_ref() {
                        Some(inst) => (
                            !inst.currentUrl.is_empty(),
                            inst.siteId,
                            inst.identity.is_some(),
                        ),
                        None => (false, currentSite, false),
                    }
                };
                if !isUp || targetSite != runningSite {
                    self.ensureStarted(Some(targetSite), None).await?;
                } else if !hasIdentity || self.models.read().is_empty() {
                    self.maybeSyncAccountOnPoll(targetSite).await;
                }
                if let Some(rawSid) = inputStr(&input, "sessionId") {
                    let targetSid = rawSid.trim();
                    if !targetSid.is_empty() {
                        let _ = self.subscribeSession(targetSid).await;
                    } else {
                        let prevStream = self.live.lock().activeSessionFollow.take().map(|f| f.streamId);
                        if let Some(sid) = prevStream {
                            self.sendMuxFrame(json!({ "type": "cancel", "streamId": sid }))
                                .await;
                        }
                    }
                }
                Ok(self.buildStateSnapshot().await)
            }
            "refresh" => {
                let currentSite = *self.siteId.lock();
                let targetSite = parseTenant(inputStr(&input, "siteId"), currentSite);
                self.refreshUnlockedOrLock(Some(targetSite)).await
            }
            "createWorkspace" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let path = validateExecutable(inputStr(&input, "path").unwrap_or(""))?;
                let created = self
                    .dshRpc("workspace/create", json!({ "request": { "path": path } }))
                    .await?;
                let wsVal = created.get("workspace").cloned().unwrap_or(Value::Null);
                if let Ok(ws) = serde_json::from_value::<WorkspaceItem>(wsVal.clone()) {
                    let mut live = self.live.lock();
                    if let Some(existing) = live
                        .workspaceList
                        .iter_mut()
                        .find(|w| w.workspaceId == ws.workspaceId)
                    {
                        *existing = ws;
                    } else {
                        live.workspaceList.insert(0, ws);
                    }
                }
                Ok(json!({ "workspace": wsVal, "state": self.buildStateSnapshot().await }))
            }
            "renameWorkspace" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let workspaceId = inputTrimmed(&input, "workspaceId");
                let title = inputTrimmed(&input, "title");
                if workspaceId.is_empty() || title.is_empty() {
                    return Err(TurnError::bad("项目名称不能为空"));
                }
                let renamed = self
                    .dshRpc(
                        "workspace/rename",
                        json!({ "request": { "workspaceId": workspaceId, "title": title } }),
                    )
                    .await?;
                let wsVal = renamed.get("workspace").cloned().unwrap_or(Value::Null);
                if let Ok(ws) = serde_json::from_value::<WorkspaceItem>(wsVal.clone()) {
                    let mut live = self.live.lock();
                    if let Some(existing) = live
                        .workspaceList
                        .iter_mut()
                        .find(|w| w.workspaceId == workspaceId)
                    {
                        *existing = ws;
                    }
                }
                Ok(json!({ "workspace": wsVal, "state": self.buildStateSnapshot().await }))
            }
            "deleteWorkspace" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let workspaceId = inputTrimmed(&input, "workspaceId");
                if workspaceId.is_empty() {
                    return Err(TurnError::bad("项目标识无效"));
                }
                let _ = self
                    .dshRpc("workspace/delete", json!({ "request": { "workspaceId": workspaceId } }))
                    .await?;
                self.live
                    .lock()
                    .workspaceList
                    .retain(|w| w.workspaceId != workspaceId);
                Ok(json!({ "state": self.buildStateSnapshot().await }))
            }
            "createSession" => self.actionCreateSession(&input).await,
            "openSession" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let sessionId = inputTrimmed(&input, "sessionId");
                if sessionId.is_empty() {
                    return Err(TurnError::bad("会话标识无效"));
                }
                let _ = self.subscribeSession(&sessionId).await;
                Ok(json!({ "state": self.buildStateSnapshot().await }))
            }
            "renameSession" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let sessionId = inputTrimmed(&input, "sessionId");
                let title = inputTrimmed(&input, "title");
                if sessionId.is_empty() || title.is_empty() {
                    return Err(TurnError::bad("会话标题不能为空"));
                }
                let _ = self
                    .dshRpc(
                        "session/rename",
                        json!({ "request": { "sessionId": sessionId, "title": title } }),
                    )
                    .await?;
                {
                    let mut live = self.live.lock();
                    if let Some(sum) = live.sessionSummaries.get_mut(&sessionId) {
                        sum.title = title.clone();
                    }
                    if let Some(active) = live.activeSessionFollow.as_mut()
                        && active.sessionId == sessionId
                    {
                        active.projections.insert("title".into(), json!(title));
                    }
                }
                Ok(json!({ "state": self.buildStateSnapshot().await }))
            }
            "archiveSession" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let sessionId = inputTrimmed(&input, "sessionId");
                if sessionId.is_empty() {
                    return Err(TurnError::bad("会话标识无效"));
                }
                let res = self
                    .dshRpc(
                        "workspace/archiveSession",
                        json!({ "request": { "sessionId": sessionId, "stopActivity": true } }),
                    )
                    .await?;
                let cancelStream = {
                    let mut live = self.live.lock();
                    if let Some(ids) = res
                        .get("archivedSessionIds")
                        .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                    {
                        live.archivedSessionIds = ids;
                    }
                    if live
                        .activeSessionFollow
                        .as_ref()
                        .is_some_and(|f| f.sessionId == sessionId)
                    {
                        live.activeSessionFollow.take().map(|f| f.streamId)
                    } else {
                        None
                    }
                };
                if let Some(sid) = cancelStream {
                    self.sendMuxFrame(json!({ "type": "cancel", "streamId": sid }))
                        .await;
                }
                Ok(json!({ "state": self.buildStateSnapshot().await }))
            }
            "unarchiveSession" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let sessionId = inputTrimmed(&input, "sessionId");
                if sessionId.is_empty() {
                    return Err(TurnError::bad("会话标识无效"));
                }
                let res = self
                    .dshRpc(
                        "workspace/unarchiveSession",
                        json!({ "request": { "sessionId": sessionId } }),
                    )
                    .await?;
                if let Some(ids) = res
                    .get("archivedSessionIds")
                    .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                {
                    self.live.lock().archivedSessionIds = ids;
                }
                Ok(json!({ "state": self.buildStateSnapshot().await }))
            }
            "pinSession" | "unpinSession" => {
                if !self.isRunning().await {
                    self.ensureStarted(None, None).await?;
                }
                let sessionId = inputTrimmed(&input, "sessionId");
                if sessionId.is_empty() {
                    return Err(TurnError::bad("会话标识无效"));
                }
                let endpoint = if action == "pinSession" {
                    "workspace/pinSession"
                } else {
                    "workspace/unpinSession"
                };
                let res = self
                    .dshRpc(endpoint, json!({ "request": { "sessionId": sessionId } }))
                    .await?;
                if let Some(ids) = res
                    .get("pinnedSessionIds")
                    .and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok())
                {
                    self.live.lock().pinnedSessionIds = ids;
                }
                Ok(json!({ "state": self.buildStateSnapshot().await }))
            }
            "selectModel" => self.actionSelectModel(&input).await,
            "sendPrompt" => self.actionSendPrompt(&input).await,
            "cancelSession" => {
                if !self.isRunning().await {
                    return Ok(json!({ "state": self.buildStateSnapshot().await }));
                }
                let sid = {
                    let fromInput = inputTrimmed(&input, "sessionId");
                    if !fromInput.is_empty() {
                        fromInput
                    } else {
                        self.live
                            .lock()
                            .activeSessionFollow
                            .as_ref()
                            .map(|f| f.sessionId.clone())
                            .unwrap_or_default()
                    }
                };
                if !sid.is_empty() {
                    let _ = self
                        .dshRpc("session/cancel", json!({ "request": { "sessionId": sid } }))
                        .await;
                    if let Some(sum) = self.live.lock().sessionSummaries.get_mut(&sid) {
                        sum.running = false;
                    }
                }
                Ok(json!({ "state": self.buildStateSnapshot().await }))
            }
            _ => Err(TurnError::bad("未知 Harness 操作")),
        }
    }

    async fn actionCreateSession(
        self: &Arc<Self>,
        input: &Map<String, Value>,
    ) -> Result<Value, TurnError> {
        if !self.isRunning().await {
            self.ensureStarted(None, None).await?;
        }
        let workspaceId = inputStr(input, "workspaceId")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let cwd = if workspaceId.is_none() {
            match inputStr(input, "cwd").map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => Some(validateExecutable(raw)?),
                None => None,
            }
        } else {
            None
        };
        let mut reqObj = Map::new();
        if let Some(ref wid) = workspaceId {
            reqObj.insert("workspaceId".into(), json!(wid));
        }
        if let Some(ref dir) = cwd {
            reqObj.insert("cwd".into(), json!(dir));
        }
        let created = self
            .dshRpc("session/create", json!({ "request": reqObj }))
            .await?;
        let sessionId = created
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| TurnError::new(StatusCode::BAD_GATEWAY, "DSH 未返回会话标识"))?
            .to_owned();
        {
            let mut live = self.live.lock();
            let wsPath = workspaceId.as_deref().and_then(|wid| {
                live.workspaceList.iter_mut().find(|w| w.workspaceId == wid).map(|w| {
                    if !w.sessionIds.contains(&sessionId) {
                        w.sessionIds.insert(0, sessionId.clone());
                    }
                    w.path.clone()
                })
            });
            live.sessionSummaries
                .entry(sessionId.clone())
                .or_insert_with(|| SessionSummaryItem {
                    sessionId: sessionId.clone(),
                    title: "新对话".to_owned(),
                    updatedAt: nowMillis(),
                    running: false,
                    blank: true,
                    cwd: wsPath
                        .or(cwd)
                        .or_else(|| Some(userHomeDir().to_string_lossy().into_owned())),
                    origin: None,
                    parentSessionId: None,
                    error: None,
                });
        }
        let _ = self.subscribeSession(&sessionId).await;
        Ok(json!({ "sessionId": sessionId, "state": self.buildStateSnapshot().await }))
    }

    async fn actionSelectModel(
        self: &Arc<Self>,
        input: &Map<String, Value>,
    ) -> Result<Value, TurnError> {
        if !self.isRunning().await {
            self.ensureStarted(None, None).await?;
        }
        let sessionId = inputTrimmed(input, "sessionId");
        let provider = inputTrimmed(input, "provider");
        let model = inputTrimmed(input, "model");
        let reasoningEffort = inputStr(input, "reasoningEffort")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if sessionId.is_empty() || provider.is_empty() || model.is_empty() {
            return Err(TurnError::bad("模型选择参数不完整"));
        }
        {
            let models = self.models.read();
            if models.is_empty() {
                return Err(TurnError::new(
                    StatusCode::FORBIDDEN,
                    "请先登录账号或在供应商管理中配置可用模型",
                ));
            }
            if !isCodaProvider(&provider) || !models.iter().any(|m| m.modelId == model) {
                return Err(TurnError::new(
                    StatusCode::FORBIDDEN,
                    "所选模型不在当前可用范围内",
                ));
            }
        }
        let mut reqObj = json!({
            "sessionId": sessionId,
            "provider": self.dshProviderForModel(&model),
            "model": model,
        });
        if let Some(ref effort) = reasoningEffort
            && let Some(obj) = reqObj.as_object_mut()
        {
            obj.insert("reasoningEffort".into(), json!(effort));
        }
        let res = self
            .dshRpc("session/selectModel", json!({ "request": reqObj }))
            .await?;
        let selected = normalizeSelectedCoda(res.get("selected"));
        {
            let mut live = self.live.lock();
            if let Some(active) = live.activeSessionFollow.as_mut()
                && active.sessionId == sessionId
            {
                let lastUsed = active
                    .projections
                    .get("modelSelection")
                    .and_then(|m| m.get("lastUsed"))
                    .cloned()
                    .unwrap_or(Value::Null);
                active.projections.insert(
                    "modelSelection".into(),
                    json!({ "lastUsed": lastUsed, "next": selected }),
                );
            }
        }
        Ok(json!({ "selected": selected, "state": self.buildStateSnapshot().await }))
    }

    async fn actionSendPrompt(
        self: &Arc<Self>,
        input: &Map<String, Value>,
    ) -> Result<Value, TurnError> {
        if !self.isRunning().await {
            self.ensureStarted(None, None).await?;
        }
        let text = inputTrimmed(input, "text");
        if text.is_empty() {
            return Err(TurnError::bad("发送内容不能为空"));
        }
        let requestedProvider = inputTrimmed(input, "provider");
        let requestedModel = inputTrimmed(input, "model");
        {
            let models = self.models.read();
            if models.is_empty() {
                return Err(TurnError::new(
                    StatusCode::FORBIDDEN,
                    "请先登录账号或在供应商管理中配置可用模型",
                ));
            }
            if !requestedProvider.is_empty() && !isCodaProvider(&requestedProvider) {
                return Err(TurnError::new(
                    StatusCode::FORBIDDEN,
                    "所选模型不在当前可用范围内",
                ));
            }
            if !requestedModel.is_empty() && !models.iter().any(|m| m.modelId == requestedModel) {
                return Err(TurnError::new(
                    StatusCode::FORBIDDEN,
                    "所选模型不在当前可用范围内",
                ));
            }
        }
        let reasoningEffort = inputStr(input, "reasoningEffort")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let mut sessionId = inputTrimmed(input, "sessionId");
        let workspaceId = inputStr(input, "workspaceId")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let cwd = if workspaceId.is_none() {
            match inputStr(input, "cwd").map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => Some(validateExecutable(raw)?),
                None => None,
            }
        } else {
            None
        };

        if !sessionId.is_empty() && (workspaceId.is_some() || cwd.is_some()) {
            let live = self.live.lock();
            let targetWs = workspaceId
                .as_deref()
                .and_then(|wid| live.workspaceList.iter().find(|w| w.workspaceId == wid));
            if workspaceId.is_some() && targetWs.is_none() {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "所选项目文件夹不存在，请重新选择项目",
                ));
            }
            let ownerWs = live
                .workspaceList
                .iter()
                .find(|w| w.sessionIds.contains(&sessionId));
            let followedCwd = live
                .activeSessionFollow
                .as_ref()
                .filter(|f| f.sessionId == sessionId)
                .and_then(|f| f.header.as_ref())
                .and_then(|h| h.get("cwd"))
                .and_then(Value::as_str);
            let sessionCwd = followedCwd.or_else(|| {
                live.sessionSummaries
                    .get(&sessionId)
                    .and_then(|s| s.cwd.as_deref())
            });
            let expectedPath = targetWs.map(|w| w.path.as_str()).or(cwd.as_deref());
            let belongs = if let Some(tw) = targetWs {
                match ownerWs {
                    Some(ow) => ow.workspaceId == tw.workspaceId,
                    None => sessionCwd.is_some_and(|c| c == tw.path),
                }
            } else {
                ownerWs.is_none_or(|ow| Some(ow.path.as_str()) == expectedPath)
                    && sessionCwd.is_none_or(|c| Some(c) == expectedPath)
            };
            if !belongs {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "当前对话不属于所选项目，请新建对话或切换回原项目",
                ));
            }
        }

        if sessionId.is_empty() {
            let mut reqObj = Map::new();
            if let Some(ref wid) = workspaceId {
                reqObj.insert("workspaceId".into(), json!(wid));
            }
            if let Some(ref dir) = cwd {
                reqObj.insert("cwd".into(), json!(dir));
            }
            let created = self
                .dshRpc("session/create", json!({ "request": reqObj }))
                .await?;
            sessionId = created
                .get("sessionId")
                .and_then(Value::as_str)
                .ok_or_else(|| TurnError::new(StatusCode::BAD_GATEWAY, "DSH 未返回会话标识"))?
                .to_owned();
            let mut live = self.live.lock();
            let wsPath = workspaceId.as_deref().and_then(|wid| {
                live.workspaceList.iter_mut().find(|w| w.workspaceId == wid).map(|w| {
                    if !w.sessionIds.contains(&sessionId) {
                        w.sessionIds.insert(0, sessionId.clone());
                    }
                    w.path.clone()
                })
            });
            let titlePreview: String = text.chars().take(48).collect();
            live.sessionSummaries
                .entry(sessionId.clone())
                .or_insert_with(|| SessionSummaryItem {
                    sessionId: sessionId.clone(),
                    title: if titlePreview.is_empty() {
                        "新对话".to_owned()
                    } else {
                        titlePreview
                    },
                    updatedAt: nowMillis(),
                    running: true,
                    blank: false,
                    cwd: wsPath
                        .or(cwd)
                        .or_else(|| Some(userHomeDir().to_string_lossy().into_owned())),
                    origin: None,
                    parentSessionId: None,
                    error: None,
                });
        }

        let _ = self.subscribeSession(&sessionId).await;
        let targetModel = {
            let models = self.models.read();
            let existingSel = {
                let live = self.live.lock();
                let proj = live
                    .activeSessionFollow
                    .as_ref()
                    .filter(|f| f.sessionId == sessionId)
                    .map(|f| &f.projections)
                    .or_else(|| live.sessionProjections.get(&sessionId));
                proj.and_then(|p| p.get("modelSelection"))
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("next").or_else(|| m.get("lastUsed")))
                    .cloned()
            };
            if !requestedModel.is_empty() {
                requestedModel
            } else if let Some(selModel) = existingSel.as_ref().and_then(|s| {
                let prov = s.get("provider").and_then(Value::as_str)?;
                let mid = s.get("model").and_then(Value::as_str)?;
                (isCodaProvider(prov) && models.iter().any(|m| m.modelId == mid))
                    .then(|| mid.to_owned())
            }) {
                selModel
            } else {
                models[0].modelId.clone()
            }
        };

        let mut selectReq = json!({
            "sessionId": sessionId,
            "provider": self.dshProviderForModel(&targetModel),
            "model": targetModel,
        });
        if let Some(ref effort) = reasoningEffort
            && let Some(obj) = selectReq.as_object_mut()
        {
            obj.insert("reasoningEffort".into(), json!(effort));
        }
        let selectedRes = self
            .dshRpc("session/selectModel", json!({ "request": selectReq }))
            .await?;
        let normalizedSel = normalizeSelectedCoda(selectedRes.get("selected"));
        {
            let mut live = self.live.lock();
            if let Some(active) = live.activeSessionFollow.as_mut()
                && active.sessionId == sessionId
            {
                let lastUsed = active
                    .projections
                    .get("modelSelection")
                    .and_then(|m| m.get("lastUsed"))
                    .cloned()
                    .unwrap_or(Value::Null);
                active.projections.insert(
                    "modelSelection".into(),
                    json!({ "lastUsed": lastUsed, "next": normalizedSel }),
                );
            }
            let titlePreview: String = text.chars().take(48).collect();
            if let Some(sum) = live.sessionSummaries.get_mut(&sessionId) {
                sum.blank = false;
                sum.running = true;
                sum.error = None;
                sum.updatedAt = nowMillis();
                if sum.title.is_empty() || sum.title == "新对话" {
                    sum.title = titlePreview;
                }
            } else {
                live.sessionSummaries.insert(
                    sessionId.clone(),
                    SessionSummaryItem {
                        sessionId: sessionId.clone(),
                        title: if titlePreview.is_empty() {
                            "新对话".to_owned()
                        } else {
                            titlePreview
                        },
                        updatedAt: nowMillis(),
                        running: true,
                        blank: false,
                        cwd: None,
                        origin: None,
                        parentSessionId: None,
                        error: None,
                    },
                );
            }
        }

        let mode = if inputStr(input, "mode") == Some("steer") {
            "steer"
        } else {
            "queue"
        };
        let _ = self
            .dshRpc(
                "session/prompt",
                json!({
                    "request": {
                        "requestId": format!("req-{}", Uuid::new_v4()),
                        "sessionId": sessionId,
                        "mode": mode,
                        "content": [{ "type": "text", "text": text }],
                    }
                }),
            )
            .await?;
        Ok(json!({ "sessionId": sessionId, "state": self.buildStateSnapshot().await }))
    }
}

fn normalizeSelectedCoda(raw: Option<&Value>) -> Value {
    match raw.and_then(Value::as_object) {
        Some(obj) => {
            let mut cloned = obj.clone();
            cloned.insert("provider".into(), json!("coda"));
            Value::Object(cloned)
        }
        None => raw.cloned().unwrap_or(Value::Null),
    }
}

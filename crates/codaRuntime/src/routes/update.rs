//! N4-C：桌面更新状态查询、检查、下载与交接（4 条路由）。
//! 复用外壳 `Updater` 与 `coda_core::update` 验签，不另建信任根，不放宽签名、布局或版本校验。
use super::{
    Caller, Control, Fail, Out,
    guard, invalidField, queryMap,
    shell::{LocalUpdateInfo, Shell, UpdateFault, UpdateProgressEvent, UpdateTarget},
};
use crate::turn::TurnError;
use axum::{
    body::{Body, Bytes, HttpBody},
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::Response,
};
use coda_core::update::compareVersions;
use hyper::body::{Frame, SizeHint};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cmp::Ordering,
    collections::HashSet,
    path::Path,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use url::Url;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Snapshot,
    Check,
    Download,
    Apply,
}

impl Op {
    pub(super) fn lookup(method: &axum::http::Method, path: &str) -> Option<Self> {
        let get = matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD);
        let post = *method == axum::http::Method::POST;
        Some(match path {
            "/api/desktop/update" if get => Self::Snapshot,
            "/api/desktop/update/check" if post => Self::Check,
            "/api/desktop/update/download" if post => Self::Download,
            "/api/desktop/update/apply" if post => Self::Apply,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateAttempt {
    attemptId: String,
    runtimeId: String,
    channel: String,
    targetVersion: String,
    targetHash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<String>,
}

#[derive(Clone, Debug)]
struct VerifiedTarget {
    baseUrl: String,
    version: String,
    hash: String,
    tarSha256: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressSnapshot {
    phase: &'static str,
    received: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    total: Option<u64>,
}

/// 下载更新时预取模块包的总时限：超时就放弃预取，不拖住更新本身。
#[cfg(any(feature = "work", feature = "harness", feature = "science"))]
const modulePrefetchTimeout: Duration = Duration::from_secs(180);

const cancelledHandoffMessage: &str = "更新交接取消，未退出外壳";
const legacyCancelledHandoffMessage: &str = "更新交接取消，未退出外殼";

fn isCancelledHandoffMessage(msg: &str) -> bool {
    msg == cancelledHandoffMessage || msg == legacyCancelledHandoffMessage
}

struct State {
    runtimeId: String,
    checkingUpdate: bool,
    downloadingUpdate: bool,
    applyingUpdate: bool,
    updateError: String,
    applyError: String,
    updateProgress: Option<ProgressSnapshot>,
    checkedSource: Option<String>,
    lastSource: Option<String>,
    target: Option<UpdateTarget>,
    release: Option<VerifiedTarget>,
    cancelledUpdateAttempt: Option<String>,
    /// 最近读到的更新说明：`(目标版本, 原文)`，同版本复查不重复下载。
    notes: Option<(String, String)>,
}

pub(super) struct UpdateManager {
    state: Mutex<State>,
}

impl Default for UpdateManager {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                runtimeId: Uuid::new_v4().to_string(),
                checkingUpdate: false,
                downloadingUpdate: false,
                applyingUpdate: false,
                updateError: String::new(),
                applyError: String::new(),
                updateProgress: None,
                checkedSource: None,
                lastSource: None,
                target: None,
                release: None,
                cancelledUpdateAttempt: None,
                notes: None,
            }),
        }
    }
}

pub(super) fn isValidUpdateUrl(value: &str) -> bool {
    if value.is_empty() || value.encode_utf16().count() > 2048 || value.trim() != value {
        return false;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

fn configuredUrl(value: &str) -> String {
    let trimmed = value.trim();
    if isValidUpdateUrl(trimmed) {
        trimmed.to_owned()
    } else {
        String::new()
    }
}

fn readSettingsJson(data: &Path) -> Value {
    let path = data.join("settings.json");
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_else(|| json!({}))
}

struct UpdateSource {
    key: String,
    urls: Vec<String>,
}

fn getUpdateSource(data: &Path, local: &LocalUpdateInfo) -> UpdateSource {
    let root = readSettingsJson(data);
    let settings = root.get("settings").and_then(Value::as_object);
    let source = settings
        .and_then(|s| s.get("desktopUpdateSource"))
        .and_then(Value::as_str)
        .unwrap_or("auto");
    let custom = settings
        .and_then(|s| s.get("desktopUpdateCustomUrl"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let official = configuredUrl(&local.officialUrl);
    let github = configuredUrl(&local.githubUrl);

    if source == "custom" && isValidUpdateUrl(custom) {
        return UpdateSource {
            key: format!("custom:{custom}"),
            urls: vec![custom.to_owned()],
        };
    }
    if source == "official" {
        return UpdateSource {
            key: "official".into(),
            urls: if official.is_empty() {
                Vec::new()
            } else {
                vec![official]
            },
        };
    }
    if source == "github" {
        return UpdateSource {
            key: "github".into(),
            urls: if github.is_empty() {
                Vec::new()
            } else {
                vec![github]
            },
        };
    }
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    for url in [official, github] {
        if !url.is_empty() && seen.insert(url.clone()) {
            urls.push(url);
        }
    }
    UpdateSource {
        key: "auto".into(),
        urls,
    }
}

/// 工作台包只发布到主源与自定义源；GitHub 备源只同步安装包，不含工作台。
#[cfg_attr(not(any(feature = "work", feature = "harness")), allow(dead_code))]
pub(super) fn workbenchSourceUrls(data: &Path, local: &LocalUpdateInfo) -> Vec<String> {
    let github = configuredUrl(&local.githubUrl);
    getUpdateSource(data, local)
        .urls
        .into_iter()
        .filter(|url| url != &github)
        .collect()
}

fn downloadPageUrl(local: &LocalUpdateInfo) -> String {
    let github = configuredUrl(&local.githubUrl);
    if github.is_empty() {
        return "https://codabot.app/#download".into();
    }
    let trimmed = github.trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/releases/latest/download") {
        return format!("{prefix}/releases/latest");
    }
    github
}

fn sourceError(url: &str, message: &str) -> String {
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| url.to_owned());
    format!("{host}：{message}")
}

const maxNotesBytes: usize = 64 * 1024;
const notesTimeout: Duration = Duration::from_secs(8);
const zhNotesMarker: &str = "<!-- lang:zh -->";

/// 更新说明与平台无关，由 `publishRelease.ts` 只上传到主源；经 GitHub 备源检查成功时多半主源不通，不再白等说明。
fn notesUrl(base: &str, local: &LocalUpdateInfo, version: &str) -> Option<Url> {
    if base.is_empty() || base == configuredUrl(&local.githubUrl) {
        return None;
    }
    let product = coda_core::update::AppTarget::fromIdentifier(&local.identifier).ok()?;
    let file = match product.product() {
        "bot" => format!("coda-{version}-notes.md"),
        other => format!("coda-{other}-{version}-notes.md"),
    };
    Url::parse(&format!("{}/{file}", base.trim_end_matches('/'))).ok()
}

/// 说明只用于展示，读不到不影响检查结果：不跟随跳转、限时限长。
async fn fetchReleaseNotes(url: Url) -> Option<String> {
    use futures_util::StreamExt;
    #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
    let client = super::workbench::httpClient(false).ok()?;
    #[cfg(not(any(feature = "work", feature = "harness", feature = "science")))]
    let client = {
        use rustls_platform_verifier::BuilderVerifierExt;
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .and_then(|b| b.with_platform_verifier())
        .ok()?
        .with_no_client_auth();
        reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?
    };
    let response = client.get(url).timeout(notesTimeout).send().await.ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|n| n > maxNotesBytes as u64)
    {
        return None;
    }
    let mut out = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.ok()?;
        if out.len().saturating_add(bytes.len()) > maxNotesBytes {
            return None;
        }
        out.extend_from_slice(&bytes);
    }
    let text = String::from_utf8(out).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// 说明正文先英文、`<!-- lang:zh -->` 之后为中文；中文界面取中文段，其余取英文段。
fn notesForLanguage(raw: &str, language: &str) -> String {
    let part = match raw.split_once(zhNotesMarker) {
        Some((_, zh)) if language.starts_with("zh") => zh,
        Some((en, _)) => en,
        None => raw,
    };
    part.trim().to_owned()
}

/// 只读当前安装版本的公共说明，不接受客户端传入 URL、版本或签名信息。
pub(super) async fn currentNotes(control: &Control, caller: &Caller) -> super::Reply {
    guard::strictLocalWith(caller, "请在当前设备查看更新说明")?;
    let version = control.shell.updateInfo().version;
    if !coda_core::update::validVersion(&version) {return Err(invalidField("version"));}
    let url = Url::parse(&format!("https://dl.codabot.app/desktop/coda-{version}-notes.md"))
        .map_err(|_|super::unavailable())?;
    let text = fetchReleaseNotes(url).await.ok_or_else(|| TurnError::new(StatusCode::NOT_FOUND,"暂时无法获取此版本的更新说明"))?;
    Ok((json!(coda_contracts::ClientReleaseNotes {version,content:notesForLanguage(&text,&caller.language)}),"成功"))
}

fn validAttemptField(value: Option<&Value>) -> Option<String> {
    let text = value?.as_str()?;
    let units = text.encode_utf16().count();
    (1..=512).contains(&units).then(|| text.to_owned())
}

fn parseAttempt(raw: &Value) -> Option<UpdateAttempt> {
    let map = raw.as_object()?;
    let failure = match map.get("failure") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return None,
    };
    Some(UpdateAttempt {
        attemptId: validAttemptField(map.get("attemptId"))?,
        runtimeId: validAttemptField(map.get("runtimeId"))?,
        channel: validAttemptField(map.get("channel"))?,
        targetVersion: validAttemptField(map.get("targetVersion"))?,
        targetHash: validAttemptField(map.get("targetHash"))?,
        failure,
    })
}

fn deleteAttemptSync(
    store: &super::SettingsStore,
    targetId: Option<&str>,
) -> Result<(), super::StoreError> {
    store.updateIf(|map| {
        let matches = match targetId {
            None => map.contains_key("desktopUpdateAttempt"),
            Some(id) => map
                .get("desktopUpdateAttempt")
                .and_then(|v| v.get("attemptId"))
                .and_then(Value::as_str)
                == Some(id),
        };
        if matches {
            map.remove("desktopUpdateAttempt");
            Ok(((), true))
        } else {
            Ok(((), false))
        }
    })
}

async fn writeAttempt(
    control: &Control,
    _language: &str,
    payload: Value,
) -> Result<(), super::BackendError> {
    let store = control.settings.clone();
    tokio::task::spawn_blocking(move || -> Result<(), super::BackendError> {
        let action = payload["action"].as_str().unwrap_or_default();
        match action {
            "set" => store.updateIf(|map| {
                let Some(attemptRaw) = payload.get("attempt") else {
                    return Ok(((), false));
                };
                let Some(validated) = parseAttempt(attemptRaw) else {
                    return Err(super::StoreError::bad("更新记录参数无效"));
                };
                let value = serde_json::to_value(validated)
                    .map_err(|_| super::StoreError::bad("更新记录参数无效"))?;
                map.insert("desktopUpdateAttempt".into(), value);
                Ok(((), true))
            }),
            "delete" => deleteAttemptSync(&store, payload.get("attemptId").and_then(Value::as_str)),
            _ => Ok(()),
        }
        .map_err(|err| super::BackendError {
            status: err.status,
            message: err.message,
            code: err.code.map(str::to_owned),
        })
    })
    .await
    .map_err(|_| super::BackendError {
        status: 503,
        message: "服务暂时不可用，请稍后再试".into(),
        code: None,
    })?
}

async fn resolveInstallFailure(
    control: &Control,
    local: &LocalUpdateInfo,
    runtimeId: &str,
    cancelledAttempt: Option<&str>,
    language: &str,
) -> Option<Value> {
    if local.channel == "dev" {
        return None;
    }
    let root = readSettingsJson(&control.data);
    let raw = root.get("desktopUpdateAttempt")?;
    if raw.is_null() {
        return None;
    }
    let Some(attempt) = parseAttempt(raw) else {
        let _ = writeAttempt(control, language, json!({ "action": "delete" })).await;
        return None;
    };
    if cancelledAttempt.is_some_and(|id| id == attempt.attemptId)
        || attempt.failure.as_deref().is_some_and(isCancelledHandoffMessage)
    {
        let _ = writeAttempt(
            control,
            language,
            json!({ "action": "delete", "attemptId": attempt.attemptId }),
        )
        .await;
        return None;
    }
    // ACT: 页面刷新不算重启；由进程内标识区分交接中与下一次实际启动。
    if attempt.runtimeId == runtimeId && attempt.failure.is_none() {
        return None;
    }
    if compareVersions(&attempt.targetVersion, &attempt.targetVersion).is_none() {
        let _ = writeAttempt(control, language, json!({ "action": "delete" })).await;
        return None;
    }
    let installedNewer =
        compareVersions(&local.version, &attempt.targetVersion) == Some(Ordering::Greater);
    if local.channel == attempt.channel
        && ((local.version == attempt.targetVersion && local.hash == attempt.targetHash)
            || installedNewer)
    {
        let _ = writeAttempt(
            control,
            language,
            json!({ "action": "delete", "attemptId": attempt.attemptId }),
        )
        .await;
        return None;
    }
    let message = attempt
        .failure
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            "更新重启后的版本或构建号与目标不一致，请下载完整安装包重新安装。".into()
        });
    if attempt.failure.is_none() {
        let mut updated = attempt.clone();
        updated.failure = Some(message.clone());
        let _ = writeAttempt(
            control,
            language,
            json!({ "action": "set", "attempt": updated }),
        )
        .await;
    }
    Some(json!({
        "attemptId": attempt.attemptId,
        "targetVersion": attempt.targetVersion,
        "targetHash": attempt.targetHash,
        "currentVersion": local.version,
        "currentHash": local.hash,
        "message": message,
        "downloadUrl": downloadPageUrl(local),
    }))
}

async fn snapshot(control: &Control, language: &str) -> Value {
    let local = control.shell.updateInfo();
    let source = getUpdateSource(&control.data, &local);
    let canUpdate = !local.manualUpdate && !local.unavailable && local.channel != "dev";
    let manualUpdate = !canUpdate;
    let downloadUrl = if manualUpdate {
        Some(
            local
                .downloadUrl
                .clone()
                .unwrap_or_else(|| downloadPageUrl(&local)),
        )
    } else {
        None
    };

    let (runtimeId, cancelled) = {
        let st = control.update.state.lock();
        (st.runtimeId.clone(), st.cancelledUpdateAttempt.clone())
    };

    let installFailure = resolveInstallFailure(
        control,
        &local,
        &runtimeId,
        cancelled.as_deref(),
        language,
    )
    .await;

    let st = control.update.state.lock();
    let validUpdate = st.checkedSource.as_deref() == Some(source.key.as_str());
    let target = st.target.as_ref();
    let fallbackError = if st.lastSource.as_deref() == Some(source.key.as_str()) {
        if !st.updateError.is_empty() {
            st.updateError.clone()
        } else if validUpdate && !st.applyError.is_empty() {
            st.applyError.clone()
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let error = installFailure
        .as_ref()
        .and_then(|f| f.get("message").and_then(Value::as_str))
        .map(str::to_owned)
        .unwrap_or(fallbackError);
    let hasInstallFailure = installFailure.is_some();

    let mut out = json!({
        "version": local.version,
        "channel": local.channel,
        "hash": local.hash,
        "latestVersion": if validUpdate { target.map_or("", |t| t.version.as_str()) } else { "" },
        "latestHash": if validUpdate { target.map_or("", |t| t.hash.as_str()) } else { "" },
        "error": error,
        "updateAvailable": !hasInstallFailure && validUpdate && target.is_some_and(|t| t.updateAvailable),
        "updateReady": !hasInstallFailure && canUpdate && validUpdate && target.is_some_and(|t| t.updateReady),
        "updating": st.downloadingUpdate || st.applyingUpdate,
        "canUpdate": canUpdate,
        "manualUpdate": manualUpdate,
    });
    if let Some(obj) = out.as_object_mut() {
        if let Some(failure) = installFailure {
            obj.insert("installFailure".into(), failure);
        }
        if let Some(url) = downloadUrl {
            obj.insert("downloadUrl".into(), Value::String(url));
        }
        if validUpdate
            && !hasInstallFailure
            && let Some(target) = target.filter(|t| t.updateAvailable)
            && let Some((version, raw)) = &st.notes
            && version == &target.version
        {
            let notes = notesForLanguage(raw, language);
            if !notes.is_empty() {
                obj.insert("releaseNotes".into(), Value::String(notes));
            }
        }
        if st.downloadingUpdate && validUpdate
            && let Some(progress) = &st.updateProgress
            && let Ok(val) = serde_json::to_value(progress)
        {
            obj.insert("updateProgress".into(), val);
        }
    }
    out
}

fn assertNotDowngrade(local: &LocalUpdateInfo, version: &str) -> Result<(), UpdateFault> {
    if version.is_empty() {
        return Ok(());
    }
    if compareVersions(version, &local.version) == Some(Ordering::Less) {
        return Err(UpdateFault {
            message: format!(
                "更新源版本 {version} 早于当前版本 {}，已阻止降级",
                local.version
            ),
            status: 409,
            localFailure: false,
        });
    }
    Ok(())
}

fn faultToFail(fault: UpdateFault) -> Fail {
    let status = StatusCode::from_u16(fault.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    // 页面只看到概括提示，原因写进诊断日志。
    tracing::warn!(status = fault.status, "更新失败：{}", fault.message);
    let message = if status.is_server_error() {
        "服务暂时不可用，请稍后再试".into()
    } else {
        fault.message
    };
    TurnError::new(status, message).into()
}

fn aggregateFailures(failures: &[(String, UpdateFault)]) -> Fail {
    for (message, fault) in failures {
        tracing::warn!(status = fault.status, "更新源不可用：{message}");
    }
    let statuses: Vec<u16> = failures.iter().map(|(_, f)| f.status).collect();
    let status = if !statuses.is_empty() && statuses.iter().all(|&s| s == 400) {
        400
    } else if statuses.contains(&409) {
        409
    } else if statuses.contains(&502) {
        502
    } else {
        503
    };
    let message = if status >= 500 {
        "服务暂时不可用，请稍后再试".to_owned()
    } else {
        failures
            .iter()
            .map(|(m, _)| m.as_str())
            .collect::<Vec<_>>()
            .join("；")
    };
    TurnError::new(
        StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        message,
    )
    .into()
}

/// 在 HTTP 200 响应体完全交出后再触发外壳更新交接；连接在写响应体前中断则立即取消交接。
struct ApplyGuard {
    sentAll: bool,
    handoffId: Option<String>,
    shell: Arc<dyn Shell>,
}

impl Drop for ApplyGuard {
    fn drop(&mut self) {
        if let Some(id) = self.handoffId.take() {
            self.shell.finishUpdateApply(id, self.sentAll);
        }
    }
}

struct ApplyBody {
    payload: Option<Bytes>,
    guard: ApplyGuard,
}

impl HttpBody for ApplyBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.as_mut().get_mut();
        match this.payload.take() {
            Some(bytes) => {
                // 声明了精确 Content-Length 时，Hyper 在交出完整首帧且 is_end_stream() == true 后
                // 不再发起第二次 poll_frame；在此标为已发送并由 Drop 触发 finishUpdateApply(id, true)。
                this.guard.sentAll = true;
                Poll::Ready(Some(Ok(Frame::data(bytes))))
            }
            None => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.payload.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.payload.as_ref().map_or(0, |b| b.len() as u64))
    }
}

fn applyResponseBody(payload: Vec<u8>, guard: ApplyGuard) -> Body {
    Body::new(ApplyBody {
        payload: Some(Bytes::from(payload)),
        guard,
    })
}

/// 防止客户端中途断连取消 future 时更新互斥位永久卡住。
struct BusyGuard {
    manager: Arc<UpdateManager>,
    kind: BusyKind,
    active: bool,
}

#[derive(Clone, Copy)]
enum BusyKind {
    Checking,
    Downloading,
    Applying,
}

impl BusyGuard {
    fn new(manager: Arc<UpdateManager>, kind: BusyKind) -> Self {
        Self {
            manager,
            kind,
            active: true,
        }
    }
    fn defuse(&mut self) {
        self.active = false;
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut st = self.manager.state.lock();
        match self.kind {
            BusyKind::Checking => st.checkingUpdate = false,
            BusyKind::Downloading => {
                st.downloadingUpdate = false;
                st.updateProgress = None;
            }
            BusyKind::Applying => st.applyingUpdate = false,
        }
    }
}

async fn handleCheck(control: &Control, parts: &Parts, language: &str) -> Result<Out, Fail> {
    let query = queryMap(parts);
    let silent = match query.get("silent") {
        None => false,
        Some(Value::String(s)) if s == "1" => true,
        Some(_) => return Err(invalidField("silent")),
    };
    let local = control.shell.updateInfo();
    let source = getUpdateSource(&control.data, &local);
    {
        let mut st = control.update.state.lock();
        if st.checkingUpdate || st.downloadingUpdate || st.applyingUpdate {
            return Err(
                TurnError::new(StatusCode::CONFLICT, "更新操作正在执行，请稍后再试。").into(),
            );
        }
        st.checkingUpdate = true;
        if !silent {
            st.updateError.clear();
            st.applyError.clear();
        }
        st.lastSource = Some(source.key.clone());
    }
    let _busy = BusyGuard::new(control.update.clone(), BusyKind::Checking);

    let finishError = |message: String, clearTarget: bool| {
        let mut st = control.update.state.lock();
        let sameSource = st.checkedSource.as_deref() == Some(source.key.as_str());
        let keepTarget = !clearTarget
            && sameSource
            && st.target.as_ref().is_some_and(|t| t.updateReady || silent);
        if !keepTarget {
            st.checkedSource = None;
            st.target = None;
            st.release = None;
        }
        if !silent {
            st.updateError = message;
        }
        st.checkingUpdate = false;
    };

    let errorSnapshot = |mut out: Value, message: &str| {
        // 静默检查失败不写入后台状态（避免后续 GET 误报），但本次响应带出 error 供前端退避与转前台时展示。
        if silent
            && let Some(obj) = out.as_object_mut()
            && obj.get("installFailure").is_none()
        {
            obj.insert("error".into(), Value::String(message.to_owned()));
        }
        out
    };

    if local.unavailable || local.channel == "dev" {
        let message = "此驗證版未啟用更新".to_owned();
        finishError(message.clone(), true);
        return Ok(Out::Data(errorSnapshot(
            snapshot(control, language).await,
            &message,
        )));
    }
    if source.urls.is_empty() {
        let message = "此客户端未配置所选更新源，请切换更新源或下载完整安装包。".to_owned();
        finishError(message.clone(), true);
        return Ok(Out::Data(errorSnapshot(
            snapshot(control, language).await,
            &message,
        )));
    }

    let mut errors = Vec::new();
    // ACT: 自动选择按主源、GitHub 顺序取第一个可用的源，不比较各源版本高低。
    for url in &source.urls {
        match control.shell.updateCheck(url.clone()).await {
            Ok(target) => match assertNotDowngrade(&local, &target.version) {
                Ok(()) => {
                    let targetVersion = target.version.clone();
                    let needNotes = target.updateAvailable;
                    let release = target.updateAvailable.then(|| VerifiedTarget {
                        baseUrl: url.clone(),
                        version: target.version.clone(),
                        hash: target.hash.clone(),
                        tarSha256: target.tarSha256.clone(),
                    });
                    // 外壳 Updater.selected 已切换为本次检查结果：在拉取更新说明（可能耗时或断连）前先提交状态，
                    // 避免请求中途取消时运行时保留旧 updateReady 与外壳 selected 脱节。
                    let notesVersion = {
                        let mut st = control.update.state.lock();
                        st.target = Some(target);
                        st.release = release;
                        st.checkedSource = Some(source.key.clone());
                        st.updateError.clear();
                        st.applyError.clear();
                        st.notes.as_ref().map(|(version, _)| version.clone())
                    };
                    if needNotes
                        && notesVersion.as_deref() != Some(targetVersion.as_str())
                        && let Some(link) = notesUrl(url, &local, &targetVersion)
                        && let Some(text) = fetchReleaseNotes(link).await
                    {
                        control.update.state.lock().notes = Some((targetVersion, text));
                    }
                    control.update.state.lock().checkingUpdate = false;
                    return Ok(Out::Data(snapshot(control, language).await));
                }
                Err(fault) => {
                    errors.push(if source.urls.len() > 1 {
                        sourceError(url, &fault.message)
                    } else {
                        fault.message
                    });
                }
            },
            Err(fault) => {
                errors.push(if source.urls.len() > 1 {
                    sourceError(url, &fault.message)
                } else {
                    fault.message
                });
            }
        }
    }
    let message = errors.join("；");
    finishError(message.clone(), false);
    Ok(Out::Data(errorSnapshot(
        snapshot(control, language).await,
        &message,
    )))
}

async fn handleDownload(control: &Control, language: &str) -> Result<Out, Fail> {
    let local = control.shell.updateInfo();
    let canUpdate = !local.manualUpdate && !local.unavailable && local.channel != "dev";
    if !canUpdate {
        return Err(TurnError::bad("当前客户端不支持应用内更新，请下载安装包。").into());
    }
    let source = getUpdateSource(&control.data, &local);
    let targetRelease = {
        let mut st = control.update.state.lock();
        if st.checkingUpdate || st.downloadingUpdate || st.applyingUpdate {
            return Err(
                TurnError::new(StatusCode::CONFLICT, "更新操作正在执行，请稍后再试。").into(),
            );
        }
        if st.checkedSource.as_deref() != Some(source.key.as_str()) {
            return Err(TurnError::bad("更新源已切换，请重新检查更新。").into());
        }
        let Some(release) = st.release.clone() else {
            return Err(TurnError::bad("请先检查并确认有可用更新。").into());
        };
        if !st.target.as_ref().is_some_and(|t| t.updateAvailable) {
            return Err(TurnError::bad("请先检查并确认有可用更新。").into());
        }
        st.downloadingUpdate = true;
        st.updateError.clear();
        st.applyError.clear();
        st.updateProgress = Some(ProgressSnapshot {
            phase: "downloading",
            received: 0,
            total: None,
        });
        release
    };
    let _busy = BusyGuard::new(control.update.clone(), BusyKind::Downloading);

    let mut urls = vec![targetRelease.baseUrl.clone()];
    for url in &source.urls {
        if url != &targetRelease.baseUrl {
            urls.push(url.clone());
        }
    }

    let manager = control.update.clone();
    let onProgress: Arc<dyn Fn(UpdateProgressEvent) + Send + Sync> = Arc::new(move |event| {
        let mut st = manager.state.lock();
        match event {
            UpdateProgressEvent::Downloading { received, total } => {
                st.updateProgress = Some(ProgressSnapshot {
                    phase: "downloading",
                    received,
                    total: total.filter(|&n| n > 0),
                });
            }
            UpdateProgressEvent::Preparing => {
                let received = st.updateProgress.as_ref().map_or(0, |p| p.received);
                let total = st.updateProgress.as_ref().and_then(|p| p.total);
                st.updateProgress = Some(ProgressSnapshot {
                    phase: "preparing",
                    received,
                    total,
                });
            }
        }
    });

    let mut failures: Vec<(String, UpdateFault)> = Vec::new();
    let mut currentRelease = targetRelease.clone();

    for url in &urls {
        let step = async {
            if url != &targetRelease.baseUrl {
                let checked = control.shell.updateCheck(url.clone()).await?;
                assertNotDowngrade(&local, &checked.version)?;
                if !checked.updateAvailable
                    || checked.version != targetRelease.version
                    || checked.hash != targetRelease.hash
                    || checked.tarSha256 != targetRelease.tarSha256
                {
                    return Err(UpdateFault {
                        message: "该源的更新与已检查的版本不一致".into(),
                        status: 409,
                        localFailure: false,
                    });
                }
                currentRelease = VerifiedTarget {
                    baseUrl: url.clone(),
                    version: checked.version,
                    hash: checked.hash,
                    tarSha256: checked.tarSha256,
                };
            }
            let downloaded = control
                .shell
                .updateDownload(url.clone(), onProgress.clone())
                .await?;
            if !downloaded.updateReady {
                return Err(UpdateFault {
                    message: "更新包尚未准备完成，请重试。".into(),
                    status: 503,
                    localFailure: false,
                });
            }
            assertNotDowngrade(&local, &downloaded.version)?;
            if downloaded.version != currentRelease.version
                || downloaded.hash != currentRelease.hash
            {
                return Err(UpdateFault {
                    message: "更新包与已验证的签名不一致，请重新检查更新。".into(),
                    status: 409,
                    localFailure: false,
                });
            }
            let verified = control
                .shell
                .updateVerify(url.clone(), currentRelease.tarSha256.clone())
                .await?;
            Ok::<UpdateTarget, UpdateFault>(verified)
        }
        .await;

        match step {
            Ok(verified) => {
                // 模块包只发布到主源与自定义源；安装包经 GitHub 备源下载成功时多半主源不通，
                // 预取只会逐个请求超时，白白拖住「可重启」，跳过（重启后照常按需下载）。
                if url.as_str() != configuredUrl(&local.githubUrl) {
                    prefetchModules(control, &currentRelease.version).await;
                }
                {
                    let mut st = control.update.state.lock();
                    st.target = Some(verified);
                    st.release = Some(currentRelease);
                    st.checkedSource = Some(source.key.clone());
                    st.downloadingUpdate = false;
                    st.updateProgress = None;
                }
                return Ok(Out::Data(snapshot(control, language).await));
            }
            Err(fault) => {
                if fault.localFailure {
                    let mut st = control.update.state.lock();
                    st.checkedSource = None;
                    st.updateError = fault.message.clone();
                    st.downloadingUpdate = false;
                    st.updateProgress = None;
                    return Err(faultToFail(fault));
                }
                let formatted = if urls.len() > 1 {
                    sourceError(url, &fault.message)
                } else {
                    fault.message.clone()
                };
                failures.push((formatted, fault));
            }
        }
    }

    {
        let mut st = control.update.state.lock();
        st.checkedSource = None;
        st.updateError = failures
            .iter()
            .map(|(m, _)| m.as_str())
            .collect::<Vec<_>>()
            .join("；");
        st.downloadingUpdate = false;
        st.updateProgress = None;
    }
    Err(aggregateFailures(&failures))
}

/// 安装包就绪后顺带预取新版本的模块包，重启后不必再下载；尽力而为，失败或超时时新版本启动后照旧下载。
async fn prefetchModules(control: &Control, version: &str) {
    #[cfg(any(feature = "work", feature = "harness", feature = "science"))]
    {
        let manager = control.update.clone();
        let onModules = move |received: u64, total: Option<u64>| {
            manager.state.lock().updateProgress = Some(ProgressSnapshot {
                phase: "modules",
                received,
                total,
            });
        };
        onModules(0, None);
        let _ = tokio::time::timeout(
            modulePrefetchTimeout,
            super::workbench::prefetchForUpdate(control, version, &onModules),
        )
        .await;
    }
    #[cfg(not(any(feature = "work", feature = "harness", feature = "science")))]
    let _ = (control, version);
}

async fn handleApply(control: &Control, language: &str) -> Result<Out, Fail> {
    let local = control.shell.updateInfo();
    let canUpdate = !local.manualUpdate && !local.unavailable && local.channel != "dev";
    if !canUpdate {
        return Err(TurnError::bad("当前客户端不支持应用内更新，请下载安装包。").into());
    }
    let source = getUpdateSource(&control.data, &local);
    let (release, runtimeId) = {
        let mut st = control.update.state.lock();
        if st.checkingUpdate || st.downloadingUpdate || st.applyingUpdate {
            return Err(
                TurnError::new(StatusCode::CONFLICT, "更新操作正在执行，请稍后再试。").into(),
            );
        }
        if st.checkedSource.as_deref() != Some(source.key.as_str()) {
            return Err(TurnError::bad("更新源已切换，请重新检查更新。").into());
        }
        let Some(release) = st.release.clone() else {
            return Err(TurnError::bad("请先下载更新。").into());
        };
        if !st.target.as_ref().is_some_and(|t| t.updateReady) {
            return Err(TurnError::bad("请先下载更新。").into());
        }
        st.applyingUpdate = true;
        st.updateError.clear();
        st.applyError.clear();
        (release, st.runtimeId.clone())
    };
    let mut busy = BusyGuard::new(control.update.clone(), BusyKind::Applying);

    let attemptId = Uuid::new_v4().to_string();
    let mut attemptRecorded = false;
    let applyResult = async {
        assertNotDowngrade(&local, &release.version).map_err(faultToFail)?;
        let verified = control
            .shell
            .updateVerify(release.baseUrl.clone(), release.tarSha256.clone())
            .await
            .map_err(|fault| {
                control.update.state.lock().checkedSource = None;
                faultToFail(fault)
            })?;
        if verified.version.is_empty() || verified.hash.is_empty() {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "更新包缺少目标版本或构建号，请重新下载。",
            )
            .into());
        }
        let attempt = UpdateAttempt {
            attemptId: attemptId.clone(),
            runtimeId,
            channel: local.channel.clone(),
            targetVersion: verified.version,
            targetHash: verified.hash,
            failure: None,
        };
        // 交接后宿主会退出，必须先在应用目录外记录安装目标。
        writeAttempt(
            control,
            language,
            json!({ "action": "set", "attempt": attempt }),
        )
        .await
        .map_err(|e| -> Fail {
            TurnError {
                status: StatusCode::from_u16(e.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
                message: e.message,
                code: e.code,
            }
            .into()
        })?;
        attemptRecorded = true;

        let manager = control.update.clone();
        let settingsStore = control.settings.clone();
        let attemptForCancel = attemptId.clone();
        let onHandoffFailed: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            {
                let mut st = manager.state.lock();
                st.applyError = cancelledHandoffMessage.into();
                st.cancelledUpdateAttempt = Some(attemptForCancel.clone());
                st.applyingUpdate = false;
            }
            // 释放 state 锁后再写盘：退出前已取消交接，必须清掉待重启核验记录，否则会永久阻塞后续更新。
            for retry in 0..2 {
                if deleteAttemptSync(&settingsStore, Some(&attemptForCancel)).is_ok() {
                    break;
                }
                if retry == 0 {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });

        let handoffId = control
            .shell
            .updateApply(release.baseUrl.clone(), onHandoffFailed)
            .await
            .map_err(faultToFail)?;
        Ok::<String, Fail>(handoffId)
    }
    .await;

    match applyResult {
        Ok(handoffId) => {
            // 尽早挂上响应体守卫：若后续读取快照或序列化期间客户端断连，Drop 会立即取消交接。
            let guard = ApplyGuard {
                sentAll: false,
                handoffId: Some(handoffId),
                shell: control.shell.clone(),
            };
            let data = snapshot(control, language).await;
            let message =
                crate::dispatch::LocaleService::translate(&crate::desktop::Language, language, "成功");
            let payload = serde_json::to_vec(&json!({
                "code": 200,
                "data": data,
                "message": message,
            }))
            .map_err(|_| super::unavailable())?;
            // ACT: 成功后宿主即将退出，保持互斥直到进程结束（或由 onHandoffFailed 复位）。
            busy.defuse();
            let len = payload.len();
            let body = applyResponseBody(payload, guard);
            let mut response = Response::new(body);
            let headers = response.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
            Ok(Out::Raw(response))
        }
        Err(fail) => {
            {
                let mut st = control.update.state.lock();
                st.updateError = fail.error.message.clone();
                if attemptRecorded {
                    st.cancelledUpdateAttempt = Some(attemptId.clone());
                }
                st.applyingUpdate = false;
            }
            if attemptRecorded {
                // ACT: 短暂写锁仅重试一次，后续查询可补清理；退出前仍不可写时无法跨进程确认取消。
                for retry in 0..2 {
                    if writeAttempt(
                        control,
                        language,
                        json!({ "action": "delete", "attemptId": attemptId }),
                    )
                    .await
                    .is_ok()
                    {
                        break;
                    }
                    if retry == 0 {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
            Err(fail)
        }
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
) -> Result<Out, Fail> {
    match op {
        Op::Snapshot => Ok(Out::Data(snapshot(control, &caller.language).await)),
        Op::Check => {
            guard::desktopPost(caller)?;
            handleCheck(control, parts, &caller.language).await
        }
        Op::Download => {
            guard::desktopPost(caller)?;
            tracing::info!("开始下载更新");
            handleDownload(control, &caller.language).await
        }
        Op::Apply => {
            guard::desktopPost(caller)?;
            tracing::info!("开始安装更新");
            handleApply(control, &caller.language).await
        }
    }
}

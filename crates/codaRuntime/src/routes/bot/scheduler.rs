//! 原生例行任务调度器与 `tmp/` 过期滚动清理（对应 `utils/bot/scheduler.ts` 与 `utils/bot/qqMedia.ts` 的 `cleanExpiredBotTmp`）。
//!
//! 桌面端切换后，例行任务计时与 24h 临时缓存清理仅由此处单一时钟驱动，串行执行：
//! - 每 30 秒检查一次（启动后立即检查一次）；
//! - 每 15 分钟清理一次 `~/.coda/tmp` 与各 `cd-<uuid>/tmp` 下超过 24 小时的普通文件与空子目录；
//! - 到期任务先在 `BotRegistryStore` 串行队列内复核领取（写入 `lastRunAt` 并排好 `nextRunAt`），
//!   经 QuickJS `packages/bot` 生成转达正文后直接交由 `NativeDispatch::background` 执行；
//! - 会话正忙（`EBUSY`/409）时恢复原记录并推迟 60 秒重试，其他失败写入 `lastError`，修改过的任务不回写；
//! - 宿主退出或停服时经 `CancellationToken` 停止调度。
use super::registry::{
    BotRegistryStore, BotSchedule, BotTimer, forgetBot, isBotStoreId, isTimerDue,
};
#[cfg(feature = "bot")]
use crate::plugins::BackgroundPlugins;
use crate::{
    delegation::background::{BackgroundRequest, BackgroundTurn, CloudRelay, Relay, RelayKind},
    desktop::DesktopHost,
    dispatch::NativeDispatch,
    groupRoom::state::TriggerAuthority,
    policy::{BotPolicy, PolicyInput, PolicyOutput, RelayKind as PolicyRelayKind, RelaySource},
    turn::TurnError,
};
use axum::{body::to_bytes, http::StatusCode};
use chrono::Utc;
use coda_core::desktopAccount::DesktopAccountAuthority;
use coda_plugin_host::Cancellation;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::ErrorKind,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// ACT: 30 秒检查一次、串行执行，同一时刻只跑一个例行任务；需要并发时再按 bot 分队列。
const checkInterval: Duration = Duration::from_secs(30);
const tmpCleanInterval: Duration = Duration::from_secs(15 * 60);
const tmpRetention: Duration = Duration::from_secs(24 * 60 * 60);
const busyRetryMs: i64 = 60_000;

pub struct BotScheduler {
    cancel: CancellationToken,
}

impl BotScheduler {
    /// 与常规定时执行共用同一宿主和入口。后台协调器不持有调度器，也不创建第二个时钟。
    #[cfg(feature = "bot")]
    pub fn routineResumer(
        host: &Arc<DesktopHost>,
        account: Option<Arc<DesktopAccountAuthority>>,
    ) -> crate::plugins::background::RoutineResumer {
        let host = Arc::downgrade(host);
        Box::new(move |pending, note| {
            let host = host.upgrade();
            let account = account.clone();
            Box::pin(async move {
                let host = host.ok_or_else(TurnError::stopping)?;
                let dispatch = host.dispatch().ok_or_else(TurnError::stopping)?;
                continueRoutine(&host, &dispatch, account.as_deref(), pending, note)
                    .await
                    .map_err(anyhow::Error::msg)
            })
        })
    }

    /// 在数据目录就绪后启动单一调度时钟。`isLocal` 为 false（连接远程电脑）时跳过本机例行任务执行。
    pub fn start(
        handle: &tokio::runtime::Handle,
        store: Arc<BotRegistryStore>,
        host: Arc<DesktopHost>,
        dispatch: Arc<NativeDispatch>,
        account: Option<Arc<DesktopAccountAuthority>>,
        isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        Self::startLoop(
            handle,
            store,
            host,
            dispatch,
            account,
            #[cfg(feature = "bot")]
            None,
            isLocal,
        )
    }

    /// 在数据目录就绪后启动单一调度时钟，并同步驱动原生插件后台轮询（单一时钟、无重复轮询）。
    #[cfg(feature = "bot")]
    pub fn startWithBackground(
        handle: &tokio::runtime::Handle,
        store: Arc<BotRegistryStore>,
        host: Arc<DesktopHost>,
        dispatch: Arc<NativeDispatch>,
        account: Option<Arc<DesktopAccountAuthority>>,
        background: Option<Arc<BackgroundPlugins>>,
        isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        Self::startLoop(handle, store, host, dispatch, account, background, isLocal)
    }

    fn startLoop(
        handle: &tokio::runtime::Handle,
        store: Arc<BotRegistryStore>,
        host: Arc<DesktopHost>,
        dispatch: Arc<NativeDispatch>,
        account: Option<Arc<DesktopAccountAuthority>>,
        #[cfg(feature = "bot")] background: Option<Arc<BackgroundPlugins>>,
        isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        handle.spawn(async move {
            let startedAt = Instant::now();
            let mut lastTmpClean: Option<Instant> = None;
            let mut lastMemoryTick: Option<Instant> = None;
            let mut memoryTask: Option<tokio::task::JoinHandle<()>> = None;
            loop {
                runTick(
                    &store,
                    &host,
                    &dispatch,
                    account.as_deref(),
                    #[cfg(feature = "bot")]
                    background.as_ref(),
                    isLocal.as_ref(),
                    startedAt,
                    &mut lastTmpClean,
                    &mut lastMemoryTick,
                    &mut memoryTask,
                    &token,
                )
                .await;
                tokio::select! {
                    biased;
                    _ = token.cancelled() => break,
                    _ = tokio::time::sleep(checkInterval) => {}
                }
            }
            if let Some(task) = memoryTask.take() {
                task.abort();
            }
        });
        Self { cancel }
    }

    pub fn stop(&self) {
        self.cancel.cancel();
    }
}

impl Drop for BotScheduler {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[allow(clippy::too_many_arguments)]
async fn runTick(
    store: &Arc<BotRegistryStore>,
    host: &Arc<DesktopHost>,
    dispatch: &Arc<NativeDispatch>,
    account: Option<&DesktopAccountAuthority>,
    #[cfg(feature = "bot")] background: Option<&Arc<BackgroundPlugins>>,
    isLocal: &(dyn Fn() -> bool + Send + Sync),
    startedAt: Instant,
    lastTmpClean: &mut Option<Instant>,
    lastMemoryTick: &mut Option<Instant>,
    memoryTask: &mut Option<tokio::task::JoinHandle<()>>,
    cancel: &CancellationToken,
) {
    if cancel.is_cancelled() || !isLocal() {
        return;
    }
    #[cfg(feature = "bot")]
    if let Some(bg) = background {
        bg.tick().await;
    }
    let shouldCleanTmp = lastTmpClean.is_none_or(|t| t.elapsed() >= tmpCleanInterval);
    if shouldCleanTmp {
        *lastTmpClean = Some(Instant::now());
        let botsRoot = store.botsRoot().to_path_buf();
        let _ = tokio::task::spawn_blocking(move || cleanExpiredBotTmp(&botsRoot)).await;
    }
    if memoryTask.as_ref().is_some_and(|t| t.is_finished()) {
        *memoryTask = None;
    }
    if memoryTask.is_none()
        && lastMemoryTick.is_none_or(|t| t.elapsed() >= Duration::from_secs(5 * 60))
    {
        *lastMemoryTick = Some(Instant::now());
        let hostClone = host.clone();
        let childCancel = cancel.child_token();
        *memoryTask = Some(tokio::spawn(async move {
            crate::desktop::memory::tickIfDue(&hostClone, startedAt, childCancel).await;
        }));
    }
    if cancel.is_cancelled() {
        return;
    }
    let storeRead = store.clone();
    let due: Vec<(String, String)> = match tokio::task::spawn_blocking(move || {
        let now = Utc::now();
        let reg = storeRead.read()?;
        let items = reg
            .bots
            .into_iter()
            .flat_map(|(file, meta)| {
                meta.timers
                    .into_iter()
                    .filter(move |t| isTimerDue(t, now))
                    .map(move |t| (file.clone(), t.id))
            })
            .collect::<Vec<_>>();
        Ok::<_, TurnError>(items)
    })
    .await
    {
        Ok(Ok(items)) => items,
        Ok(Err(err)) => {
            tracing::warn!("例行任务读取登记失败：{}", err.message);
            return;
        }
        Err(_) => return,
    };

    for (file, id) in due {
        if cancel.is_cancelled() || !isLocal() {
            break;
        }
        fireTimer(store, host, dispatch, account, &file, &id, cancel).await;
    }
}

fn deterministicRequestId(parts: &[&str]) -> Uuid {
    let mut hasher = Sha256::new();
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            hasher.update(b"\0");
        }
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn formatTimerPromptViaPolicy(timer: &BotTimer) -> Result<String, TurnError> {
    let policy = BotPolicy::start()
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match policy
        .callBot(
            PolicyInput::FormatRelayMessage {
                source: RelaySource {
                    kind: PolicyRelayKind::Timer,
                    name: timer.title.clone(),
                    monitor: matches!(timer.schedule, BotSchedule::Interval { .. }),
                    direct: false,
                    connector: false,
                },
                content: timer.prompt.clone(),
            },
            Cancellation::new(),
        )
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        PolicyOutput::FormatRelayMessage(text) => Ok(text),
        _ => Err(TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "内置策略返回了无效的例行任务正文",
        )),
    }
}

struct FireFailure {
    busy: bool,
    message: String,
}

/// 权限连接器批准后的补跑（docs/imConnectorDesign.md §6.3）：待批编号决定请求编号，批准说明附在任务内容后。
struct GrantResume<'a> {
    pendingId: &'a str,
    note: &'a str,
}

/// 例行任务触发前的接力账号核验（单聊与群聊同一份）：经接力保存的任务须与电脑当前登录的账号一致。
async fn checkRelayAccount(
    account: Option<&DesktopAccountAuthority>,
    timer: &BotTimer,
) -> Result<(), FireFailure> {
    if let Some(ref relay) = timer.cloudRelay {
        let Some(acc) = account else {
            return Err(FireFailure {
                busy: false,
                message: "这个例行任务经接力保存，电脑当前登录的账号已变化，请重新保存后再运行"
                    .into(),
            });
        };
        let statusVal = acc
            .status()
            .await
            .ok()
            .and_then(|s| serde_json::to_value(s).ok());
        let matched = statusVal.as_ref().is_some_and(|v| {
            v["signedIn"].as_bool() == Some(true)
                && v["tenant"].as_str() == Some(relay.tenant.as_str())
                && v["user"]["id"].as_str() == Some(relay.userId.as_str())
        });
        if !matched {
            return Err(FireFailure {
                busy: false,
                message: "这个例行任务经接力保存，电脑当前登录的账号已变化，请重新保存后再运行"
                    .into(),
            });
        }
    }
    Ok(())
}

/// 单聊例行任务：核验后经内置策略构造任务正文（群聊由成员回合按群聊模板另行包装，不走这一层）。
async fn timerPreflight(
    account: Option<&DesktopAccountAuthority>,
    timer: &BotTimer,
) -> Result<String, FireFailure> {
    checkRelayAccount(account, timer).await?;
    let timerClone = timer.clone();
    tokio::task::spawn_blocking(move || formatTimerPromptViaPolicy(&timerClone))
        .await
        .map_err(|_| FireFailure {
            busy: false,
            message: "构造例行任务内容失败".into(),
        })?
        .map_err(|e| FireFailure {
            busy: false,
            message: e.message,
        })
}

#[allow(clippy::too_many_arguments)]
async fn runTimerBackground(
    host: &Arc<DesktopHost>,
    dispatch: &Arc<NativeDispatch>,
    account: Option<&DesktopAccountAuthority>,
    file: &str,
    id: &str,
    timer: &BotTimer,
    lastRunAt: &str,
    resume: Option<GrantResume<'_>>,
) -> Result<(), FireFailure> {
    let prompt = timerPreflight(account, timer).await?;

    // 旧任务缺少 restricted 记录时按来源判定：非本机创建的任务按受限设备处理，不能借例行任务升级为完整工具。
    let restricted = timer.restricted.unwrap_or(!timer.localClient);
    let thread = if restricted {
        let hostClone = host.clone();
        let fileOwned = file.to_owned();
        tokio::task::spawn_blocking(move || {
            let home = hostClone.ensureBotHome()?;
            hostClone.ensureRestrictedThreadSync(&home, &fileOwned)
        })
        .await
        .map_err(|_| FireFailure {
            busy: false,
            message: "准备受限设备会话失败".into(),
        })?
        .map_err(|e| FireFailure {
            busy: false,
            message: e.message,
        })?
    } else {
        file.to_owned()
    };

    let (requestId, prompt) = match &resume {
        Some(resume) => (
            deterministicRequestId(&["timerGrant", file, id, resume.pendingId]),
            format!(
                "{prompt}\n\n{}。这是批准后的补跑：从上次被拒的步骤继续完成这项任务，已经完成的步骤不要重复。",
                resume.note
            ),
        ),
        None => (deterministicRequestId(&["timer", file, id, lastRunAt]), prompt),
    };
    let bgTurn = BackgroundTurn {
        requestId,
        file: file.to_owned(),
        thread,
        relay: Relay {
            kind: RelayKind::Timer,
            name: timer.title.clone(),
            content: timer.prompt.clone(),
            file: None,
            direct: false,
            monitor: matches!(timer.schedule, BotSchedule::Interval { .. }),
        },
        prompt,
        modelId: timer.modelId.clone(),
        thinkingLevel: None,
        contextWindow: None,
        maxOutputTokens: None,
        localClient: timer.localClient,
        restricted,
        connector: None,
        sender: None,
        cloudRelay: timer.cloudRelay.as_ref().map(|c| CloudRelay {
            userId: c.userId.clone(),
            tenant: c.tenant.clone(),
        }),
        depth: None,
        intent: Some(timer.prompt.clone()),
        queryText: None,
        routineId: Some(id.to_owned()),
        resumed: resume.is_some(),
    };

    let response = dispatch.background(BackgroundRequest::Run(Box::new(bgTurn))).await;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
        .await
        .map_err(|e| FireFailure {
            busy: false,
            message: format!("读取例行任务结果失败：{e}"),
        })?;
    if !status.is_success() {
        let bodyJson: Option<Value> = serde_json::from_slice(&bytes).ok();
        let code = bodyJson
            .as_ref()
            .and_then(|v| v["data"]["code"].as_str())
            .unwrap_or_default();
        let busy = status == StatusCode::CONFLICT || code == "EBUSY";
        let message = bodyJson
            .as_ref()
            .and_then(|v| v["message"].as_str())
            .unwrap_or("例行任务执行失败")
            .to_owned();
        return Err(FireFailure { busy, message });
    }

    // NDJSON 流里最后一个 error 事件表示执行中途失败。
    let text = String::from_utf8_lossy(&bytes);
    let mut streamError: Option<FireFailure> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if ev["type"].as_str() == Some("error") {
            let code = ev["code"].as_str().unwrap_or_default();
            let message = ev["message"]
                .as_str()
                .unwrap_or("例行任务执行失败")
                .to_owned();
            streamError = Some(FireFailure {
                busy: code == "EBUSY",
                message,
            });
        }
    }
    if let Some(err) = streamError {
        return Err(err);
    }
    Ok(())
}

/// 群聊例行任务：与单聊相同的接力账号核验与受限判定，再投递进群聊房间。
/// 正文只用主人写的原文，由成员回合套群聊模板（含 `[NO_REPLY]` 约定），不再叠一层单聊的例行任务指令。
async fn deliverGroupTimer(
    host: &Arc<DesktopHost>,
    account: Option<&DesktopAccountAuthority>,
    file: &str,
    id: &str,
    timer: &BotTimer,
) -> Result<(), FireFailure> {
    checkRelayAccount(account, timer).await?;
    // 旧任务缺少 restricted 记录时按来源判定，与单聊路径一致：非本机创建的任务按受限设备处理。
    let restricted = timer.restricted.unwrap_or(!timer.localClient);
    host.openGroupRoom(file)
        .and_then(|room| {
            room.deliverTimer(
                id.to_owned(),
                timer.title.clone(),
                matches!(timer.schedule, BotSchedule::Interval { .. }),
                timer.prompt.clone(),
                TriggerAuthority::timer(timer.localClient, restricted),
            )
        })
        .map(|_| ())
        .map_err(|err| FireFailure {
            busy: err.status == StatusCode::CONFLICT || err.status == StatusCode::TOO_MANY_REQUESTS,
            message: err.message,
        })
}

async fn fireTimer(
    store: &Arc<BotRegistryStore>,
    host: &Arc<DesktopHost>,
    dispatch: &Arc<NativeDispatch>,
    account: Option<&DesktopAccountAuthority>,
    file: &str,
    id: &str,
    cancel: &CancellationToken,
) {
    let storePrep = store.clone();
    let hostPrep = host.clone();
    let filePrep = file.to_owned();
    let idPrep = id.to_owned();
    let claimed = match tokio::task::spawn_blocking(move || -> Result<Option<(BotTimer, String)>, TurnError> {
        let home = hostPrep.ensureBotHome()?;
        let sessionPath = home.join(".agent").join("sessions").join(&filePrep);
        let exists = match fs::metadata(&sessionPath) {
            Ok(m) => m.is_file(),
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            Err(_) => return Ok(None),
        };
        if !exists {
            let _ = storePrep.update(|_, _, reg| {
                forgetBot(reg, &filePrep);
                Ok(())
            });
            return Ok(None);
        }
        storePrep.claimTimer(
            &filePrep,
            &idPrep,
            || hostPrep.isSessionActive(&home, &filePrep),
            busyRetryMs,
        )
    })
    .await
    {
        Ok(Ok(Some(c))) => c,
        _ => return,
    };

    if cancel.is_cancelled() {
        return;
    }
    let (timer, lastRunAt) = claimed;
    tracing::info!(timer = id, "例行任务触发");
    // D8：群聊例行任务直接投递进 GroupRoom（绕过防抖，按 @ 直达或全员自决，使用成员自身模型，无 askUser）。
    let result = if host.isGroupBotFile(file) {
        deliverGroupTimer(host, account, file, id, &timer).await
    } else {
        runTimerBackground(host, dispatch, account, file, id, &timer, &lastRunAt, None).await
    };
    if let Err(err) = result {
        tracing::warn!(timer = id, busy = err.busy, "例行任务未能执行：{}", err.message);
        let storePatch = store.clone();
        let filePatch = file.to_owned();
        let _ = tokio::task::spawn_blocking(move || {
            storePatch.patchTimerAfterRun(
                &filePatch,
                &lastRunAt,
                &timer,
                err.busy.then_some(busyRetryMs),
                &err.message,
            )
        })
        .await;
    }
}

/// 权限连接器批准后立即补跑一次这条例行任务，不改变下一次的定时；会话正忙时每 10 秒重试，最多 5 分钟。
#[cfg(feature = "bot")]
async fn continueRoutine(
    host: &Arc<DesktopHost>,
    dispatch: &Arc<NativeDispatch>,
    account: Option<&DesktopAccountAuthority>,
    pending: &crate::permissionConnector::Pending,
    note: &str,
) -> Result<String, String> {
    let crate::permissionConnector::PendingSource::Routine { routineId: id, .. } = &pending.source
    else {
        return Err("不是例行任务的请求".into());
    };
    let stopped = &dispatch.turns().shutdown.stopped;
    let file = pending.file.as_str();
    let id = id.as_str();
    let timer = host
        .botRegistry()
        .read()
        .map_err(|e| e.message)?
        .bots
        .get(file)
        .and_then(|meta| meta.timers.iter().find(|t| t.id == id).cloned())
        .ok_or_else(|| "这条例行任务已删除".to_owned())?;
    if timer.restricted.unwrap_or(!timer.localClient) {
        return Err("受限设备保存的例行任务不能用长期授权".into());
    }
    if !timer.enabled {
        return Err("这条例行任务已停用，没有补跑".into());
    }
    for _ in 0..30 {
        if stopped.is_cancelled() {
            return Err(TurnError::stopping().message);
        }
        let resume = GrantResume {
            pendingId: &pending.id,
            note,
        };
        match runTimerBackground(host, dispatch, account, file, id, &timer, "", Some(resume)).await {
            Ok(()) => return Ok("已补跑这条例行任务，结果见例行任务报告".into()),
            Err(err) if err.busy => tokio::select! {
                _ = stopped.cancelled() => return Err(TurnError::stopping().message),
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
            },
            Err(err) => return Err(err.message),
        }
    }
    Err("Coda 一直在忙，没能补跑；可以在例行任务里手动运行".into())
}

fn isSymlinkMeta(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn pruneDirOlderThan(dir: &Path, rootReal: &Path, cutoffMs: u128, removeSelf: bool) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return true;
    };
    if isSymlinkMeta(&meta) || !meta.is_dir() {
        return false;
    }
    let Ok(realDir) = coda_core::path::canonicalizePath(dir) else {
        return false;
    };
    if !coda_core::path::isSameOrWithinPath(rootReal, &realDir) {
        return false;
    }
    let Ok(entries) = fs::read_dir(&realDir) else {
        return false;
    };
    let mut remaining = 0usize;
    for entry in entries.flatten() {
        let childPath = realDir.join(entry.file_name());
        let Ok(childMeta) = fs::symlink_metadata(&childPath) else {
            continue;
        };
        if isSymlinkMeta(&childMeta) {
            remaining += 1;
            continue;
        }
        if childMeta.is_dir() {
            if !pruneDirOlderThan(&childPath, rootReal, cutoffMs, true) {
                remaining += 1;
            }
            continue;
        }
        if !childMeta.is_file() {
            remaining += 1;
            continue;
        }
        let mtimeMs = childMeta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
            .unwrap_or(u128::MAX);
        if mtimeMs < cutoffMs {
            if fs::remove_file(&childPath).is_err() {
                remaining += 1;
            }
        } else {
            remaining += 1;
        }
    }
    if removeSelf && remaining == 0 {
        let _ = fs::remove_dir(&realDir);
        return true;
    }
    remaining == 0
}

/// 24 小时滚动清理 `~/.coda/tmp` 与各 `cd-<uuid>/tmp`（拒绝跟随符号链接）。
pub(crate) fn cleanExpiredBotTmp(home: &Path) {
    let Ok(realHome) = coda_core::path::canonicalizePath(home) else {
        return;
    };
    let nowMs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let cutoffMs = nowMs.saturating_sub(tmpRetention.as_millis());

    let mut targets = vec![realHome.join("tmp")];
    if let Ok(entries) = fs::read_dir(&realHome) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && let Ok(name) = entry.file_name().into_string()
                && isBotStoreId(&name)
            {
                targets.push(realHome.join(name).join("tmp"));
            }
        }
    }
    for dir in targets {
        if let Ok(realTarget) = coda_core::path::canonicalizePath(&dir)
            && coda_core::path::isSameOrWithinPath(&realHome, &realTarget)
        {
            let _ = pruneDirOlderThan(&realTarget, &realTarget, cutoffMs, false);
        }
    }
}

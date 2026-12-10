//! 每个绑定的三条后台循环：本机监听、远端检测、检测对账（设计 §6.5）。后台只登记改动（本机改动进「待推回」、
//! 远端改动进待同步列表），从不落盘或推送；同步只在主人或工具发起时经 [`super::handoff`] 进行。

use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleOptions, runCycle, toolsFor};
use super::localWatch::{LocalEvent, LocalWatch, recursiveNative};
use super::super::helper::{HelperEvent, watchViaHelper};
use super::remoteWatch::{WatchMode, WatchMsg, chooseMode, findNewer, gitDirtyPaths, startInotify};
use super::rules::{RuleSet, watchExcludeRegex};
use super::runtime::Runtime;
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

const localBatch: Duration = Duration::from_millis(250);
const fullEvery: Duration = Duration::from_secs(600);
const degradedFullEvery: Duration = Duration::from_secs(30);
const headEvery: Duration = Duration::from_secs(5);
const pollMin: Duration = Duration::from_secs(1);
const pollMax: Duration = Duration::from_secs(30);
const errorRetry: Duration = Duration::from_secs(5);
/// 成批前等待改动安静的窗口与上限。
const settleQuiet: Duration = Duration::from_millis(400);
const settleMax: Duration = Duration::from_secs(3);

/// 启动三条循环（先 [`stop`] 旧的）。
pub(crate) fn start(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>) {
    rt.abortTasks();
    let weak = Arc::downgrade(hub);
    let mut tasks = rt.tasks.lock();
    tasks.push(tokio::spawn(cycleLoop(weak.clone(), rt.clone())));
    tasks.push(tokio::spawn(localLoop(rt.clone())));
    tasks.push(tokio::spawn(remoteLoop(weak, rt.clone())));
    drop(tasks);
    rt.requestFull();
}

async fn cycleLoop(weak: Weak<RemoteHub>, rt: Arc<Runtime>) {
    loop {
        let _ = tokio::time::timeout(Duration::from_secs(30), rt.wake.notified()).await;
        settle(&rt).await;
        let Some(hub) = weak.upgrade() else { return };
        if rt.isPaused() || rt.st.lock().handoffBusy {
            continue;
        }
        let _op = rt.op.lock().await;
        if rt.isPaused() {
            continue;
        }
        match runCycle(&hub, &rt, CycleOptions::default()).await {
            Ok(_) => {}
            Err(e) if e.code == Some("NOT_CONNECTED") => rt.setState(SyncState::Offline),
            Err(e) => {
                rt.setError(e.message);
                drop(_op);
                tokio::time::sleep(errorRetry).await;
            }
        }
    }
}

/// 等改动安静下来再成批检测：连续 [`settleQuiet`] 没有新事件即开始，最多等 [`settleMax`]。
/// 一次大改动（如远端 `rm -rf`）的事件会陆续到达，不等安静就会被拆成许多次小扫描。
async fn settle(rt: &Runtime) {
    let until = tokio::time::Instant::now() + settleMax;
    tokio::time::sleep(Duration::from_millis(120)).await;
    while tokio::time::Instant::now() < until {
        if tokio::time::timeout(settleQuiet, rt.wake.notified()).await.is_err() {
            break;
        }
    }
}

async fn localLoop(rt: Arc<Runtime>) {
    let (root, filter) = (rt.root(), rt.binding().filter);
    let (rootCopy, filterCopy) = (root.clone(), filter.clone());
    let watch = tokio::task::spawn_blocking(move || LocalWatch::start(&rootCopy, &filterCopy)).await.ok().flatten();
    let Some(mut watch) = watch else {
        fallbackLocal(&rt).await;
        return;
    };
    let mut full = tokio::time::interval(if watch.degraded { degradedFullEvery } else { fullEvery });
    full.tick().await;
    loop {
        tokio::select! {
            ev = watch.rx.recv() => {
                let Some(first) = ev else { return };
                let mut paths = HashSet::new();
                let mut rescan = absorb(first, &mut paths);
                let deadline = tokio::time::Instant::now() + localBatch;
                while let Ok(Some(more)) = tokio::time::timeout_at(deadline, watch.rx.recv()).await {
                    rescan |= absorb(more, &mut paths);
                }
                let headChanged = paths.remove(".git/HEAD");
                let rules = rt.rules.lock().local.clone();
                if let Some(rules) = rules {
                    paths.retain(|p| RuleSet::isRuleFile(p) || rules.allowed(p, false));
                    // 仅非原生递归监听平台（Linux inotify）需要为新建目录补注册监听，且放进阻塞线程避免卡住异步 worker。
                    if !recursiveNative && !paths.is_empty() {
                        let checkRoot = root.clone();
                        let checkPaths: Vec<String> = paths.iter().cloned().collect();
                        let checkRules = rules.clone();
                        let Ok(returned) = tokio::task::spawn_blocking(move || {
                            for p in &checkPaths {
                                if checkRoot.join(p).is_dir() {
                                    watch.addTree(p, &checkRules);
                                }
                            }
                            watch
                        })
                        .await else { return };
                        watch = returned;
                    }
                }
                if headChanged {
                    rt.dirty.lock().headCheck = true;
                }
                if rescan {
                    rt.requestFull();
                } else if !paths.is_empty() {
                    rt.markDirtyLocal(paths);
                } else if headChanged {
                    rt.wake.notify_one();
                }
            }
            _ = full.tick() => rt.requestFull(),
        }
    }
}

fn absorb(event: LocalEvent, paths: &mut HashSet<String>) -> bool {
    match event {
        LocalEvent::Paths(list) => {
            paths.extend(list);
            false
        }
        LocalEvent::Rescan => true,
    }
}

/// 本机监听不可用：只能靠更勤的完整对账。
async fn fallbackLocal(rt: &Arc<Runtime>) {
    loop {
        tokio::time::sleep(degradedFullEvery).await;
        rt.requestFull();
    }
}

fn debugMode() -> Option<WatchMode> {
    match std::env::var("CODA_HARNESS_SYNC_WATCH").ok().as_deref() {
        Some("inotify") => Some(WatchMode::Inotify),
        Some("git") => Some(WatchMode::GitStatus),
        Some("find") => Some(WatchMode::FindNewer),
        _ => None,
    }
}

async fn remoteLoop(weak: Weak<RemoteHub>, rt: Arc<Runtime>) {
    let mut forced = debugMode();
    let mut afterHelper = false;
    loop {
        let Some(hub) = weak.upgrade() else { return };
        let (hostId, root) = (rt.binding().hostId, rt.binding().remotePath);
        // 可选远端助手可用时优先使用其 inotify 监听；不可用或降级时落入下面的无代理检测
        if forced.is_none() {
            match helperLoop(&hub, &rt, &hostId, &root).await {
                Some(Ok(())) => {
                    drop(hub);
                    // 助手监听中断到下一种监听建立之间的改动，靠接替监听建立后的一次完整对账兜底
                    afterHelper = true;
                    tokio::time::sleep(errorRetry).await;
                    continue;
                }
                // 助手监听降级：同样在接替的无代理监听建立后补一次完整对账
                Some(Err(_)) => afterHelper = true,
                None => {}
            }
        }
        let Ok(tools) = toolsFor(&hub, &hostId).await else {
            tokio::time::sleep(errorRetry).await;
            continue;
        };
        let dirs = hub.sync.watchDirCount(&rt.id);
        let isGit = hub.sync.isGit(&rt.id);
        let mode = chooseMode(&tools, isGit, dirs, forced);
        rt.st.lock().mode = Some(mode);
        if std::mem::take(&mut afterHelper) {
            rt.requestFull();
        }
        let ended = match mode {
            WatchMode::Inotify => inotifyLoop(&hub, &rt, &hostId, &root).await,
            WatchMode::GitStatus => pollLoop(&hub, &rt, &hostId, &root, true).await,
            // `Helper` 只由上面的 `helperLoop` 使用，不会走到这里
            WatchMode::FindNewer | WatchMode::Helper => pollLoop(&hub, &rt, &hostId, &root, false).await,
        };
        drop(hub);
        if ended.is_err() && forced.is_none() && mode == WatchMode::Inotify {
            // 监听启动失败（监听数达上限等）：退回轮询方式
            forced = Some(if isGit { WatchMode::GitStatus } else { WatchMode::FindNewer });
        }
        tokio::time::sleep(errorRetry).await;
    }
}

/// 助手监听循环：`None` 表示本次没有可用的助手（直接走无代理方案）；`Some(Ok)` 表示监听中途结束，需重新选择。
async fn helperLoop(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, hostId: &str, root: &str) -> Option<Result<(), RemoteError>> {
    let filter = rt.binding().filter;
    let mut watch = match watchViaHelper(hub, hostId, root, &filter).await? {
        Ok(watch) => watch,
        Err(reason) => {
            hub.helperFail(hostId, &reason);
            return None;
        }
    };
    rt.st.lock().mode = Some(WatchMode::Helper);
    // 监听建立瞬间到首次对账之间的改动靠一次完整对账兜底
    rt.requestFull();
    let mut heads = tokio::time::interval(headEvery);
    let mut full = tokio::time::interval(fullEvery);
    full.tick().await;
    loop {
        tokio::select! {
            event = watch.rx.recv() => match event {
                Some(HelperEvent::Watch { paths, rescan }) => {
                    let rules = rt.rules.lock().remote.clone();
                    let kept: Vec<String> = paths.into_iter().filter(|p| RuleSet::isRuleFile(p) || rules.as_ref().is_none_or(|r| r.allowed(p, false))).collect();
                    if !kept.is_empty() { rt.markDirtyRemote(kept); }
                    if rescan { rt.requestFull(); }
                }
                Some(HelperEvent::Degraded(reason)) => {
                    hub.helperFail(hostId, &format!("助手监听降级（{reason}）"));
                    return Some(Err(RemoteError::bad("助手监听降级")));
                }
                None => return Some(Ok(())),
            },
            _ = heads.tick() => { rt.dirty.lock().headCheck = true; rt.wake.notify_one(); }
            _ = rt.nudge.notified() => { rt.dirty.lock().headCheck = true; rt.wake.notify_one(); }
            _ = full.tick() => rt.requestFull(),
        }
    }
}

async fn inotifyLoop(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, hostId: &str, root: &str) -> Result<(), RemoteError> {
    let regex = watchExcludeRegex(&hub.sync.ignoredDirs(&rt.id));
    let mut watch = startInotify(hub, hostId, root, &regex).await?;
    let mut heads = tokio::time::interval(headEvery);
    let mut full = tokio::time::interval(fullEvery);
    full.tick().await;
    loop {
        tokio::select! {
            msg = watch.rx.recv() => match msg {
                Some(WatchMsg::Paths(paths)) => {
                    let rules = rt.rules.lock().remote.clone();
                    let kept: Vec<String> = paths.into_iter().filter(|p| RuleSet::isRuleFile(p) || rules.as_ref().is_none_or(|r| r.allowed(p, false))).collect();
                    if !kept.is_empty() { rt.markDirtyRemote(kept); }
                }
                _ => return Err(RemoteError::bad("监听结束")),
            },
            _ = heads.tick() => { rt.dirty.lock().headCheck = true; rt.wake.notify_one(); }
            _ = rt.nudge.notified() => { rt.dirty.lock().headCheck = true; rt.wake.notify_one(); }
            _ = full.tick() => rt.requestFull(),
        }
    }
}

async fn pollLoop(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>, hostId: &str, root: &str, git: bool) -> Result<(), RemoteError> {
    let mut gap = pollMin;
    let mut previous: HashSet<String> = HashSet::new();
    let mut sinceFull = Duration::ZERO;
    let mut sinceHead = Duration::ZERO;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(gap) => {}
            _ = rt.nudge.notified() => gap = pollMin,
        }
        sinceFull += gap;
        sinceHead += gap;
        let changed = if git { gitPoll(hub, rt, hostId, root, &mut previous).await? } else { findPoll(hub, rt, hostId, root).await? };
        if sinceHead >= headEvery {
            sinceHead = Duration::ZERO;
            rt.dirty.lock().headCheck = true;
        }
        // 无助手时的兜底：`find -newer` 看不到删除，周期性做完整对账
        if sinceFull >= if git { fullEvery } else { Duration::from_secs(60) } {
            sinceFull = Duration::ZERO;
            rt.requestFull();
        }
        if changed {
            gap = pollMin;
        } else {
            gap = (gap * 2).min(pollMax);
        }
        rt.wake.notify_one();
    }
}

async fn gitPoll(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str, previous: &mut HashSet<String>) -> Result<bool, RemoteError> {
    let now: HashSet<String> = gitDirtyPaths(hub, hostId, root).await?.into_iter().collect();
    // 当前脏集合与上一轮脏集合的并集都要复查（还原后的文件不再出现在状态里）
    let union: Vec<String> = now.union(previous).cloned().collect();
    let moved = !union.is_empty();
    *previous = now;
    if moved {
        rt.markDirtyRemote(union);
    }
    Ok(moved)
}

async fn findPoll(hub: &RemoteHub, rt: &Arc<Runtime>, hostId: &str, root: &str) -> Result<bool, RemoteError> {
    match findNewer(hub, hostId, root, &rt.id).await? {
        None => {
            rt.requestFull();
            Ok(true)
        }
        Some(entries) => {
            let moved = !entries.is_empty();
            rt.markDirtyRemote(entries.into_keys());
            Ok(moved)
        }
    }
}

//! 每个绑定的后台检测（设计 §6.5）：定时看两端 `HEAD` 与未提交的改动数，只更新状态，从不落盘或推送。

use super::super::RemoteHub;
use super::super::syncApi::SyncState;
use super::gitSync::detect;
use super::runtime::Runtime;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const headEvery: Duration = Duration::from_secs(5);
/// 未提交的改动要读整个工作区，查得疏一些。
const changesEvery: Duration = Duration::from_secs(30);

/// 启动检测（先停掉旧的）。
pub(crate) fn start(hub: &Arc<RemoteHub>, rt: &Arc<Runtime>) {
    rt.abortTasks();
    rt.tasks.lock().push(tokio::spawn(detectLoop(Arc::downgrade(hub), rt.clone())));
}

async fn detectLoop(weak: Weak<RemoteHub>, rt: Arc<Runtime>) {
    let mut lastFull: Option<Instant> = None;
    // 刚失败的操作先让主人看到原因，不立刻被下一次检测清掉
    if rt.st.lock().state == SyncState::Error {
        let _ = tokio::time::timeout(headEvery, rt.wake.notified()).await;
    }
    loop {
        {
            let Some(hub) = weak.upgrade() else { return };
            // 同步、联调传输进行中就跳过这一次，结束后会再唤醒
            if let Ok(_op) = rt.op.try_lock()
                && !rt.st.lock().userPaused
            {
                let full = std::mem::take(&mut *rt.recheck.lock()) || lastFull.is_none_or(|t| t.elapsed() >= changesEvery);
                match detect(&hub, &rt, full).await {
                    Ok(()) if full => lastFull = Some(Instant::now()),
                    Ok(()) => {}
                    Err(e) if e.code == Some("NOT_CONNECTED") => rt.setState(SyncState::Offline),
                    Err(e) if !rt.isPaused() => rt.setError(e.message),
                    Err(_) => {}
                }
            }
        }
        let _ = tokio::time::timeout(headEvery, rt.wake.notified()).await;
    }
}

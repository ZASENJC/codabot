//! 连接事件驱动的后台工作（设计 §4.6）：连接成功后立即清扫远端缓存并每小时再扫一次；
//! 连接断开时丢弃该主机的 SFTP 会话与缓存，并移除其端口转发。
//! 另在启动时拉起空闲终端自动结束与中栏缓存同步的巡检循环（见 `idleClose`）。

use super::connection::PoolEvent;
use super::stageCache::{stageSweepInterval, sweepStages};
use super::sweep::{sweepHost, sweepInterval};
use super::RemoteHub;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// 连接成功到首次清扫之间的等待：让终端层先完成会话接回，避免把刚接回的目录当孤儿。
const firstSweepDelay: Duration = Duration::from_secs(3);

/// 启动事件监听任务（须在 tokio 运行时内；不在运行时内则跳过，由调用方保证后续在运行时内使用）。
pub(super) fn start(hub: &Arc<RemoteHub>) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let weak = Arc::downgrade(hub);
    startStageSweeper(weak.clone(), hub.hosts.dataDir().join("dragCache"));
    super::idleClose::start(weak.clone());
    let mut events = hub.connections.events();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let Some(hub) = weak.upgrade() else { break };
                    handle(&hub, &weak, event).await;
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
}

async fn handle(hub: &Arc<RemoteHub>, weak: &Weak<RemoteHub>, event: PoolEvent) {
    match event {
        PoolEvent::Connected { hostId } => startSweeper(hub, weak.clone(), hostId),
        PoolEvent::Lost { hostId, retrying } => {
            hub.helper.forget(&hostId);
            hub.files.forgetHost(&hostId).await;
            if !retrying {
                hub.forwards.removeHost(&hostId);
            }
        }
        PoolEvent::Disconnected { hostId } => {
            hub.helper.forget(&hostId);
            hub.files.forgetHost(&hostId).await;
            hub.forwards.removeHost(&hostId);
        }
    }
}

/// 为该主机（重新）启动清扫循环。
fn startSweeper(hub: &RemoteHub, weak: Weak<RemoteHub>, hostId: String) {
    let id = hostId.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(firstSweepDelay).await;
        loop {
            let Some(hub) = weak.upgrade() else { break };
            sweepHost(&hub, &id).await;
            drop(hub);
            tokio::time::sleep(sweepInterval).await;
        }
    });
    if let Some(old) = hub.files.tickers.lock().insert(hostId, task) {
        old.abort();
    }
}

/// 启动时与之后每 10 分钟清扫一次拖出暂存（超过 1 小时的整个目录）。
fn startStageSweeper(weak: Weak<RemoteHub>, root: std::path::PathBuf) {
    tokio::spawn(async move {
        loop {
            let dir = root.clone();
            let _ = tokio::task::spawn_blocking(move || sweepStages(&dir)).await;
            tokio::time::sleep(stageSweepInterval).await;
            if weak.strong_count() == 0 {
                break;
            }
        }
    });
}

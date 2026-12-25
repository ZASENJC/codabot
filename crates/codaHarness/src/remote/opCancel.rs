//! 传输的取消（设计 §6.9）：文件栏操作按前端的 `opId`、终端上传按 `uploadId` 登记；取消只置信号，由传输自己停下并清理半成品。

use super::syncApi::FileCancelResult;
use super::uploads::FilesState;
use super::{RemoteError, RemoteHub};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

/// 一次传输的取消信号；未登记的默认值不会被取消。
#[derive(Clone, Default)]
pub(crate) struct CancelSignal(Arc<Flag>);

#[derive(Default)]
struct Flag {
    set: AtomicBool,
    wake: Notify,
}

impl CancelSignal {
    fn cancel(&self) {
        self.0.set.store(true, Ordering::SeqCst);
        self.0.wake.notify_waiters();
    }

    /// 已取消时返回错误，供逐项循环在每一步之间停下。
    pub(crate) fn check(&self) -> Result<(), RemoteError> {
        if self.0.set.load(Ordering::SeqCst) { Err(cancelled()) } else { Ok(()) }
    }

    async fn wait(&self) {
        // 先登记再看标记：`Notified` 自创建起就能收到 `notify_waiters`，不会漏掉两步之间的取消
        let wake = self.0.wake.notified();
        if self.check().is_ok() {
            wake.await;
        }
    }

    /// 执行 `work`，期间被取消就放弃它并返回取消错误。
    pub(crate) async fn race<T>(&self, work: impl Future<Output = Result<T, RemoteError>>) -> Result<T, RemoteError> {
        tokio::select! {
            biased;
            () = self.wait() => Err(cancelled()),
            out = work => out,
        }
    }
}

const cancelledCode: &str = "TRANSFER_CANCELLED";

fn cancelled() -> RemoteError {
    RemoteError::conflict(cancelledCode, "已取消")
}

/// 批量传输取消时已传完的文件保留，在说明里写明数量。
pub(super) fn cancelledAfter(done: usize) -> RemoteError {
    if done == 0 { cancelled() } else { RemoteError::conflict(cancelledCode, format!("已取消，已传完的 {done} 个文件保留")) }
}

pub(super) fn isCancelled(error: &RemoteError) -> bool {
    error.code == Some(cancelledCode)
}

/// 登记期间可按标识取消；丢弃即撤销登记（请求中途断开同样生效）。
pub(super) struct CancelEntry<'a> {
    files: &'a FilesState,
    key: (String, String),
}

impl Drop for CancelEntry<'_> {
    fn drop(&mut self) {
        self.files.cancels.lock().remove(&self.key);
    }
}

impl FilesState {
    pub(super) fn enroll(&self, hostId: &str, id: &str, signal: &CancelSignal) -> CancelEntry<'_> {
        let key = (hostId.to_owned(), id.to_owned());
        self.cancels.lock().insert(key.clone(), signal.clone());
        CancelEntry { files: self, key }
    }

    /// 取得该主机的传输闸门：前面还有传输时先调用 `onQueued`，排队期间可取消。
    pub(super) async fn turn(&self, hostId: &str, signal: &CancelSignal, onQueued: impl FnOnce()) -> Result<tokio::sync::OwnedMutexGuard<()>, RemoteError> {
        let gate = self.gate(hostId);
        if let Ok(turn) = gate.clone().try_lock_owned() {
            return Ok(turn);
        }
        onQueued();
        signal.race(async { Ok(gate.lock_owned().await) }).await
    }
}

impl RemoteHub {
    /// 取消排队中或进行中的传输；标识不存在（已结束）时 `cancelled` 为假。
    pub fn cancelTransfer(&self, hostId: &str, opId: &str) -> FileCancelResult {
        let signal = self.files.cancels.lock().get(&(hostId.to_owned(), opId.to_owned())).cloned();
        if let Some(signal) = &signal {
            signal.cancel();
        }
        FileCancelResult { cancelled: signal.is_some() }
    }
}

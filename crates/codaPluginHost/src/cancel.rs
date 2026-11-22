use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Notify;

#[derive(Clone, Debug)]
pub struct Cancellation {
    flag: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl Cancellation {
    pub fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn cancel(&self) {
        if !self.flag.swap(true, Ordering::Release) {
            self.notify.notify_waiters();
        }
    }

    pub fn isCancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub(crate) fn rawFlag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    pub async fn cancelled(&self) {
        if self.isCancelled() {
            return;
        }
        let notified = self.notify.notified();
        if self.isCancelled() {
            return;
        }
        notified.await;
    }
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new()
    }
}

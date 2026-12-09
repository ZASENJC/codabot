//! 全宿主统一的成员/资源活动租约表（`ActivityRegistry`）。
//!
//! 协调单聊、群聊、例行任务、单聊 `messageBot` 与 QQ 连接器对同一成员或资源的并发占用：
//! - 后台调用（例行任务、单聊 `messageBot`、QQ）调用 `tryAcquire` 遇忙立即返回忙态（杜绝 AB-BA 死锁）；
//! - 主人单聊页面直发调用 `acquireOrWait` 支持可取消等待；
//! - V1 按 `ActivitySlot::Chat` 实现成员级轻互斥，V2 可平滑拆分为 `Chat`（聊天槽）与 `WorkspaceWrite`（工作区写锁）。
#![allow(non_snake_case, non_upper_case_globals)]

use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    sync::Arc,
};
use tokio::sync::Notify;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivitySlot {
    /// 成员聊天对话槽位（V1 主槽位）。
    Chat,
    /// V2 后台任务预留：工作区独占写租约。
    WorkspaceWrite,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityKind {
    SingleChat,
    GroupRoom { groupFile: String },
    Timer,
    RelayBot,
    Connector,
}

#[derive(Clone, Debug)]
pub struct ActivityHolder {
    pub kind: ActivityKind,
    pub ownerId: String,
    pub label: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ActivityBusy {
    pub key: String,
    pub slot: ActivitySlot,
    pub holder: ActivityHolder,
}

impl std::fmt::Display for ActivityBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.holder.kind {
            ActivityKind::GroupRoom { .. } => {
                if let Some(label) = &self.holder.label {
                    write!(f, "该 Coda 正在群聊「{label}」中回复")
                } else {
                    write!(f, "该 Coda 正在群聊中回复")
                }
            }
            ActivityKind::SingleChat => write!(f, "该 Coda 正在单聊中回复"),
            ActivityKind::Timer => write!(f, "该 Coda 正在执行例行任务"),
            ActivityKind::RelayBot => write!(f, "该 Coda 正在处理其他 Coda 的消息"),
            ActivityKind::Connector => write!(f, "该 Coda 正在处理外部连接器消息"),
        }
    }
}

impl std::error::Error for ActivityBusy {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityWaitError {
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LeaseKey {
    resource: String,
    slot: ActivitySlot,
}

struct ActiveEntry {
    token: Uuid,
    holder: ActivityHolder,
}

/// 进程内全局资源活动租约表。
#[derive(Default)]
pub struct ActivityRegistry {
    active: Mutex<HashMap<LeaseKey, ActiveEntry>>,
    notify: Notify,
}

/// RAII 租约守卫：析构时按 token 校验并释放占用，同时唤醒所有等待者。
pub struct ActivityLease {
    registry: Arc<ActivityRegistry>,
    key: LeaseKey,
    token: Uuid,
    released: bool,
}

impl std::fmt::Debug for ActivityLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActivityLease")
            .field("resource", &self.key.resource)
            .field("slot", &self.key.slot)
            .field("released", &self.released)
            .finish()
    }
}

impl ActivityLease {
    pub fn resource(&self) -> &str {
        &self.key.resource
    }

    pub fn slot(&self) -> ActivitySlot {
        self.key.slot
    }

    pub fn release(mut self) {
        self.releaseInner();
    }

    fn releaseInner(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let removed = {
            let mut active = self.registry.active.lock();
            match active.get(&self.key) {
                Some(entry) if entry.token == self.token => {
                    active.remove(&self.key);
                    true
                }
                _ => false,
            }
        };
        if removed {
            self.registry.notify.notify_waiters();
        }
    }
}

impl Drop for ActivityLease {
    fn drop(&mut self) {
        self.releaseInner();
    }
}

impl ActivityRegistry {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// 非阻塞尝试占用默认 `Chat` 槽位；遇忙立即返回当前持有者信息。
    pub fn tryAcquire(
        self: &Arc<Self>,
        resource: impl Into<String>,
        holder: ActivityHolder,
    ) -> Result<ActivityLease, ActivityBusy> {
        self.tryAcquireSlot(resource, ActivitySlot::Chat, holder)
    }

    /// 非阻塞尝试占用指定槽位；遇忙立即返回当前持有者信息。
    pub fn tryAcquireSlot(
        self: &Arc<Self>,
        resource: impl Into<String>,
        slot: ActivitySlot,
        holder: ActivityHolder,
    ) -> Result<ActivityLease, ActivityBusy> {
        let resource = resource.into();
        let key = LeaseKey {
            resource: resource.clone(),
            slot,
        };
        let mut active = self.active.lock();
        if let Some(existing) = active.get(&key) {
            return Err(ActivityBusy {
                key: resource,
                slot,
                holder: existing.holder.clone(),
            });
        }
        let token = Uuid::new_v4();
        active.insert(key.clone(), ActiveEntry { token, holder });
        Ok(ActivityLease {
            registry: self.clone(),
            key,
            token,
            released: false,
        })
    }

    /// 可取消等待直到获取默认 `Chat` 槽位。
    pub async fn acquireOrWait(
        self: &Arc<Self>,
        resource: impl Into<String>,
        holder: ActivityHolder,
        cancel: &CancellationToken,
    ) -> Result<ActivityLease, ActivityWaitError> {
        self.acquireSlotOrWait(resource, ActivitySlot::Chat, holder, cancel)
            .await
    }

    /// 可取消等待直到获取指定槽位（先 pin 并 `enable()` 注册到等待队列，再检查锁，彻底杜绝漏唤醒）。
    pub async fn acquireSlotOrWait(
        self: &Arc<Self>,
        resource: impl Into<String>,
        slot: ActivitySlot,
        holder: ActivityHolder,
        cancel: &CancellationToken,
    ) -> Result<ActivityLease, ActivityWaitError> {
        let resource = resource.into();
        loop {
            if cancel.is_cancelled() {
                return Err(ActivityWaitError::Cancelled);
            }
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            match self.tryAcquireSlot(resource.clone(), slot, holder.clone()) {
                Ok(lease) => return Ok(lease),
                Err(_) => {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return Err(ActivityWaitError::Cancelled),
                        _ = notified => {}
                    }
                }
            }
        }
    }

    pub fn isActive(&self, resource: &str) -> bool {
        self.isSlotActive(resource, ActivitySlot::Chat)
    }

    pub fn isSlotActive(&self, resource: &str, slot: ActivitySlot) -> bool {
        self.active.lock().contains_key(&LeaseKey {
            resource: resource.to_owned(),
            slot,
        })
    }

    pub fn holderOf(&self, resource: &str) -> Option<ActivityHolder> {
        self.slotHolderOf(resource, ActivitySlot::Chat)
    }

    pub fn slotHolderOf(&self, resource: &str, slot: ActivitySlot) -> Option<ActivityHolder> {
        self.active
            .lock()
            .get(&LeaseKey {
                resource: resource.to_owned(),
                slot,
            })
            .map(|entry| entry.holder.clone())
    }

    pub fn activeSnapshot(&self) -> Vec<(String, ActivitySlot, ActivityHolder)> {
        self.active
            .lock()
            .iter()
            .map(|(k, v)| (k.resource.clone(), k.slot, v.holder.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder(kind: ActivityKind, id: &str) -> ActivityHolder {
        ActivityHolder {
            kind,
            ownerId: id.into(),
            label: None,
        }
    }

    #[test]
    fn tryAcquireRejectsBusyAndReleasesOnDrop() {
        let reg = ActivityRegistry::new();
        let lease = reg
            .tryAcquire("alice.jsonl", holder(ActivityKind::SingleChat, "r1"))
            .expect("first acquire");
        assert!(reg.isActive("alice.jsonl"));
        let err = reg
            .tryAcquire("alice.jsonl", holder(ActivityKind::Timer, "r2"))
            .unwrap_err();
        assert_eq!(err.holder.ownerId, "r1");
        drop(lease);
        assert!(!reg.isActive("alice.jsonl"));
        reg.tryAcquire("alice.jsonl", holder(ActivityKind::Timer, "r2"))
            .expect("reacquire after drop");
    }

    #[tokio::test]
    async fn acquireOrWaitUnblocksWhenReleased() {
        let reg = ActivityRegistry::new();
        let lease = reg
            .tryAcquire(
                "alice.jsonl",
                holder(
                    ActivityKind::GroupRoom {
                        groupFile: "g1.jsonl".into(),
                    },
                    "g-run",
                ),
            )
            .expect("group lease");
        let reg2 = reg.clone();
        let cancel = CancellationToken::new();
        let task = tokio::spawn(async move {
            reg2.acquireOrWait("alice.jsonl", holder(ActivityKind::SingleChat, "s1"), &cancel)
                .await
                .map(|l| l.resource().to_owned())
        });
        tokio::task::yield_now().await;
        drop(lease);
        let acquired = task.await.unwrap().expect("should acquire after release");
        assert_eq!(acquired, "alice.jsonl");
    }

    #[tokio::test]
    async fn acquireOrWaitHonorsCancel() {
        let reg = ActivityRegistry::new();
        let _lease = reg
            .tryAcquire("bob.jsonl", holder(ActivityKind::SingleChat, "r1"))
            .expect("lease");
        let cancel = CancellationToken::new();
        let cancel2 = cancel.clone();
        let reg2 = reg.clone();
        let task = tokio::spawn(async move {
            reg2.acquireOrWait("bob.jsonl", holder(ActivityKind::SingleChat, "r2"), &cancel2)
                .await
                .map(|_| ())
        });
        tokio::task::yield_now().await;
        cancel.cancel();
        assert_eq!(task.await.unwrap(), Err(ActivityWaitError::Cancelled));
    }
}

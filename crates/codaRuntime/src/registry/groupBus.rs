//! 群聊协作的实时消息总线（迁移自 `apps/desktop/server/src/utils/bot/groupBus.ts`）。
//!
//! 主持交出的成员在回合进行期间登记在这里，可并发运行：
//! - 成员用 `postToGroup` 发言时，先经 `publish` 写入群聊主会话，再投递给协作中的其他成员；
//! - 对方在 `waitGroup` 中等待时立即唤醒，正在干活时经 `NativeDispatch::background(GroupPost)` 插话；
//! - 主人中途插话或单独传话（`deliverOwnerMessage`）同样走这里投递，并在插话 details 中标明 `owner: true`，
//!   由 `Steering::groupPost` 自动追加至成员本轮的主人原话审查依据。
//!
//! ACT: 登记只在单进程内存中维护；进程退出时尚未送达的收件箱消息丢失（群里已展示的发言已落盘）。
//! 需要跨进程持久投递时改为落盘收件箱。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    delegation::background::BackgroundRequest,
    dispatch::NativeDispatch,
    policy::{BotPolicy, PolicyInput, PolicyOutput},
};
use chrono::{SecondsFormat, Utc};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::oneshot;
use uuid::Uuid;

pub const groupTurnLimitsPosts: u32 = 30;
pub const groupTurnLimitsWaits: u32 = 30;
pub const groupTurnLimitsWaitSeconds: u64 = 300;
pub const groupTurnLimitsMaxWaitSeconds: u64 = 1800;
const displayLimit: usize = 1000;
const inboxRetryMs: u64 = 500;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupMember {
    pub file: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupPost {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct: Option<bool>,
    pub content: String,
    pub at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitEnd {
    Message,
    Queued,
    OthersDone,
    AllWaiting,
    Timeout,
}

impl WaitEnd {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Queued => "queued",
            Self::OthersDone => "othersDone",
            Self::AllWaiting => "allWaiting",
            Self::Timeout => "timeout",
        }
    }

    pub fn hint(self) -> Option<&'static str> {
        match self {
            Self::Message => None,
            Self::Queued => {
                Some("已有成员的消息在送达途中，这一步结束后就会收到，先看消息再决定要不要等")
            }
            Self::OthersDone => Some("其他成员都已结束，不会再有新消息，按已有信息直接收尾"),
            Self::AllWaiting => Some("所有人都在等、没人在干活，不要再等，按已有信息继续或收尾"),
            Self::Timeout => Some("等待超时；可以再等一次，或按已有信息继续"),
        }
    }
}

pub type PublishCallback = Arc<dyn Fn(&GroupMember, &str) + Send + Sync>;

struct Slot {
    slotId: Uuid,
    member: GroupMember,
    requestId: Uuid,
    dispatch: Weak<NativeDispatch>,
    inbox: Vec<GroupPost>,
    posts: u32,
    waits: u32,
    wake: Option<oneshot::Sender<WaitEnd>>,
    queued: bool,
    sending: bool,
    retryScheduled: bool,
}

struct Room {
    home: PathBuf,
    group: String,
    slots: HashMap<String, Slot>,
    publish: PublishCallback,
}

#[derive(Default)]
pub struct GroupBus {
    rooms: Arc<Mutex<HashMap<String, Room>>>,
}

/// RAII 守卫：成员回合退出（正常、错误或取消）时自动注销成员并唤醒可能死等的同伴。
pub struct GroupRunGuard {
    rooms: Arc<Mutex<HashMap<String, Room>>>,
    group: String,
    memberFile: String,
    slotId: Uuid,
}

impl Drop for GroupRunGuard {
    fn drop(&mut self) {
        let mut rooms = self.rooms.lock();
        let Some(room) = rooms.get_mut(&self.group) else {
            return;
        };
        if room
            .slots
            .get(&self.memberFile)
            .is_some_and(|s| s.slotId == self.slotId)
        {
            room.slots.remove(&self.memberFile);
            if room.slots.is_empty() {
                rooms.remove(&self.group);
            } else {
                wakeIfStalled(room);
            }
        }
    }
}

fn nowIso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn clipChars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn wakeIfStalled(room: &mut Room) {
    if room.slots.is_empty() || room.slots.values().any(|s| s.wake.is_none()) {
        return;
    }
    let reason = if room.slots.len() == 1 {
        WaitEnd::OthersDone
    } else {
        WaitEnd::AllWaiting
    };
    for slot in room.slots.values_mut() {
        if let Some(tx) = slot.wake.take() {
            let _ = tx.send(reason);
        }
    }
}

fn homeKey(path: &Path) -> String {
    let resolved = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy().into_owned();
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

fn formatGroupPostViaPolicy(post: &GroupPost) -> String {
    let fallback = || {
        if post.owner == Some(true) {
            let scope = if post.direct == Some(true) {
                "单独对你说"
            } else {
                "在群里说"
            };
            format!("[主人{scope}] {}", post.content)
        } else {
            format!(
                "[群聊消息] 成员 {}：{}",
                post.name, post.content
            )
        }
    };
    let Ok(policy) = BotPolicy::start() else {
        return fallback();
    };
    match policy.callBot(
        PolicyInput::FormatGroupPost {
            name: post.name.clone(),
            file: post.file.clone(),
            owner: post.owner == Some(true),
            direct: post.direct == Some(true),
            content: post.content.clone(),
        },
        Cancellation::new(),
    ) {
        Ok(PolicyOutput::FormatGroupPost(text)) => text,
        _ => fallback(),
    }
}

impl GroupBus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn isMemberInGroupRun(&self, home: &Path, member: &str) -> bool {
        let target = homeKey(home);
        let rooms = self.rooms.lock();
        rooms
            .values()
            .any(|room| homeKey(&room.home) == target && room.slots.contains_key(member))
    }

    pub fn join(
        &self,
        home: PathBuf,
        group: String,
        member: GroupMember,
        publish: PublishCallback,
        requestId: Uuid,
        dispatch: Weak<NativeDispatch>,
    ) -> Result<GroupRunGuard, String> {
        let mut rooms = self.rooms.lock();
        let room = rooms.entry(group.clone()).or_insert_with(|| Room {
            home,
            group: group.clone(),
            slots: HashMap::new(),
            publish: publish.clone(),
        });
        room.publish = publish;
        if room.slots.contains_key(&member.file) {
            return Err(format!(
                "{} 正在处理群里的另一项任务，等它回复后再交",
                member.name
            ));
        }
        let slotId = Uuid::new_v4();
        let memberFile = member.file.clone();
        room.slots.insert(
            memberFile.clone(),
            Slot {
                slotId,
                member,
                requestId,
                dispatch,
                inbox: Vec::new(),
                posts: 0,
                waits: 0,
                wake: None,
                queued: false,
                sending: false,
                retryScheduled: false,
            },
        );
        Ok(GroupRunGuard {
            rooms: self.rooms.clone(),
            group,
            memberFile,
            slotId,
        })
    }

    /// 触发指定成员槽位的收件箱投递：在等待则立即唤醒，否则经原生 `GroupPost` 插话（409 忙则 500ms 重试）。
    fn triggerFlush(&self, group: &str, memberFile: &str) {
        let spawnArgs = {
            let mut rooms = self.rooms.lock();
            let Some(room) = rooms.get_mut(group) else {
                return;
            };
            let Some(slot) = room.slots.get_mut(memberFile) else {
                return;
            };
            if slot.inbox.is_empty() {
                return;
            }
            if let Some(tx) = slot.wake.take() {
                let _ = tx.send(WaitEnd::Message);
                return;
            }
            if slot.sending {
                return;
            }
            slot.sending = true;
            Some((slot.slotId, slot.requestId, slot.dispatch.clone()))
        };
        let Some((slotId, requestId, weakDispatch)) = spawnArgs else {
            return;
        };
        let rooms = self.rooms.clone();
        let groupOwned = group.to_owned();
        let memberOwned = memberFile.to_owned();
        tokio::spawn(async move {
            flushSlotLoop(rooms, groupOwned, memberOwned, slotId, requestId, weakDispatch).await;
        });
    }

    /// 主人中途插话或单独传话：送给群里正在协作的全部或指定成员，返回收到消息的成员名称列表。
    pub fn deliverOwnerMessage(
        &self,
        group: &str,
        content: &str,
        member: Option<&str>,
    ) -> Vec<String> {
        let post = GroupPost {
            name: "主人".into(),
            file: None,
            owner: Some(true),
            direct: member.map(|_| true),
            content: content.to_owned(),
            at: nowIso(),
        };
        let (targetFiles, targetNames) = {
            let mut rooms = self.rooms.lock();
            let Some(room) = rooms.get_mut(group) else {
                return Vec::new();
            };
            let mut files = Vec::new();
            let mut names = Vec::new();
            for (file, slot) in &mut room.slots {
                if member.is_some_and(|m| m != file) {
                    continue;
                }
                slot.inbox.push(post.clone());
                files.push(file.clone());
                names.push(slot.member.name.clone());
            }
            (files, names)
        };
        for file in targetFiles {
            self.triggerFlush(group, &file);
        }
        targetNames
    }

    /// 成员在群里发言：显示到群聊主会话，并投递给目标成员，同时带回自己收件箱中尚未读到的消息。
    pub fn postMessage(
        &self,
        group: &str,
        member: &str,
        content: &str,
        to: Option<&[GroupMember]>,
    ) -> Result<Value, String> {
        let (publishCb, senderMember, displayText, deliveredNames, notInCollab, received, flushFiles) = {
            let mut rooms = self.rooms.lock();
            let Some(room) = rooms.get_mut(group) else {
                return Err("只有群聊主持交来的协作进行中才能在群里发言或等待".into());
            };
            let Some(slot) = room.slots.get_mut(member) else {
                return Err("只有群聊主持交来的协作进行中才能在群里发言或等待".into());
            };
            if slot.posts >= groupTurnLimitsPosts {
                return Err(format!(
                    "这次协作你已在群里发言 {groupTurnLimitsPosts} 条，请直接收尾，把结论写进最终回复"
                ));
            }
            slot.posts += 1;
            let senderMember = slot.member.clone();
            let received = std::mem::take(&mut slot.inbox);
            let publishCb = room.publish.clone();

            let otherFiles: Vec<(String, String)> = room
                .slots
                .values()
                .filter(|item| item.member.file != member)
                .map(|item| (item.member.file.clone(), item.member.name.clone()))
                .collect();

            let targetFiles: Vec<(String, String)> = match to {
                Some(list) => otherFiles
                    .iter()
                    .filter(|(f, _)| list.iter().any(|t| &t.file == f))
                    .cloned()
                    .collect(),
                None => otherFiles.clone(),
            };
            let notInCollab: Vec<String> = to
                .unwrap_or(&[])
                .iter()
                .filter(|item| !otherFiles.iter().any(|(f, _)| f == &item.file))
                .map(|item| item.name.clone())
                .collect();
            let mention = match to {
                Some(list) if !list.is_empty() => {
                    let tags: Vec<String> = list.iter().map(|m| format!("@{}", m.name)).collect();
                    format!("{} ", tags.join(" "))
                }
                _ => String::new(),
            };
            let displayText = clipChars(&format!("{mention}{content}"), displayLimit);

            let post = GroupPost {
                file: Some(senderMember.file.clone()),
                name: senderMember.name.clone(),
                owner: None,
                direct: None,
                content: content.to_owned(),
                at: nowIso(),
            };
            let mut flushFiles = Vec::new();
            let mut deliveredNames = Vec::new();
            for (file, name) in targetFiles {
                if let Some(targetSlot) = room.slots.get_mut(&file) {
                    targetSlot.inbox.push(post.clone());
                    flushFiles.push(file);
                    deliveredNames.push(name);
                }
            }
            (
                publishCb,
                senderMember,
                displayText,
                deliveredNames,
                notInCollab,
                received,
                flushFiles,
            )
        };

        publishCb(&senderMember, &displayText);
        for file in flushFiles {
            self.triggerFlush(group, &file);
        }

        Ok(json!({
            "delivered": deliveredNames,
            "notInCollab": notInCollab,
            "received": received,
        }))
    }

    /// 等待其他成员的群消息：收件箱非空立即返回；有插话排队先放行；其余成员都结束或都在等则立即唤醒。
    pub async fn waitMessages(
        &self,
        group: &str,
        member: &str,
        seconds: u64,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        if cancel.is_cancelled() {
            return Err("已中断".into());
        }
        enum WaitAction {
            Immediate(WaitEnd),
            Wait(oneshot::Receiver<WaitEnd>, Uuid),
        }

        let action = {
            let mut rooms = self.rooms.lock();
            let Some(room) = rooms.get_mut(group) else {
                return Err("只有群聊主持交来的协作进行中才能在群里发言或等待".into());
            };
            let Some(slot) = room.slots.get_mut(member) else {
                return Err("只有群聊主持交来的协作进行中才能在群里发言或等待".into());
            };
            if slot.wake.is_some() {
                return Err("已经在等群消息了".into());
            }
            if slot.waits >= groupTurnLimitsWaits {
                return Err(format!(
                    "这次协作你已等待 {groupTurnLimitsWaits} 次，请按已有信息收尾"
                ));
            }
            slot.waits += 1;
            if !slot.inbox.is_empty() {
                WaitAction::Immediate(WaitEnd::Message)
            } else if slot.queued {
                slot.queued = false;
                WaitAction::Immediate(WaitEnd::Queued)
            } else {
                let (tx, rx) = oneshot::channel();
                let slotId = slot.slotId;
                slot.wake = Some(tx);
                wakeIfStalled(room);
                WaitAction::Wait(rx, slotId)
            }
        };

        let rawReason = match action {
            WaitAction::Immediate(r) => r,
            WaitAction::Wait(rx, slotId) => {
                let outcome = tokio::select! {
                    res = rx => res.unwrap_or(WaitEnd::Timeout),
                    _ = tokio::time::sleep(Duration::from_secs(seconds)) => WaitEnd::Timeout,
                    _ = cancel.cancelled() => WaitEnd::Timeout,
                };
                let mut rooms = self.rooms.lock();
                if let Some(room) = rooms.get_mut(group)
                    && let Some(slot) = room.slots.get_mut(member)
                    && slot.slotId == slotId
                {
                    slot.wake = None;
                }
                outcome
            }
        };

        if cancel.is_cancelled() {
            return Err("已中断".into());
        }

        let (messages, others) = {
            let mut rooms = self.rooms.lock();
            let Some(room) = rooms.get_mut(group) else {
                return Ok(json!({
                    "reason": rawReason.asStr(),
                    "messages": [],
                    "others": [],
                }));
            };
            let messages = room
                .slots
                .get_mut(member)
                .map(|slot| std::mem::take(&mut slot.inbox))
                .unwrap_or_default();
            let others: Vec<Value> = room
                .slots
                .values()
                .filter(|item| item.member.file != member)
                .map(|item| {
                    json!({
                        "name": item.member.name,
                        "file": item.member.file,
                        "waiting": item.wake.is_some(),
                    })
                })
                .collect();
            (messages, others)
        };

        let effective = if !messages.is_empty() {
            WaitEnd::Message
        } else {
            rawReason
        };
        let mut out = json!({
            "reason": effective.asStr(),
            "messages": messages,
            "others": others,
        });
        if let Some(hint) = effective.hint() {
            out["hint"] = json!(hint);
        }
        Ok(out)
    }
}

async fn flushSlotLoop(
    rooms: Arc<Mutex<HashMap<String, Room>>>,
    group: String,
    memberFile: String,
    slotId: Uuid,
    requestId: Uuid,
    weakDispatch: Weak<NativeDispatch>,
) {
    let thread = format!("groups/{}/{memberFile}", group.trim_end_matches(".jsonl"));
    loop {
        let nextPost = {
            let mut guard = rooms.lock();
            let Some(room) = guard.get_mut(&group) else {
                return;
            };
            let Some(slot) = room.slots.get_mut(&memberFile) else {
                return;
            };
            if slot.slotId != slotId {
                return;
            }
            if slot.inbox.is_empty() {
                slot.sending = false;
                return;
            }
            if let Some(tx) = slot.wake.take() {
                let _ = tx.send(WaitEnd::Message);
                slot.sending = false;
                return;
            }
            slot.inbox.remove(0)
        };

        let Some(dispatch) = weakDispatch.upgrade() else {
            let mut guard = rooms.lock();
            if let Some(room) = guard.get_mut(&group)
                && let Some(slot) = room.slots.get_mut(&memberFile)
                && slot.slotId == slotId
            {
                slot.inbox.insert(0, nextPost);
                slot.sending = false;
            }
            return;
        };

        let postForFormat = nextPost.clone();
        let text = tokio::task::spawn_blocking(move || formatGroupPostViaPolicy(&postForFormat))
            .await
            .unwrap_or_else(|_| nextPost.content.clone());
        let details = serde_json::to_value(&nextPost).unwrap_or_else(|_| json!({}));

        let resp = dispatch
            .background(BackgroundRequest::GroupPost {
                requestId,
                thread: thread.clone(),
                text,
                details,
            })
            .await;

        if resp.status().is_success() {
            let mut guard = rooms.lock();
            if let Some(room) = guard.get_mut(&group)
                && let Some(slot) = room.slots.get_mut(&memberFile)
                && slot.slotId == slotId
            {
                slot.queued = true;
                if let Some(tx) = slot.wake.take() {
                    let _ = tx.send(WaitEnd::Queued);
                }
            }
            continue;
        }

        // 409 表示成员回合尚未建好或未入队：放回队首 500ms 后重试；其他状态（如 410 已结束）放弃重试。
        let shouldRetry = resp.status() == axum::http::StatusCode::CONFLICT;
        let spawnRetry = {
            let mut guard = rooms.lock();
            let Some(room) = guard.get_mut(&group) else {
                return;
            };
            let Some(slot) = room.slots.get_mut(&memberFile) else {
                return;
            };
            if slot.slotId != slotId {
                return;
            }
            slot.sending = false;
            if shouldRetry {
                slot.inbox.insert(0, nextPost);
                if !slot.retryScheduled {
                    slot.retryScheduled = true;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if spawnRetry {
            let roomsRetry = rooms.clone();
            let groupRetry = group.clone();
            let memberRetry = memberFile.clone();
            let dispatchRetry = weakDispatch.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(inboxRetryMs)).await;
                let shouldRun = {
                    let mut guard = roomsRetry.lock();
                    if let Some(room) = guard.get_mut(&groupRetry)
                        && let Some(slot) = room.slots.get_mut(&memberRetry)
                        && slot.slotId == slotId
                    {
                        slot.retryScheduled = false;
                        if !slot.inbox.is_empty() && !slot.sending {
                            if let Some(tx) = slot.wake.take() {
                                let _ = tx.send(WaitEnd::Message);
                                false
                            } else {
                                slot.sending = true;
                                true
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if shouldRun {
                    Box::pin(flushSlotLoop(
                        roomsRetry,
                        groupRetry,
                        memberRetry,
                        slotId,
                        requestId,
                        dispatchRetry,
                    ))
                    .await;
                }
            });
        }
        return;
    }
}

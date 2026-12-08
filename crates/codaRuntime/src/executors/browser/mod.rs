//! `BrowserBridge` 的原生实现：本机 Chromium + CDP，每个 ownerSession 独立进程与临时 profile。
//! 工具调用、人工输入与画面流共用同一个会话。
mod actions;
mod cdp;
mod keys;
mod launch;
mod policy;
mod proxy;
mod session;

use super::{failure, forbidden, invalid};
use coda_contracts::{HostBrowserInput, HostBrowserInputAction, HostFailure};
use coda_host::{
    BoxFuture, BrowserBridge, BrowserContext, defaultBrowserTimeout, maxPendingBrowserCalls,
};
use policy::Policy;
use serde::Serialize;
use serde_json::{Map, Value};
use session::Session;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, watch};

/// 同时存活的浏览器上限。
// ACT: 每个会话独占一个浏览器进程；满额时回收最久没用的空闲会话，没有闲置超时。
const maxSessions: usize = 8;

fn nowMillis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[derive(Clone, Debug, Default)]
pub struct BrowserSettings {
    pub executablePath: Option<PathBuf>,
    pub allowPrivateNetwork: bool,
}

/// 宿主读取插件设置；插件参数里的同名字段在 `codaHost` 已被拒绝。
pub trait BrowserSettingsProvider: Send + Sync {
    fn settings(&self, pluginId: &str) -> BrowserSettings;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserTabSummary {
    pub tabId: String,
    pub url: String,
    pub title: String,
    pub active: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSessionState {
    pub browserSessionId: String,
    pub tabId: String,
    pub url: String,
    pub title: String,
    pub canGoBack: bool,
    pub canGoForward: bool,
    pub status: &'static str,
    pub control: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attention: Option<&'static str>,
    /// 实时标签页列表：不进入模型 `toolResult`，仅向 `/api/browser/*` 人工视图接口与流输出。
    #[serde(skip)]
    pub tabs: Vec<BrowserTabSummary>,
    /// 最近一次被拦截的原因，供画面订阅方提示。
    #[serde(skip)]
    pub error: Option<String>,
}

impl Default for BrowserSessionState {
    fn default() -> Self {
        Self {
            browserSessionId: String::new(),
            tabId: String::new(),
            url: String::new(),
            title: String::new(),
            canGoBack: false,
            canGoForward: false,
            status: "",
            control: "agent",
            attention: None,
            tabs: Vec::new(),
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BrowserSessionRecord {
    pub owner: BrowserOwner,
    pub state: BrowserSessionState,
    pub startedAt: u64,
    pub updatedAt: u64,
}

/// 一帧 JPEG（base64）。
#[derive(Clone, Debug)]
pub struct Frame {
    pub sessionId: String,
    pub tabId: String,
    pub data: Arc<str>,
    pub width: u32,
    pub height: u32,
}

/// 浏览器归属；与工具调用的 `BrowserContext` 对应。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BrowserOwner {
    pub workspaceId: Option<String>,
    pub ownerSessionId: String,
}

type Slot = Arc<tokio::sync::Mutex<Option<Arc<Session>>>>;

struct Held {
    slot: Slot,
    used: Instant,
    startedAt: u64,
    updatedAt: u64,
}

/// 画面订阅与人工输入的调用方；受限标记与工具调用的 `BrowserContext` 同义。
#[derive(Clone, Debug)]
pub struct BrowserViewer {
    pub owner: BrowserOwner,
    pub restricted: bool,
    pub mobile: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputClaim {
    None,
    Canvas,
    Toolbar,
}

fn classifyInputClaim(input: &Value) -> InputClaim {
    let kind = input["type"].as_str().unwrap_or_default();
    let event = input["event"].as_str();
    match kind {
        "mouse" if event == Some("down") => InputClaim::Canvas,
        "click" | "wheel" | "text" => InputClaim::Canvas,
        "key" if event != Some("up") => InputClaim::Canvas,
        "navigate" | "back" | "forward" | "reload" | "selectTab" | "newTab" | "closeTab" => {
            InputClaim::Toolbar
        }
        _ => InputClaim::None,
    }
}

/// 工具调用、画面订阅与人工输入共用的准入检查。
fn admit(restricted: bool, mobile: bool, ownerSessionId: &str) -> Result<(), HostFailure> {
    if restricted || mobile {
        return Err(forbidden("当前环境不允许调用本地浏览器"));
    }
    if ownerSessionId.trim().is_empty() {
        return Err(invalid("浏览器操作缺少 Agent 会话身份"));
    }
    Ok(())
}

/// 关闭最久没用的空闲会话，优先选没有画面订阅的；正在启动或执行动作的不动。
fn evictIdle(slots: &mut HashMap<BrowserOwner, Held>) -> bool {
    let victim = slots
        .iter()
        .filter_map(|(owner, held)| {
            let slot = held.slot.try_lock().ok()?;
            let session = slot.as_ref()?;
            let _idle = session.actions.try_lock().ok()?;
            let watched = session.subscribers.load(Ordering::Acquire) > 0;
            Some(((watched, held.used), owner.clone()))
        })
        .min_by_key(|(order, _)| *order)
        .map(|(_, owner)| owner);
    let Some(held) = victim.and_then(|owner| slots.remove(&owner)) else {
        return false;
    };
    if let Ok(mut slot) = held.slot.try_lock()
        && let Some(session) = slot.take()
    {
        session.close();
    }
    true
}

/// 画面订阅。丢弃即退订；最后一个订阅离开时停流并释放按住的输入。
pub struct Subscription {
    pub state: watch::Receiver<BrowserSessionState>,
    pub frames: watch::Receiver<Option<Frame>>,
    session: Arc<Session>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let last = self.session.subscribers.fetch_sub(1, Ordering::AcqRel) == 1;
        let session = self.session.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _turn = session.actions.lock().await;
                if last {
                    let tabs: Vec<String> = session
                        .lock()
                        .tabs
                        .iter()
                        .map(|tab| tab.id.clone())
                        .collect();
                    for tab in tabs {
                        session.releaseInput(&tab).await;
                    }
                }
                session.stream().await;
            });
        }
    }
}

/// 动作中途被取消或超时：关闭会话，避免操作继续执行。
struct CloseOnCancel(Option<Arc<Session>>);

impl Drop for CloseOnCancel {
    fn drop(&mut self) {
        if let Some(session) = self.0.take() {
            session.close();
        }
    }
}

pub struct NativeBrowserBridge {
    settings: Arc<dyn BrowserSettingsProvider>,
    policy: Arc<Policy>,
    sessions: Mutex<HashMap<BrowserOwner, Held>>,
    calls: Semaphore,
}

impl NativeBrowserBridge {
    pub fn new(settings: Arc<dyn BrowserSettingsProvider>) -> Self {
        Self {
            settings,
            policy: Arc::default(),
            sessions: Mutex::default(),
            calls: Semaphore::new(maxPendingBrowserCalls),
        }
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<BrowserOwner, Held>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 取出归属者的槽位并记录使用时间。
    fn used(&self, owner: &BrowserOwner) -> Option<Slot> {
        let now = nowMillis();
        self.slots().get_mut(owner).map(|held| {
            held.used = Instant::now();
            held.updatedAt = now;
            held.slot.clone()
        })
    }

    /// 只有 `open` 能新建槽位，其他动作不会因此挤掉别人的会话。
    fn slot(&self, owner: &BrowserOwner, opening: bool) -> Result<Slot, HostFailure> {
        let now = nowMillis();
        let mut slots = self.slots();
        // 清掉已关闭且没有人持有的槽位。
        slots.retain(|_, held| {
            Arc::strong_count(&held.slot) > 1
                || held
                    .slot
                    .try_lock()
                    .map_or(true, |s| s.as_ref().is_some_and(|s| !s.isClosed()))
        });
        if let Some(held) = slots.get_mut(owner) {
            held.used = Instant::now();
            held.updatedAt = now;
            return Ok(held.slot.clone());
        }
        if !opening {
            return Err(invalid("请先调用 open 打开浏览器"));
        }
        if slots.len() >= maxSessions && !evictIdle(&mut slots) {
            return Err(failure(429, "BUSY", "打开的浏览器都在使用中，请稍后再试"));
        }
        let held = Held {
            slot: Slot::default(),
            used: Instant::now(),
            startedAt: now,
            updatedAt: now,
        };
        let slot = held.slot.clone();
        slots.insert(owner.clone(), held);
        Ok(slot)
    }

    async fn removeSessionIfSame(&self, owner: &BrowserOwner, target: &Arc<Session>) {
        let slot = self.slots().get(owner).map(|held| held.slot.clone());
        if let Some(slot) = slot {
            {
                let mut held = slot.lock().await;
                if held.as_ref().is_some_and(|s| Arc::ptr_eq(s, target)) {
                    held.take();
                } else {
                    return;
                }
            }
            let mut slots = self.slots();
            if slots
                .get(owner)
                .is_some_and(|h| h.slot.try_lock().is_ok_and(|g| g.is_none()))
            {
                slots.remove(owner);
            }
        }
    }

    /// 按启动时间列出仍在运行的受控浏览器，供常驻远程状态面板展示。
    pub async fn listSessions(&self) -> Vec<BrowserSessionRecord> {
        let pairs: Vec<(BrowserOwner, Slot, u64, u64)> = {
            let mut slots = self.slots();
            slots.retain(|_, held| {
                Arc::strong_count(&held.slot) > 1
                    || held
                        .slot
                        .try_lock()
                        .map_or(true, |s| s.as_ref().is_some_and(|s| !s.isClosed()))
            });
            slots
                .iter()
                .map(|(owner, held)| {
                    (
                        owner.clone(),
                        held.slot.clone(),
                        held.startedAt,
                        held.updatedAt,
                    )
                })
                .collect()
        };
        let mut records = Vec::with_capacity(pairs.len());
        for (owner, slot, startedAt, updatedAt) in pairs {
            let session = slot.lock().await.clone();
            let Some(session) = session.filter(|s| !s.isClosed()) else {
                continue;
            };
            let mut state = session.published.borrow().clone();
            if state.tabs.is_empty() {
                state.tabs = session.tabSummaries();
            }
            records.push(BrowserSessionRecord {
                owner,
                state,
                startedAt,
                updatedAt,
            });
        }
        records.sort_by(|a, b| {
            a.startedAt
                .cmp(&b.startedAt)
                .then_with(|| a.state.browserSessionId.cmp(&b.state.browserSessionId))
        });
        records
    }

    /// 只返回属于该归属者且仍在运行的会话。
    async fn existing(
        &self,
        owner: &BrowserOwner,
        browserSessionId: &str,
    ) -> Result<Arc<Session>, HostFailure> {
        let session = match self.used(owner) {
            Some(slot) => slot.lock().await.clone(),
            None => None,
        };
        session
            .filter(|s| s.id == browserSessionId && !s.isClosed())
            .ok_or_else(|| {
                failure(
                    404,
                    "NOT_FOUND",
                    "浏览器会话不存在，或不属于当前 Agent 对话",
                )
            })
    }

    /// 按 `browserSessionId` 查找仍在运行的会话归属（供工作区 HTTP 路由校验后构造 `BrowserViewer`）。
    pub async fn ownerOf(&self, browserSessionId: &str) -> Option<BrowserOwner> {
        let pairs: Vec<(BrowserOwner, Slot)> = self
            .slots()
            .iter()
            .map(|(owner, held)| (owner.clone(), held.slot.clone()))
            .collect();
        for (owner, slot) in pairs {
            if let Some(session) = slot.lock().await.as_ref()
                && session.id == browserSessionId
                && !session.isClosed()
            {
                return Some(owner);
            }
        }
        None
    }

    async fn run(
        &self,
        context: &BrowserContext,
        input: HostBrowserInput,
    ) -> Result<Value, HostFailure> {
        let owner = BrowserOwner {
            workspaceId: context.workspaceId.clone(),
            ownerSessionId: context.ownerSessionId.clone(),
        };
        let action = input.action;
        let mut args: Map<String, Value> = input
            .args
            .into_iter()
            .map(|(key, value)| (key, value.0))
            .collect();
        let requested = args
            .remove("browserSessionId")
            .and_then(|v| v.as_str().map(str::to_owned))
            .or_else(|| input.session.map(|id| id.to_string()));
        let settings = self.settings.settings(&context.pluginId);
        let session = match requested {
            Some(id) => self.existing(&owner, &id).await?,
            None => {
                let slot = self.slot(&owner, action == HostBrowserInputAction::Open)?;
                let mut held = slot.lock().await;
                match held.as_ref().filter(|s| !s.isClosed()) {
                    Some(session) => session.clone(),
                    None if action == HostBrowserInputAction::Open => {
                        // 创建途中被取消时 Session 随 future 丢弃，进程与 profile 一起回收。
                        let session = Session::open(
                            settings.executablePath.as_deref(),
                            settings.allowPrivateNetwork,
                            self.policy.clone(),
                        )
                        .await?;
                        *held = Some(session.clone());
                        session
                    }
                    None => return Err(invalid("请先调用 open 打开浏览器")),
                }
            }
        };
        let _turn = session.actions.lock().await;
        session
            .allowPrivate
            .store(settings.allowPrivateNetwork, Ordering::Relaxed);
        let mut guard = CloseOnCancel(Some(session.clone()));
        let result = actions::perform(&session, &self.policy, action, &args).await;
        if !matches!(&result, Err(error) if error.status == 504) {
            guard.0 = None;
        }
        result
    }

    pub async fn subscribe(
        &self,
        viewer: &BrowserViewer,
        browserSessionId: &str,
    ) -> Result<Subscription, HostFailure> {
        let owner = &viewer.owner;
        admit(viewer.restricted, viewer.mobile, &owner.ownerSessionId)?;
        let session = self.existing(owner, browserSessionId).await?;
        session.subscribers.fetch_add(1, Ordering::AcqRel);
        let subscription = Subscription {
            state: session.published.subscribe(),
            frames: session.frames.subscribe(),
            session: session.clone(),
        };
        let _turn = session.actions.lock().await;
        session.stream().await;
        Ok(subscription)
    }

    /// 页面画面上的人工操作；页面或输入状态在排队期间变化时返回 409。
    pub async fn input(
        &self,
        viewer: &BrowserViewer,
        browserSessionId: &str,
        tabId: &str,
        input: Value,
    ) -> Result<BrowserSessionState, HostFailure> {
        let owner = &viewer.owner;
        admit(viewer.restricted, viewer.mobile, &owner.ownerSessionId)?;
        let session = self.existing(owner, browserSessionId).await?;
        match classifyInputClaim(&input) {
            InputClaim::Canvas => {
                if session.claimHuman() {
                    return Ok(session.published.borrow().clone());
                }
            }
            InputClaim::Toolbar => {
                session.claimHuman();
            }
            InputClaim::None => {}
        }
        let kind = input["type"].as_str().unwrap_or_default();
        if matches!(kind, "selectTab" | "newTab" | "closeTab") {
            let _turn = session.actions.lock().await;
            if session.isClosed() {
                return Err(failure(
                    409,
                    "BROWSER_CLOSED",
                    "浏览器会话已关闭，请重新 open",
                ));
            }
            let mut guard = CloseOnCancel(Some(session.clone()));
            let result = tokio::time::timeout(
                defaultBrowserTimeout,
                actions::manualTab(&session, &input),
            )
            .await
            .map_err(|_| failure(504, "TIMEOUT", "浏览器操作超时，已关闭当前浏览器会话"))?;
            guard.0 = None;
            result?;
            if session.isClosed() {
                self.removeSessionIfSame(owner, &session).await;
                return Ok(session.published.borrow().clone());
            }
            return Ok(session.refresh().await);
        }
        let release = kind == "release";
        let before = {
            let mut state = session.lock();
            state.tab(tabId).map(|tab| {
                if release {
                    tab.input += 1;
                }
                (tab.navigation, tab.input)
            })
        };
        let _turn = session.actions.lock().await;
        if release {
            session.releaseInput(tabId).await;
            return Ok(session.published.borrow().clone());
        }
        let changed = || {
            failure(
                409,
                "PAGE_CHANGED",
                "页面或输入状态已变化，请等待新画面后重试",
            )
        };
        let tab = session.current()?;
        if tab.id != tabId || before != Some((tab.navigation, tab.input)) {
            return Err(changed());
        }
        let mut guard = CloseOnCancel(Some(session.clone()));
        let result = tokio::time::timeout(
            defaultBrowserTimeout,
            actions::manual(&session, &self.policy, &tab, &input),
        )
        .await
        .map_err(|_| failure(504, "TIMEOUT", "浏览器输入超时，已关闭当前浏览器会话"))?;
        guard.0 = None;
        if let Err(error) = result {
            if let Some(tab) = session.lock().tab(tabId) {
                tab.input += 1;
            }
            session.releaseInput(tabId).await;
            return Err(error);
        }
        Ok(session.refresh().await)
    }

    /// 立即关闭指定运行中浏览器进程树并释放槽位。
    pub async fn closeSession(
        &self,
        viewer: &BrowserViewer,
        browserSessionId: &str,
    ) -> Result<BrowserSessionState, HostFailure> {
        admit(viewer.restricted, viewer.mobile, &viewer.owner.ownerSessionId)?;
        let session = self.existing(&viewer.owner, browserSessionId).await?;
        let reaped = session.close();
        self.removeSessionIfSame(&viewer.owner, &session).await;
        if let Some(reaped) = reaped {
            let _ = reaped.await;
        }
        Ok(session.published.borrow().clone())
    }

    /// 主人显式将控制权交还给 Agent；释放按住的输入并清空全部元素引用。
    pub async fn handback(
        &self,
        viewer: &BrowserViewer,
        browserSessionId: &str,
    ) -> Result<BrowserSessionState, HostFailure> {
        admit(viewer.restricted, viewer.mobile, &viewer.owner.ownerSessionId)?;
        let session = self.existing(&viewer.owner, browserSessionId).await?;
        let _turn = session.actions.lock().await;
        if session.isClosed() {
            return Err(failure(
                409,
                "BROWSER_CLOSED",
                "浏览器会话已关闭，请重新 open",
            ));
        }
        let tabs: Vec<String> = session
            .lock()
            .tabs
            .iter()
            .map(|tab| tab.id.clone())
            .collect();
        for tab in tabs {
            session.releaseInput(&tab).await;
        }
        Ok(session.handbackToAgent())
    }

    async fn closeSlot(slot: Slot) {
        if let Some(session) = slot.lock().await.take()
            && let Some(reaped) = session.close()
        {
            let _ = reaped.await;
        }
    }

    pub async fn closeOwner(&self, owner: &BrowserOwner) {
        let held = self.slots().remove(owner);
        if let Some(held) = held {
            Self::closeSlot(held.slot).await;
        }
    }

    pub async fn closeAll(&self) {
        let slots: Vec<Slot> = self.slots().drain().map(|(_, held)| held.slot).collect();
        for slot in slots {
            Self::closeSlot(slot).await;
        }
    }
}

impl BrowserBridge for NativeBrowserBridge {
    fn call<'a>(
        &'a self,
        context: &'a BrowserContext,
        input: HostBrowserInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            admit(context.restricted, context.mobile, &context.ownerSessionId)?;
            let _slot = self
                .calls
                .try_acquire()
                .map_err(|_| failure(429, "BUSY", "浏览器并发调用过多"))?;
            tokio::time::timeout(defaultBrowserTimeout, self.run(context, input))
                .await
                .map_err(|_| {
                    failure(
                        504,
                        "TIMEOUT",
                        "浏览器操作超时，已关闭当前浏览器会话，避免操作继续执行",
                    )
                })?
        })
    }
}

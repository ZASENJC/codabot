//! 一个 ownerSession 独占的浏览器：标签页、事件处理、请求拦截与画面流。
use super::super::{failure, internal};
use super::cdp::{Cdp, Event};
use super::policy::{Policy, isWebUrl, privateNetworkMessage};
use super::{BrowserSessionState, BrowserTabSummary, Frame, launch, proxy};
use coda_contracts::HostFailure;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

const errorPage: &str = "chrome-error://chromewebdata/";
pub(super) const maxTabs: usize = 32;
const controlAgent: u8 = 0;
const controlHuman: u8 = 1;
/// 轮询浏览器主进程是否退出的间隔。
const processPollInterval: Duration = Duration::from_millis(500);

fn viewport() -> Value {
    json!({"width": 1280, "height": 800, "deviceScaleFactor": 1, "mobile": false})
}

fn sanitizedUrl(url: &str) -> String {
    match isWebUrl(url) {
        true => url.chars().take(2000).collect(),
        false => "about:blank".into(),
    }
}

fn clipTitle(title: &str) -> String {
    title.chars().take(300).collect()
}

#[derive(Clone, Default)]
pub(super) struct Tab {
    /// 同时是 CDP targetId 与主框架 ID。
    pub id: String,
    pub cdp: String,
    pub url: String,
    pub title: String,
    pub ready: bool,
    pub loads: u64,
    pub navigation: u64,
    pub input: u64,
    pub keys: HashSet<String>,
    pub buttons: HashSet<String>,
}

pub(super) struct Entry {
    pub line: String,
    pub depth: usize,
    pub node: Option<i64>,
}

#[derive(Default)]
pub(super) struct State {
    pub tabs: Vec<Tab>,
    pub iframes: Vec<String>,
    pub current: String,
    pub snapshot: Vec<Entry>,
    pub refs: HashMap<String, i64>,
    pub snapshotVersion: u64,
    /// 当前画面流所在的 CDP 会话。
    streaming: Option<String>,
    frameSize: Option<(String, f64, f64)>,
}

impl State {
    pub fn tab(&mut self, id: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub fn clearRefs(&mut self) {
        self.snapshot.clear();
        self.refs.clear();
        self.snapshotVersion += 1;
    }

    pub fn frameSize(&self, tab: &str) -> (f64, f64) {
        match &self.frameSize {
            Some((id, width, height)) if id == tab => (*width, *height),
            _ => (1280.0, 800.0),
        }
    }
}

struct ProxyGuard(Option<proxy::FilterProxy>);

impl Drop for ProxyGuard {
    fn drop(&mut self) {
        if let Some(proxy) = self.0.take() {
            proxy.shutdown();
        }
    }
}

pub(super) struct Session {
    pub id: String,
    pub cdp: Cdp,
    pub state: Mutex<State>,
    /// 工具动作与人工输入共用的串行队列。
    pub actions: tokio::sync::Mutex<()>,
    pub allowPrivate: Arc<AtomicBool>,
    control: AtomicU8,
    controlEpoch: AtomicU64,
    pub published: watch::Sender<BrowserSessionState>,
    pub frames: watch::Sender<Option<Frame>>,
    pub subscribers: AtomicUsize,
    changed: watch::Sender<u64>,
    process: Mutex<Option<launch::Process>>,
    proxy: Mutex<Option<proxy::FilterProxy>>,
    policy: Arc<Policy>,
    userAgent: Value,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(proxy) = self.proxy.lock().unwrap_or_else(|e| e.into_inner()).take() {
            proxy.shutdown();
        }
    }
}

fn closed() -> HostFailure {
    failure(409, "BROWSER_CLOSED", "浏览器会话已关闭，请重新 open")
}

/// 空白页拿不到真实客户端提示，从浏览器自身的可信页面读取，只去掉 Headless 标记。
async fn userAgent(cdp: &Cdp) -> Result<Value, HostFailure> {
    let target = cdp
        .call(
            None,
            "Target.createTarget",
            json!({"url": "chrome://version/"}),
        )
        .await?["targetId"]
        .clone();
    let attached = cdp
        .call(
            None,
            "Target.attachToTarget",
            json!({"targetId": target, "flatten": true}),
        )
        .await?;
    let session = attached["sessionId"].as_str().unwrap_or_default();
    let expression = "(async () => { for (let i = 0; i < 100 && (document.readyState !== 'complete' || !navigator.userAgentData); i++) await new Promise(r => setTimeout(r, 50)); \
        const { uaFullVersion, ...metadata } = await navigator.userAgentData.getHighEntropyValues(['architecture','bitness','formFactors','fullVersionList','model','platformVersion','uaFullVersion','wow64']); \
        return { userAgent: navigator.userAgent.replace('HeadlessChrome/', 'Chrome/'), userAgentMetadata: { ...metadata, fullVersion: uaFullVersion } }; })()";
    let result = cdp
        .call(
            Some(session),
            "Runtime.evaluate",
            json!({"expression": expression, "awaitPromise": true, "returnByValue": true}),
        )
        .await;
    cdp.call(None, "Target.closeTarget", json!({"targetId": target}))
        .await?;
    let value = result?["result"]["value"].take();
    match value["userAgent"].is_string() {
        true => Ok(value),
        false => Err(internal(
            "无法读取浏览器客户端信息，请升级本机 Chrome 或 Edge",
        )),
    }
}

impl Session {
    pub async fn open(
        executable: Option<&std::path::Path>,
        allowPrivate: bool,
        policy: Arc<Policy>,
    ) -> Result<Arc<Self>, HostFailure> {
        let allowPrivate = Arc::new(AtomicBool::new(allowPrivate));
        let mut filterProxy = ProxyGuard(
            proxy::FilterProxy::startIfDirect(policy.clone(), allowPrivate.clone()).await?,
        );
        let proxyUrl = filterProxy.0.as_ref().map(|p| p.url());
        let (process, pipe) = launch::start(executable, proxyUrl.as_deref()).await?;
        let (cdp, mut events) = Cdp::connectPipe(pipe);
        let userAgent = userAgent(&cdp).await?;
        cdp.call(
            None,
            "Browser.setDownloadBehavior",
            json!({"behavior": "deny"}),
        )
        .await?;
        // 读取客户端信息用的临时页事件不能当作标签页处理。
        while events.try_recv().is_ok() {}
        let id = uuid::Uuid::new_v4().to_string();
        let session = Arc::new(Self {
            published: watch::Sender::new(BrowserSessionState {
                browserSessionId: id.clone(),
                url: "about:blank".into(),
                status: "running",
                control: "agent",
                ..BrowserSessionState::default()
            }),
            id,
            cdp,
            state: Mutex::default(),
            actions: tokio::sync::Mutex::default(),
            allowPrivate,
            control: AtomicU8::new(controlAgent),
            controlEpoch: AtomicU64::new(0),
            frames: watch::Sender::new(None),
            subscribers: AtomicUsize::new(0),
            changed: watch::Sender::new(0),
            process: Mutex::new(Some(process)),
            proxy: Mutex::new(filterProxy.0.take()),
            policy,
            userAgent,
        });
        tokio::spawn(dispatch(Arc::downgrade(&session), events));
        tokio::spawn(watchProcess(Arc::downgrade(&session)));
        session
            .cdp
            .call(
                None,
                "Target.setAutoAttach",
                json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
            )
            .await?;
        let _ = session
            .cdp
            .call(None, "Target.setDiscoverTargets", json!({"discover": true}))
            .await;
        session
            .waitFor(Duration::from_secs(10), |state| {
                state.tabs.iter().any(|tab| tab.ready) && !state.current.is_empty()
            })
            .await?;
        session.syncTabs();
        Ok(session)
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn isClosed(&self) -> bool {
        self.published.borrow().status == "closed"
    }

    pub fn isHumanControlled(&self) -> bool {
        self.control.load(Ordering::Acquire) == controlHuman
    }

    pub fn controlEpoch(&self) -> u64 {
        self.controlEpoch.load(Ordering::Acquire)
    }

    /// 原子将控制权从 `agent` 切到 `human`；发生切换时递增代数、清空 `ref` 并推送状态。
    pub fn claimHuman(&self) -> bool {
        if self
            .control
            .compare_exchange(
                controlAgent,
                controlHuman,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return false;
        }
        self.controlEpoch.fetch_add(1, Ordering::AcqRel);
        self.lock().clearRefs();
        self.published.send_modify(|state| state.control = "human");
        true
    }

    /// 交还控制权给 `agent` 并清空全部 `ref`，要求 Agent 重新读取快照后再操作。
    pub fn handbackToAgent(&self) -> BrowserSessionState {
        self.control.store(controlAgent, Ordering::Release);
        self.lock().clearRefs();
        self.published.send_modify(|state| {
            state.control = "agent";
            state.attention = None;
        });
        self.published.borrow().clone()
    }

    pub(super) fn setAttention(&self, attention: Option<&'static str>) {
        if self.published.borrow().attention != attention {
            self.published
                .send_modify(|state| state.attention = attention);
        }
    }

    pub(super) fn tabSummaries(&self) -> Vec<BrowserTabSummary> {
        let state = self.lock();
        let current = state.current.as_str();
        state
            .tabs
            .iter()
            .filter(|tab| tab.ready)
            .map(|tab| BrowserTabSummary {
                tabId: tab.id.clone(),
                url: sanitizedUrl(&tab.url),
                title: clipTitle(&tab.title),
                active: tab.id == current,
            })
            .collect()
    }

    pub(super) fn syncTabs(&self) {
        if self.isClosed() {
            return;
        }
        let tabs = self.tabSummaries();
        if self.published.borrow().tabs != tabs {
            self.published.send_modify(|state| state.tabs = tabs);
        }
    }

    fn notify(&self) {
        self.changed.send_modify(|version| *version += 1);
    }

    pub async fn waitFor(
        &self,
        timeout: Duration,
        mut done: impl FnMut(&State) -> bool,
    ) -> Result<(), HostFailure> {
        let mut changes = self.changed.subscribe();
        tokio::time::timeout(timeout, async {
            loop {
                if self.isClosed() {
                    return Err(closed());
                }
                if done(&self.lock()) {
                    return Ok(());
                }
                changes.changed().await.map_err(|_| closed())?;
            }
        })
        .await
        .map_err(|_| failure(504, "TIMEOUT", "等待页面超时"))?
    }

    /// 结束进程树、关闭过滤代理并删除 profile（在阻塞线程上进行）；可重复调用。
    pub fn close(&self) -> Option<JoinHandle<()>> {
        if self.isClosed() {
            return None;
        }
        self.published.send_modify(|state| {
            state.status = "closed";
            state.attention = None;
            state.tabs.clear();
        });
        self.cdp.shutdown();
        self.lock().clearRefs();
        self.frames.send_replace(None);
        self.notify();
        if let Some(proxy) = self
            .proxy
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            proxy.shutdown();
        }
        let process = self
            .process
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        process?.reap()
    }

    pub fn current(&self) -> Result<Tab, HostFailure> {
        if self.isClosed() {
            return Err(closed());
        }
        let state = self.lock();
        state
            .tabs
            .iter()
            .find(|tab| tab.id == state.current)
            .cloned()
            .ok_or_else(|| failure(409, "BROWSER_CLOSED", "浏览器没有可用标签页，请重新 open"))
    }

    pub async fn send(&self, tab: &Tab, method: &str, params: Value) -> Result<Value, HostFailure> {
        self.cdp.call(Some(&tab.cdp), method, params).await
    }

    /// 读取当前标签页的地址、标题与前进后退状态并发布。
    pub async fn refresh(&self) -> BrowserSessionState {
        let Ok(tab) = self.current() else {
            return self.published.borrow().clone();
        };
        let Ok(history) = self
            .send(&tab, "Page.getNavigationHistory", json!({}))
            .await
        else {
            return self.published.borrow().clone();
        };
        let index = history["currentIndex"].as_u64().unwrap_or(0) as usize;
        let entries = history["entries"].as_array().map_or(&[][..], Vec::as_slice);
        let entry = entries.get(index);
        let mut url = entry
            .and_then(|e| e["url"].as_str())
            .filter(|url| isWebUrl(url))
            .unwrap_or("about:blank")
            .to_owned();
        let allowPrivate = self.allowPrivate.load(Ordering::Relaxed);
        if tab.url == errorPage && !self.policy.allows(&url, allowPrivate, true).await {
            url = "about:blank".into();
        }
        let title: String = entry
            .and_then(|e| e["title"].as_str())
            .unwrap_or_default()
            .chars()
            .take(1000)
            .collect();
        let tabs = {
            let mut state = self.lock();
            if state.current != tab.id || self.isClosed() {
                None
            } else {
                if let Some(currentTab) = state.tab(&tab.id) {
                    currentTab.title = clipTitle(&title);
                    if currentTab.url != errorPage {
                        currentTab.url = url.clone();
                    }
                }
                let current = state.current.as_str();
                Some(
                    state
                        .tabs
                        .iter()
                        .filter(|item| item.ready)
                        .map(|item| BrowserTabSummary {
                            tabId: item.id.clone(),
                            url: sanitizedUrl(&item.url),
                            title: clipTitle(&item.title),
                            active: item.id == current,
                        })
                        .collect::<Vec<_>>(),
                )
            }
        };
        if let Some(tabs) = tabs {
            self.published.send_modify(|state| {
                state.tabId = tab.id.clone();
                state.url = url;
                state.title = title;
                state.canGoBack = index > 0;
                state.canGoForward = index + 1 < entries.len();
                state.tabs = tabs;
            });
        }
        self.published.borrow().clone()
    }

    /// 释放仍按着的键与鼠标键。
    pub async fn releaseInput(&self, id: &str) {
        let (tab, keys, buttons) = {
            let mut state = self.lock();
            let Some(tab) = state.tab(id) else { return };
            let keys = std::mem::take(&mut tab.keys);
            let buttons = std::mem::take(&mut tab.buttons);
            (tab.clone(), keys, buttons)
        };
        for key in keys {
            if let Ok(event) = super::keys::keyEvent(&key, false, 0) {
                let _ = self.send(&tab, "Input.dispatchKeyEvent", event).await;
            }
        }
        for button in buttons {
            let event =
                json!({"type": "mouseReleased", "x": 0, "y": 0, "button": button, "clickCount": 1});
            let _ = self.send(&tab, "Input.dispatchMouseEvent", event).await;
        }
    }

    pub async fn activate(&self, id: &str) -> Result<(), HostFailure> {
        let previous = {
            let mut state = self.lock();
            if state.tab(id).is_none() {
                return Err(failure(404, "NOT_FOUND", "标签页不属于当前浏览器会话"));
            }
            let previous = state.current.clone();
            if previous != id {
                state.current = id.to_owned();
                state.clearRefs();
            }
            previous
        };
        if previous != id {
            if let Some(tab) = self.lock().tab(&previous) {
                tab.input += 1;
            }
            self.releaseInput(&previous).await;
            self.frames.send_replace(None);
        }
        let tab = self.current()?;
        self.send(&tab, "Page.bringToFront", json!({})).await?;
        // 切换标签页后视口覆盖可能失效，重新下发，画面帧与输入坐标才一致。
        self.send(&tab, "Emulation.setDeviceMetricsOverride", viewport())
            .await?;
        self.setAttention(None);
        self.refresh().await;
        self.stream().await;
        self.notify();
        Ok(())
    }

    /// 按订阅者数量启停当前标签页的画面流。
    pub async fn stream(&self) {
        let wanted = match self.subscribers.load(Ordering::Acquire) {
            0 => None,
            _ => self.current().ok().map(|tab| tab.cdp),
        };
        let previous = {
            let mut state = self.lock();
            if state.streaming == wanted {
                return;
            }
            std::mem::replace(&mut state.streaming, wanted.clone())
        };
        if let Some(previous) = previous {
            let _ = self
                .cdp
                .call(Some(&previous), "Page.stopScreencast", json!({}))
                .await;
        }
        if let Some(next) = wanted {
            let params = json!({"format": "jpeg", "quality": 65, "maxWidth": 1280, "maxHeight": 800, "everyNthFrame": 1});
            if self
                .cdp
                .call(Some(&next), "Page.startScreencast", params)
                .await
                .is_err()
            {
                self.lock().streaming = None;
            }
        }
    }

    /// 新页面在恢复执行前装好请求拦截，弹窗的首个请求也受策略约束。
    async fn attach(self: Arc<Self>, session: String, info: Value, waiting: bool) {
        let kind = info["type"].as_str().unwrap_or_default();
        let target = info["targetId"].as_str().unwrap_or_default().to_owned();
        let url = info["url"].as_str().unwrap_or_default().to_owned();
        let call = |method: &'static str, params: Value| {
            let (cdp, session) = (self.cdp.clone(), session.clone());
            async move { cdp.call(Some(&session), method, params).await }
        };
        let intercept = json!({"patterns": [{"urlPattern": "*"}]});
        let children = json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true});
        if kind != "page" {
            if kind == "iframe" {
                let mut state = self.lock();
                if !state.iframes.contains(&session) {
                    state.iframes.push(session.clone());
                }
            }
            let _ = tokio::join!(
                call("Fetch.enable", intercept),
                call("Target.setAutoAttach", children),
                call("Runtime.runIfWaitingForDebugger", json!({})),
            );
            return;
        }
        let allowPrivate = self.allowPrivate.load(Ordering::Relaxed);
        let web = isWebUrl(&url) || url.is_empty() || url == errorPage;
        // 弹窗可能带着地址创建，先挡掉非网页协议与内网目标。
        let allowed = web
            && (url.is_empty()
                || url == errorPage
                || self.policy.allows(&url, allowPrivate, true).await);
        let full = self.lock().tabs.len() >= maxTabs;
        if !allowed || full {
            let _ = self
                .cdp
                .call(None, "Target.closeTarget", json!({"targetId": target}))
                .await;
            return;
        }
        let initialTitle = clipTitle(info["title"].as_str().unwrap_or_default());
        self.lock().tabs.push(Tab {
            id: target.clone(),
            cdp: session.clone(),
            url,
            title: initialTitle,
            ..Tab::default()
        });
        // 按顺序发出，最后才恢复执行；任一拦截装配失败则关闭页面。
        let (page, fetch, ..) = tokio::join!(
            call("Page.enable", json!({})),
            call("Fetch.enable", intercept),
            call("Network.enable", json!({})),
            call("Network.setBypassServiceWorker", json!({"bypass": true})),
            call("Emulation.setUserAgentOverride", self.userAgent.clone()),
            call("Emulation.setDeviceMetricsOverride", viewport()),
            call("Target.setAutoAttach", children),
            async {
                if waiting {
                    let _ = call("Runtime.runIfWaitingForDebugger", json!({})).await;
                }
            },
        );
        if page.is_err() || fetch.is_err() {
            let _ = self
                .cdp
                .call(None, "Target.closeTarget", json!({"targetId": target}))
                .await;
            return;
        }
        let activate = {
            let mut state = self.lock();
            if let Some(tab) = state.tab(&target) {
                tab.ready = true;
            }
            let opener = info["openerId"].as_str();
            let first = state.current.is_empty();
            if first {
                state.current = target.clone();
            }
            first || opener == Some(state.current.as_str())
        };
        self.syncTabs();
        self.notify();
        if activate {
            // 弹窗切换排在当前动作之后。
            let session = self.clone();
            tokio::spawn(async move {
                let _turn = session.actions.lock().await;
                let _ = session.activate(&target).await;
            });
        }
    }

    async fn request(self: Arc<Self>, session: Option<String>, params: Value) {
        let url = params["request"]["url"].as_str().unwrap_or_default();
        let id = &params["requestId"];
        let main = params["resourceType"] == "Document"
            && self.lock().tabs.iter().any(|tab| {
                Some(&tab.cdp) == session.as_ref() && params["frameId"] == tab.id.as_str()
            });
        let allowPrivate = self.allowPrivate.load(Ordering::Relaxed);
        let allowed = self.policy.allows(url, allowPrivate, main).await;
        let (method, body) = match allowed {
            true => ("Fetch.continueRequest", json!({"requestId": id})),
            false => (
                "Fetch.failRequest",
                json!({"requestId": id, "errorReason": "BlockedByClient"}),
            ),
        };
        // 先记录原因再放弃请求，导航返回时一定能读到。
        if !allowed && main {
            self.published
                .send_modify(|state| state.error = Some(privateNetworkMessage.into()));
        }
        let _ = self.cdp.call(session.as_deref(), method, body).await;
    }

    fn handle(self: &Arc<Self>, event: Event) {
        let Event {
            method,
            params,
            session,
        } = event;
        let owner = |state: &State| {
            state
                .tabs
                .iter()
                .position(|tab| Some(&tab.cdp) == session.as_ref())
        };
        match method.as_str() {
            "Target.attachedToTarget" => {
                let child = params["sessionId"].as_str().unwrap_or_default().to_owned();
                // 手动 attach（读取客户端信息）不带等待标记且指向可信页面。
                if params["targetInfo"]["url"]
                    .as_str()
                    .is_some_and(|url| url.starts_with("chrome://"))
                {
                    return;
                }
                tokio::spawn(self.clone().attach(
                    child,
                    params["targetInfo"].clone(),
                    params["waitingForDebugger"] == true,
                ));
            }
            "Fetch.requestPaused" => {
                tokio::spawn(self.clone().request(session, params));
            }
            "Target.detachedFromTarget" => {
                let gone = params["sessionId"].as_str().unwrap_or_default();
                let next = {
                    let mut state = self.lock();
                    state.iframes.retain(|id| id != gone);
                    let Some(index) = state.tabs.iter().position(|tab| tab.cdp == gone) else {
                        return;
                    };
                    let removed = state.tabs.remove(index);
                    if removed.id != state.current {
                        None
                    } else {
                        state.clearRefs();
                        Some(state.tabs.first().map(|tab| tab.id.clone()))
                    }
                };
                self.syncTabs();
                self.notify();
                match next {
                    Some(Some(next)) => {
                        let session = self.clone();
                        tokio::spawn(async move {
                            let _ = session.activate(&next).await;
                        });
                    }
                    Some(None) => {
                        self.close();
                    }
                    None => {}
                }
            }
            "Target.targetInfoChanged" => {
                let info = &params["targetInfo"];
                let targetId = info["targetId"].as_str().unwrap_or_default();
                let Some(title) = info["title"].as_str().map(clipTitle) else {
                    return;
                };
                let mut updated = false;
                {
                    let mut state = self.lock();
                    if let Some(tab) = state.tab(targetId)
                        && tab.title != title
                    {
                        tab.title = title;
                        updated = true;
                    }
                }
                if updated {
                    self.syncTabs();
                }
            }
            "Page.frameNavigated" => {
                let mut state = self.lock();
                let Some(index) = owner(&state) else { return };
                if state.tabs[index].id == state.current {
                    state.clearRefs();
                }
                let tab = &mut state.tabs[index];
                if !params["frame"]["parentId"].is_null() {
                    return;
                }
                tab.url = params["frame"]["url"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                tab.navigation += 1;
                tab.input += 1;
                let (id, web) = (tab.id.clone(), isWebUrl(&tab.url) || tab.url == errorPage);
                drop(state);
                self.syncTabs();
                let session = self.clone();
                tokio::spawn(async move {
                    session.releaseInput(&id).await;
                    if !web {
                        let _ = session
                            .cdp
                            .call(None, "Target.closeTarget", json!({"targetId": id}))
                            .await;
                    }
                });
            }
            "Page.navigatedWithinDocument" | "Page.domContentEventFired" => {
                {
                    let mut state = self.lock();
                    let Some(index) = owner(&state) else { return };
                    if method == "Page.domContentEventFired" {
                        state.tabs[index].loads += 1;
                    }
                }
                self.notify();
                let session = self.clone();
                tokio::spawn(async move {
                    session.refresh().await;
                });
            }
            "Page.screencastFrame" => {
                let Some(cdp) = session else { return };
                let (client, ack) = (self.cdp.clone(), params["sessionId"].clone());
                let target = cdp.clone();
                tokio::spawn(async move {
                    let _ = client
                        .call(
                            Some(&target),
                            "Page.screencastFrameAck",
                            json!({"sessionId": ack}),
                        )
                        .await;
                });
                let mut state = self.lock();
                if state.streaming.as_ref() != Some(&cdp) {
                    return;
                }
                let tab = state.current.clone();
                let width = params["metadata"]["deviceWidth"].as_f64().unwrap_or(1280.0);
                let height = params["metadata"]["deviceHeight"].as_f64().unwrap_or(800.0);
                state.frameSize = Some((tab.clone(), width.round(), height.round()));
                // watch 只保留最新一帧，慢订阅者不积压。
                self.frames
                    .send_replace(params["data"].as_str().map(|data| Frame {
                        sessionId: self.id.clone(),
                        tabId: tab,
                        data: data.into(),
                        width: width.round() as u32,
                        height: height.round() as u32,
                    }));
            }
            _ => {}
        }
    }
}

/// 浏览器主进程退出即结束会话，不只依赖管道 EOF：Windows 上并发启动的其他子进程可能在继承窗口内
/// 拿到管道写端副本，浏览器崩溃后读端迟迟收不到 EOF。只持弱引用，会话关闭或被丢弃即停止轮询。
async fn watchProcess(session: Weak<Session>) {
    let mut ticks = tokio::time::interval(processPollInterval);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let Some(session) = session.upgrade() else {
            return;
        };
        let exited = session
            .process
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .is_none_or(launch::Process::exited);
        if exited {
            session.close();
            return;
        }
    }
}

/// 事件循环只持弱引用：会话被丢弃即结束进程。
async fn dispatch(session: Weak<Session>, mut events: mpsc::UnboundedReceiver<Event>) {
    while let Some(event) = events.recv().await {
        match session.upgrade() {
            Some(session) => session.handle(event),
            None => return,
        }
    }
    if let Some(session) = session.upgrade() {
        session.close();
    }
}

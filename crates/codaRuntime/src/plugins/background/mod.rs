//! N2-B2：原生插件后台实例协调器（`mailbox`、`qqOfficial`、`fishPet`）。
//!
//! N2-B2 / N2-E 桌面缺省由外壳装配，并与 N4-G2 `BotScheduler` 共用单一时钟：
//! - 绑定 `fishPet` 悬浮页互动回调（`pat` / `feed` / `nap` / `wake`），经独立 `TrustedContext` +
//!   `CallKind::Inbound` 驱动 QuickJS `fishPet` v2 实例计算并落盘；
//! - 启动期处理 `fishPet` `autoOverlay` 与 `qqOfficial` 设置自启；
//! - `tick()` 驱动 `mailbox` 5 分钟轮询与投递去重，同时持续对账磁盘禁用/卸载标记，
//!   停用/卸载后立即撤销插件实例、关闭悬浮页与回环监听、断开 QQ 网关。
pub(crate) mod mailbox;
pub(crate) mod qqOfficial;

use crate::{
    bot::registry::BotRegistry,
    permissionConnector::{Pending, PermissionContext},
    plugins::{
        CallKind, PluginRuntime, TrustedContext, currentAccountScope,
        services::mailbox::MailboxDelivery,
    },
    settings::SettingsStore,
};
use coda_contracts::{HostFailure, HostId};
use coda_core::desktopAccount::DesktopAccountAuthority;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const watchdogInterval: Duration = Duration::from_secs(1);

/// 宿主注入的例行任务续跑入口。插件只转交已处理的待批记录与批准说明。
pub type RoutineResumer = Box<
    dyn for<'a> Fn(&'a Pending, &'a str) -> BoxFuture<'a, anyhow::Result<String>> + Send + Sync,
>;

/// 启动时分发给各实例。每次读取新登记快照，后台无权修改登记表。
pub(crate) type ReadBots = Arc<dyn Fn() -> Option<BotRegistry> + Send + Sync>;

pub(crate) struct BackgroundServices {
    pub(crate) readBots: ReadBots,
    pub(crate) permissions: PermissionContext,
    pub(crate) delivery: Arc<dyn MailboxDelivery>,
    pub(crate) qq: qqOfficial::QqInbound,
    pub(crate) resumeRoutine: RoutineResumer,
}

static backgroundRegistry: OnceLock<Mutex<HashMap<PathBuf, Weak<BackgroundPlugins>>>> =
    OnceLock::new();

fn canonicalDataKey(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn registerBackground(dataRoot: &Path, bg: &Arc<BackgroundPlugins>) {
    let reg = backgroundRegistry.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = reg.lock();
    guard.retain(|_, weak| weak.strong_count() > 0);
    guard.insert(canonicalDataKey(dataRoot), Arc::downgrade(bg));
}

pub(crate) fn forDataRoot(dataRoot: &Path) -> Option<Arc<BackgroundPlugins>> {
    let reg = backgroundRegistry.get()?;
    let guard = reg.lock();
    guard
        .get(&canonicalDataKey(dataRoot))
        .or_else(|| guard.get(dataRoot))
        .and_then(Weak::upgrade)
}

pub struct BackgroundPlugins {
    runtime: Arc<PluginRuntime>,
    readBots: ReadBots,
    permissions: PermissionContext,
    settings: Arc<SettingsStore>,
    account: Option<Arc<DesktopAccountAuthority>>,
    mailbox: Arc<mailbox::MailboxBackground>,
    qqOfficial: Arc<qqOfficial::QqOfficialBackground>,
    resumeRoutine: RoutineResumer,
    isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    cancel: CancellationToken,
}

fn fail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

impl BackgroundPlugins {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn startWithServices(
        handle: &tokio::runtime::Handle,
        dataRoot: PathBuf,
        profile: String,
        runtime: Arc<PluginRuntime>,
        services: BackgroundServices,
        settings: Arc<SettingsStore>,
        account: Option<Arc<DesktopAccountAuthority>>,
        isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Arc<Self> {
        let routes = runtime
            .routes()
            .unwrap_or_else(|| Arc::new(crate::plugins::LoopbackRouteManager::new()));
        let mailboxBg = mailbox::MailboxBackground::new(
            dataRoot.clone(),
            profile.clone(),
            runtime.clone(),
            services.readBots.clone(),
            services.delivery,
            routes,
            account.clone(),
        );
        let qqBg = qqOfficial::QqOfficialBackground::new(
            dataRoot.clone(),
            profile,
            runtime.clone(),
            services.qq,
            services.permissions.clone(),
            settings.clone(),
            account.clone(),
            isLocal.clone(),
        );
        let bg = Arc::new(Self {
            runtime: runtime.clone(),
            readBots: services.readBots,
            permissions: services.permissions,
            settings,
            account,
            mailbox: mailboxBg,
            qqOfficial: qqBg,
            resumeRoutine: services.resumeRoutine,
            isLocal,
            cancel: CancellationToken::new(),
        });
        registerBackground(&dataRoot, &bg);

        // 绑定悬浮页互动（摸头/投喂/休息）到插件实例入站执行。
        if let Some(native) = runtime.nativeServices() {
            let bgWeak = Arc::downgrade(&bg);
            native.setCompanionActionHandler(Arc::new(move |pluginId, instanceId, args| {
                let bgWeak = bgWeak.clone();
                Box::pin(async move {
                    let Some(bg) = bgWeak.upgrade() else {
                        return Err(fail(503, "SERVICE_UNAVAILABLE", "后台插件宿主已停止"));
                    };
                    bg.handleCompanionAction(&pluginId, &instanceId, args).await
                })
            }));
        }

        // 启动期任务：桌面伴侣 autoOverlay 与 QQ 官方机器人自动连接。
        let bootBg = bg.clone();
        handle.spawn(async move {
            bootBg.runStartup().await;
        });

        // 轻量 1 秒看门狗：磁盘出现 .disabled / .removed（如经旧 /api/tools/setEnabled 停用）时立即回收实例与回环监听。
        let watchBg = bg.clone();
        handle.spawn(async move {
            watchBg.watchdogLoop().await;
        });

        bg
    }

    async fn runStartup(self: &Arc<Self>) {
        if self.cancel.is_cancelled() || !(self.isLocal)() {
            return;
        }
        self.startFishPetAutoOverlay().await;
        self.qqOfficial.autoStart().await;
    }

    async fn startFishPetAutoOverlay(&self) {
        if !self.runtime.isPluginEnabled("fishPet") {
            return;
        }
        let hasFish = (self.readBots)()
            .is_some_and(|reg| reg.bots.values().any(|m| m.preset.as_deref() == Some("fish")));
        if !hasFish {
            return;
        }
        let Ok(confMap) = self.settings.read() else {
            return;
        };
        let conf = Value::Object(confMap);
        if conf.pointer("/toolConfigs/fishPet/autoOverlay").and_then(Value::as_bool) != Some(true) {
            return;
        }
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        let ctx = TrustedContext {
            sessionId: "background:fishPet:startup".into(),
            workspace: None,
            workspaceId: None,
            codaId: None,
            leaseClient: None,
            isOwner: true,
            isLocalDevice: false,
            restricted: false,
            mobile: false,
            accountScope,
        };
        let mut args = Map::new();
        args.insert("action".into(), json!("openOverlay"));
        let _ = self
            .runtime
            .executeToolDirect(
                "fishPet",
                "fishPet",
                args,
                &conf,
                &ctx,
                CallKind::Background,
                self.cancel.clone(),
            )
            .await;
    }

    async fn handleCompanionAction(
        &self,
        pluginId: &str,
        instanceId: &str,
        args: Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        if self.cancel.is_cancelled() || !self.runtime.isPluginEnabled(pluginId) {
            return Err(fail(409, "INSTANCE_REVOKED", "桌宠插件已停用或卸载"));
        }
        let conf = Value::Object(
            self.settings
                .read()
                .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取设置"))?,
        );
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        let ctx = TrustedContext {
            sessionId: format!("inbound:{instanceId}"),
            workspace: None,
            workspaceId: None,
            codaId: None,
            leaseClient: None,
            isOwner: true,
            isLocalDevice: false,
            restricted: false,
            mobile: false,
            accountScope,
        };
        let result = self
            .runtime
            .executeToolDirect(
                pluginId,
                pluginId,
                args,
                &conf,
                &ctx,
                CallKind::Inbound,
                self.cancel.clone(),
            )
            .await?;
        if result.is_error == Some(true) {
            return Err(fail(400, "INVALID_INPUT", "桌宠互动执行失败"));
        }
        let state = result
            .details
            .0
            .get("state")
            .cloned()
            .unwrap_or_else(|| result.details.0.clone());
        Ok(state)
    }

    /// 由 `BotScheduler` 30 秒单一时钟驱动。
    pub async fn tick(self: &Arc<Self>) {
        if self.cancel.is_cancelled() || !(self.isLocal)() {
            return;
        }
        self.reconcileDisabled().await;
        self.qqOfficial.reconcileAccountScope().await;
        self.mailbox.pollIfDue().await;
    }

    /// 桌面账号登录、退出或切换后立即同步受账号作用域隔离的后台连接（如 QQ 官方机器人）。
    pub async fn onAccountChanged(self: &Arc<Self>) {
        if self.cancel.is_cancelled() {
            return;
        }
        self.qqOfficial.onAccountChanged().await;
    }

    async fn reconcileDisabled(&self) {
        for id in ["fishPet", "mailbox", "qqOfficial"] {
            if !self.runtime.isPluginEnabled(id) {
                self.runtime.unload(id).await;
                if id == "mailbox" {
                    self.mailbox.stop().await;
                } else if id == "qqOfficial" {
                    self.qqOfficial.stop().await;
                }
            }
        }
    }

    async fn watchdogLoop(self: &Arc<Self>) {
        loop {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => break,
                _ = tokio::time::sleep(watchdogInterval) => {
                    self.reconcileDisabled().await;
                }
            }
        }
    }

    /// 供管理入口调用 `mailbox` / `qqOfficial` / `fishPet` 的后台管理动作。
    pub async fn manage(
        self: &Arc<Self>,
        pluginId: &str,
        action: &str,
        input: Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        if action == "unload" {
            self.runtime.unload(pluginId).await;
            if pluginId == "mailbox" {
                self.mailbox.stop().await;
            } else if pluginId == "qqOfficial" {
                self.qqOfficial.stop().await;
            }
            return Ok(json!({ "unloaded": true }));
        }
        if action == "validateConfig" {
            let rawConfig = input
                .get("config")
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| fail(400, "INVALID_INPUT", "工具配置必须是对象"))?;
            // 与 N4-H1 原生 `tools/save` 共用同一校验入口：已停用的插件在隔离临时宿主内校验。
            let validated = self
                .runtime
                .validateToolConfig(pluginId, rawConfig)
                .await
                .map_err(|(status, message)| {
                    let code = if status == 404 { "NOT_FOUND" } else { "INVALID_INPUT" };
                    fail(i64::from(status), code, message)
                })?;
            return Ok(Value::Object(validated));
        }
        if pluginId == "qqOfficial" && matches!(action, "bindSecret" | "listModels") {
            return self.qqOfficial.manage(action, &input).await;
        }
        if pluginId == crate::permissionConnector::pluginId {
            // 停用时只读动作照常返回（面板显示已停用），其余动作由模块自己拒绝。
            let continuation: Arc<dyn crate::permissionConnector::Continuation> = self.clone();
            return crate::permissionConnector::manage(
                &self.permissions,
                Some(continuation),
                action,
                &input,
            )
            .await
            .map_err(|err| fail(400, "INVALID_INPUT", format!("{err:#}")));
        }
        if !self.runtime.isPluginEnabled(pluginId) {
            if pluginId == "fishPet" && action == "status" {
                return Ok(json!({ "running": false, "enabled": false }));
            }
            if pluginId == "fishPet" && matches!(action, "open" | "openOverlay" | "toggle") {
                crate::plugins::setToolEnabled(
                    &self.runtime.config().dataRoot,
                    Some(&self.runtime),
                    "fishPet",
                    true,
                    false,
                )
                .await
                .map_err(|e| fail(e.status, "STORAGE_UNAVAILABLE", e.message))?;
            } else if action == "applyConfig" {
                return Ok(json!({ "applied": false }));
            } else {
                return Err(fail(403, "FORBIDDEN", "工具已禁用"));
            }
        }
        match pluginId {
            "mailbox" => {
                if action == "applyConfig" {
                    return Ok(json!({ "applied": true }));
                }
                self.mailbox.manage(action, &input).await
            }
            "qqOfficial" => self.qqOfficial.manage(action, &input).await,
            "fishPet" => {
                if action == "applyConfig" {
                    return Ok(json!({ "applied": true }));
                }
                self.manageFishPet(action).await
            }
            other => {
                let conf = Value::Object(
                    self.settings
                        .read()
                        .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取设置"))?,
                );
                let accountScope = currentAccountScope(self.account.as_deref()).await;
                let ctx = TrustedContext {
                    sessionId: format!("manage:{other}"),
                    workspace: None,
                    workspaceId: None,
                    codaId: None,
                    leaseClient: None,
                    isOwner: true,
                    isLocalDevice: false,
                    restricted: false,
                    mobile: false,
                    accountScope,
                };
                self.runtime
                    .managePlugin(
                        other,
                        action,
                        input,
                        &conf,
                        &ctx,
                        CallKind::Manage,
                        self.cancel.clone(),
                    )
                    .await
            }
        }
    }

    async fn manageFishPet(&self, action: &str) -> Result<Value, HostFailure> {
        let conf = Value::Object(
            self.settings
                .read()
                .map_err(|_| fail(503, "SERVICE_UNAVAILABLE", "无法读取设置"))?,
        );
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        let ctx = TrustedContext {
            sessionId: "manage:fishPet".into(),
            workspace: None,
            workspaceId: None,
            codaId: None,
            leaseClient: None,
            isOwner: true,
            isLocalDevice: false,
            restricted: false,
            mobile: false,
            accountScope,
        };
        let toolAction = if action == "toggle" {
            let mut probe = Map::new();
            probe.insert("action".into(), json!("status"));
            let res = self
                .runtime
                .executeToolDirect(
                    "fishPet",
                    "fishPet",
                    probe,
                    &conf,
                    &ctx,
                    CallKind::Manage,
                    self.cancel.clone(),
                )
                .await?;
            if res.details.0.get("overlayRunning").and_then(Value::as_bool) == Some(true) {
                "closeOverlay"
            } else {
                "openOverlay"
            }
        } else {
            match action {
                "status" => "status",
                "open" | "openOverlay" => "openOverlay",
                "close" | "closeOverlay" => "closeOverlay",
                _ => return Err(fail(400, "INVALID_INPUT", "未知的大肥鱼桌宠管理动作")),
            }
        };
        let mut args = Map::new();
        args.insert("action".into(), json!(toolAction));
        let res = self
            .runtime
            .executeToolDirect(
                "fishPet",
                "fishPet",
                args,
                &conf,
                &ctx,
                CallKind::Manage,
                self.cancel.clone(),
            )
            .await?;
        let details = &res.details.0;
        let running = details
            .get("overlayRunning")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut out = json!({ "running": running });
        if let Some(url) = details
            .get("state")
            .and_then(|s| s.get("overlayUrl"))
            .and_then(Value::as_str)
        {
            out["url"] = json!(url);
        }
        Ok(out)
    }

    pub(crate) fn mailbox(&self) -> &Arc<mailbox::MailboxBackground> {
        &self.mailbox
    }

    pub(crate) fn qqOfficial(&self) -> &Arc<qqOfficial::QqOfficialBackground> {
        &self.qqOfficial
    }

    pub async fn shutdown(&self) {
        self.cancel.cancel();
        self.mailbox.stop().await;
        self.qqOfficial.stop().await;
    }
}

#[async_trait::async_trait]
impl crate::permissionConnector::Continuation for BackgroundPlugins {
    async fn continueConnector(
        &self,
        pending: &crate::permissionConnector::Pending,
        note: &str,
    ) -> anyhow::Result<String> {
        let crate::permissionConnector::PendingSource::Connector { connector, .. } = &pending.source
        else {
            anyhow::bail!("不是 IM 来的请求");
        };
        match connector.as_str() {
            "qqOfficial" => {
                if !self.runtime.isPluginEnabled("qqOfficial") {
                    anyhow::bail!("QQ 官方机器人已停用");
                }
                self.qqOfficial
                    .continueAfterGrant(pending, note)
                    .await
                    .map_err(anyhow::Error::msg)
            }
            _ => anyhow::bail!("这个 IM 平台不支持自动继续"),
        }
    }

    async fn continueRoutine(
        &self,
        pending: &crate::permissionConnector::Pending,
        note: &str,
    ) -> anyhow::Result<String> {
        (self.resumeRoutine)(pending, note).await
    }
}

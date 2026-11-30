//! N2-B2 / N4-H：受限 v2 独立模块运行时（`list` / `run` / `view`）。
//!
//! 严格遵守 C2 边界：
//! - 只加载首行带 `/*! codaModule:<JSON> */` 的 v2 ESM 模块（`schemaVersion: 2`、`apiVersion: 2`、
//!   `type: "module"`、`backend: "esm"`）；未迁移的旧 unrestricted `.module.js` 绝不执行；
//! - 能力 = 清单申请 ∩ 宿主授权（内置发行原件须与随包目录字节完全一致；非内置包按 `grants.json` 授权）；
//! - 具名宿主能力只提供 `routes.*`（经共享 `LoopbackRouteManager`）、`modelCatalog` 服务、
//!   `kv`、`secretStore`、`random`、`events`、`log`、`network`；绝不向模块暴露 `siteSession`、
//!   自定义供应商明文 API Key 或整个 Express app；
//! - 停用、卸载、文件变更或宿主退出时立即撤销 `InstanceSession` 并关闭全部回环监听。
use super::{
    LoopbackRouteManager, PluginRuntime, currentAccountScope, grant,
    services::{Limited, LimitedTarget, maxPendingServiceCalls},
};
use crate::turn::TurnError;
use axum::http::StatusCode;
use coda_contracts::{
    HostCapabilitiesServicesItem, HostFailure, PluginManifestV2, PluginManifestV2Type,
};
use coda_core::{
    desktopAccount::DesktopAccountAuthority,
    storage::{FileKind, ScopedFiles, WriteMode},
};
use coda_host::{
    Invocation, KvScope, KvStore, RouteContext, ServiceContext, VaultContext,
};
use coda_plugin_host::{
    Cancellation, ModuleDispatchRequest, ModuleViewRequest, PluginHandle, PluginHost,
    PluginSession,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

const moduleHeaderPrefix: &str = "/*! codaModule:";
const maxModuleFileBytes: usize = 20 * 1024 * 1024;
const maxModuleV2Bytes: usize = 4 * 1024 * 1024;
const watchInterval: Duration = Duration::from_secs(1);

pub(crate) fn validModuleName(name: &str) -> bool {
    let bytes = name.as_bytes();
    (1..=64).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes.iter().all(u8::is_ascii_alphanumeric)
}

struct ParsedModule {
    manifest: PluginManifestV2,
    source: String,
    revision: String,
}

fn parseModuleV2(name: &str, bytes: &[u8]) -> Result<ParsedModule, TurnError> {
    if bytes.len() > maxModuleV2Bytes {
        return Err(TurnError::bad("v2 模块体积超过 4 MiB 上限"));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| TurnError::bad("模块尚未迁移至受限 v2 格式，无法加载"))?;
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim_end_matches('\r');
    let Some(rawJson) = first
        .strip_prefix(moduleHeaderPrefix)
        .and_then(|s| s.strip_suffix(" */"))
    else {
        return Err(TurnError::bad("模块尚未迁移至受限 v2 格式，拒绝加载旧后端"));
    };
    let manifest: PluginManifestV2 = serde_json::from_str(rawJson)
        .map_err(|_| TurnError::bad("模块清单不是有效的 v2 清单"))?;
    if manifest.schema_version != 2
        || manifest.api_version != 2
        || manifest.backend != "esm"
        || manifest.type_ != PluginManifestV2Type::Module
        || manifest.name.as_str() != name
    {
        return Err(TurnError::bad("模块清单版本、类型或名称不符"));
    }
    let revision = format!("{:x}", Sha256::digest(bytes));
    Ok(ParsedModule {
        manifest,
        source: format!("{first}\n{rest}"),
        revision,
    })
}

fn mapHostFailure(err: HostFailure) -> TurnError {
    let status = StatusCode::from_u16(err.status as u16).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: err.message,
        code: Some(err.code.as_str().to_owned()),
    }
}

struct ActiveModule {
    name: String,
    instanceId: String,
    revision: String,
    builtin: bool,
    manifest: PluginManifestV2,
    handle: PluginHandle,
}

pub struct ModuleRuntimeConfig {
    pub dataRoot: PathBuf,
    pub builtinDir: Option<PathBuf>,
    pub profile: String,
    pub account: Option<Arc<DesktopAccountAuthority>>,
}

pub struct ModuleRuntime {
    dataRoot: PathBuf,
    modulesDir: PathBuf,
    builtinDir: Option<PathBuf>,
    profile: String,
    account: Option<Arc<DesktopAccountAuthority>>,
    plugins: Arc<PluginRuntime>,
    routes: Arc<LoopbackRouteManager>,
    host: PluginHost,
    servicePermits: Arc<Semaphore>,
    active: Mutex<HashMap<String, Arc<ActiveModule>>>,
    cancel: CancellationToken,
}

impl ModuleRuntime {
    pub fn start(
        handle: &tokio::runtime::Handle,
        config: ModuleRuntimeConfig,
        plugins: Arc<PluginRuntime>,
    ) -> Arc<Self> {
        let routes = plugins
            .routes()
            .unwrap_or_else(|| Arc::new(LoopbackRouteManager::new()));
        let modulesDir = config.dataRoot.join("modules");
        let runtime = Arc::new(Self {
            dataRoot: config.dataRoot,
            modulesDir,
            builtinDir: config.builtinDir,
            profile: config.profile,
            account: config.account,
            plugins,
            routes,
            host: PluginHost::new(),
            servicePermits: Arc::new(Semaphore::new(maxPendingServiceCalls)),
            active: Mutex::default(),
            cancel: CancellationToken::new(),
        });
        let watcher = runtime.clone();
        handle.spawn(async move {
            watcher.watchLoop().await;
        });
        runtime
    }

    fn openModulesDir(&self) -> Result<ScopedFiles, TurnError> {
        if !self.modulesDir.exists() {
            std::fs::create_dir_all(&self.modulesDir).map_err(|_| {
                TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法创建模块目录")
            })?;
        }
        ScopedFiles::openUnleased(&self.modulesDir)
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "模块目录不可用"))
    }

    fn isBuiltin(&self, name: &str, bytes: &[u8]) -> bool {
        let Some(root) = &self.builtinDir else {
            return false;
        };
        let (Ok(root), Ok(install)) = (
            dunce::canonicalize(root),
            dunce::canonicalize(&self.modulesDir),
        ) else {
            return false;
        };
        if root.starts_with(&install) {
            return false;
        }
        ScopedFiles::openUnleased(&root)
            .and_then(|f| f.read(&format!("{name}.module.js"), maxModuleV2Bytes))
            .is_ok_and(|original| original == bytes)
    }

    fn readRegularModuleBytes(&self, files: &ScopedFiles, name: &str) -> Result<Vec<u8>, TurnError> {
        let file = format!("{name}.module.js");
        let meta = files.stat(&file).map_err(|e| {
            if e.code() == "ENOENT" {
                TurnError::new(StatusCode::NOT_FOUND, "模块不存在")
            } else {
                TurnError::bad("模块文件无法读取")
            }
        })?;
        if meta.kind != FileKind::File || meta.size > maxModuleFileBytes as u64 {
            return Err(TurnError::bad("模块必须是不超过 20 MB 的普通文件"));
        }
        files
            .read(&file, maxModuleFileBytes)
            .map_err(|_| TurnError::bad("模块文件无法读取"))
    }

    fn isDisabledOrRemoved(files: &ScopedFiles, name: &str) -> bool {
        files.stat(&format!("{name}.disabled")).is_ok()
            || files.stat(&format!("{name}.removed")).is_ok()
    }

    /// 列出已安装模块与启用态；未迁移的旧模块不执行，按 `enabled: false` 返回。
    pub async fn list(&self) -> Result<Value, TurnError> {
        let files = self.openModulesDir()?;
        let entries = files
            .list("")
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法读取模块目录"))?;
        let mut out = Vec::new();
        for entry in entries {
            if entry.kind != FileKind::File {
                continue;
            }
            let Some(name) = entry.name.strip_suffix(".module.js") else {
                continue;
            };
            if !validModuleName(name) {
                continue;
            }
            let enabled = !Self::isDisabledOrRemoved(&files, name);
            match self
                .readRegularModuleBytes(&files, name)
                .and_then(|bytes| parseModuleV2(name, &bytes))
            {
                Ok(parsed) => {
                    out.push(json!({
                        "id": name,
                        "label": parsed.manifest.display_name.as_str(),
                        "enabled": enabled,
                    }));
                }
                Err(_) => {
                    // 未迁移的旧 unrestricted 模块或损坏文件绝不加载执行，仅以禁用态展示。
                    out.push(json!({
                        "id": name,
                        "label": name,
                        "enabled": false,
                    }));
                }
            }
        }
        Ok(Value::Array(out))
    }

    async fn unloadLocked(&self, active: &mut HashMap<String, Arc<ActiveModule>>, name: &str) {
        if let Some(item) = active.remove(name) {
            self.host.unload(&item.instanceId).await;
            self.routes.revokeInstance(&item.instanceId).await;
        }
    }

    async fn loadOrGet(&self, name: &str) -> Result<Arc<ActiveModule>, TurnError> {
        let mut active = self.active.lock().await;
        let files = self.openModulesDir()?;
        let bytes = self.readRegularModuleBytes(&files, name)?;
        if Self::isDisabledOrRemoved(&files, name) {
            self.unloadLocked(&mut active, name).await;
            return Err(TurnError::new(StatusCode::NOT_FOUND, "模块已停用"));
        }
        let parsed = parseModuleV2(name, &bytes)?;
        if let Some(existing) = active.get(name)
            && existing.revision == parsed.revision
            && !existing.handle.session().isRevoked()
        {
            return Ok(existing.clone());
        }
        self.unloadLocked(&mut active, name).await;
        let builtin = self.isBuiltin(name, &bytes);
        let instanceId = format!("module:{name}");
        let handle = self
            .host
            .loadModule(
                PluginSession {
                    instanceId: instanceId.clone(),
                    pluginId: name.to_owned(),
                },
                parsed.source,
            )
            .await
            .map_err(|e| {
                TurnError::new(
                    StatusCode::from_u16(e.status as u16).unwrap_or(StatusCode::BAD_REQUEST),
                    e.message,
                )
            })?;
        if Self::isDisabledOrRemoved(&files, name) {
            self.host.unload(&instanceId).await;
            self.routes.revokeInstance(&instanceId).await;
            return Err(TurnError::new(StatusCode::NOT_FOUND, "模块已移除或停用"));
        }
        let item = Arc::new(ActiveModule {
            name: name.to_owned(),
            instanceId,
            revision: parsed.revision,
            builtin,
            manifest: parsed.manifest,
            handle,
        });
        active.insert(name.to_owned(), item.clone());
        Ok(item)
    }

    fn buildInvocation(
        &self,
        module: &ActiveModule,
        accountScope: Option<String>,
        callId: &str,
    ) -> Result<Invocation, HostFailure> {
        let declared = &module.manifest.capabilities;
        // 独立模块仅允许白名单具名服务（当前仅 modelCatalog），不开放 question/canvas/pluginBuilder/mailboxDelivery。
        let mut granted = grant::granted(
            &self.dataRoot,
            &module.name,
            &module.revision,
            module.manifest.version.as_str(),
            declared,
            module.builtin,
        );
        granted
            .services
            .retain(|svc| matches!(svc, HostCapabilitiesServicesItem::ModelCatalog));
        let mut invocation = Invocation::new(declared, &granted);
        if !declared.routes.is_empty() {
            invocation = invocation.attachRoutes(
                declared,
                &granted,
                RouteContext {
                    instanceId: module.instanceId.clone(),
                    pluginId: module.name.clone(),
                    restricted: false,
                },
                self.routes.clone(),
            );
        }
        if !declared.services.is_empty()
            && let Some(native) = self.plugins.nativeServices()
        {
            let bridge = Arc::new(Limited {
                target: LimitedTarget::Shared(native),
                permits: self.servicePermits.clone(),
            });
            invocation = invocation.attachServices(
                declared,
                &granted,
                ServiceContext {
                    instanceId: module.instanceId.clone(),
                    pluginId: module.name.clone(),
                    callId: callId.to_owned(),
                    workspaceId: None,
                    codaId: None,
                    isOwner: true,
                    restricted: false,
                    accountScope: accountScope.clone(),
                },
                bridge,
            );
        }
        let account = accountScope.clone().unwrap_or_else(|| "local".into());
        if declared.kv == Some(true) {
            let kvInstance = match &accountScope {
                Some(scope) => format!("{}@{scope}", module.instanceId),
                None => module.instanceId.clone(),
            };
            let kv = KvStore::open(
                self.dataRoot.join("pluginKv"),
                KvScope {
                    profile: self.profile.clone(),
                    principal: module.name.clone(),
                    instance: kvInstance,
                },
            )?;
            invocation = invocation.attachKv(declared, &granted, kv);
        }
        let needsVault = declared.secret_store == Some(true)
            || declared
                .network
                .as_ref()
                .is_some_and(|n| !n.credentials.is_empty());
        if needsVault {
            let vault =
                VaultContext::new(&self.profile, &module.name, &module.instanceId, account)?;
            invocation = invocation.attachVault(declared, &granted, vault)?;
        }
        Ok(module.handle.attachSession(invocation))
    }

    pub async fn run(
        &self,
        name: &str,
        action: &str,
        input: Option<Value>,
    ) -> Result<Value, TurnError> {
        if !validModuleName(name) || !validModuleName(action) {
            return Err(TurnError::bad("参数错误"));
        }
        if matches!(action, "enable" | "disable" | "uninstall") {
            let mut active = self.active.lock().await;
            let files = self.openModulesDir()?;
            let _ = self.readRegularModuleBytes(&files, name)?;
            match action {
                "enable" => {
                    let _ = files.remove(&format!("{name}.disabled"), false);
                    return Ok(json!({}));
                }
                "disable" => {
                    files
                        .write(&format!("{name}.disabled"), b"", WriteMode::Atomic, None)
                        .map_err(|_| {
                            TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法停用模块")
                        })?;
                    self.unloadLocked(&mut active, name).await;
                    return Ok(json!({}));
                }
                _ => {
                    files
                        .write(&format!("{name}.removed"), b"", WriteMode::Atomic, None)
                        .map_err(|_| {
                            TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法卸载模块")
                        })?;
                    self.unloadLocked(&mut active, name).await;
                    let _ = files.remove(&format!("{name}.module.js"), false);
                    return Ok(json!({}));
                }
            }
        }

        let module = self.loadOrGet(name).await?;
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        let callId = format!("mod-run-{}", uuid::Uuid::new_v4().simple());
        let invocation = self
            .buildInvocation(&module, accountScope, &callId)
            .map_err(mapHostFailure)?;
        let stop = Cancellation::new();
        let fut = module.handle.moduleDispatch(ModuleDispatchRequest {
            invocation: Arc::new(invocation),
            action: action.to_owned(),
            input,
            cancel: stop.clone(),
        });
        tokio::pin!(fut);
        let outcome = tokio::select! {
            res = &mut fut => res,
            _ = self.cancel.cancelled() => {
                stop.cancel();
                Err(coda_plugin_host::PluginError::cancelled())
            }
        };
        outcome.map_err(|e| {
            TurnError::new(
                StatusCode::from_u16(e.status as u16).unwrap_or(StatusCode::BAD_REQUEST),
                e.message,
            )
        })
    }

    pub async fn view(&self, name: &str) -> Result<String, TurnError> {
        if !validModuleName(name) {
            return Err(TurnError::bad("参数错误"));
        }
        let module = self.loadOrGet(name).await?;
        let accountScope = currentAccountScope(self.account.as_deref()).await;
        let callId = format!("mod-view-{}", uuid::Uuid::new_v4().simple());
        let invocation = self
            .buildInvocation(&module, accountScope, &callId)
            .map_err(mapHostFailure)?;
        let stop = Cancellation::new();
        let fut = module.handle.moduleView(ModuleViewRequest {
            invocation: Arc::new(invocation),
            cancel: stop.clone(),
        });
        tokio::pin!(fut);
        let outcome = tokio::select! {
            res = &mut fut => res,
            _ = self.cancel.cancelled() => {
                stop.cancel();
                Err(coda_plugin_host::PluginError::cancelled())
            }
        };
        outcome.map_err(|e| {
            TurnError::new(
                StatusCode::from_u16(e.status as u16).unwrap_or(StatusCode::BAD_REQUEST),
                e.message,
            )
        })
    }

    async fn watchLoop(self: &Arc<Self>) {
        loop {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => break,
                _ = tokio::time::sleep(watchInterval) => {
                    let mut active = self.active.lock().await;
                    if active.is_empty() {
                        continue;
                    }
                    let Ok(files) = self.openModulesDir() else {
                        let names: Vec<String> = active.keys().cloned().collect();
                        for name in names {
                            self.unloadLocked(&mut active, &name).await;
                        }
                        continue;
                    };
                    let mut stale = Vec::new();
                    for (name, item) in active.iter() {
                        let missingOrDisabled = Self::isDisabledOrRemoved(&files, name)
                            || self
                                .readRegularModuleBytes(&files, name)
                                .map(|b| format!("{:x}", Sha256::digest(&b)) != item.revision)
                                .unwrap_or(true);
                        if missingOrDisabled {
                            if files.stat(&format!("{name}.module.js")).is_err()
                                && files.stat(&format!("{name}.removed")).is_err()
                            {
                                let _ = files.write(
                                    &format!("{name}.removed"),
                                    b"",
                                    WriteMode::Exclusive,
                                    None,
                                );
                            }
                            stale.push(name.clone());
                        }
                    }
                    for name in stale {
                        self.unloadLocked(&mut active, &name).await;
                    }
                }
            }
        }
    }

    pub async fn shutdown(&self) {
        self.cancel.cancel();
        let mut active = self.active.lock().await;
        let names: Vec<String> = active.keys().cloned().collect();
        for name in names {
            self.unloadLocked(&mut active, &name).await;
        }
        self.host.shutdown().await;
    }
}

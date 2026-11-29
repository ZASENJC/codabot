//! 桌面组合根。公开入口、私有后台投递与回合查询共享同一个宿主注册表。
#![allow(non_snake_case, non_upper_case_globals)]
pub(crate) mod catalog;
mod children;
mod direct;
mod execution;
mod history;
mod inputs;
mod locale;
pub(crate) use locale::Language;
mod mcpRun;
pub mod memory;
pub(crate) mod model;
pub(crate) mod reads;
mod resources;
mod single;
use crate::{
    bridge::ToolBridge,
    dispatch::{NativeDispatch, RequestContext, RequestSource},
    history::{HistoryDirectory, WorkHistory},
    interactions::Interactions,
    management::{ActiveHistory, HistoryTarget, ManagementHost, WorkAction},
    model::ModelAuthority,
    turn::{
        Entry, PairedRoots, PreparedTurn, TurnError, TurnHost, TurnRequest, TurnSignals, Turns,
        single::SingleSessions,
    },
};
use anyhow::{Context, Result, ensure};
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_core::{
    lease::Leases,
    storage::{ScopedFiles, StorageError},
};
use coda_kernel::KernelError;
use execution::Execution;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Weak},
};
use uuid::Uuid;

type Runs = Arc<Mutex<HashMap<(PathBuf, String), Weak<Execution>>>>;
#[derive(Clone)]
pub struct DesktopHost {
    data: PathBuf,
    bots: PathBuf,
    model: Option<ModelAuthority>,
    bridge: Arc<ToolBridge>,
    interactions: Arc<Interactions>,
    runs: Runs,
    sessionClient: String,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    appVersion: String,
    memory: Arc<crate::memory::MemoryStore>,
    mcp: Option<Arc<crate::mcpClient::McpClients>>,
    plugins: Option<Arc<crate::plugins::PluginRuntime>>,
    pageControl: Option<Arc<crate::registry::control::PageControl>>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    browser: Arc<std::sync::OnceLock<Arc<crate::executors::browser::NativeBrowserBridge>>>,
}

impl DesktopHost {
    /// 注入共享的原生浏览器执行器，以便临时对话关闭时同步回收对应浏览器会话。
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub fn setBrowser(&self, browser: Arc<crate::executors::browser::NativeBrowserBridge>) {
        let _ = self.browser.set(browser);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn routes(
    data: PathBuf,
    bots: PathBuf,
    model: Option<ModelAuthority>,
    bridge: Arc<ToolBridge>,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    appVersion: String,
    memory: Arc<crate::memory::MemoryStore>,
    mcp: Option<Arc<crate::mcpClient::McpClients>>,
    plugins: Option<Arc<crate::plugins::PluginRuntime>>,
) -> Result<Arc<NativeDispatch>> {
    let (dispatch, _) = routesWithRegistry(
        data,
        bots,
        model,
        bridge,
        bundleTools,
        protectedRoots,
        appVersion,
        memory,
        mcp,
        plugins,
        None,
    )?;
    Ok(dispatch)
}

/// N3-C：装配桌面组合根并返回共享的 `DesktopHost`，供原生对外 `/mcp` 复用同一套回合与工具注册。
#[allow(clippy::too_many_arguments)]
pub fn routesWithRegistry(
    data: PathBuf,
    bots: PathBuf,
    model: Option<ModelAuthority>,
    bridge: Arc<ToolBridge>,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    appVersion: String,
    memory: Arc<crate::memory::MemoryStore>,
    mcp: Option<Arc<crate::mcpClient::McpClients>>,
    plugins: Option<Arc<crate::plugins::PluginRuntime>>,
    pageControl: Option<Arc<crate::registry::control::PageControl>>,
) -> Result<(Arc<NativeDispatch>, Arc<DesktopHost>)> {
    ensure!(
        data.is_absolute() && bots.is_absolute(),
        "宿主数据根必须是绝对目录"
    );
    let host = Arc::new(DesktopHost {
        data: data.clone(),
        bots,
        model,
        bridge,
        bundleTools,
        protectedRoots,
        appVersion,
        memory,
        mcp,
        plugins,
        pageControl,
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        browser: Arc::new(std::sync::OnceLock::new()),
        interactions: Interactions::new(),
        runs: Default::default(),
        sessionClient: Uuid::new_v4().to_string(),
    });
    let turns = Turns::new(host.clone());
    let single = SingleSessions::new(Arc::new(crate::management::single::TemporaryHost::new(
        data,
        host.clone(),
    )));
    let dispatch = Arc::new(
        NativeDispatch::new(turns, single, Arc::new(locale::Language))
            .withManagement(host.clone())
            .withReads(host.clone()),
    );
    Ok((dispatch, host))
}

fn turnError(error: impl Into<anyhow::Error>) -> TurnError {
    let error = error.into();
    let code = error
        .downcast_ref::<KernelError>()
        .map(|e| e.0)
        .or_else(|| error.downcast_ref::<StorageError>().map(StorageError::code))
        .or_else(|| {
            error
                .downcast_ref::<crate::driver::ToolStopped>()
                .map(|e| e.code)
        });
    let status = match code {
        // 授权被拒是对主人的答复，原因随消息返回；授权环节失败则是本轮状态已变化。
        Some("TOOL_DENIED") => 403,
        Some("TOOL_REVIEW") => 409,
        Some("ENOENT") => 404,
        Some(
            "EEXIST"
            | "ESTALE"
            | "EBUSY"
            | "LEASE_HELD"
            | "LEASE_LOST"
            | "HISTORY_READONLY"
            | "MODEL_GRANT_CHANGED",
        ) => 409,
        Some("EACCES" | "EPERM") => 403,
        Some("EINVAL" | "INVALID_RESEND_TARGET" | "INVALID_SESSION_FILE") => 400,
        Some("EFBIG") => 413,
        _ => error
            .downcast_ref::<StorageError>()
            .map(StorageError::status)
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::model::ModelError>()
                    .map(|e| e.status())
            })
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::desktopAccount::DesktopAccountError>()
                    .map(|e| e.status())
            })
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::offlineProviders::OfflineProviderError>()
                    .map(|e| e.status())
            })
            .unwrap_or(503),
    };
    TurnError {
        status: StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        message: if status >= 500 {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.to_string()
        },
        code: code.map(str::to_owned),
    }
}
fn optional(files: &ScopedFiles, name: &str, max: usize) -> Result<Option<Vec<u8>>> {
    match files.read(name, max) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(crate) fn readJson(dir: &Path, name: &str) -> Result<Value> {
    let files = ScopedFiles::openUnleased(dir)?;
    optional(&files, name, 16 * 1024 * 1024)?
        .map(|v| serde_json::from_slice(&v))
        .transpose()?
        .map_or_else(
            || Ok(json!({})),
            |v: Value| {
                ensure!(v.is_object(), "配置必须是对象");
                Ok(v)
            },
        )
}
fn canonicalDirectory(path: &Path) -> Result<PathBuf, TurnError> {
    if !path.is_absolute() {
        return Err(TurnError::bad("工作目录必须是绝对路径"));
    }
    let dir = dunce::canonicalize(path)
        .map_err(|_| TurnError::new(StatusCode::NOT_FOUND, "工作目录不存在，请重新选择文件夹"))?;
    if !dir.is_dir() {
        return Err(TurnError::new(
            StatusCode::NOT_FOUND,
            "工作目录不是文件夹，请重新选择",
        ));
    }
    Ok(dir)
}
impl DesktopHost {
    fn settings(&self) -> Result<Value> {
        readJson(&self.data, "settings.json")
    }
    fn active(&self, workspace: &Path, file: &str) -> Option<Arc<Execution>> {
        self.runs
            .lock()
            .get(&(workspace.to_owned(), file.into()))
            .and_then(Weak::upgrade)
    }
    fn shared(&self) -> Result<Vec<PathBuf>, TurnError> {
        let conf = self.settings().map_err(turnError)?;
        Ok(conf["mobileLink"]["directories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|v| canonicalDirectory(Path::new(v)).ok())
            .collect())
    }
    fn resolveWorkspace(&self, context: &RequestContext, path: &str) -> Result<PathBuf, TurnError> {
        let dir = canonicalDirectory(Path::new(path))?;
        if context.localOwner && !matches!(context.source, RequestSource::Paired(_)) {
            return Ok(dir);
        }
        let permitted = dunce::canonicalize(&self.bots)
            .ok()
            .is_some_and(|p| dir.starts_with(p))
            || match &context.source {
                RequestSource::Paired(_) | RequestSource::Relay(_) => {
                    self.shared()?.iter().any(|p| dir.starts_with(p))
                }
                RequestSource::Local => dunce::canonicalize(self.data.join("workspaces"))
                    .ok()
                    .is_some_and(|p| dir.starts_with(p)),
            };
        permitted
            .then_some(dir)
            .ok_or_else(|| TurnError::forbidden("只能访问已授权的工作目录"))
    }
    fn client<'a>(&'a self, context: &'a RequestContext) -> &'a str {
        context
            .lease
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&self.sessionClient)
    }
    fn history(
        &self,
        dir: &Path,
        sessionDir: &str,
        context: &RequestContext,
    ) -> Result<HistoryDirectory, TurnError> {
        let client = self.client(context);
        // 先拒绝已经被另一页面接管的旧 client，再取得当前租约；不调用强制接管。
        Leases::assertWrite(dir, Some(client)).map_err(turnError)?;
        Leases::open(dir, client)
            .and_then(|l| l.claim())
            .map_err(turnError)?;
        HistoryDirectory::open(
            dir.to_str().ok_or_else(|| TurnError::bad("工作目录无效"))?,
            sessionDir,
            client,
        )
        .map_err(turnError)
    }
}

#[async_trait]
impl TurnHost for DesktopHost {
    async fn pairedRoots(&self, _: &str) -> Result<PairedRoots, TurnError> {
        Ok(PairedRoots {
            botHome: canonicalDirectory(&self.bots)?,
            shared: self.shared()?,
        })
    }
    async fn preflight(
        &self,
        request: &TurnRequest,
        _: &TurnSignals,
    ) -> Result<PreparedTurn, TurnError> {
        let workspace = match request.entry {
            Entry::Bot => canonicalDirectory(&self.bots)?,
            Entry::Work => self.resolveWorkspace(
                &request.context,
                request.input.directory.as_deref().unwrap_or_default(),
            )?,
        };
        if request.input.resendFrom.is_some() && request.input.sessionFile.is_none() {
            return Err(TurnError::bad("重发需要指定原对话"));
        }
        inputs::validate(&request.input)?;
        let file = request
            .botThread
            .clone()
            .or_else(|| request.input.sessionFile.clone())
            .unwrap_or_else(|| format!("{}.jsonl", Uuid::new_v4()));
        Leases::assertWrite(&workspace, Some(self.client(&request.context))).map_err(turnError)?;
        let execution = Execution::new(self.clone(), workspace.clone(), file.clone());
        execution.setRelay(request.background.is_some());
        Ok(PreparedTurn {
            workspace,
            file,
            execution,
        })
    }
}

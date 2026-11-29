#![allow(non_snake_case, non_upper_case_globals)]
use crate::{layout::Layout, window};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{Method, StatusCode, Uri},
    middleware,
    response::{IntoResponse, Response},
    routing::{any, post},
};
use coda_core::{desktopAccount::DesktopAccountConfig, supervisor::runtime::GatewayHost};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, RelayAgent},
    gateway::{ExecutionDevice, NativeRoutes},
    offlineProviders::OfflineProviderStore,
};
use coda_runtime::{
    bridge::ToolBridge,
    dispatch::{NativeDispatch, RequestSource},
    mcpServer::McpHost,
    routes::{
        BunRelay, BunSettings, Control, ControlRoutes, MutateOp, RelayControlToken, SettingsStore,
        Shell,
    },
    plugins::{PluginRuntime, PluginRuntimeConfig, PluginServices},
};
use parking_lot::RwLock;
use serde::Deserialize;
use std::io;
use std::{path::Path, sync::Arc};
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

const defaultAccountOrigin: &str = "https://auth.codabot.app";
const defaultGatewayOrigin: &str = "https://gateway.codabot.app";
const defaultWorkbenchOrigin: &str = "https://web.codabot.app";

fn resolveServiceOrigin(envName: &str, baked: Option<&str>, fallback: &str) -> Option<String> {
    if let Ok(runtimeVal) = std::env::var(envName) {
        let trimmed = runtimeVal.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    if let Some(bakedVal) = baked {
        let trimmed = bakedVal.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    Some(fallback.to_owned())
}

#[derive(Clone)]
pub struct Native {
    pub routes: Arc<NativeDispatch>,
    /// 账号、供应商、接力控制与工作区占用的原生入口，包在对话分派外面。
    pub control: Arc<ControlRoutes>,
    /// 当前代 Bun 的接力代理；账号变化时由原生路由通知它重新核验。
    pub relayAgent: Arc<parking_lot::Mutex<Option<Arc<RelayAgent>>>>,
    /// 当前代 Bun 接力控制入口的专用令牌。
    pub relayControl: RelayControlToken,
    pub device: Arc<RwLock<ExecutionDevice>>,
    pub settings: Arc<SettingsStore>,
    pub memory: Arc<coda_runtime::memory::MemoryStore>,
    pub account: Option<Arc<DesktopAccountAuthority>>,
    pub providers: Arc<OfflineProviderStore>,
    mcp: Option<Arc<McpHost>>,
    pub plugins: Option<Arc<PluginRuntime>>,
    /// 仅开发构建设 `CODA_RUST_MCP=1` 时存在，否则外部 MCP 仍由 Bun 连接。
    pub mcpClients: Option<Arc<coda_runtime::mcpClient::McpClients>>,
}

struct NativeShell {
    app: AppHandle,
    relay: Arc<parking_lot::Mutex<Option<Arc<RelayAgent>>>>,
}
#[async_trait::async_trait]
impl Shell for NativeShell {
    fn activateWindow(&self) {
        window::activate(&self.app);
    }
    async fn accountChanged(&self) {
        let agent = self.relay.lock().clone();
        if let Some(agent) = agent {
            agent.notifyAccountChange().await;
        }
    }
}

// A persisted remote target has to be honored even if there is no Bun process to connect to it.
pub fn savedDevice(data: &Path) -> ExecutionDevice {
    let path = data.join("mobileConnection.json");
    match std::fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ExecutionDevice::Local,
        Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(value) if value["mode"] == "local" => ExecutionDevice::Local,
            Ok(value) if value.is_object() => ExecutionDevice::Remote,
            _ => ExecutionDevice::Unknown,
        },
        _ => ExecutionDevice::Unknown,
    }
}

#[derive(Clone)]
struct Private {
    native: Native,
    bridge: Arc<ToolBridge>,
    generation: String,
}

#[derive(Deserialize)]
struct Lookup {
    method: String,
    path: String,
}
impl Native {
    pub fn start(
        app: &AppHandle,
        layout: &Layout,
        toolBridge: Arc<ToolBridge>,
        gateway: &mut GatewayHost,
    ) -> io::Result<Self> {
        let (roots, _, isolatedVaultProfile) = layout.resolve_data_roots()?;
        std::fs::create_dir_all(&roots.data)?;
        let ssoOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_ACCOUNT_ORIGIN",
            option_env!("CODA_DESKTOP_ACCOUNT_ORIGIN"),
            defaultAccountOrigin,
        );
        let gatewayOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_GATEWAY_ORIGIN",
            option_env!("CODA_DESKTOP_GATEWAY_ORIGIN"),
            defaultGatewayOrigin,
        );
        let workbenchOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_WORKBENCH_ORIGIN",
            option_env!("CODA_DESKTOP_WORKBENCH_ORIGIN"),
            defaultWorkbenchOrigin,
        );

        let account = match ssoOrigin {
            Some(sso) => {
                let authority = DesktopAccountAuthority::new(DesktopAccountConfig {
                    dataDir: roots.data.clone(),
                    isolatedDataDir: isolatedVaultProfile,
                    ssoOrigin: sso,
                    gatewayOrigin,
                    workbenchOrigin,
                })
                .map_err(|err| {
                    io::Error::other(format!("無法初始化桌面帳號權威：{}", err.code()))
                })?;
                Some(authority)
            }
            None => None,
        };
        let providers = OfflineProviderStore::open(&roots.data, isolatedVaultProfile)
            .map_err(io::Error::other)?;
        let assets = if cfg!(debug_assertions) {
            layout.install.join("build")
        } else {
            layout.assets.clone()
        };
        let appVersion = app.package_info().version.to_string();
        let home = if cfg!(debug_assertions) {
            roots.data.join("devHome")
        } else {
            crate::layout::user_home_dir()?
        };
        let mut homes = vec![roots.bots.clone()];
        if home.join(".coda") != roots.bots {
            homes.push(home.join(".coda"));
        }
        let model = account.as_ref().map(|a| {
            coda_runtime::model::ModelAuthority::new(
                a.clone(),
                providers.clone(),
                homes,
                appVersion.clone(),
            )
        });
        let settings = Arc::new(
            SettingsStore::open(&roots.data).map_err(|e| io::Error::other(e.to_string()))?,
        );
        if let Err(err) = settings.prepareOnStartup() {
            eprintln!("初始化设置文件失败：{}", err.message);
        }
        let memory = coda_runtime::desktop::memory::open(&roots.data).map_err(io::Error::other)?;
        let mut protected = vec![assets.clone()];
        if cfg!(debug_assertions) {
            protected.push(layout.install.join("packages"));
        }
        // 只在开发构建读开关，正式安装版的环境变量不能把外部 MCP 切到未验收的路径。
        let mcpClients = (cfg!(debug_assertions)
            && std::env::var(coda_runtime::mcpClient::switchVariable)
                .is_ok_and(|value| value == "1"))
        .then(|| coda_runtime::mcpClient::McpClients::new(roots.data.clone(), home.clone()));
        // N2-A 开发期开关：缺省所有插件仍由 Bun 工具桥提供，正式安装版不受环境变量影响。
        let nativePlugins = cfg!(debug_assertions)
            && std::env::var("CODA_N2_NATIVE_PLUGINS").is_ok_and(|value| value == "1");
        let plugins = nativePlugins.then(|| {
            PluginRuntime::new(
                PluginRuntimeConfig {
                    installDir: roots.data.join("toolsV2"),
                    productBundle: Some(assets.join("tools")),
                    builtinDir: Some(assets.join("toolsV2")),
                    dataRoot: roots.data.clone(),
                },
                PluginServices::unavailable(),
            )
        });
        let routes = coda_runtime::desktop::routes(
            roots.data.clone(),
            roots.bots.clone(),
            model,
            toolBridge,
            Some(assets.join("tools")),
            protected,
            appVersion,
            memory.clone(),
            mcpClients.clone(),
            plugins.clone(),
        )
        .map_err(io::Error::other)?;
        let device = Arc::new(parking_lot::RwLock::new(crate::native::savedDevice(
            &roots.data,
        )));
        // N3-B 开发期开关：缺省仍由 Bun 提供 `/mcp`。
        let nativeMcp = cfg!(debug_assertions)
            && std::env::var("CODA_N3_NATIVE_MCP").is_ok_and(|value| value == "1");
        let mcp = if nativeMcp {
            let selected = device.clone();
            let host = McpHost::start(
                tauri::async_runtime::handle().inner(),
                roots.data.clone(),
                move || *selected.read() == ExecutionDevice::Local,
            )
            .map_err(io::Error::other)?;
            Some(Arc::new(host))
        } else {
            None
        };
        let selected = device.clone();
        let inner: Arc<dyn NativeRoutes> = match &mcp {
            Some(mcp) => mcp.routes(routes.clone()),
            None => routes.clone(),
        };
        let relayAgent = Arc::new(parking_lot::Mutex::new(None));
        let upstream = Arc::new(std::sync::OnceLock::new());
        let relayControl = RelayControlToken::default();
        let control = ControlRoutes::new(
            Control::new(
                roots.data.clone(),
                roots.bots.clone(),
                account.clone(),
                providers.clone(),
                Arc::new(NativeShell {
                    app: app.clone(),
                    relay: relayAgent.clone(),
                }),
                Arc::new(
                    BunRelay::new(upstream.clone(), relayControl.clone())
                        .map_err(io::Error::other)?,
                ),
                settings.clone(),
                memory.clone(),
                Arc::new(
                    BunSettings::new(upstream.clone(), relayControl.clone())
                        .map_err(io::Error::other)?,
                ),
                mcp.as_ref().map(|host| host.reconciler()),
                mcpClients.clone(),
            ),
            routes.clone(),
            inner,
        );
        let publicRoutes: Arc<dyn NativeRoutes> = control.clone();
        let readyApp = app.clone();
        gateway.ensureStartedWith(tauri::async_runtime::handle().inner(), move |g| {
            let _ = upstream.set(g.upstream());
            g.withNativeRoutes(publicRoutes, move || *selected.read())
                .withStaticPage(assets.join("web"), move |failed| {
                    let updater = readyApp.state::<crate::update::Updater>();
                    if !updater.has_transaction() && !updater.is_recovering() {
                        let _ = window::event(&readyApp, window::Event::Ready { failed });
                    }
                })
        })?;
        Ok(Self {
            routes,
            control,
            relayAgent,
            relayControl,
            device,
            settings,
            account,
            providers,
            memory,
            mcp,
            mcpClients,
            plugins,
        })
    }

    pub fn privateRouter(
        &self,
        token: Arc<Zeroizing<String>>,
        bridge: Arc<ToolBridge>,
        generation: String,
    ) -> Router {
        let state = Private {
            // 私有路由随代际异步释放，不持有 MCP 句柄，停服时外壳丢弃 Native 即可同步清理。
            native: Self {
                mcp: None,
                ..self.clone()
            },
            bridge,
            generation,
        };
        let mcpControl = self.mcp.as_ref().map(|mcp| {
            mcp.controlRouter(state.bridge.clone(), state.generation.clone())
                .layer(middleware::from_fn_with_state(
                    token.clone(),
                    crate::kernel::authorize,
                ))
        });
        let router = Router::new()
            .route("/_control/native/owns", post(owns))
            .route("/_control/native/switching", post(switching))
            .route("/_control/native/execute/{*path}", any(execute))
            .route("/_control/settings/mutate", post(mutateSettings))
            .route("/_control/turn/bot", post(background))
            .layer(middleware::from_fn_with_state(state.clone(), live))
            .layer(middleware::from_fn_with_state(
                token,
                crate::kernel::authorize,
            ))
            .with_state(state);
        match mcpControl {
            Some(control) => router.merge(control),
            None => router,
        }
    }
}
async fn live(State(s): State<Private>, request: Request, next: middleware::Next) -> Response {
    if !s.bridge.current().is_some_and(|g| g.id() == s.generation) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    next.run(request).await
}
async fn owns(State(s): State<Private>, Json(query): Json<Lookup>) -> Json<bool> {
    Json(
        Method::from_bytes(query.method.as_bytes())
            .is_ok_and(|m| s.native.control.ownsForBun(&m, &query.path)),
    )
}
async fn switching(State(s): State<Private>) -> StatusCode {
    *s.native.device.write() = ExecutionDevice::Switching;
    StatusCode::NO_CONTENT
}
async fn background(
    State(s): State<Private>,
    Json(input): Json<coda_runtime::delegation::background::BackgroundRequest>,
) -> Response {
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    s.native.routes.background(input).await
}
async fn execute(State(s): State<Private>, mut request: Request) -> Response {
    if *s.native.device.read() != ExecutionDevice::Local {
        return StatusCode::CONFLICT.into_response();
    }
    let Some(target) = request
        .uri()
        .path_and_query()
        .and_then(|v| v.as_str().strip_prefix("/_control/native/execute"))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(uri) = target.parse::<Uri>() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !s.native.control.ownsForBun(request.method(), uri.path()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    *request.uri_mut() = uri;
    let source = {
        let read = |key: &str| request.headers().get(key).and_then(|v| v.to_str().ok());
        let scope = read("x-coda-native-scope").filter(|s| !s.is_empty() && s.len() <= 256);
        match (read("x-coda-native-source"), scope) {
            (Some("local"), None) => RequestSource::Local,
            (Some("paired"), Some(s)) if uuid::Uuid::parse_str(s).is_ok() => {
                RequestSource::Paired(s.to_owned())
            }
            (Some("relay"), Some(s)) => RequestSource::Relay(s.to_owned()),
            _ => return StatusCode::FORBIDDEN.into_response(),
        }
    };
    request.headers_mut().remove("x-coda-vault-proxy-token");
    s.native.control.handleVerified(request, source, true).await
}

/// Bun 过渡期通过 `utils/conf` 写入非 `settings` 顶层键的唯一入口；所有落盘均在 Rust `WriteQueue` 内完成。
async fn mutateSettings(State(s): State<Private>, request: Request) -> Response {
    let Ok(bytes) = axum::body::to_bytes(request.into_body(), 16 * 1024 * 1024).await else {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({"ok": false, "message": "请求正文过大"})),
        )
            .into_response();
    };
    let Ok(op) = serde_json::from_slice::<MutateOp>(&bytes) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"ok": false, "code": "EINVAL", "message": "参数错误"})),
        )
            .into_response();
    };
    let store = s.native.settings.clone();
    match tokio::task::spawn_blocking(move || store.mutate(op)).await {
        Ok(Ok(())) => (StatusCode::OK, Json(serde_json::json!({"ok": true}))).into_response(),
        Ok(Err(error)) => {
            let status =
                StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let message = if status.is_server_error() {
                "服务暂时不可用，请稍后再试"
            } else {
                &error.message
            };
            (
                status,
                Json(serde_json::json!({"ok": false, "code": error.code, "message": message})),
            )
                .into_response()
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ok": false, "message": "服务暂时不可用，请稍后再试"})),
        )
            .into_response(),
    }
}

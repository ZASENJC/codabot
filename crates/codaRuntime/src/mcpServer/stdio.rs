//! 原生对外 MCP stdio 入口（桌面隐藏工作模式 `--coda-mcp-stdio`）。
//!
//! 对齐旧 Bun 版 `packages/mcp/src/stdio.ts`：
//! - 只连接正在运行的 Coda Bot 或远端 Streamable HTTP MCP 服务，不另起应用进程；
//! - 支持 `--runtime <运行信息文件>` 与 `--url <URL> [--token-env <变量名>]` 两种模式；
//! - 桥接工具列表/调用与资源列表/读取/模板列表，透传并传播取消信号（`notifications/cancelled`），
//!   每次工具调用最长等待 30 分钟，禁用客户端响应缓存以始终读取最新目录与内容；
//! - stdout 只传 MCP JSON-RPC 消息，错误与帮助只写 stderr；
//! - 兼容 `2025-03-26`、`2025-06-18`、`2025-11-25`（及更早 `2024-11-05`/`2024-10-07`）协议初始化与自动回退。
// 由外部 MCP 客户端启动：stdout 是协议通道，stderr 归外部客户端，帮助与参数错误照常写终端。
#![allow(clippy::disallowed_macros)]

use super::handler::supportedVersions;
use crate::dispatch::LocaleService;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::{
    ClientCacheConfig, ErrorData, RoleClient, RoleServer, ServerHandler, ServiceError,
    model::*,
    service::{Peer, PeerRequestOptions, RequestContext, ServerInitializeError},
    transport::{
        StreamableHttpClientTransport, async_rw::AsyncRwTransport,
        streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use rustls_platform_verifier::BuilderVerifierExt;
use serde::Deserialize;
use std::{
    borrow::Cow,
    collections::HashMap,
    ffi::OsString,
    fs::OpenOptions,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

/// 桌面主程序启动隐藏 stdio 桥接模式使用的保留参数（必须在 Tauri/GUI 初始化前匹配）。
pub const stdioWorkerArg: &str = "--coda-mcp-stdio";

const defaultTokenEnv: &str = "CODA_MCP_TOKEN";
const maxRuntimeFileBytes: usize = 64 * 1024;
/// 与 `mcpServer/http.rs` `maxBodyBytes` 对齐，确保 `workspaceFiles` 20 MiB 二进制 Base64 传输不截断。
const maxMessageBytes: usize = 100 * 1024 * 1024;
const connectTimeout: Duration = Duration::from_secs(30);
const httpConnectTimeout: Duration = Duration::from_secs(15);
const callTimeout: Duration = Duration::from_secs(30 * 60);
const closeTimeout: Duration = Duration::from_secs(2);

enum CliAction {
    Help,
    Run(CliOptions),
}

struct CliOptions {
    url: Option<String>,
    tokenEnv: String,
    /// 显式给出 `--token-env`：`--runtime` 模式下令牌改从该环境变量读（远程工具包授权，运行信息文件不含令牌）。
    tokenEnvExplicit: bool,
    runtime: Option<PathBuf>,
}

struct Target {
    url: url::Url,
    token: String,
    local: bool,
    owner: Option<OwnerWatch>,
}

struct OwnerWatch {
    pid: u32,
    runtimePath: PathBuf,
    #[cfg(windows)]
    handle: Option<std::os::windows::io::OwnedHandle>,
}

impl OwnerWatch {
    fn open(pid: u32, runtimePath: PathBuf) -> Self {
        #[cfg(windows)]
        let handle = {
            use std::os::windows::io::{FromRawHandle, OwnedHandle};
            use windows_sys::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            };
            // SAFETY: 请求最小只读查询与等待权限；仅在返回值非零时转交 `OwnedHandle` 管理生命周期。
            let raw = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pid,
                )
            };
            if raw != 0 {
                // SAFETY: `raw` 为上方 `OpenProcess` 返回的有效非零进程句柄，所有权唯一移交 `OwnedHandle`。
                Some(unsafe { OwnedHandle::from_raw_handle(raw as _) })
            } else {
                None
            }
        };
        Self {
            pid,
            runtimePath,
            #[cfg(windows)]
            handle,
        }
    }
}

#[derive(Deserialize)]
struct RuntimeInfo {
    pid: u32,
    url: String,
    #[serde(default)]
    token: String,
}

/// 在 `coda-desktop` `main()` 最开头调用：若第一个参数为 `--coda-mcp-stdio`，
/// 直接运行无 GUI 的 stdio ↔ Streamable HTTP 桥接并返回退出码，不初始化 Tauri、AppKit 或单实例锁。
pub fn tryRunStdioWorker() -> Option<i32> {
    let mut args = std::env::args_os();
    let _exe = args.next();
    if args.next().as_deref() != Some(std::ffi::OsStr::new(stdioWorkerArg)) {
        return None;
    }
    let rest: Vec<OsString> = args.collect();
    Some(runCli(&rest))
}

fn runCli(args: &[OsString]) -> i32 {
    let options = match parseArgs(args) {
        Ok(CliAction::Help) => {
            eprintln!(
                "coda-desktop {stdioWorkerArg} --url <MCP URL> --token-env <环境变量名>\ncoda-desktop {stdioWorkerArg} --runtime <运行信息文件> [--token-env <环境变量名>]"
            );
            return 0;
        }
        Ok(CliAction::Run(options)) => options,
        Err(message) => {
            eprintln!("{message}");
            return 1;
        }
    };

    let target = match resolveTarget(&options) {
        Ok(target) => target,
        Err(message) => {
            eprintln!("{message}");
            return 1;
        }
    };

    let locale = detectLocale();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!("无法启动运行时：{err}");
            return 1;
        }
    };

    let tokenForSanitize = target.token.clone();
    let outcome = runtime.block_on(runBridge(target, locale));
    // `tokio::io::stdin()` 的阻塞读线程在收到信号时不可取消，避免 `drop(runtime)` 无限阻塞。
    runtime.shutdown_timeout(Duration::from_millis(200));

    match outcome {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("{}", sanitize(&message, &tokenForSanitize));
            1
        }
    }
}

fn parseArgs(args: &[OsString]) -> Result<CliAction, String> {
    let mut url: Option<String> = None;
    let mut tokenEnv = defaultTokenEnv.to_owned();
    let mut tokenEnvExplicit = false;
    let mut runtime: Option<PathBuf> = None;
    let mut index = 0;

    while index < args.len() {
        let current = &args[index];
        let asStr = current.to_str();
        match asStr {
            Some("--help" | "-h") => return Ok(CliAction::Help),
            Some("--url") => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "缺少 --url 参数值".to_owned())?
                    .to_str()
                    .ok_or_else(|| "--url 参数不是有效的 UTF-8 文本".to_owned())?;
                url = Some(value.to_owned());
            }
            Some("--token-env") => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "缺少 --token-env 参数值".to_owned())?
                    .to_str()
                    .ok_or_else(|| "--token-env 参数不是有效的 UTF-8 文本".to_owned())?;
                tokenEnv = value.to_owned();
                tokenEnvExplicit = true;
            }
            Some("--runtime") => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "缺少 --runtime 参数值".to_owned())?;
                runtime = Some(PathBuf::from(value));
            }
            Some(flag) if flag.starts_with("--url=") => {
                url = Some(flag["--url=".len()..].to_owned());
            }
            Some(flag) if flag.starts_with("--token-env=") => {
                tokenEnv = flag["--token-env=".len()..].to_owned();
                tokenEnvExplicit = true;
            }
            Some(flag) if flag.starts_with("--runtime=") => {
                runtime = Some(PathBuf::from(&flag["--runtime=".len()..]));
            }
            _ => {
                return Err(format!("不支持的参数：{}", current.to_string_lossy()));
            }
        }
        index += 1;
    }

    if url.is_some() == runtime.is_some() {
        return Err("请指定 --url 或 --runtime，二者只能选择一个".to_owned());
    }
    if (url.is_some() || tokenEnvExplicit) && tokenEnv.trim().is_empty() {
        return Err("--token-env 不能为空".to_owned());
    }
    Ok(CliAction::Run(CliOptions {
        url,
        tokenEnv,
        tokenEnvExplicit,
        runtime,
    }))
}

fn resolveTarget(options: &CliOptions) -> Result<Target, String> {
    let (endpoint, token, owner) = if let Some(runtimePath) = &options.runtime {
        let info = readRuntimeFile(runtimePath)?;
        let token = if options.tokenEnvExplicit {
            std::env::var(&options.tokenEnv).unwrap_or_default()
        } else {
            info.token
        };
        if token.is_empty() {
            return Err(if options.tokenEnvExplicit {
                format!("未找到 MCP 访问凭证，请设置环境变量 {}", options.tokenEnv)
            } else {
                "运行信息文件不含访问凭证，请用 --token-env 指定存放令牌的环境变量".to_owned()
            });
        }
        (
            info.url,
            token,
            Some(OwnerWatch::open(info.pid, runtimePath.clone())),
        )
    } else {
        let endpoint = options
            .url
            .clone()
            .ok_or_else(|| "请指定 --url 或 --runtime，二者只能选择一个".to_owned())?;
        let token = std::env::var(&options.tokenEnv).unwrap_or_default();
        if token.is_empty() {
            return Err(format!("未找到 MCP 访问凭证，请设置 {}", options.tokenEnv));
        }
        (endpoint, token, None)
    };

    let url = url::Url::parse(&endpoint).map_err(|_| "MCP URL 格式无效".to_owned())?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if !matches!(url.scheme(), "http" | "https") || (url.scheme() == "http" && !local) {
        return Err("远程 MCP 必须使用 HTTPS；本机连接允许 HTTP".to_owned());
    }
    if owner.is_some() && !local {
        return Err("运行信息文件只允许指向本机 Coda Bot".to_owned());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("MCP URL 不允许包含账号或密码".to_owned());
    }
    if HeaderValue::from_str(&format!("Bearer {token}")).is_err() {
        return Err("MCP 访问凭证格式无效".to_owned());
    }

    Ok(Target {
        url,
        token,
        local,
        owner,
    })
}

fn readRuntimeFile(path: &Path) -> Result<RuntimeInfo, String> {
    let mut open = OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // 避免遇到命名管道（FIFO）时在 open() 阻塞，后续由 `is_file()` 立即拒绝。
        open.custom_flags(libc::O_NONBLOCK);
    }
    let file = open
        .open(path)
        .map_err(|err| format!("无法读取运行信息文件：{err}"))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("无法读取运行信息文件属性：{err}"))?;
    if !meta.is_file() {
        return Err("运行信息文件无效".to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: POSIX getuid() 无入参且恒成功，仅读取当前进程真实用户 ID。
        let currentUid = unsafe { libc::getuid() };
        if (meta.mode() & 0o077) != 0 || meta.uid() != currentUid {
            return Err(
                "运行信息文件必须属于当前用户，且仅允许当前用户访问（chmod 600）".to_owned(),
            );
        }
    }

    let mut raw = Vec::new();
    file.take(maxRuntimeFileBytes as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|err| format!("读取运行信息文件失败：{err}"))?;
    if raw.len() > maxRuntimeFileBytes {
        return Err("运行信息文件过大".to_owned());
    }

    let info: RuntimeInfo =
        serde_json::from_slice(&raw).map_err(|_| "运行信息文件格式无效".to_owned())?;
    if info.pid == 0 {
        return Err("运行信息文件缺少有效进程号".to_owned());
    }
    ensureProcessAlive(info.pid)?;
    Ok(info)
}

#[cfg(unix)]
fn ensureProcessAlive(pid: u32) -> Result<(), String> {
    let raw = libc::pid_t::try_from(pid)
        .ok()
        .filter(|&value| value > 0)
        .ok_or_else(|| "运行信息文件中的进程号无效".to_owned())?;
    // SAFETY: raw 已校验为正 pid_t，信号 0 仅探测进程是否存在，不投递任何信号。
    if unsafe { libc::kill(raw, 0) } == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::ESRCH) {
        Err(format!("Coda Bot 进程（PID {pid}）未在运行"))
    } else {
        Err(format!("无法确认 Coda Bot 进程（PID {pid}）状态：{err}"))
    }
}

#[cfg(windows)]
fn ensureProcessAlive(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, STILL_ACTIVE},
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    // SAFETY: 仅以最小查询权限请求指定 PID 的进程句柄；非零句柄必由下方 CloseHandle 关闭。
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle == 0 {
        return Err(format!("Coda Bot 进程（PID {pid}）未在运行"));
    }
    let mut exitCode: u32 = 0;
    // SAFETY: handle 已判非零且有效，exitCode 为可写有效栈变量指针。
    let ok = unsafe { GetExitCodeProcess(handle, &mut exitCode) };
    // SAFETY: handle 为上方 OpenProcess 返回的有效非零句柄，且仅在此关闭一次。
    unsafe {
        CloseHandle(handle);
    }
    if ok != 0 && exitCode == STILL_ACTIVE as u32 {
        Ok(())
    } else {
        Err(format!("Coda Bot 进程（PID {pid}）未在运行"))
    }
}

fn detectLocale() -> String {
    let raw = std::env::var("LC_ALL")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var("LC_MESSAGES").ok().filter(|v| !v.is_empty()))
        .or_else(|| std::env::var("LANG").ok().filter(|v| !v.is_empty()));
    let normalized = raw.as_deref().map(|value| {
        value
            .split('.')
            .next()
            .unwrap_or(value)
            .split('@')
            .next()
            .unwrap_or(value)
            .replace('_', "-")
    });
    crate::desktop::Language.resolve(normalized.as_deref())
}

fn buildHttpClient(local: bool) -> Result<reqwest::Client, String> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|err| err.to_string())?
    .with_platform_verifier()
    .map_err(|err| err.to_string())?
    .with_no_client_auth();
    let mut builder = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(httpConnectTimeout)
        .pool_max_idle_per_host(0)
        .redirect(reqwest::redirect::Policy::none());
    if local {
        // 本机回环连接不走环境代理，避免代理环境变量劫持 `127.0.0.1`。
        builder = builder.no_proxy();
    }
    builder.build().map_err(|err| err.to_string())
}

fn spawnSignalWatcher(ct: CancellationToken) {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut sigterm = signal(SignalKind::terminate()).ok();
            tokio::select! {
                _ = ct.cancelled() => {}
                _ = tokio::signal::ctrl_c() => {
                    ct.cancel();
                }
                _ = async {
                    if let Some(stream) = sigterm.as_mut() {
                        let _ = stream.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    ct.cancel();
                }
            }
        }
        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = ct.cancelled() => {}
                _ = tokio::signal::ctrl_c() => {
                    ct.cancel();
                }
            }
        }
    });
}

struct CancelOnDrop(CancellationToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn readRuntimePid(path: &Path) -> Option<u32> {
    let raw = std::fs::read(path).ok()?;
    if raw.len() > maxRuntimeFileBytes {
        return None;
    }
    let info: RuntimeInfo = serde_json::from_slice(&raw).ok()?;
    Some(info.pid)
}

fn ownerHasExitedPolling(pid: u32, runtimePath: &Path) -> bool {
    ensureProcessAlive(pid).is_err()
        || matches!(readRuntimePid(runtimePath), Some(currentPid) if currentPid != pid)
}

fn spawnOwnerWatcher(owner: OwnerWatch, ct: CancellationToken, ownerExited: Arc<AtomicBool>) {
    #[cfg(windows)]
    if let Some(handle) = owner.handle {
        std::thread::spawn(move || {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::{
                Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
                System::Threading::WaitForSingleObject,
            };
            while !ct.is_cancelled() {
                // SAFETY: `handle` 由 `OwnedHandle` 持有，在循环等待期间保持有效。
                match unsafe { WaitForSingleObject(handle.as_raw_handle() as _, 250) } {
                    WAIT_TIMEOUT => continue,
                    WAIT_OBJECT_0 => {
                        ownerExited.store(true, Ordering::Release);
                        ct.cancel();
                        break;
                    }
                    _ => {
                        if ensureProcessAlive(owner.pid).is_err() {
                            ownerExited.store(true, Ordering::Release);
                            ct.cancel();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            }
        });
        return;
    }

    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // 跳过首次立即触发，等待一个轮询周期后再检查宿主存活。
        interval.tick().await;
        loop {
            tokio::select! {
                _ = ct.cancelled() => break,
                _ = interval.tick() => {
                    if ownerHasExitedPolling(owner.pid, &owner.runtimePath) {
                        ownerExited.store(true, Ordering::Release);
                        ct.cancel();
                        break;
                    }
                }
            }
        }
    });
}

async fn runBridge(target: Target, locale: String) -> Result<(), String> {
    let shutdownCt = CancellationToken::new();
    let _shutdownGuard = CancelOnDrop(shutdownCt.clone());
    let ownerExited = Arc::new(AtomicBool::new(false));
    spawnSignalWatcher(shutdownCt.clone());
    if let Some(owner) = target.owner {
        spawnOwnerWatcher(owner, shutdownCt.clone(), ownerExited.clone());
    }

    let httpClient = buildHttpClient(target.local)?;
    let mut customHeaders = HashMap::new();
    if let Ok(lang) = HeaderValue::from_str(&locale) {
        customHeaders.insert(HeaderName::from_static("accept-language"), lang);
    }
    let config = StreamableHttpClientTransportConfig::with_uri(target.url.as_str().to_owned())
        .auth_header(target.token.clone())
        .custom_headers(customHeaders)
        .max_sse_event_size(maxMessageBytes)
        .max_json_response_size(maxMessageBytes)
        .reinit_on_expired_session(false);
    let transport = StreamableHttpClientTransport::with_client(httpClient, config);
    let clientInfo = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("coda-stdio", "0.0.0"),
    )
    .with_protocol_version(ProtocolVersion::V_2025_11_25);

    let mut upstream = tokio::select! {
        biased;
        _ = shutdownCt.cancelled() => return Ok(()),
        outcome = tokio::time::timeout(
            connectTimeout,
            rmcp::service::serve_client_with_ct(clientInfo, transport, shutdownCt.child_token()),
        ) => match outcome {
            Ok(Ok(service)) => service,
            Ok(Err(rmcp::service::ClientInitializeError::Cancelled)) => return Ok(()),
            Ok(Err(err)) if err.is_authorization_required() => {
                return Err("MCP 未开启或访问凭证无效（HTTP 401）".to_owned());
            }
            Ok(Err(err)) => return Err(format!("连接 MCP 服务失败：{err}")),
            Err(_) => return Err("连接 MCP 服务超时".to_owned()),
        },
    };

    // 始终刷新上游工具与资源，不缓存技能内容。
    upstream
        .peer()
        .set_response_cache_config(ClientCacheConfig::disabled())
        .await;

    let serverInfo = upstream.peer().peer_info();
    let hasTools = serverInfo
        .as_ref()
        .is_some_and(|info| info.capabilities.tools.is_some());
    if !hasTools {
        if !ownerExited.load(Ordering::Acquire) {
            let _ = upstream.close_with_timeout(closeTimeout).await;
        }
        return Err("目标服务未提供 MCP 工具".to_owned());
    }
    let hasResources = serverInfo
        .as_ref()
        .is_some_and(|info| info.capabilities.resources.is_some());
    let instructions = serverInfo.and_then(|info| info.instructions.clone());

    let handler = BridgeHandler {
        upstream: upstream.peer().clone(),
        token: Arc::new(target.token),
        hasResources,
        instructions,
    };

    let (reader, writer) = rmcp::transport::io::stdio_pipes();
    let stdioTransport = AsyncRwTransport::<RoleServer, _, _>::new_server(reader, writer)
        .with_max_line_length(maxMessageBytes);

    let bridgeResult = tokio::select! {
        biased;
        _ = shutdownCt.cancelled() => Ok(()),
        served = rmcp::service::serve_server_with_ct(
            handler,
            stdioTransport,
            shutdownCt.clone(),
        ) => match served {
            Ok(running) => {
                tokio::select! {
                    biased;
                    _ = shutdownCt.cancelled() => Ok(()),
                    _ = running.waiting() => Ok(()),
                }
            }
            Err(ServerInitializeError::ConnectionClosed(_) | ServerInitializeError::Cancelled) => {
                Ok(())
            }
            Err(err) => Err(format!("MCP stdio 会话错误：{err}")),
        },
    };

    // 仅在宿主仍在运行时关闭上游并发送 DELETE，避免向已退出宿主等待 HTTP 超时。
    if !ownerExited.load(Ordering::Acquire) {
        let _ = upstream.close_with_timeout(closeTimeout).await;
    }
    bridgeResult
}

fn sanitize(text: &str, token: &str) -> String {
    if token.is_empty() || !text.contains(token) {
        text.to_owned()
    } else {
        text.replace(token, "[REDACTED]")
    }
}

fn unknownMethod() -> ErrorData {
    ErrorData::new(ErrorCode::METHOD_NOT_FOUND, "Method not found", None)
}

#[derive(Clone)]
struct BridgeHandler {
    upstream: Peer<RoleClient>,
    token: Arc<String>,
    hasResources: bool,
    instructions: Option<String>,
}

impl BridgeHandler {
    fn mapServiceError(&self, error: ServiceError) -> ErrorData {
        match error {
            ServiceError::McpError(data) => data,
            ServiceError::TransportClosed => {
                ErrorData::internal_error("与 MCP 服务的连接已断开", None)
            }
            err if err.is_authorization_required() => {
                ErrorData::new(ErrorCode(-32001), "MCP 未开启或访问凭证无效", None)
            }
            other => ErrorData::internal_error(sanitize(&other.to_string(), &self.token), None),
        }
    }

    async fn forward(
        &self,
        request: ClientRequest,
        ct: &CancellationToken,
        timeout: Option<Duration>,
    ) -> Result<ServerResult, ErrorData> {
        let handle = tokio::select! {
            biased;
            _ = ct.cancelled() => {
                return Err(ErrorData::internal_error("This operation was aborted", None));
            }
            sent = self
                .upstream
                .send_request_with_option(request, PeerRequestOptions::no_options()) => {
                sent.map_err(|err| self.mapServiceError(err))?
            }
        };
        let requestId = handle.id.clone();

        let response = async {
            match timeout {
                Some(limit) => match tokio::time::timeout(limit, handle.await_response()).await {
                    Ok(result) => Ok(result),
                    Err(_) => Err(()),
                },
                None => Ok(handle.await_response().await),
            }
        };

        tokio::select! {
            biased;
            _ = ct.cancelled() => {
                let _ = tokio::time::timeout(
                    closeTimeout,
                    self.upstream.notify_cancelled(CancelledNotificationParam::new(
                        Some(requestId),
                        Some("Cancelled by client".to_owned()),
                    )),
                )
                .await;
                Err(ErrorData::internal_error("This operation was aborted", None))
            }
            outcome = response => match outcome {
                Ok(result) => result.map_err(|err| self.mapServiceError(err)),
                Err(()) => {
                    let _ = tokio::time::timeout(
                        closeTimeout,
                        self.upstream.notify_cancelled(CancelledNotificationParam::new(
                            Some(requestId),
                            Some("Request timed out".to_owned()),
                        )),
                    )
                    .await;
                    Err(ErrorData::internal_error("MCP 工具调用超时（30 分钟）", None))
                }
            }
        }
    }
}

impl ServerHandler for BridgeHandler {
    fn get_info(&self) -> ServerConfig {
        let mut capabilities = ServerCapabilities::default();
        capabilities.tools = Some(
            serde_json::from_value(serde_json::json!({"listChanged": false}))
                .expect("固定能力声明"),
        );
        if self.hasResources {
            capabilities.resources = Some(
                serde_json::from_value(
                    serde_json::json!({"subscribe": false, "listChanged": false}),
                )
                .expect("固定能力声明"),
            );
        }
        let mut info =
            ServerConfig::new(capabilities).with_server_info(Implementation::new("coda", "0.0.0"));
        if let Some(instructions) = &self.instructions {
            info = info.with_instructions(instructions.clone());
        }
        info.protocol_version = ProtocolVersion::V_2025_11_25;
        info
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        supportedVersions()
            .iter()
            .filter_map(|v| serde_json::from_value(serde_json::json!(v)).ok())
            .collect::<Vec<_>>()
            .into()
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let result = self
            .forward(
                ClientRequest::ListToolsRequest(ListToolsRequest {
                    method: Default::default(),
                    params: request,
                    extensions: Default::default(),
                }),
                &context.ct,
                None,
            )
            .await?;
        match result {
            ServerResult::ListToolsResult(list) => Ok(list),
            _ => Err(ErrorData::internal_error("上游返回了非预期的工具列表结果", None)),
        }
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let result = self
            .forward(
                ClientRequest::CallToolRequest(CallToolRequest::new(request)),
                &context.ct,
                Some(callTimeout),
            )
            .await?;
        match result {
            ServerResult::CallToolResult(done) => Ok(CallToolResponse::Complete(done)),
            ServerResult::EmptyResult(_) => {
                Ok(CallToolResponse::Complete(CallToolResult::default()))
            }
            _ => Err(ErrorData::internal_error("上游返回了非预期的工具调用结果", None)),
        }
    }

    async fn list_resources(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        if !self.hasResources {
            return Err(unknownMethod());
        }
        let result = self
            .forward(
                ClientRequest::ListResourcesRequest(ListResourcesRequest {
                    method: Default::default(),
                    params: request,
                    extensions: Default::default(),
                }),
                &context.ct,
                None,
            )
            .await?;
        match result {
            ServerResult::ListResourcesResult(list) => Ok(list),
            _ => Err(ErrorData::internal_error("上游返回了非预期的资源列表结果", None)),
        }
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if !self.hasResources {
            return Err(unknownMethod());
        }
        let result = self
            .forward(
                ClientRequest::ReadResourceRequest(ReadResourceRequest::new(request)),
                &context.ct,
                None,
            )
            .await?;
        match result {
            ServerResult::ReadResourceResult(done) => Ok(ReadResourceResponse::Complete(done)),
            _ => Err(ErrorData::internal_error("上游返回了非预期的资源读取结果", None)),
        }
    }

    async fn list_resource_templates(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        if !self.hasResources {
            return Err(unknownMethod());
        }
        let result = self
            .forward(
                ClientRequest::ListResourceTemplatesRequest(ListResourceTemplatesRequest {
                    method: Default::default(),
                    params: request,
                    extensions: Default::default(),
                }),
                &context.ct,
                None,
            )
            .await?;
        match result {
            ServerResult::ListResourceTemplatesResult(list) => Ok(list),
            _ => Err(ErrorData::internal_error(
                "上游返回了非预期的资源模板列表结果",
                None,
            )),
        }
    }

    async fn discover(
        &self,
        _context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        Err(unknownMethod())
    }

    async fn complete(
        &self,
        _request: CompleteRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CompleteResult, ErrorData> {
        Err(unknownMethod())
    }

    #[allow(deprecated)]
    async fn set_level(
        &self,
        _request: SetLevelRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Err(unknownMethod())
    }

    async fn get_prompt(
        &self,
        _request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        Err(unknownMethod())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Err(unknownMethod())
    }

    #[allow(deprecated)]
    async fn subscribe(
        &self,
        _request: SubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Err(unknownMethod())
    }

    #[allow(deprecated)]
    async fn unsubscribe(
        &self,
        _request: UnsubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Err(unknownMethod())
    }

    async fn on_custom_request(
        &self,
        request: CustomRequest,
        _context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, ErrorData> {
        let method = request.method.as_str();
        let known = matches!(method, "initialize" | "ping" | "tools/list" | "tools/call")
            || (self.hasResources
                && matches!(
                    method,
                    "resources/list" | "resources/read" | "resources/templates/list"
                ));
        Err(if known {
            ErrorData::invalid_params(format!("Invalid params for {}", request.method), None)
        } else {
            unknownMethod()
        })
    }
}

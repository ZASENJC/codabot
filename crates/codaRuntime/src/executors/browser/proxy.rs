//! 受控浏览器本机过滤代理（B-D5）：仅实现 HTTP/1.1 转发与 CONNECT 隧道，不解密 TLS；
//! 每次连接实时解析并直连校验通过的 IP，消除 DNS 重绑定窗口并覆盖 WebSocket 与 Worker。
//! 检测到系统代理或 PAC 时不启用（§8 第 5 项），由调用方保留现行 Fetch + DNS 预检；检测超时或无法确认时同样按已配置处理。
use super::super::internal;
use super::policy::Policy;
use coda_contracts::HostFailure;
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;
use url::Url;

const maxConnections: usize = 256;
const maxHeaderBytes: usize = 64 * 1024;
const headerReadTimeout: Duration = Duration::from_secs(10);
const connectTimeout: Duration = Duration::from_secs(10);
const totalConnectTimeout: Duration = Duration::from_secs(20);

/// 系统代理检测（在阻塞线程池中）的总时限；超时按已配置系统代理处理。
const systemProxyTimeout: Duration = Duration::from_secs(3);
/// 单个外部探测命令（`scutil` / `gsettings`）的时限，短于总时限。
#[cfg(not(windows))]
const probeTimeout: Duration = Duration::from_secs(2);
/// 外部探测命令输出与桌面代理配置文件最多读取的字节数。
#[cfg(not(windows))]
const maxProbeBytes: u64 = 64 * 1024;

pub(super) struct FilterProxy {
    address: SocketAddr,
    cancel: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl FilterProxy {
    /// 检测系统代理或 PAC（§8 第 5 项）：检测到系统代理/PAC 时返回 `Ok(None)`，
    /// 保留现行 Fetch + DNS 预检；否则在 `127.0.0.1:0` 启动本机过滤代理。
    /// 检测超时（如 Windows WPAD 探测过慢）或检测线程异常时无法确认，同样返回 `Ok(None)`：
    /// 宁可少一层出网加固，也不让依赖系统代理上网的用户断网。
    pub async fn startIfDirect(
        policy: Arc<Policy>,
        allowPrivate: Arc<AtomicBool>,
    ) -> Result<Option<Self>, HostFailure> {
        let systemProxy = tokio::time::timeout(
            systemProxyTimeout,
            tokio::task::spawn_blocking(hasSystemProxy),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(true);
        if systemProxy {
            return Ok(None);
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| internal("无法启动本机浏览器过滤代理"))?;
        let address = listener
            .local_addr()
            .map_err(|_| internal("无法读取本机浏览器过滤代理地址"))?;
        let cancel = CancellationToken::new();
        let slots = Arc::new(Semaphore::new(maxConnections));
        let task = tokio::spawn(acceptLoop(
            listener,
            policy,
            allowPrivate,
            slots,
            cancel.clone(),
        ));
        Ok(Some(Self {
            address,
            cancel,
            task: Mutex::new(Some(task)),
        }))
    }

    /// 返回给 Chromium `--proxy-server` 的地址，如 `"http://127.0.0.1:54321"`。
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// 停止监听并取消后台任务（Drop 时同样触发）。
    pub fn shutdown(&self) {
        self.cancel.cancel();
        if let Some(handle) = self
            .task
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            handle.abort();
        }
    }
}

impl Drop for FilterProxy {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn hasSystemProxy() -> bool {
    hasEnvProxy() || hasOsProxy()
}

fn hasEnvProxy() -> bool {
    std::env::vars_os().any(|(key, value)| {
        let Some(name) = key.to_str() else {
            return false;
        };
        let isProxyVar = name.eq_ignore_ascii_case("http_proxy")
            || name.eq_ignore_ascii_case("https_proxy")
            || name.eq_ignore_ascii_case("all_proxy");
        isProxyVar && !value.to_string_lossy().trim().is_empty()
    })
}

#[cfg(windows)]
fn hasOsProxy() -> bool {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        Networking::WinHttp::{
            WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A,
            WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WinHttpDetectAutoProxyConfigUrl,
            WinHttpGetIEProxyConfigForCurrentUser,
        },
    };

    fn wideNotBlank(ptr: *mut u16) -> bool {
        if ptr.is_null() {
            return false;
        }
        let mut len = 0usize;
        unsafe {
            while *ptr.add(len) != 0 {
                len += 1;
            }
            if len == 0 {
                return false;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            String::from_utf16_lossy(slice)
                .chars()
                .any(|ch| !ch.is_whitespace())
        }
    }

    fn freeGlobal(ptr: *mut u16) {
        if !ptr.is_null() {
            unsafe {
                GlobalFree(ptr.cast());
            }
        }
    }

    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG {
        fAutoDetect: 0,
        lpszAutoConfigUrl: std::ptr::null_mut(),
        lpszProxy: std::ptr::null_mut(),
        lpszProxyBypass: std::ptr::null_mut(),
    };
    let ok = unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) };
    let explicit = ok != 0
        && (wideNotBlank(config.lpszAutoConfigUrl) || wideNotBlank(config.lpszProxy));
    let autoDetect = ok != 0 && config.fAutoDetect != 0;
    freeGlobal(config.lpszAutoConfigUrl);
    freeGlobal(config.lpszProxy);
    freeGlobal(config.lpszProxyBypass);
    if explicit {
        return true;
    }
    if !autoDetect {
        return false;
    }
    // Windows 默认开启「自动检测设置」，只有 WPAD 实际发现 PAC 地址时才退回系统代理路径；
    // 探测超出 `systemProxyTimeout` 时由 `startIfDirect` 按已配置处理。
    let mut detectedUrl: *mut u16 = std::ptr::null_mut();
    let found = unsafe {
        WinHttpDetectAutoProxyConfigUrl(
            WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A,
            &mut detectedUrl,
        )
    };
    let hasWpad = found != 0 && wideNotBlank(detectedUrl);
    freeGlobal(detectedUrl);
    hasWpad
}

#[cfg(target_os = "macos")]
fn parseScutilProxy(output: &str) -> bool {
    output.lines().any(|line| {
        let Some((key, value)) = line.split_once(':') else {
            return false;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "HTTPEnable"
            | "HTTPSEnable"
            | "SOCKSEnable"
            | "ProxyAutoConfigEnable"
            | "ProxyAutoDiscoveryEnable" => value == "1",
            _ => false,
        }
    })
}

#[cfg(target_os = "macos")]
fn hasOsProxy() -> bool {
    match runProbe("/usr/sbin/scutil", &["--proxy"]) {
        Probe::Output(output) => parseScutilProxy(&output),
        Probe::TimedOut => true,
        Probe::Unavailable => false,
    }
}

/// Linux 与 Chromium 读取的桌面代理设置对齐：KDE（`kioslaverc`）或 GNOME（`gsettings`）任一配置了代理即视为系统代理。
/// 两者都查、不按当前桌面区分：宁可多退回现行 Fetch + DNS 预检，也不让依赖桌面代理上网的用户断网。
#[cfg(not(any(windows, target_os = "macos")))]
fn hasOsProxy() -> bool {
    hasKdeProxy() || hasGnomeProxy()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn hasGnomeProxy() -> bool {
    match runProbe("gsettings", &["get", "org.gnome.system.proxy", "mode"]) {
        Probe::Output(output) => parseGnomeProxyMode(&output),
        Probe::TimedOut => true,
        Probe::Unavailable => false,
    }
}

/// `gsettings get org.gnome.system.proxy mode` 输出 `'none'` / `'manual'` / `'auto'`（PAC）。
#[cfg(not(any(windows, target_os = "macos")))]
fn parseGnomeProxyMode(output: &str) -> bool {
    matches!(output.trim().trim_matches('\''), "manual" | "auto")
}

#[cfg(not(any(windows, target_os = "macos")))]
fn hasKdeProxy() -> bool {
    use std::{io::Read, path::PathBuf};

    let nonEmpty = |key: &str| std::env::var_os(key).filter(|value| !value.is_empty());
    #[cfg(target_os = "linux")]
    let Some(configDir) = nonEmpty("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| nonEmpty("HOME").map(|home| PathBuf::from(home).join(".config")))
    else {
        return false;
    };
    #[cfg(not(target_os = "linux"))]
    let Some(configDir) = nonEmpty("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| nonEmpty("HOME").map(|home| PathBuf::from(home).join(".config")))
    else {
        return false;
    };
    let Ok(file) = std::fs::File::open(configDir.join("kioslaverc")) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file.take(maxProbeBytes).read_to_end(&mut bytes).is_err() {
        return false;
    }
    parseKioslavercProxy(&String::from_utf8_lossy(&bytes))
}

#[cfg(target_os = "linux")]
fn hasKdeEnvProxy(customVarNames: &[Option<&str>; 4]) -> bool {
    if hasEnvProxy() {
        return true;
    }
    let hasSocksEnv = std::env::vars_os().any(|(key, value)| {
        key.to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("socks_proxy"))
            && !value.to_string_lossy().trim().is_empty()
    });
    if hasSocksEnv {
        return true;
    }
    customVarNames.iter().flatten().any(|varName| {
        !varName.is_empty()
            && !varName.contains(['\0', '='])
            && std::env::var_os(varName)
                .is_some_and(|value| !value.to_string_lossy().trim().is_empty())
    })
}

/// KDE `[Proxy Settings]` 的 `ProxyType`：0 直连，1 手动，2 PAC，3 WPAD，4 读取环境变量。
/// KDE Plasma 6 默认可写 `ProxyType=4`；此时除标准 `http_proxy`/`https_proxy`/`all_proxy`/`socks_proxy`
/// 外，还需按 `kioslaverc` 中 `httpProxy`/`httpsProxy`/`ftpProxy`/`socksProxy` 指定的自定义环境变量名
/// 核查进程环境，仅当实际存在非空代理值时才视为已配置系统代理，避免无代理环境被误关本机 SSRF 过滤代理。
#[cfg(target_os = "linux")]
fn parseKioslavercProxy(text: &str) -> bool {
    let mut inProxySection = false;
    let mut proxyType: Option<Result<u32, ()>> = None;
    let mut customVarNames: [Option<&str>; 4] = [None; 4];

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            inProxySection = line == "[Proxy Settings]";
            continue;
        }
        if !inProxySection {
            continue;
        }
        let Some((rawKey, rawValue)) = line.split_once('=') else {
            continue;
        };
        let key = rawKey.trim();
        let key = key.strip_suffix("[$i]").unwrap_or(key);
        let value = rawValue.trim();
        match key {
            "ProxyType" => {
                proxyType = Some(value.parse::<u32>().map_err(|_| ()));
            }
            "httpProxy" => {
                customVarNames[0] = (!value.is_empty()).then_some(value);
            }
            "httpsProxy" => {
                customVarNames[1] = (!value.is_empty()).then_some(value);
            }
            "ftpProxy" => {
                customVarNames[2] = (!value.is_empty()).then_some(value);
            }
            "socksProxy" => {
                customVarNames[3] = (!value.is_empty()).then_some(value);
            }
            _ => {}
        }
    }

    match proxyType {
        Some(Ok(0)) => false,
        Some(Ok(4)) => hasKdeEnvProxy(&customVarNames),
        Some(Ok(_)) => true,
        Some(Err(())) | None => false,
    }
}

/// KDE `[Proxy Settings]` 的 `ProxyType`：0 直连，1 手动，2 PAC，3 WPAD，4 读取环境变量（变量名可自定义）；非 0 即视为已配置。
#[cfg(all(not(target_os = "linux"), not(any(windows, target_os = "macos"))))]
fn parseKioslavercProxy(text: &str) -> bool {
    let mut inProxySection = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inProxySection = line == "[Proxy Settings]";
            continue;
        }
        if !inProxySection {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "ProxyType"
        {
            return value.trim().parse::<u32>().is_ok_and(|kind| kind != 0);
        }
    }
    false
}

#[cfg(not(windows))]
enum Probe {
    /// 命令成功退出时的标准输出。
    Output(String),
    /// 超出 `probeTimeout` 仍未结束：无法确认，按已配置系统代理处理。
    TimedOut,
    /// 命令不存在、启动失败或非零退出：按该途径未配置代理处理。
    Unavailable,
}

/// 在阻塞线程中运行外部探测命令，限时 `probeTimeout`，超时即结束子进程；输出最多读 `maxProbeBytes`。
#[cfg(not(windows))]
fn runProbe(program: &str, args: &[&str]) -> Probe {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };

    let mut command = Command::new(program);
    #[cfg(target_os = "linux")]
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut command);
    let Ok(mut child) = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Probe::Unavailable;
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Probe::Unavailable;
    };
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(maxProbeBytes).read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + probeTimeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let Ok(bytes) = reader.join() else {
                    return Probe::Unavailable;
                };
                return if status.success() {
                    Probe::Output(String::from_utf8_lossy(&bytes).into_owned())
                } else {
                    Probe::Unavailable
                };
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(15));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Probe::TimedOut;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Probe::Unavailable;
            }
        }
    }
}

async fn acceptLoop(
    listener: TcpListener,
    policy: Arc<Policy>,
    allowPrivate: Arc<AtomicBool>,
    slots: Arc<Semaphore>,
    cancel: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = tokio::time::sleep(Duration::from_millis(50)) => continue,
                    }
                };
                let Ok(permit) = slots.clone().try_acquire_owned() else {
                    drop(stream);
                    continue;
                };
                let _ = stream.set_nodelay(true);
                let policy = policy.clone();
                let allowPrivate = allowPrivate.clone();
                let connCancel = cancel.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    tokio::select! {
                        _ = connCancel.cancelled() => {}
                        _ = handleConnection(stream, policy, allowPrivate) => {}
                    }
                });
            }
        }
    }
}

enum ReadHeadError {
    Closed,
    Timeout,
    TooLarge,
    Malformed,
}

enum ParseHeadError {
    BadRequest,
    UnsupportedVersion,
}

struct ParsedHead {
    method: String,
    target: String,
    version: String,
    headers: Vec<(String, Vec<u8>)>,
}

struct HttpTarget {
    host: String,
    port: u16,
    relativePath: String,
}

async fn handleConnection(
    mut client: TcpStream,
    policy: Arc<Policy>,
    allowPrivate: Arc<AtomicBool>,
) {
    let (headBytes, extra) = match readRequestHead(&mut client).await {
        Ok(parts) => parts,
        Err(ReadHeadError::Closed) => return,
        Err(ReadHeadError::Timeout) => {
            writeStatus(&mut client, "408 Request Timeout").await;
            return;
        }
        Err(ReadHeadError::TooLarge) => {
            writeStatus(&mut client, "431 Request Header Fields Too Large").await;
            return;
        }
        Err(ReadHeadError::Malformed) => {
            writeStatus(&mut client, "400 Bad Request").await;
            return;
        }
    };
    let head = match parseRequestHead(&headBytes) {
        Ok(head) => head,
        Err(ParseHeadError::BadRequest) => {
            writeStatus(&mut client, "400 Bad Request").await;
            return;
        }
        Err(ParseHeadError::UnsupportedVersion) => {
            writeStatus(&mut client, "505 HTTP Version Not Supported").await;
            return;
        }
    };
    let allow = allowPrivate.load(Ordering::Relaxed);
    if head.method == "CONNECT" {
        handleConnect(client, &head, &extra, &policy, allow).await;
    } else {
        handleHttp(client, &head, &extra, &policy, allow).await;
    }
}

async fn handleConnect(
    mut client: TcpStream,
    head: &ParsedHead,
    extra: &[u8],
    policy: &Policy,
    allowPrivate: bool,
) {
    let Some((host, port)) = parseConnectTarget(&head.target) else {
        writeStatus(&mut client, "400 Bad Request").await;
        return;
    };
    let addresses = match policy.resolveAllowed(&host, port, allowPrivate).await {
        Ok(addresses) => addresses,
        Err(err) => {
            writeStatus(&mut client, statusForFailure(&err)).await;
            return;
        }
    };
    let Ok(mut upstream) = connectAllowed(&addresses).await else {
        writeStatus(&mut client, "502 Bad Gateway").await;
        return;
    };
    if client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .is_err()
        || client.flush().await.is_err()
    {
        return;
    }
    if !extra.is_empty()
        && (upstream.write_all(extra).await.is_err() || upstream.flush().await.is_err())
    {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
}

async fn handleHttp(
    mut client: TcpStream,
    head: &ParsedHead,
    extra: &[u8],
    policy: &Policy,
    allowPrivate: bool,
) {
    let hostHeaders: Vec<&[u8]> = head
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, value)| value.as_slice())
        .collect();
    if hostHeaders.len() > 1 {
        writeStatus(&mut client, "400 Bad Request").await;
        return;
    }
    let hasTransferEncoding = head
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("transfer-encoding"));
    let hasContentLength = head
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    if hasTransferEncoding && hasContentLength {
        writeStatus(&mut client, "400 Bad Request").await;
        return;
    }
    let target = match parseHttpTarget(&head.method, &head.target, hostHeaders.first().copied()) {
        Ok(target) => target,
        Err(status) => {
            writeStatus(&mut client, status).await;
            return;
        }
    };
    let addresses = match policy
        .resolveAllowed(&target.host, target.port, allowPrivate)
        .await
    {
        Ok(addresses) => addresses,
        Err(err) => {
            writeStatus(&mut client, statusForFailure(&err)).await;
            return;
        }
    };
    let Ok(mut upstream) = connectAllowed(&addresses).await else {
        writeStatus(&mut client, "502 Bad Gateway").await;
        return;
    };
    let requestBytes = buildUpstreamRequest(head, &target);
    if upstream.write_all(&requestBytes).await.is_err() {
        return;
    }
    if !extra.is_empty() && upstream.write_all(extra).await.is_err() {
        return;
    }
    if upstream.flush().await.is_err() {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
}

fn buildUpstreamRequest(head: &ParsedHead, target: &HttpTarget) -> Vec<u8> {
    let isUpgrade = head
        .headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("upgrade") && !value.is_empty());

    let mut out = Vec::with_capacity(1024);
    out.extend_from_slice(head.method.as_bytes());
    out.push(b' ');
    out.extend_from_slice(target.relativePath.as_bytes());
    out.push(b' ');
    out.extend_from_slice(head.version.as_bytes());
    out.extend_from_slice(b"\r\nHost: ");
    out.extend_from_slice(formatHostHeader(&target.host, target.port).as_bytes());
    out.extend_from_slice(b"\r\n");

    let mut hasUpgradeConnection = false;
    for (name, value) in &head.headers {
        if name.eq_ignore_ascii_case("host")
            || name.eq_ignore_ascii_case("proxy-connection")
            || name.eq_ignore_ascii_case("proxy-authorization")
            || name.eq_ignore_ascii_case("proxy-authenticate")
            || name.eq_ignore_ascii_case("keep-alive")
        {
            continue;
        }
        if name.eq_ignore_ascii_case("connection") {
            if !isUpgrade {
                continue;
            }
            if std::str::from_utf8(value).is_ok_and(|text| {
                text.split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
            }) {
                hasUpgradeConnection = true;
            }
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(b": ");
            out.extend_from_slice(value);
            out.extend_from_slice(b"\r\n");
            continue;
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    }
    if isUpgrade {
        if !hasUpgradeConnection {
            out.extend_from_slice(b"Connection: Upgrade\r\n");
        }
    } else {
        out.extend_from_slice(b"Connection: close\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

async fn connectAllowed(addresses: &[SocketAddr]) -> io::Result<TcpStream> {
    let deadline = Instant::now() + totalConnectTimeout;
    let mut lastError = None;
    for (index, addr) in addresses.iter().enumerate() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if index > 0 && remaining.is_zero() {
            break;
        }
        let attemptTimeout = if index == 0 {
            connectTimeout
        } else {
            connectTimeout.min(remaining)
        };
        match tokio::time::timeout(attemptTimeout, TcpStream::connect(*addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(err)) => lastError = Some(err),
            Err(_) => {
                lastError = Some(io::Error::new(io::ErrorKind::TimedOut, "upstream connect timeout"));
            }
        }
    }
    Err(lastError.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "no address")))
}

async fn readRequestHead(stream: &mut TcpStream) -> Result<(Vec<u8>, Vec<u8>), ReadHeadError> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    tokio::time::timeout(headerReadTimeout, async {
        loop {
            let n = stream
                .read(&mut chunk)
                .await
                .map_err(|_| ReadHeadError::Closed)?;
            if n == 0 {
                return Err(if buf.is_empty() {
                    ReadHeadError::Closed
                } else {
                    ReadHeadError::Malformed
                });
            }
            let searchFrom = buf.len().saturating_sub(3);
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = findHeaderEnd(&buf[searchFrom..]) {
                let end = searchFrom + pos;
                if end + 4 > maxHeaderBytes {
                    return Err(ReadHeadError::TooLarge);
                }
                let extra = buf.split_off(end + 4);
                buf.truncate(end);
                return Ok((buf, extra));
            }
            if buf.len() >= maxHeaderBytes {
                return Err(ReadHeadError::TooLarge);
            }
        }
    })
    .await
    .map_err(|_| ReadHeadError::Timeout)?
}

fn findHeaderEnd(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|window| window == b"\r\n\r\n")
}

fn splitCrlf(mut bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    while let Some(pos) = bytes.windows(2).position(|window| window == b"\r\n") {
        lines.push(&bytes[..pos]);
        bytes = &bytes[pos + 2..];
    }
    lines.push(bytes);
    lines
}

fn trimHttpOws(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first == b' ' || first == b'\t' {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if last == b' ' || last == b'\t' {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn isHttpToken(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

fn parseRequestHead(head: &[u8]) -> Result<ParsedHead, ParseHeadError> {
    let lines = splitCrlf(head);
    let requestLineBytes = *lines.first().ok_or(ParseHeadError::BadRequest)?;
    if requestLineBytes
        .iter()
        .any(|&b| b == 0 || b == b'\r' || b == b'\n')
    {
        return Err(ParseHeadError::BadRequest);
    }
    let requestLine =
        std::str::from_utf8(requestLineBytes).map_err(|_| ParseHeadError::BadRequest)?;
    let mut parts = requestLine.split(' ');
    let method = parts.next().ok_or(ParseHeadError::BadRequest)?;
    let target = parts.next().ok_or(ParseHeadError::BadRequest)?;
    let version = parts.next().ok_or(ParseHeadError::BadRequest)?;
    if parts.next().is_some()
        || method.is_empty()
        || !method.bytes().all(isHttpToken)
        || target.is_empty()
        || target.bytes().any(|b| b.is_ascii_control() || b == b' ')
    {
        return Err(ParseHeadError::BadRequest);
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ParseHeadError::UnsupportedVersion);
    }
    let mut headers = Vec::with_capacity(lines.len().saturating_sub(1));
    for &line in &lines[1..] {
        if line.iter().any(|&b| b == b'\r' || b == b'\n') {
            return Err(ParseHeadError::BadRequest);
        }
        let colon = line
            .iter()
            .position(|&b| b == b':')
            .ok_or(ParseHeadError::BadRequest)?;
        let nameBytes = &line[..colon];
        let valueBytes = trimHttpOws(&line[colon + 1..]);
        if nameBytes.is_empty() || !nameBytes.iter().all(|&b| isHttpToken(b)) {
            return Err(ParseHeadError::BadRequest);
        }
        if valueBytes
            .iter()
            .any(|&b| (b < 0x20 && b != b'\t') || b == 0x7f)
        {
            return Err(ParseHeadError::BadRequest);
        }
        let name = std::str::from_utf8(nameBytes)
            .map_err(|_| ParseHeadError::BadRequest)?
            .to_owned();
        headers.push((name, valueBytes.to_vec()));
    }
    Ok(ParsedHead {
        method: method.to_owned(),
        target: target.to_owned(),
        version: version.to_owned(),
        headers,
    })
}

fn parseConnectTarget(target: &str) -> Option<(String, u16)> {
    if target.is_empty()
        || target.contains(['/', '\\', '@', '?', '#', ' ', '\t'])
        || target.bytes().any(|b| b.is_ascii_control())
    {
        return None;
    }
    let (host, portStr) = if let Some(rest) = target.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        let portStr = after.strip_prefix(':')?;
        if inside.is_empty() || inside.contains(['[', ']']) {
            return None;
        }
        (format!("[{inside}]"), portStr)
    } else {
        let (host, portStr) = target.rsplit_once(':')?;
        if host.is_empty() || host.contains(':') {
            return None;
        }
        (host.to_owned(), portStr)
    };
    if portStr.is_empty() || !portStr.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port = portStr.parse::<u16>().ok()?;
    Some((host, port))
}

fn parseHostHeader(value: &str) -> Option<(String, u16)> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.contains(['/', '\\', '@', '?', '#', ' ', '\t'])
        || trimmed.bytes().any(|b| b.is_ascii_control())
    {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        if inside.is_empty() || inside.contains(['[', ']']) {
            return None;
        }
        let host = format!("[{inside}]");
        if after.is_empty() {
            return Some((host, 80));
        }
        let portStr = after.strip_prefix(':')?;
        if portStr.is_empty() || !portStr.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = portStr.parse::<u16>().ok()?;
        return Some((host, port));
    }
    if let Some((host, portStr)) = trimmed.rsplit_once(':') {
        if host.is_empty() || host.contains(':') {
            return None;
        }
        if portStr.is_empty() || !portStr.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = portStr.parse::<u16>().ok()?;
        return Some((host.to_owned(), port));
    }
    Some((trimmed.to_owned(), 80))
}

fn parseHttpTarget(
    method: &str,
    target: &str,
    hostHeader: Option<&[u8]>,
) -> Result<HttpTarget, &'static str> {
    if target.starts_with('/') || (method == "OPTIONS" && target == "*") {
        let rawHost = hostHeader
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .ok_or("400 Bad Request")?;
        let (host, port) = parseHostHeader(rawHost).ok_or("400 Bad Request")?;
        return Ok(HttpTarget {
            host,
            port,
            relativePath: target.to_owned(),
        });
    }
    let url = Url::parse(target).map_err(|_| "400 Bad Request")?;
    if url.scheme() != "http" {
        return Err("400 Bad Request");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("403 Forbidden");
    }
    if let Some(rawHost) = hostHeader {
        let text = std::str::from_utf8(rawHost).map_err(|_| "400 Bad Request")?;
        if parseHostHeader(text).is_none() {
            return Err("400 Bad Request");
        }
    }
    let host = url.host_str().ok_or("400 Bad Request")?.to_owned();
    let port = url.port_or_known_default().unwrap_or(80);
    let relativePath = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    Ok(HttpTarget {
        host,
        port,
        relativePath,
    })
}

fn formatHostHeader(host: &str, port: u16) -> String {
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let authority = if bare.contains(':') {
        format!("[{bare}]")
    } else {
        bare.to_owned()
    };
    if port == 80 {
        authority
    } else {
        format!("{authority}:{port}")
    }
}

fn statusForFailure(err: &HostFailure) -> &'static str {
    match err.status {
        400 => "400 Bad Request",
        403 => "403 Forbidden",
        _ => "502 Bad Gateway",
    }
}

async fn writeStatus(stream: &mut TcpStream, status: &str) {
    let response =
        format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

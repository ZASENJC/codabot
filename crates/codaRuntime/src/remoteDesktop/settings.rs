//! 宿主机远程控制设置的持久化管理（`<dataDir>/remoteDesktop/settings.json`）。
//!
//! 仅保存非机密偏好配置（总开关、公共 STUN 开关、选路策略、设备信任天数），
//! 不保存任何私钥、PIN 派生值或 TURN 共享密钥。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::remoteDesktop::{
    IceServerConfig, RoutePolicy, SelfHostedServer,
    security::{defaultTrustDays, maxTrustDays},
};
use base64::{Engine, engine::general_purpose::STANDARD as base64Std};
use parking_lot::Mutex;
use ring::hmac;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

/// 默认内置的可关闭公共 STUN 地址（§11 A4）；仅在 `publicStunEnabled == true` 时下发。
pub const defaultPublicStunUrl: &str = "stun:stun.cloudflare.com:3478";
pub const defaultTurnPort: u16 = 3478;
pub const defaultTurnTlsPort: u16 = 5349;
pub const turnBootstrapCredentialTtlSecs: u64 = 180;
pub const turnCredentialTtlSecs: u64 = 12 * 3_600;
pub const turnCredentialRefreshLeadSecs: u64 = 600;
pub const turnTestCredentialTtlSecs: u64 = 300;
pub const maxRelayAcquiresPerSession: u32 = 3;

fn defaultPublicStunEnabled() -> bool {
    true
}

fn defaultTurnTcpEnabled() -> bool {
    true
}

fn defaultTrustDaysValue() -> u32 {
    defaultTrustDays
}

/// 持久化的自建 TURN 服务器非机密配置（保存在 `settings.json`，共享密钥只存系统钥匙串）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredSelfHostedServer {
    pub host: String,
    #[serde(default = "defaultTurnPortValue")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tlsHost: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tlsPort: Option<u16>,
    #[serde(default = "defaultTurnTcpEnabled")]
    pub tcpEnabled: bool,
    #[serde(default)]
    pub updatedAt: u64,
}

fn defaultTurnPortValue() -> u16 {
    defaultTurnPort
}

impl StoredSelfHostedServer {
    /// 生成下发给查看端的中转 `turn:` / `turns:` 地址列表（不含 STUN）。
    pub fn buildTurnUrls(&self) -> Vec<String> {
        let mut urls = vec![formatTurnUrl("turn", &self.host, self.port, Some("udp"))];
        if self.tcpEnabled {
            urls.push(formatTurnUrl("turn", &self.host, self.port, Some("tcp")));
        }
        if let Some(tlsPort) = self.tlsPort {
            let tlsHost = self.tlsHost.as_deref().unwrap_or(&self.host);
            urls.push(formatTurnUrl("turns", tlsHost, tlsPort, Some("tcp")));
        }
        urls
    }

    /// 生成供展示的完整 ICE URL 列表（`stun:` + `turn:`/`turns:`）。
    pub fn buildUrls(&self) -> Vec<String> {
        let mut urls = self.buildStunUrls();
        urls.extend(self.buildTurnUrls());
        urls
    }

    /// 生成 `stun:` 地址列表。
    pub fn buildStunUrls(&self) -> Vec<String> {
        vec![formatTurnUrl("stun", &self.host, self.port, None)]
    }

    /// 返回宿主机工作进程用于打洞反射探测的 `host:port`。
    pub fn workerStunEndpoint(&self) -> String {
        formatHostPort(&self.host, self.port)
    }

    /// 转换为设置接口与前端使用的公开视图。
    pub fn toPublicView(&self, hasSecret: bool) -> SelfHostedServer {
        SelfHostedServer {
            configured: true,
            host: Some(self.host.clone()),
            port: Some(self.port),
            tlsHost: self.tlsHost.clone(),
            tlsPort: self.tlsPort,
            tcpEnabled: self.tcpEnabled,
            urls: self.buildUrls(),
            hasSecret,
            updatedAt: Some(self.updatedAt),
        }
    }
}

/// 手动保存自建 TURN 服务器配置时的输入结构。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualTurnConfigInput {
    pub host: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub tlsHost: Option<String>,
    #[serde(default)]
    pub tlsPort: Option<u16>,
    #[serde(default)]
    pub tcpEnabled: Option<bool>,
    #[serde(default)]
    pub secret: Option<Zeroizing<String>>,
}

/// 按 RFC / coturn `use-auth-secret` 规则签发的短期 TURN 凭据。
#[derive(Clone, Debug)]
pub struct TurnCredential {
    pub username: String,
    pub credential: Zeroizing<String>,
    pub expiresAt: u64,
}

/// 宿主机远程控制持久化配置。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDesktopSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub allowVirtualDisplay: bool,
    #[serde(default = "defaultPublicStunEnabled")]
    pub publicStunEnabled: bool,
    #[serde(default)]
    pub routePolicy: RoutePolicy,
    #[serde(default = "defaultTrustDaysValue")]
    pub trustDays: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selfHostedServer: Option<StoredSelfHostedServer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixedUdpPort: Option<u16>,
}

impl Default for RemoteDesktopSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            allowVirtualDisplay: false,
            publicStunEnabled: true,
            routePolicy: RoutePolicy::Auto,
            trustDays: defaultTrustDays,
            selfHostedServer: None,
            fixedUdpPort: None,
        }
    }
}

/// 远程控制设置的部分更新补丁。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDesktopSettingsPatch {
    pub enabled: Option<bool>,
    pub allowVirtualDisplay: Option<bool>,
    pub publicStunEnabled: Option<bool>,
    pub routePolicy: Option<RoutePolicy>,
    pub trustDays: Option<u32>,
    /// 传入 `1024..=65535` 固定宿主机本地 UDP 端口；传 `0` 清除固定设置。
    pub fixedUdpPort: Option<u16>,
    #[serde(default)]
    pub clearFixedUdpPort: Option<bool>,
}

/// 签发一次会话用的 coturn 短期 HMAC-SHA1 凭据（§4.4.3）：
/// - `username` 为 `<过期 Unix 秒>:<32位随机十六进制标签>`，不含账号或设备信息；
/// - `secret` 按原始 ASCII 字节传入（与 coturn `static-auth-secret` 一致）。
pub fn issueTurnCredential(
    secret: &str,
    randomHexTag: &str,
    nowSecs: u64,
    ttlSecs: u64,
) -> TurnCredential {
    let cleanTag: String = randomHexTag
        .chars()
        .filter(|c| c.is_ascii_hexdigit() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    let expiresAt = nowSecs.saturating_add(ttlSecs.max(60));
    let tagPart = if cleanTag.is_empty() { "session" } else { &cleanTag };
    let username = format!("{expiresAt}:{tagPart}");
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.as_bytes());
    let sig = hmac::sign(&key, username.as_bytes());
    let credential = Zeroizing::new(base64Std.encode(sig.as_ref()));
    TurnCredential {
        username,
        credential,
        expiresAt,
    }
}

/// 解析一键部署脚本生成的连接串（§4.4.2）：
/// `coda-turn://<共享密钥>@<主机>[:<端口>][?tls=<TLS 主机>:<TLS 端口>][&tcp=0]`
///
/// 共享密钥仅接受 32–128 位小写十六进制字符 `[0-9a-f]{32,128}`。
pub fn parseTurnConnectionString(
    raw: &str,
) -> Result<(StoredSelfHostedServer, Zeroizing<String>), String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("coda-turn://")
        .ok_or_else(|| "连接串必须以 coda-turn://<密钥>@<主机> 开头".to_owned())?;
    let (authority, queryOpt) = match rest.split_once('?') {
        Some((auth, q)) => (auth, Some(q)),
        None => (rest, None),
    };
    let (rawSecret, hostPortRaw) = authority
        .split_once('@')
        .ok_or_else(|| "连接串格式无效：缺少 `<密钥>@<主机>` 分隔符".to_owned())?;
    let secret = validateConnectionStringSecret(rawSecret)?;
    let (host, port) = parseHostAndOptionalPort(hostPortRaw, defaultTurnPort, "TURN 端口")?;

    let mut tlsHost: Option<String> = None;
    let mut tlsPort: Option<u16> = None;
    let mut tcpEnabled = true;

    if let Some(query) = queryOpt {
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (rawKey, rawVal) = pair
                .split_once('=')
                .ok_or_else(|| "连接串查询参数格式无效".to_owned())?;
            let key = percentDecode(rawKey)?;
            let val = percentDecode(rawVal)?;
            match key.as_str() {
                "tls" => {
                    if !val.trim().is_empty() {
                        let (parsedTlsHost, parsedTlsPort) =
                            parseHostAndOptionalPort(&val, defaultTurnTlsPort, "TLS 端口")?;
                        tlsHost = Some(parsedTlsHost);
                        tlsPort = Some(parsedTlsPort);
                    }
                }
                "tcp" => tcpEnabled = parseBoolParam(&val)?,
                _ => {}
            }
        }
    }

    Ok((
        StoredSelfHostedServer {
            host,
            port,
            tlsHost,
            tlsPort,
            tcpEnabled,
            updatedAt: nowUnixSecs(),
        },
        secret,
    ))
}

/// 校验并整理手动填写的自建 TURN 服务器表单；`secret` 为空时要求系统钥匙串中已存有旧密钥。
pub fn parseManualTurnConfig(
    input: ManualTurnConfigInput,
    hasExistingSecret: bool,
) -> Result<(StoredSelfHostedServer, Option<Zeroizing<String>>), String> {
    let host = normalizeHost(&input.host)?;
    let port = match input.port {
        Some(0) => return Err("TURN 端口须为 1–65535".to_owned()),
        Some(p) => p,
        None => defaultTurnPort,
    };
    let tlsHost = match input.tlsHost.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => Some(normalizeHost(s)?),
        _ => None,
    };
    let mut tlsPort = match input.tlsPort {
        Some(0) => return Err("TLS 端口须为 1–65535".to_owned()),
        other => other,
    };
    if tlsHost.is_some() && tlsPort.is_none() {
        tlsPort = Some(defaultTurnTlsPort);
    }
    let nextSecret = match input.secret {
        Some(s) if !s.trim().is_empty() => Some(validateManualTurnSecret(&s)?),
        _ => {
            if !hasExistingSecret {
                return Err("首次配置自建 TURN 服务器必须填写共享密钥".to_owned());
            }
            None
        }
    };
    Ok((
        StoredSelfHostedServer {
            host,
            port,
            tlsHost,
            tlsPort,
            tcpEnabled: input.tcpEnabled.unwrap_or(true),
            updatedAt: nowUnixSecs(),
        },
        nextSecret,
    ))
}

/// 构建建连初期（`GET /status` 与 `POST /sessions`）下发的 ICE 清单（§3.2、§4.4.3）：
/// 一律只含 STUN 地址，绝不在确认前签发 TURN 凭据；`RelayOnly` 时返回空列表。
pub fn buildInitialStunIceServers(settings: &RemoteDesktopSettings) -> Vec<IceServerConfig> {
    if settings.routePolicy == RoutePolicy::RelayOnly {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(srv) = &settings.selfHostedServer {
        out.push(IceServerConfig {
            urls: srv.buildStunUrls(),
            username: None,
            credential: None,
        });
    }
    if settings.publicStunEnabled {
        out.push(IceServerConfig {
            urls: vec![defaultPublicStunUrl.to_owned()],
            username: None,
            credential: None,
        });
    }
    out
}

/// 构建确认后按需申请中转（`POST /sessions/{id}/relay` 与到期前续签）返回的自建 TURN ICE 条目。
pub fn buildSessionTurnIceServers(
    settings: &RemoteDesktopSettings,
    turnCred: &TurnCredential,
) -> Vec<IceServerConfig> {
    let Some(srv) = &settings.selfHostedServer else {
        return Vec::new();
    };
    vec![IceServerConfig {
        urls: srv.buildTurnUrls(),
        username: Some(turnCred.username.clone()),
        credential: Some((*turnCred.credential).clone()),
    }]
}

/// 返回宿主机媒体工作进程在建连阶段需要查询的 STUN `host:port` 列表。
///
/// 即便在 `RelayOnly` 策略下，查看端通过 TURN 中转发包前也需要知晓宿主机反射候选，
/// 因此只要配置了自建 TURN，工作进程仍会向自建 TURN 端口发起轻量 STUN 绑定探测；
/// 同时在 `RelayOnly` 下会刻意跳过公共 STUN，避免暴露公网地址给第三方服务器。
pub fn collectWorkerStunServers(settings: &RemoteDesktopSettings) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(srv) = &settings.selfHostedServer {
        out.push(srv.workerStunEndpoint());
    }
    if settings.routePolicy != RoutePolicy::RelayOnly && settings.publicStunEnabled {
        let publicHostPort = defaultPublicStunUrl.trim_start_matches("stun:").to_owned();
        if !out.contains(&publicHostPort) {
            out.push(publicHostPort);
        }
    }
    out
}

fn parseHostAndOptionalPort(
    raw: &str,
    defaultPort: u16,
    portLabel: &str,
) -> Result<(String, u16), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("自建服务器地址不能为空".to_owned());
    }
    if let Some(afterOpen) = trimmed.strip_prefix('[') {
        let (addrPart, rest) = afterOpen
            .split_once(']')
            .ok_or_else(|| "IPv6 地址缺少右括号 `]`".to_owned())?;
        let host = normalizeHost(addrPart)?;
        let port = if rest.is_empty() {
            defaultPort
        } else if let Some(portStr) = rest.strip_prefix(':') {
            parsePort(portStr, portLabel)?
        } else {
            return Err("自建服务器端口格式无效".to_owned());
        };
        return Ok((host, port));
    }
    if trimmed.matches(':').count() > 1 {
        let host = normalizeHost(trimmed)?;
        return Ok((host, defaultPort));
    }
    if let Some((hostPart, portPart)) = trimmed.split_once(':') {
        let host = normalizeHost(hostPart)?;
        let port = if portPart.trim().is_empty() {
            defaultPort
        } else {
            parsePort(portPart, portLabel)?
        };
        return Ok((host, port));
    }
    let host = normalizeHost(trimmed)?;
    Ok((host, defaultPort))
}

fn validateConnectionStringSecret(raw: &str) -> Result<Zeroizing<String>, String> {
    let trimmed = raw.trim();
    if !(32..=128).contains(&trimmed.len())
        || !trimmed
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err("连接串中的共享密钥须为 32–128 位小写十六进制字符".to_owned());
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

fn validateManualTurnSecret(raw: &str) -> Result<Zeroizing<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return Err("TURN 共享密钥长度须为 1–256 字符".to_owned());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("TURN 共享密钥不能包含控制字符".to_owned());
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

fn formatHostPort(host: &str, port: u16) -> String {
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn formatTurnUrl(scheme: &str, host: &str, port: u16, transport: Option<&str>) -> String {
    let hostPort = formatHostPort(host, port);
    match transport {
        Some(tr) => format!("{scheme}:{hostPort}?transport={tr}"),
        None => format!("{scheme}:{hostPort}"),
    }
}

fn normalizeHost(raw: &str) -> Result<String, String> {
    let mut s = raw.trim();
    if s.starts_with('[') && s.ends_with(']') && s.len() > 2 {
        s = &s[1..s.len() - 1];
    }
    if s.is_empty() || s.len() > 253 {
        return Err("自建服务器域名或 IP 长度无效".to_owned());
    }
    if s.chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '?' | '#' | '@' | '\\'))
    {
        return Err("自建服务器地址包含非法字符".to_owned());
    }
    if let Ok(ip) = s.parse::<IpAddr>() {
        if ip.is_unspecified() || ip.is_loopback() {
            return Err("自建服务器地址不能为未指定或本机回环地址".to_owned());
        }
        return Ok(ip.to_string());
    }
    if s.contains(':') || s.eq_ignore_ascii_case("localhost") {
        return Err("自建服务器域名格式无效（请勿在主机字段中附带端口，或填写 localhost）".to_owned());
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with('.')
        || lower.ends_with('.')
        || lower.starts_with('-')
        || lower.ends_with('-')
        || !lower
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err("自建服务器域名格式无效".to_owned());
    }
    Ok(lower)
}

fn parsePort(raw: &str, label: &str) -> Result<u16, String> {
    let port: u16 = raw
        .trim()
        .parse()
        .map_err(|_| format!("{label}须为 1–65535 的整数"))?;
    if port == 0 {
        return Err(format!("{label}须为 1–65535 的整数"));
    }
    Ok(port)
}

fn parseBoolParam(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Ok(true),
        "0" | "false" | "no" => Ok(false),
        _ => Err("连接串中的布尔参数格式无效".to_owned()),
    }
}

fn percentDecode(raw: &str) -> Result<String, String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err("连接串包含不完整的百分号编码".to_owned());
            }
            let hi = (bytes[i + 1] as char)
                .to_digit(16)
                .ok_or_else(|| "连接串包含无效的百分号编码".to_owned())?;
            let lo = (bytes[i + 2] as char)
                .to_digit(16)
                .ok_or_else(|| "连接串包含无效的百分号编码".to_owned())?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "连接串包含非 UTF-8 字符".to_owned())
}

fn nowUnixSecs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 线程安全的宿主机远程控制配置句柄。
pub struct SettingsHandle {
    path: PathBuf,
    current: Mutex<RemoteDesktopSettings>,
}

impl SettingsHandle {
    pub fn new(dataDir: PathBuf) -> Self {
        let path = dataDir.join("remoteDesktop").join("settings.json");
        let loaded = loadSettings(&path).unwrap_or_default();
        Self {
            path,
            current: Mutex::new(loaded),
        }
    }

    pub fn get(&self) -> RemoteDesktopSettings {
        self.current.lock().clone()
    }

    pub fn update(
        &self,
        patch: RemoteDesktopSettingsPatch,
    ) -> Result<RemoteDesktopSettings, String> {
        if let Some(days) = patch.trustDays
            && !(1..=maxTrustDays).contains(&days)
        {
            return Err(format!("设备信任有效期须为 1 至 {maxTrustDays} 天"));
        }
        if let Some(port) = patch.fixedUdpPort
            && port != 0
            && port < 1024
        {
            return Err("固定 UDP 端口须为 1024–65535，传 0 表示自动分配".to_owned());
        }

        let mut guard = self.current.lock();
        let mut next = guard.clone();
        if let Some(enabled) = patch.enabled {
            next.enabled = enabled;
        }
        if let Some(allow) = patch.allowVirtualDisplay {
            next.allowVirtualDisplay = allow && cfg!(target_os = "macos");
        }
        if let Some(publicStunEnabled) = patch.publicStunEnabled {
            next.publicStunEnabled = publicStunEnabled;
        }
        if let Some(routePolicy) = patch.routePolicy {
            next.routePolicy = routePolicy;
        }
        if let Some(trustDays) = patch.trustDays {
            next.trustDays = trustDays;
        }
        if patch.clearFixedUdpPort == Some(true) || patch.fixedUdpPort == Some(0) {
            next.fixedUdpPort = None;
        } else if let Some(port) = patch.fixedUdpPort {
            next.fixedUdpPort = Some(port);
        }

        let payload = serde_json::to_vec_pretty(&next)
            .map_err(|_| "序列化远程控制设置失败".to_owned())?;
        writeAtomicPrivate(&self.path, &payload)?;
        *guard = next.clone();
        Ok(next)
    }

    pub fn setSelfHostedServer(
        &self,
        server: Option<StoredSelfHostedServer>,
    ) -> Result<RemoteDesktopSettings, String> {
        let mut guard = self.current.lock();
        let mut next = guard.clone();
        next.selfHostedServer = server;
        let payload = serde_json::to_vec_pretty(&next)
            .map_err(|_| "序列化远程控制设置失败".to_owned())?;
        writeAtomicPrivate(&self.path, &payload)?;
        *guard = next.clone();
        Ok(next)
    }
}

fn loadSettings(path: &Path) -> Option<RemoteDesktopSettings> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let raw = fs::read(path).ok()?;
    if raw.iter().all(u8::is_ascii_whitespace) {
        return Some(RemoteDesktopSettings::default());
    }
    let mut parsed = serde_json::from_slice::<RemoteDesktopSettings>(&raw).ok()?;
    parsed.trustDays = parsed.trustDays.clamp(1, maxTrustDays);
    if parsed.fixedUdpPort.is_some_and(|p| p < 1024) {
        parsed.fixedUdpPort = None;
    }
    if parsed
        .selfHostedServer
        .as_ref()
        .is_some_and(|srv| srv.host.trim().is_empty() || srv.port == 0)
    {
        parsed.selfHostedServer = None;
    }
    Some(parsed)
}

fn ensureSafeDir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir).map_err(|_| "创建远程控制配置目录失败".to_owned())?;
    }
    let meta = fs::symlink_metadata(dir).map_err(|_| "读取远程控制配置目录状态失败".to_owned())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("远程控制配置目录不安全".to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn writeAtomicPrivate(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "远程控制配置文件路径无效".to_owned())?;
    ensureSafeDir(dir)?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err("远程控制配置文件不安全".to_owned());
    }
    let mut temp =
        NamedTempFile::new_in(dir).map_err(|_| "创建远程控制临时配置文件失败".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = temp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    temp.write_all(bytes)
        .map_err(|_| "写入远程控制配置文件失败".to_owned())?;
    temp.as_file()
        .sync_all()
        .map_err(|_| "刷盘远程控制配置文件失败".to_owned())?;
    temp.persist(path)
        .map_err(|_| "原子替换远程控制配置文件失败".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

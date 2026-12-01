//! Shared typed contract and validation rules for the Tauri mobile plugin.
#![allow(non_snake_case, non_upper_case_globals)]

use serde::{Deserialize, Serialize};
use std::{fmt, net::Ipv4Addr};
use url::{Host, Url};
use uuid::Uuid;

pub const pluginName: &str = "codaMobile";
pub const androidPackage: &str = "com.coda.mobile.tauri";
pub const androidClass: &str = "mobilePlugin";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HapticKind {
    Tap,
    Back,
    Long,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HostPhase {
    Starting,
    Ready,
    Restarting,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    pub phase: HostPhase,
    pub origin: Option<String>,
    pub activeCount: u32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HapticArgs {
    pub kind: HapticKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemBarsArgs {
    pub dark: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveExportRequest {
    pub requestId: String,
    pub url: String,
    pub fileName: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveExportResult {
    pub saved: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MobileError {
    InvalidArgument(&'static str),
    Plugin(String),
}

impl fmt::Display for MobileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArgument(reason) => f.write_str(reason),
            Self::Plugin(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for MobileError {}

pub fn parseHapticKind(raw: &str) -> Option<HapticKind> {
    match raw {
        "tap" => Some(HapticKind::Tap),
        "back" => Some(HapticKind::Back),
        "long" => Some(HapticKind::Long),
        _ => None,
    }
}

/// Validates a host bootstrap loopback URL (`http://127.0.0.1:<port>/?token=<token>`).
pub fn validateLoopbackOrigin(raw: &str) -> Result<Url, MobileError> {
    if raw.is_empty() || raw.len() > 2048 || raw.bytes().any(|b| b <= 0x1f || b == 0x7f) {
        return Err(MobileError::InvalidArgument("本地服务地址格式无效"));
    }
    let url = Url::parse(raw).map_err(|_| MobileError::InvalidArgument("本地服务地址解析失败"))?;
    if url.scheme() != "http"
        || url.host() != Some(Host::Ipv4(Ipv4Addr::LOCALHOST))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_none_or(|p| p == 0)
        || url.path() != "/"
        || url.fragment().is_some()
    {
        return Err(MobileError::InvalidArgument(
            "本地服务地址不在允许的回环范围",
        ));
    }
    let mut token: Option<String> = None;
    for (key, value) in url.query_pairs() {
        if key != "token" || token.is_some() || value.is_empty() || value.len() > 256 {
            return Err(MobileError::InvalidArgument("本地服务启动凭据无效"));
        }
        if !value.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
            return Err(MobileError::InvalidArgument("本地服务启动凭据字符无效"));
        }
        token = Some(value.into_owned());
    }
    if token.is_none() {
        return Err(MobileError::InvalidArgument("缺少本地服务启动凭据"));
    }
    Ok(url)
}

/// Derives the initial WebView capability probe URL from a validated host bootstrap URL.
pub fn probeUrl(origin: &Url) -> Result<Url, MobileError> {
    let mut probe = validateLoopbackOrigin(origin.as_str())?;
    probe.query_pairs_mut().append_pair("probe", "1");
    Ok(probe)
}

/// Checks whether `candidate` shares the exact loopback scheme, host and port of `origin`.
pub fn isSameLoopbackOrigin(origin: &Url, candidate: &Url) -> bool {
    let Some(port) = origin.port().filter(|&p| p != 0) else {
        return false;
    };
    origin.scheme() == "http"
        && origin.host() == Some(Host::Ipv4(Ipv4Addr::LOCALHOST))
        && origin.username().is_empty()
        && origin.password().is_none()
        && candidate.scheme() == "http"
        && candidate.host() == Some(Host::Ipv4(Ipv4Addr::LOCALHOST))
        && candidate.username().is_empty()
        && candidate.password().is_none()
        && candidate.port() == Some(port)
}

/// Validates a snapshot returned by the native Android plugin before trusted Rust consumes it.
pub fn validateSnapshot(snapshot: HostSnapshot) -> Result<HostSnapshot, MobileError> {
    match snapshot.phase {
        HostPhase::Ready => {
            let origin = snapshot
                .origin
                .as_deref()
                .ok_or(MobileError::InvalidArgument("就绪快照缺少本地服务地址"))?;
            validateLoopbackOrigin(origin)?;
        }
        HostPhase::Starting | HostPhase::Restarting | HostPhase::Error => {
            if let Some(origin) = snapshot.origin.as_deref() {
                validateLoopbackOrigin(origin)?;
            }
        }
    }
    Ok(snapshot)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStateEvent {
    pub phase: HostPhase,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodaNavAction {
    Restart,
    Exit,
    SystemBars { dark: bool },
    Haptic(HapticKind),
    SaveExport(SaveExportRequest),
}

/// Parses a trusted main-frame `coda://` navigation request into a typed mobile action.
pub fn parseCodaNavAction(url: &Url) -> Option<CodaNavAction> {
    if !url.scheme().eq_ignore_ascii_case("coda") {
        return None;
    }
    let host = url.host_str()?;
    if host.eq_ignore_ascii_case("restart") {
        return Some(CodaNavAction::Restart);
    }
    if host.eq_ignore_ascii_case("exit") {
        return Some(CodaNavAction::Exit);
    }
    if host.eq_ignore_ascii_case("systembars") {
        let dark = url
            .query_pairs()
            .find(|(k, _)| k == "dark")
            .map(|(_, v)| v == "1" || v.eq_ignore_ascii_case("true"))?;
        return Some(CodaNavAction::SystemBars { dark });
    }
    if host.eq_ignore_ascii_case("haptic") {
        let kind = url
            .query_pairs()
            .find(|(k, _)| k == "kind")
            .and_then(|(_, v)| parseHapticKind(&v))?;
        return Some(CodaNavAction::Haptic(kind));
    }
    if host.eq_ignore_ascii_case("save") {
        let mut requestId = None;
        let mut exportUrl = None;
        let mut fileName = None;
        for (key, value) in url.query_pairs() {
            match key.as_ref() {
                "requestId" if requestId.is_none() => requestId = Some(value.into_owned()),
                "url" if exportUrl.is_none() => exportUrl = Some(value.into_owned()),
                "fileName" if fileName.is_none() => fileName = Some(value.into_owned()),
                _ => {}
            }
        }
        return Some(CodaNavAction::SaveExport(SaveExportRequest {
            requestId: requestId?,
            url: exportUrl?,
            fileName: fileName?,
        }));
    }
    None
}

/// Validates a one-time export save request against the active loopback origin.
pub fn validateSaveExport(req: &SaveExportRequest, currentOrigin: &Url) -> Result<(), MobileError> {
    validateLoopbackOrigin(currentOrigin.as_str())?;
    Uuid::parse_str(&req.requestId)
        .map_err(|_| MobileError::InvalidArgument("导出请求标识无效"))?;

    if req.url.is_empty()
        || req.url.len() > 2048
        || req.url.contains('\\')
        || req.url.contains('%')
        || req.url.bytes().any(|b| b <= 0x1f || b == 0x7f)
    {
        return Err(MobileError::InvalidArgument("导出地址格式无效"));
    }
    let target =
        Url::parse(&req.url).map_err(|_| MobileError::InvalidArgument("导出地址解析失败"))?;
    if !isSameLoopbackOrigin(currentOrigin, &target)
        || target.query().is_some()
        || target.fragment().is_some()
    {
        return Err(MobileError::InvalidArgument("导出地址不在当前本地服务范围"));
    }
    let exportId = target
        .path()
        .strip_prefix("/api/mobile/exports/")
        .ok_or(MobileError::InvalidArgument("导出路径不受允许"))?;
    if exportId.contains('/') || Uuid::parse_str(exportId).is_err() {
        return Err(MobileError::InvalidArgument("导出文件标识无效"));
    }

    let trimmed = req.fileName.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || req.fileName.encode_utf16().count() > 255
        || req
            .fileName
            .chars()
            .any(|c| c == '/' || c == '\\' || c <= '\x1f' || c == '\x7f')
    {
        return Err(MobileError::InvalidArgument("导出文件名无效"));
    }
    Ok(())
}

//! 音乐路由共用的 `.coda.json` 严格解析、站点解析、功能开关与账号错误映射。
//! 对照 `@coda/contracts/projectManifest`、`utils/desktop/{manifest,music}.ts` 与 `@coda/music-server/config`。
use super::super::{
    Control, Fail,
    files::fsPath::{self, coded, fail},
};
use crate::media::tasks::retiredBinding;
use axum::http::StatusCode;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountError},
    oidc::Tenant,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs, io,
    path::Path,
    sync::Arc,
};

pub(super) const maxSafeInt: i64 = 9_007_199_254_740_991;

/// 与 Zod v4 `z.uuid()` 及 `@coda/contracts/projectManifest` 的 `uuidPattern` 一致：
/// version 1–8、variant `[89ab]`，另接受 Nil 与全 f。
pub(super) fn isValidUuid(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() != 36 || b[8] != b'-' || b[13] != b'-' || b[18] != b'-' || b[23] != b'-' {
        return false;
    }
    if !b
        .iter()
        .enumerate()
        .all(|(i, &c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
    {
        return false;
    }
    if raw.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
        || raw.eq_ignore_ascii_case("ffffffff-ffff-ffff-ffff-ffffffffffff")
    {
        return true;
    }
    (b'1'..=b'8').contains(&b[14]) && matches!(b[19], b'8' | b'9' | b'a' | b'b' | b'A' | b'B')
}

/// 对应 JS `Number.isSafeInteger`。
pub(super) fn safeInt(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return (-maxSafeInt..=maxSafeInt).contains(&n).then_some(n);
    }
    if let Some(u) = value.as_u64() {
        return (u <= maxSafeInt as u64).then_some(u as i64);
    }
    value.as_f64().and_then(|f| {
        (f.is_finite()
            && f.fract() == 0.0
            && f >= -(maxSafeInt as f64)
            && f <= maxSafeInt as f64)
            .then_some(f as i64)
    })
}

pub(super) fn parseTenant(value: &Value) -> Option<Tenant> {
    match value.as_str()? {
        "coda" => Some(Tenant::Coda),
        "siteA" => Some(Tenant::SiteA),
        "siteB" => Some(Tenant::SiteB),
        _ => None,
    }
}

pub(super) fn conflict(message: &str) -> Fail {
    fail(StatusCode::CONFLICT, message)
}

pub(super) fn authority(control: &Control) -> Result<&Arc<DesktopAccountAuthority>, Fail> {
    control.account.as_ref().ok_or_else(|| {
        fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "客户端 SSO 服务地址不能为空",
        )
    })
}

/// 映射 `DesktopAccountError` 到音乐路由 HTTP 错误；保留精确 4xx 状态与文案、统一 5xx 文案，
/// 仅在属于 C4 契约错误码时附带 `data.code`。
pub(crate) fn accountFail(error: DesktopAccountError) -> Fail {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let message = if status.is_server_error() {
        "服务暂时不可用，请稍后再试"
    } else {
        error.message()
    };
    match error.code() {
        code @ ("upstream_redirect_rejected" | "upstream_response_too_large") => {
            coded(status, message, code)
        }
        _ => fail(status, message),
    }
}

/// 桌面宿主侧默认开启司凤功能（未显式设置 `CODA_SIFENG_ENABLED` 时默认启用）。
pub(super) fn sifengEnabled() -> bool {
    match std::env::var("CODA_SIFENG_ENABLED") {
        Ok(value) => value == "1",
        Err(_) => true,
    }
}

pub(super) fn neteaseApiBase() -> Option<String> {
    std::env::var("CODA_NETEASE_API_BASE")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

pub(super) fn publicMusicConfig(sourceUpload: bool, audioEnabled: bool) -> Value {
    let sifeng = sifengEnabled();
    json!({
        "sifeng": sifeng,
        "neteaseLyrics": sifeng && neteaseApiBase().is_some(),
        "bilibiliAudio": sourceUpload && audioEnabled,
        "sourceUpload": sourceUpload,
        "workSources": false,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectOrigin {
    Cloud,
    Desktop,
}

#[derive(Clone)]
pub(crate) struct ProjectManifest {
    pub projectId: String,
    pub origin: ProjectOrigin,
    pub siteId: Option<Tenant>,
    pub userId: Option<String>,
}

#[derive(Clone)]
pub(super) struct DesktopProject {
    pub projectId: String,
    pub origin: ProjectOrigin,
    pub siteId: Tenant,
    pub boundSiteId: Option<Tenant>,
    pub userId: Option<String>,
}

fn mediaExtension(mimeType: &str) -> Option<&'static str> {
    Some(match mimeType {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "video/ogg" => "ogv",
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "audio/webm" => "webm",
        "audio/ogg" => "ogg",
        "audio/flac" => "flac",
        "audio/aac" => "aac",
        "audio/mp4" => "m4a",
        "audio/opus" => "opus",
        "audio/pcm" => "pcm",
        _ => return None,
    })
}

fn validRelativePath(value: &str) -> bool {
    if value.is_empty()
        || value.encode_utf16().count() > 1024
        || value.starts_with('/')
        || value.contains('\\')
        || value
            .as_bytes()
            .get(..2)
            .is_some_and(|b| b[0].is_ascii_alphabetic() && b[1] == b':')
        || value.chars().any(|c| c < ' ' || c == '\x7f')
    {
        return false;
    }
    !value.split('/').any(|part| {
        part.is_empty()
            || part == "."
            || part == ".."
            || part.chars().any(|c| "<>:\"|?*".contains(c))
    })
}

fn validateAsset(value: &Value) -> Option<(String, String)> {
    const allowed: &[&str] = &[
        "id",
        "path",
        "name",
        "mimeType",
        "size",
        "kind",
        "clientRef",
        "state",
        "complete",
        "transferId",
    ];
    let map = value.as_object()?;
    if map.keys().any(|k| !allowed.contains(&k.as_str())) {
        return None;
    }
    let id = map.get("id")?.as_str().filter(|s| isValidUuid(s))?;
    let path = map.get("path")?.as_str()?;
    if !validRelativePath(path) || !path.starts_with("assets/") {
        return None;
    }
    let name = map.get("name")?.as_str()?;
    if name.is_empty()
        || name.encode_utf16().count() > 255
        || name
            .chars()
            .any(|c| c == '\\' || c == '/' || c < ' ' || c == '\x7f')
    {
        return None;
    }
    let kind = map.get("kind")?.as_str()?;
    if !matches!(kind, "input" | "generated" | "export") {
        return None;
    }
    let mimeType = map.get("mimeType")?.as_str()?;
    let ext = mediaExtension(mimeType)?;
    let prefix = if kind == "generated" {
        "assets/generated"
    } else {
        "assets"
    };
    if path != format!("{prefix}/{id}.{ext}") {
        return None;
    }
    let size = safeInt(map.get("size")?)?;
    if size < 0 {
        return None;
    }
    if let Some(clientRef) = map.get("clientRef")
        && clientRef.as_str().is_none_or(|s| !isValidUuid(s))
    {
        return None;
    }
    if let Some(state) = map.get("state")
        && !matches!(state.as_str(), Some("ready" | "pending"))
    {
        return None;
    }
    if let Some(complete) = map.get("complete")
        && !complete.is_boolean()
    {
        return None;
    }
    if let Some(transferId) = map.get("transferId")
        && transferId.as_str().is_none_or(|s| !isValidUuid(s))
    {
        return None;
    }
    Some((id.to_owned(), path.to_owned()))
}

/// 严格解析 `.coda.json`，不做静默修正或裁剪，对照 `@coda/contracts/projectManifest`。
pub(super) fn parseProjectManifest(value: &Value) -> Option<ProjectManifest> {
    const allowed: &[&str] = &[
        "formatVersion",
        "projectId",
        "origin",
        "siteId",
        "userId",
        "canvas",
        "assets",
    ];
    let map = value.as_object()?;
    if map.keys().any(|k| !allowed.contains(&k.as_str())) {
        return None;
    }
    if safeInt(map.get("formatVersion")?) != Some(1) {
        return None;
    }
    let projectId = map
        .get("projectId")?
        .as_str()
        .filter(|s| isValidUuid(s))?
        .to_owned();
    let origin = match map.get("origin")?.as_str()? {
        "cloud" => ProjectOrigin::Cloud,
        "desktop" => ProjectOrigin::Desktop,
        _ => return None,
    };
    let siteId = match map.get("siteId")? {
        Value::Null => None,
        other => Some(parseTenant(other)?),
    };
    let userId = match map.get("userId")? {
        Value::Null => None,
        Value::String(s) if isValidUuid(s) => Some(s.clone()),
        _ => return None,
    };
    if siteId.is_none() != userId.is_none() {
        return None;
    }
    let canvas = map.get("canvas")?.as_str()?;
    if !validRelativePath(canvas) {
        return None;
    }
    let assets = map.get("assets")?.as_array()?;
    let mut ids = HashSet::with_capacity(assets.len());
    let mut paths = HashSet::with_capacity(assets.len());
    for item in assets {
        let (id, path) = validateAsset(item)?;
        if !ids.insert(id) || !paths.insert(path) {
            return None;
        }
    }
    if retiredBinding(siteId) {
        return Some(ProjectManifest {
            projectId,
            origin: ProjectOrigin::Desktop,
            siteId: None,
            userId: None,
        });
    }
    Some(ProjectManifest {
        projectId,
        origin,
        siteId,
        userId,
    })
}

enum ManifestReadError {
    Missing,
    Invalid,
}

fn readManifestSync(directory: &Path) -> Result<Result<ProjectManifest, ManifestReadError>, Fail> {
    let target = fsPath::resolve(directory, ".coda.json", false)?;
    let _guard = fsPath::readLock(&target)?;
    let raw = match fs::read_to_string(&target) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Err(ManifestReadError::Missing));
        }
        Err(_) => return Ok(Err(ManifestReadError::Invalid)),
    };
    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(_) => return Ok(Err(ManifestReadError::Invalid)),
    };
    match parseProjectManifest(&parsed) {
        Some(manifest) => Ok(Ok(manifest)),
        None => Ok(Err(ManifestReadError::Invalid)),
    }
}

pub(crate) async fn readProject(
    directory: &Path,
    requested: Option<Tenant>,
    account: Option<&Arc<DesktopAccountAuthority>>,
) -> Result<(ProjectManifest, Tenant), Fail> {
    let dir = directory.to_path_buf();
    let manifest = tokio::task::spawn_blocking(move || readManifestSync(&dir))
        .await
        .map_err(|_| super::super::unavailable())??
        .map_err(|_| conflict("项目清单缺失或无效"))?;
    if manifest.origin == ProjectOrigin::Cloud
        && manifest.siteId.is_some()
        && requested.is_some()
        && manifest.siteId != requested
    {
        return Err(conflict("工程已绑定其他站点，请切换到原站点"));
    }
    if manifest.origin == ProjectOrigin::Cloud {
        let siteId = manifest
            .siteId
            .or(requested)
            .ok_or_else(|| conflict("请指定当前选中站点"))?;
        return Ok((manifest, siteId));
    }
    let activeTenant = if requested.is_some() {
        None
    } else if let Some(acc) = account {
        acc.me().await.ok().map(|u| u.tenant)
    } else {
        None
    };
    let siteId = requested
        .or(activeTenant)
        .or(manifest.siteId)
        .unwrap_or(Tenant::Coda);
    Ok((manifest, siteId))
}

pub(super) async fn readManifestAllowOffline(directory: &Path) -> Result<DesktopProject, Fail> {
    let dir = directory.to_path_buf();
    let manifest = tokio::task::spawn_blocking(move || readManifestSync(&dir))
        .await
        .map_err(|_| super::super::unavailable())??
        .map_err(|err| match err {
            ManifestReadError::Missing => conflict("项目清单缺失，不能进行生产"),
            ManifestReadError::Invalid => conflict("项目清单无效，不能进行生产"),
        })?;
    Ok(DesktopProject {
        projectId: manifest.projectId,
        origin: manifest.origin,
        siteId: manifest.siteId.unwrap_or(Tenant::Coda),
        boundSiteId: manifest.siteId,
        userId: manifest.userId,
    })
}

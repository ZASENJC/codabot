//! N4-C：外壳交互（窗口、剪贴板、开发者工具、音乐律动、协议链接、页面就绪、文件与目录对话框、系统通知）。
//! 全部能力经 `Shell` trait 直接调用桌面外壳，不经 Bun。
use super::{
    Caller, Control, Fail, ModuleWindowOpen, Out, StoreError, WindowBounds,
    files::fsPath,
    guard, invalidField, isModuleWindowId, queryMap, settings, text,
};
use crate::turn::TurnError;
use axum::{
    body::{Body, to_bytes},
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::broadcast::error::RecvError;
use url::Url;
use uuid::Uuid;

const maxSaveFileBytes: usize = 100 * 1024 * 1024;
const maxClipboardFileBytes: u64 = 100 * 1024 * 1024;
const maxClipboardTextBytes: usize = 3 * 1024 * 1024;
const saveTokenTtl: Duration = Duration::from_secs(5 * 60);
const maxWindowMessageBytes: usize = 1024 * 1024;
const maxWindowRouteChars: usize = 2048;
const maxWindowTitleChars: usize = 128;
const maxNotificationTitleChars: usize = 200;
const maxNotificationBodyChars: usize = 1000;
/// 窗口坐标与尺寸的合理上限（逻辑像素），挡住页面传来的离谱数值。
const maxWindowCoordinate: f64 = 1_000_000.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Activate,
    ClipboardRead,
    ClipboardWrite,
    DevTools,
    MusicPulse,
    NotificationPermission,
    NotificationShow,
    OpenUrl,
    Ready,
    SaveFile,
    SelectDirectory,
    SelectSaveFile,
    StartupGet,
    StartupSet,
    WindowClose,
    WindowFocus,
    WindowList,
    WindowOpen,
    WindowPost,
    WorkspaceSelectDirectory,
}

impl Op {
    pub(super) fn lookup(method: &axum::http::Method, path: &str) -> Option<Self> {
        let get = matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD);
        let post = *method == axum::http::Method::POST;
        Some(match path {
            "/api/desktop/activate" if post => Self::Activate,
            "/api/desktop/clipboard/read" if post => Self::ClipboardRead,
            "/api/desktop/clipboard/write" if post => Self::ClipboardWrite,
            "/api/desktop/devtools" if post => Self::DevTools,
            "/api/desktop/musicpulse" if get => Self::MusicPulse,
            "/api/desktop/notification/permission" if post => Self::NotificationPermission,
            "/api/desktop/notification/show" if post => Self::NotificationShow,
            "/api/desktop/openurl" if post => Self::OpenUrl,
            "/api/desktop/ready" if post => Self::Ready,
            "/api/desktop/savefile" if post => Self::SaveFile,
            "/api/desktop/selectdirectory" if post => Self::SelectDirectory,
            "/api/desktop/selectsavefile" if post => Self::SelectSaveFile,
            "/api/desktop/startup" if get => Self::StartupGet,
            "/api/desktop/startup" if post => Self::StartupSet,
            "/api/desktop/window/close" if post => Self::WindowClose,
            "/api/desktop/window/focus" if post => Self::WindowFocus,
            "/api/desktop/window/list" if get => Self::WindowList,
            "/api/desktop/window/open" if post => Self::WindowOpen,
            "/api/desktop/window/post" if post => Self::WindowPost,
            "/api/workspaces/selectdirectory" if post => Self::WorkspaceSelectDirectory,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        matches!(
            self,
            Self::NotificationPermission
                | Self::StartupGet
                | Self::StartupSet
                | Self::WindowList
                | Self::WorkspaceSelectDirectory
        )
    }
}

/// 另存为一次性 token 暂存与单对话框互斥（对应 `apps/desktop/shell/src/saveFile.ts`）。
pub(super) struct SaveDialog {
    // ACT: 同一桌面进程只显示一个保存对话框；后续若支持多窗口，可按窗口分别加锁。
    dialogOpen: AtomicBool,
    pending: Mutex<HashMap<String, (PathBuf, Instant)>>,
}

impl Default for SaveDialog {
    fn default() -> Self {
        Self {
            dialogOpen: AtomicBool::new(false),
            pending: Mutex::new(HashMap::new()),
        }
    }
}

struct DialogGuard<'a>(&'a AtomicBool);
impl Drop for DialogGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl SaveDialog {
    fn lockDialog(&self) -> Result<DialogGuard<'_>, Fail> {
        if self.dialogOpen.swap(true, Ordering::AcqRel) {
            return Err(TurnError::bad("已有保存窗口正在操作，请先完成或取消").into());
        }
        Ok(DialogGuard(&self.dialogOpen))
    }

    fn issueToken(&self, path: PathBuf) -> String {
        let now = Instant::now();
        let mut map = self.pending.lock();
        map.retain(|_, (_, expiresAt)| *expiresAt > now);
        let token = Uuid::new_v4().to_string();
        map.insert(token.clone(), (path, now + saveTokenTtl));
        token
    }

    fn consumeToken(&self, token: &str) -> Option<PathBuf> {
        let now = Instant::now();
        let mut map = self.pending.lock();
        let (path, expiresAt) = map.remove(token)?;
        (expiresAt > now).then_some(path)
    }
}

/// 已校验的 `coda://` 协议链接（供原生路由与 Tauri deep-link 共用）。
pub struct ProtocolRequest {
    pub action: &'static str,
    pub detail: Value,
}

static uuidRe: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
        .unwrap()
});
static nodeRe: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-zA-Z0-9]*\.umd\.js$").unwrap());
static extRe: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^ext-[a-z][a-zA-Z0-9]*\.umd\.js$").unwrap());
static toolRe: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-zA-Z0-9]*\.tool\.js$").unwrap());
static skillRe: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[^\\/\x00-\x1f\x7f]+\.(?:md|zip|tar|tar\.gz|tgz)$").unwrap()
});
static agentRe: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-zA-Z0-9]*\.agent\.zip$").unwrap());

fn hasControlChars(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{0000}'..='\u{001f}' | '\u{007f}'))
}

fn hasExtendedControlChars(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{0000}'..='\u{001f}' | '\u{007f}'..='\u{009f}'))
}

/// 严格校验 `coda://login` 与 `coda://install` 协议链接（对照 `apps/desktop/shell/src/protocol.ts`）。
pub fn parseProtocolUrl(value: &str) -> Result<ProtocolRequest, String> {
    if value.encode_utf16().count() <= 8192
        && !hasControlChars(value)
        && let Ok(link) = Url::parse(value)
        && link.scheme() == "coda"
        && link.host_str() == Some("login")
    {
        let pairs: Vec<(String, String)> = link
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let siteIds: Vec<&str> = pairs
            .iter()
            .filter(|(k, _)| k == "siteId")
            .map(|(_, v)| v.as_str())
            .collect();
        let ids: Vec<&str> = pairs
            .iter()
            .filter(|(k, _)| k == "id")
            .map(|(_, v)| v.as_str())
            .collect();
        let extra = pairs.iter().any(|(k, _)| k != "siteId" && k != "id");
        let siteId = siteIds.first().copied();
        let id = ids.first().copied().unwrap_or("");
        if !matches!(link.path(), "" | "/")
            || !link.username().is_empty()
            || link.password().is_some()
            || link.port().is_some()
            || link.fragment().is_some()
            || extra
            || siteIds.len() != 1
            || ids.len() != 1
            || !matches!(siteId, Some("coda" | "siteA" | "siteB"))
            || !uuidRe.is_match(id)
        {
            return Err("登录请求已失效，请重新发起".into());
        }
        return Ok(ProtocolRequest {
            action: "login",
            detail: json!({ "siteId": siteId.unwrap(), "id": id }),
        });
    }
    parseInstallUrl(value)
}

fn parseInstallUrl(value: &str) -> Result<ProtocolRequest, String> {
    if value.encode_utf16().count() > 8192 {
        return Err("安装链接不能超过 8192 个字符".into());
    }
    if hasControlChars(value) {
        return Err("安装链接不能包含换行或控制字符".into());
    }
    let link = Url::parse(value)
        .map_err(|_| "安装链接不是有效 URL，应为 coda://install?type=node&url=编码后的下载地址")?;
    if link.scheme() != "coda"
        || link.host_str() != Some("install")
        || !matches!(link.path(), "" | "/")
    {
        return Err(
            "安装链接格式错误，应为 coda://install?type=node&url=编码后的下载地址".into(),
        );
    }
    if !link.username().is_empty()
        || link.password().is_some()
        || link.port().is_some()
        || link.fragment().is_some()
    {
        return Err("安装链接不能包含账号、密码、端口或 # 片段".into());
    }
    let pairs: Vec<(String, String)> = link
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if pairs.iter().any(|(k, _)| k != "type" && k != "url") {
        return Err("安装链接只能包含 type 和 url 参数；下载地址若带有签名或 & 参数，请先用 encodeURIComponent 编码整个下载地址，再放入 url 参数".into());
    }
    let readParam = |key: &str| -> Result<String, String> {
        let values: Vec<&str> = pairs
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect();
        if values.is_empty() {
            return Err(format!("安装链接缺少 {key} 参数"));
        }
        if values.len() > 1 {
            return Err(format!(
                "安装链接的 {key} 参数不能重复；请先用 encodeURIComponent 编码完整下载地址"
            ));
        }
        let val = values[0];
        if val.trim().is_empty() {
            return Err(format!("安装链接的 {key} 参数不能为空"));
        }
        Ok(val.to_owned())
    };
    let pluginType = readParam("type")?;
    let rawUrl = readParam("url")?;
    let (pattern, example) = match pluginType.as_str() {
        "node" => (&*nodeRe, "imageNode.umd.js"),
        "ext" => (&*extRe, "ext-image.umd.js"),
        "tool" => (&*toolRe, "askUser.tool.js"),
        "skill" => (
            &*skillRe,
            "skill.zip、SKILL.md、skill.tar、skill.tar.gz 或 skill.tgz",
        ),
        "agent" => (&*agentRe, "exampleTeam.agent.zip"),
        _ => {
            return Err(
                "不支持此插件类型；type 仅支持 node（节点）、ext（文件扩展）、tool（工具）、skill（技能）或 agent（团队）"
                    .into(),
            );
        }
    };
    if rawUrl.encode_utf16().count() > 4096 {
        return Err("插件下载地址不能超过 4096 个字符".into());
    }
    if hasControlChars(&rawUrl) {
        return Err("插件下载地址不能包含换行或控制字符".into());
    }
    let address = Url::parse(&rawUrl).map_err(|_| {
        "插件下载地址无效，应为完整的 HTTP / HTTPS 文件直链，例如 https://example.com/imageNode.umd.js；url 参数只需编码一次"
    })?;
    if !matches!(address.scheme(), "http" | "https") {
        return Err("插件下载地址仅支持 HTTP / HTTPS 协议".into());
    }
    if !address.username().is_empty() || address.password().is_some() {
        return Err("插件下载地址不能包含账号密码".into());
    }
    if address.fragment().is_some() {
        return Err("插件下载地址不能包含 # 片段，请提供文件直链".into());
    }
    let lastSegment = address.path().rsplit('/').next().unwrap_or("");
    let fileName = percentDecodeStrict(lastSegment)
        .ok_or_else(|| "下载地址中的文件名编码无效，请检查 % 转义是否完整".to_owned())?;
    if fileName.is_empty() {
        return Err(format!("下载地址缺少文件名，请提供文件直链，例如 {example}"));
    }
    if fileName.encode_utf16().count() > 128 {
        return Err("插件文件名不能超过 128 个字符".into());
    }
    if !pattern.is_match(&fileName) {
        return Err(if pluginType == "skill" {
            format!("插件文件名或扩展名与 {pluginType} 类型不符；支持 {example}")
        } else {
            format!(
                "插件文件名或扩展名与 {pluginType} 类型不符；须使用小驼峰命名，例如 {example}"
            )
        });
    }
    Ok(ProtocolRequest {
        action: "install",
        detail: json!({
            "type": pluginType,
            "url": address.as_str(),
            "fileName": fileName,
        }),
    })
}

fn percentDecodeStrict(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = raw.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn mediaType(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "avi" => "video/x-msvideo",
        "m4v" | "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => return None,
    })
}

fn clipboardPaths(text: &str) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in text.split('\n') {
        let trimmed = line.trim_end_matches('\r').trim();
        let mut value = trimmed;
        if (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
            || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2)
        {
            value = &value[1..value.len() - 1];
        } else {
            value = value
                .strip_prefix(['"', '\''])
                .unwrap_or(value)
                .strip_suffix(['"', '\''])
                .unwrap_or(value);
        }
        if value.is_empty() {
            continue;
        }
        let resolved = if value
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("file:"))
        {
            let Ok(url) = Url::parse(value) else { continue };
            let Ok(path) = url.to_file_path() else {
                continue;
            };
            path.to_string_lossy().into_owned()
        } else {
            value.to_owned()
        };
        let bytes = resolved.as_bytes();
        let isWindowsDrive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        let isUnc = resolved.starts_with("\\\\");
        let isUnix = resolved.starts_with('/');
        if (isWindowsDrive || isUnc || isUnix) && seen.insert(resolved.clone()) {
            out.push(PathBuf::from(resolved));
        }
    }
    out
}

fn readClipboardFile(path: &Path) -> Result<Option<Value>, Fail> {
    let meta = std::fs::metadata(path).map_err(|_| TurnError::bad("无法读取剪贴板中的文件"))?;
    if !meta.is_file() {
        return Ok(None);
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_owned();
    if meta.len() > maxClipboardFileBytes {
        return Err(TurnError::new(
            StatusCode::BAD_REQUEST,
            format!("剪贴板文件“{name}”超过 100 MB"),
        )
        .into());
    }
    let Some(mimeType) = mediaType(path) else {
        return Err(TurnError::new(
            StatusCode::BAD_REQUEST,
            format!("剪贴板文件“{name}”不是支持的图片、视频或音频"),
        )
        .into());
    };
    let bytes = std::fs::read(path).map_err(|_| TurnError::bad("无法读取剪贴板中的文件"))?;
    Ok(Some(json!({
        "name": name,
        "mimeType": mimeType,
        "data": STANDARD.encode(&bytes),
    })))
}

fn validSaveFileName(name: &str) -> bool {
    let units = name.encode_utf16().count();
    if !(1..=240).contains(&units) || name.trim().is_empty() || name == "." || name == ".." {
        return false;
    }
    if name.ends_with(['.', ' ']) {
        return false;
    }
    !name.chars().any(|c| {
        matches!(
            c,
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\u{0000}'..='\u{001f}' | '\u{007f}'..='\u{009f}'
        )
    })
}

async fn saveFileRawBody(parts: &Parts, body: Body) -> Result<Vec<u8>, Fail> {
    let read = |key| parts.headers.get(key).and_then(|v| v.to_str().ok());
    let octet = read(header::CONTENT_TYPE).is_some_and(|v| {
        v.split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/octet-stream")
    });
    if !octet {
        return Err(TurnError::bad("请提供要保存的文件内容").into());
    }
    let tooLarge =
        || -> Fail { TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大").into() };
    if read(header::CONTENT_LENGTH)
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|n| n > maxSaveFileBytes as u64)
    {
        return Err(tooLarge());
    }
    let bytes = to_bytes(body, maxSaveFileBytes).await.map_err(|error| {
        if std::error::Error::source(&error)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            tooLarge()
        } else {
            TurnError::bad("读取请求正文失败").into()
        }
    })?;
    Ok(bytes.into())
}

struct SavedStartup {
    startHidden: Option<bool>,
}

fn readSavedStartup(root: &Map<String, Value>) -> SavedStartup {
    let obj = root
        .get("settings")
        .and_then(Value::as_object)
        .and_then(|s| s.get("deviceLink"))
        .and_then(Value::as_object);
    SavedStartup {
        startHidden: obj.and_then(|m| m.get("startHidden")).and_then(Value::as_bool),
    }
}

fn startupShellError(status: StatusCode, fallback: &str, msg: String) -> Fail {
    let text = if msg.trim().is_empty() {
        fallback.to_owned()
    } else {
        msg
    };
    TurnError::new(status, text).into()
}

/// 模块独立窗口 ID（`work` / `harness` / `science` / `news`）；`allowMain` 时另接受 `"main"`。
fn windowTarget<'a>(input: &'a Map<String, Value>, key: &str, allowMain: bool) -> Result<&'a str, Fail> {
    match input.get(key).and_then(Value::as_str) {
        Some(id) if isModuleWindowId(id) || (allowMain && id == "main") => Ok(id),
        _ => Err(invalidField(key)),
    }
}

/// 窗口路由：以 `/` 开头、不超过 2048 个字符、不含控制字符。
fn validWindowRoute(route: &str) -> bool {
    route.starts_with('/')
        && route.chars().count() <= maxWindowRouteChars
        && !hasExtendedControlChars(route)
}

fn windowBounds(value: Option<&Value>) -> Result<Option<WindowBounds>, Fail> {
    let raw = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(raw) => raw,
    };
    let fields = raw.as_object().ok_or_else(|| invalidField("bounds"))?;
    super::strictObject(fields, &["x", "y", "width", "height"]).map_err(|_| invalidField("bounds"))?;
    let bounds: WindowBounds =
        serde_json::from_value(raw.clone()).map_err(|_| invalidField("bounds"))?;
    let inRange = |v: f64| v.is_finite() && v.abs() <= maxWindowCoordinate;
    let valid = inRange(bounds.x)
        && inRange(bounds.y)
        && inRange(bounds.width)
        && inRange(bounds.height)
        && bounds.width > 0.0
        && bounds.height > 0.0;
    valid.then_some(Some(bounds)).ok_or_else(|| invalidField("bounds"))
}

fn parseModuleWindowOpen(input: &Map<String, Value>) -> Result<ModuleWindowOpen, Fail> {
    super::strictObject(input, &["module", "title", "route", "bounds"])?;
    let module = windowTarget(input, "module", false)?.to_owned();
    let title = match input.get("title").and_then(Value::as_str) {
        Some(title)
            if title.chars().count() <= maxWindowTitleChars && !hasExtendedControlChars(title) =>
        {
            title.to_owned()
        }
        _ => return Err(invalidField("title")),
    };
    let route = match input.get("route").and_then(Value::as_str) {
        Some(route) if validWindowRoute(route) => route.to_owned(),
        _ => return Err(invalidField("route")),
    };
    let bounds = windowBounds(input.get("bounds"))?;
    Ok(ModuleWindowOpen {
        module,
        title,
        route,
        bounds,
    })
}

fn windowShellError(msg: String) -> Fail {
    TurnError::new(StatusCode::CONFLICT, msg).into()
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    match op {
        Op::MusicPulse => {
            guard::pageRequest(caller)?;
            let Some(rx) = control.shell.subscribeMusicPulse() else {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "当前系统不支持音乐律动",
                )
                .into());
            };
            let stream = futures_util::stream::unfold(
                (rx, tokio::time::interval(Duration::from_secs(20)), false),
                |(mut rx, mut heartbeat, started)| async move {
                    if !started {
                        heartbeat.reset();
                        return Some((
                            Ok::<Bytes, std::convert::Infallible>(Bytes::from_static(
                                b": connected\n\n",
                            )),
                            (rx, heartbeat, true),
                        ));
                    }
                    loop {
                        tokio::select! {
                            _ = heartbeat.tick() => {
                                return Some((
                                    Ok(Bytes::from_static(b": keepalive\n\n")),
                                    (rx, heartbeat, true),
                                ));
                            }
                            next = rx.recv() => match next {
                                Ok(frame) => {
                                    if let Ok(line) = serde_json::to_string(&frame) {
                                        return Some((
                                            Ok(Bytes::from(format!("data: {line}\n\n"))),
                                            (rx, heartbeat, true),
                                        ));
                                    }
                                }
                                Err(RecvError::Lagged(_)) => continue,
                                Err(RecvError::Closed) => return None,
                            }
                        }
                    }
                },
            );
            let mut response = Response::new(Body::from_stream(stream));
            let headers = response.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/event-stream"),
            );
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-cache, no-transform"),
            );
            headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
            return Ok(Out::Raw(response));
        }
        Op::WorkspaceSelectDirectory => {
            if !caller.localClient {
                return Ok(Out::Data(json!({ "native": false, "directory": null })));
            }
            if !caller.localOwner {
                return Err(TurnError::forbidden("仅允许本机页面选择目录").into());
            }
            let selected = control.shell.selectDirectory().await.map_err(|_| {
                TurnError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "无法打开本机文件夹选择器，请重试",
                )
            })?;
            let directory = match selected {
                Some(path) => {
                    let canonical =
                        tokio::task::spawn_blocking(move || coda_core::path::canonicalizePath(&path))
                            .await
                            .map_err(|_| super::unavailable())?
                            .map_err(|_| {
                                TurnError::new(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "无法打开本机文件夹选择器，请重试",
                                )
                            })?;
                    Some(canonical.to_string_lossy().into_owned())
                }
                None => None,
            };
            return Ok(Out::Data(json!({ "native": true, "directory": directory })));
        }
        Op::SaveFile => {
            guard::desktopPost(caller)?;
            let query = queryMap(parts);
            let token = text(&query, "token", 1, 200)?.to_owned();
            let bytes = saveFileRawBody(parts, body).await?;
            let Some(path) = control.saveDialog.consumeToken(&token) else {
                return Err(TurnError::bad("保存位置已过期，请重新选择保存位置").into());
            };
            tokio::task::spawn_blocking(move || {
                let _guard = fsPath::writeLock(&[&path])?;
                fsPath::writeAtomicMode(&path, &bytes, false, 0o644)
            })
            .await
            .map_err(|_| super::unavailable())??;
            return Ok(Out::Data(json!({ "saved": true })));
        }
        Op::StartupGet => {
            guard::desktopPost(caller)?;
            if !caller.localOwner {
                return Err(TurnError::forbidden("仅允许本机客户端管理后台常驻设置").into());
            }
            let _guard = control.startupLock.lock().await;
            let store = control.settings.clone();
            let saved = tokio::task::spawn_blocking(move || {
                let root = store.read()?;
                Ok::<_, StoreError>(readSavedStartup(&root))
            })
            .await
            .map_err(|_| super::unavailable())?
            .map_err(settings::storeFail)?;
            let platform = control.shell.autoStartStatus().await.map_err(|msg| {
                startupShellError(StatusCode::SERVICE_UNAVAILABLE, "读取开机自启状态失败", msg)
            })?;
            let autoStart = platform.supported && platform.enabled;
            let startHidden = saved.startHidden.unwrap_or(platform.startHidden);
            return Ok(Out::Data(json!({
                "supported": platform.supported,
                "autoStart": autoStart,
                "startHidden": startHidden,
            })));
        }
        Op::StartupSet => {
            guard::desktopPost(caller)?;
            if !caller.localOwner {
                return Err(TurnError::forbidden("仅允许本机客户端管理后台常驻设置").into());
            }
            let _guard = control.startupLock.lock().await;
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["autoStart", "startHidden"])?;
            let reqAutoStart = match input.get("autoStart") {
                None => None,
                Some(Value::Bool(v)) => Some(*v),
                Some(_) => return Err(invalidField("autoStart")),
            };
            let reqStartHidden = match input.get("startHidden") {
                None => None,
                Some(Value::Bool(v)) => Some(*v),
                Some(_) => return Err(invalidField("startHidden")),
            };
            if reqAutoStart.is_none() && reqStartHidden.is_none() {
                return Err(TurnError::bad("请提供 autoStart 或 startHidden 参数").into());
            }
            let store = control.settings.clone();
            let saved = tokio::task::spawn_blocking(move || {
                let root = store.read()?;
                Ok::<_, StoreError>(readSavedStartup(&root))
            })
            .await
            .map_err(|_| super::unavailable())?
            .map_err(settings::storeFail)?;
            let prevPlatform = control.shell.autoStartStatus().await.map_err(|msg| {
                startupShellError(StatusCode::SERVICE_UNAVAILABLE, "读取开机自启状态失败", msg)
            })?;
            let supported = prevPlatform.supported;
            let curAutoStart = supported && prevPlatform.enabled;
            let curStartHidden = saved.startHidden.unwrap_or(prevPlatform.startHidden);
            let nextAutoStart = reqAutoStart.unwrap_or(curAutoStart);
            let nextStartHidden = reqStartHidden.unwrap_or(curStartHidden);
            let finalAutoStart = if supported {
                let applied = control
                    .shell
                    .setAutoStart(nextAutoStart, nextStartHidden)
                    .await
                    .map_err(|msg| {
                        startupShellError(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "更新开机自启设置失败",
                            msg,
                        )
                    })?;
                applied.enabled
            } else {
                if nextAutoStart {
                    return Err(TurnError::new(
                        StatusCode::CONFLICT,
                        "当前运行环境不支持开启开机自启",
                    )
                    .into());
                }
                false
            };
            let store = control.settings.clone();
            let writeResult = tokio::task::spawn_blocking(move || {
                store.update(|root| {
                    if !root.get("settings").is_some_and(Value::is_object) {
                        root.insert("settings".into(), Value::Object(Map::new()));
                    }
                    if let Some(settingsObj) = root.get_mut("settings").and_then(Value::as_object_mut) {
                        settingsObj.insert(
                            "deviceLink".into(),
                            json!({
                                "autoStart": finalAutoStart,
                                "startHidden": nextStartHidden,
                            }),
                        );
                    }
                    Ok(())
                })
            })
            .await
            .map_err(|_| super::unavailable())
            .and_then(|res| res.map_err(settings::storeFail));
            if let Err(err) = writeResult {
                if supported {
                    let _ = control
                        .shell
                        .setAutoStart(prevPlatform.enabled, prevPlatform.startHidden)
                        .await;
                }
                return Err(err);
            }
            return Ok(Out::Data(json!({
                "supported": supported,
                "autoStart": finalAutoStart,
                "startHidden": nextStartHidden,
            })));
        }
        _ => {}
    }

    // 其余是 POST /api/desktop/* 与 GET /api/desktop/window/list：沿用 desktopRequest 守卫。
    guard::desktopPost(caller)?;

    match op {
        Op::Activate => {
            control.shell.activateWindow();
            Ok(Out::Data(Value::Null))
        }
        Op::DevTools => {
            control
                .shell
                .openDevTools()
                .map_err(|msg| TurnError::forbidden(&msg))?;
            Ok(Out::Raw(StatusCode::NO_CONTENT.into_response()))
        }
        Op::Ready => {
            let input = super::input(parts, body).await?;
            let failed = match input.get("failed") {
                None => false,
                Some(Value::Bool(v)) => *v,
                Some(_) => return Err(invalidField("failed")),
            };
            control
                .shell
                .pageReady(failed)
                .await
                .map_err(|msg| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, msg))?;
            Ok(Out::Raw(StatusCode::NO_CONTENT.into_response()))
        }
        Op::OpenUrl => {
            let input = super::input(parts, body).await?;
            let url = text(&input, "url", 1, 8192)?;
            let parsed = parseProtocolUrl(url).map_err(|msg| TurnError::bad(&msg))?;
            control
                .shell
                .dispatchProtocol(parsed.action, parsed.detail)
                .map_err(|msg| TurnError::bad(&msg))?;
            Ok(Out::Data(Value::Null))
        }
        Op::ClipboardRead => {
            let input = super::input(parts, body).await?;
            let format = match input.get("format") {
                None => None,
                Some(Value::String(v)) if matches!(v.as_str(), "image" | "files") => {
                    Some(v.as_str())
                }
                Some(_) => return Err(invalidField("format")),
            };
            match format {
                Some("image") => {
                    let image = control
                        .shell
                        .readClipboardImage()
                        .await
                        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "系统剪贴板操作失败"))?;
                    Ok(Out::Data(
                        json!({ "image": image.map(|bytes| STANDARD.encode(bytes)) }),
                    ))
                }
                Some("files") => {
                    let text = control
                        .shell
                        .readClipboardText()
                        .await
                        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "系统剪贴板操作失败"))?
                        .unwrap_or_default();
                    let paths = clipboardPaths(&text);
                    let mut files = tokio::task::spawn_blocking(move || {
                        let mut out = Vec::new();
                        for path in paths {
                            if let Some(entry) = readClipboardFile(&path)? {
                                out.push(entry);
                            }
                        }
                        Ok::<_, Fail>(out)
                    })
                    .await
                    .map_err(|_| super::unavailable())??;
                    if files.is_empty()
                        && let Ok(Some(image)) = control.shell.readClipboardImage().await
                    {
                        files.push(json!({
                            "name": "clipboard-image.png",
                            "mimeType": "image/png",
                            "data": STANDARD.encode(image),
                        }));
                    }
                    Ok(Out::Data(json!({ "files": files })))
                }
                _ => {
                    let text = control
                        .shell
                        .readClipboardText()
                        .await
                        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "系统剪贴板操作失败"))?
                        .unwrap_or_default();
                    Ok(Out::Data(json!({ "text": text })))
                }
            }
        }
        Op::ClipboardWrite => {
            let input: Map<String, Value> = super::input(parts, body).await?;
            let format = match input.get("format") {
                None => None,
                Some(Value::String(v)) if v == "image" => Some("image"),
                Some(_) => return Err(invalidField("format")),
            };
            if let Some(v) = input.get("text")
                && !v.is_string()
            {
                return Err(invalidField("text"));
            }
            if let Some(v) = input.get("image")
                && !v.is_string()
            {
                return Err(invalidField("image"));
            }
            if format == Some("image") {
                let raw = input
                    .get("image")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| TurnError::bad("缺少图片数据"))?
                    .to_owned();
                let png = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, Fail> {
                    let decoded = STANDARD
                        .decode(raw.as_bytes())
                        .map_err(|_| TurnError::bad("图片数据无效"))?;
                    let img = image::load_from_memory(&decoded)
                        .map_err(|_| TurnError::bad("图片数据无效"))?;
                    let mut out = Cursor::new(Vec::new());
                    img.write_to(&mut out, image::ImageFormat::Png)
                        .map_err(|_| TurnError::bad("图片数据无效"))?;
                    Ok(out.into_inner())
                })
                .await
                .map_err(|_| super::unavailable())??;
                control
                    .shell
                    .writeClipboardImage(png)
                    .await
                    .map_err(|msg| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, msg))?;
            } else if let Some(text) = input.get("text").and_then(Value::as_str) {
                let encodedLen = serde_json::to_string(text).map_or(usize::MAX, |s| s.len());
                if encodedLen > maxClipboardTextBytes {
                    return Err(
                        TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "复制内容过大").into(),
                    );
                }
                control
                    .shell
                    .writeClipboardText(text.to_owned())
                    .await
                    .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "系统剪贴板操作失败"))?;
            } else {
                return Err(TurnError::bad("缺少剪贴板内容").into());
            }
            Ok(Out::Data(Value::Null))
        }
        Op::SelectDirectory => {
            let selected = control.shell.selectDirectory().await.map_err(|_| {
                TurnError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "无法打开本机文件夹选择器，请重试",
                )
            })?;
            let directory = match selected {
                Some(path) => {
                    let canonical =
                        tokio::task::spawn_blocking(move || coda_core::path::canonicalizePath(&path))
                            .await
                            .map_err(|_| super::unavailable())?
                            .map_err(|_| {
                                TurnError::new(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    "无法打开本机文件夹选择器，请重试",
                                )
                            })?;
                    Some(canonical.to_string_lossy().into_owned())
                }
                None => None,
            };
            Ok(Out::Data(json!({ "directory": directory })))
        }
        Op::SelectSaveFile => {
            let input = super::input(parts, body).await?;
            let fileName = match input.get("fileName").and_then(Value::as_str) {
                Some(name) if validSaveFileName(name) => name.to_owned(),
                _ => return Err(invalidField("fileName")),
            };
            let _guard = control.saveDialog.lockDialog()?;
            let selected = control
                .shell
                .selectSaveFile(fileName)
                .await
                .map_err(|msg| TurnError::new(StatusCode::BAD_REQUEST, format!("选择保存位置失败：{msg}")))?;
            let Some(path) = selected else {
                return Ok(Out::Data(json!({ "token": null })));
            };
            let raw = path.to_string_lossy();
            if !path.is_absolute() || hasExtendedControlChars(&raw) {
                return Err(TurnError::bad("另存为窗口返回了无效的文件路径").into());
            }
            let token = control.saveDialog.issueToken(path);
            Ok(Out::Data(json!({ "token": token })))
        }
        Op::WindowOpen => {
            let input = super::input(parts, body).await?;
            let request = parseModuleWindowOpen(&input)?;
            control
                .shell
                .openModuleWindow(request)
                .await
                .map_err(windowShellError)?;
            Ok(Out::Data(Value::Null))
        }
        Op::WindowFocus => {
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["module"])?;
            let module = windowTarget(&input, "module", true)?;
            control
                .shell
                .focusModuleWindow(module)
                .map_err(windowShellError)?;
            Ok(Out::Data(Value::Null))
        }
        Op::WindowClose => {
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["module", "hold"])?;
            let module = windowTarget(&input, "module", false)?;
            // `hold`：页面接手 / 放弃关闭请求（true 时走离开流程期间重复点关闭不再强制关窗，false 时清除），不关闭窗口。
            match input.get("hold") {
                None => control.shell.closeModuleWindow(module),
                Some(Value::Bool(hold)) => control.shell.holdModuleWindowClose(module, *hold),
                Some(_) => return Err(invalidField("hold")),
            }
            .map_err(windowShellError)?;
            Ok(Out::Data(Value::Null))
        }
        Op::NotificationPermission => {
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["request"])?;
            let request = match input.get("request") {
                None => false,
                Some(Value::Bool(request)) => *request,
                Some(_) => return Err(invalidField("request")),
            };
            let permission = control
                .shell
                .notificationPermission(request)
                .await
                .unwrap_or("unsupported");
            Ok(Out::Data(json!({ "permission": permission })))
        }
        Op::NotificationShow => {
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["title", "body", "silent"])?;
            let title = match input.get("title").and_then(Value::as_str).map(str::trim) {
                Some(title)
                    if !title.is_empty() && title.chars().count() <= maxNotificationTitleChars =>
                {
                    title.to_owned()
                }
                _ => return Err(invalidField("title")),
            };
            let body = match input.get("body") {
                None | Some(Value::Null) => None,
                Some(Value::String(body)) if body.chars().count() <= maxNotificationBodyChars => {
                    Some(body.trim().to_owned()).filter(|body| !body.is_empty())
                }
                Some(_) => return Err(invalidField("body")),
            };
            let silent = match input.get("silent") {
                None => true,
                Some(Value::Bool(silent)) => *silent,
                Some(_) => return Err(invalidField("silent")),
            };
            control
                .shell
                .showNotification(title, body, silent)
                .await
                .map_err(|msg| TurnError::new(StatusCode::CONFLICT, msg))?;
            Ok(Out::Data(Value::Null))
        }
        Op::WindowList => Ok(Out::Data(
            json!({ "windows": control.shell.listModuleWindows() }),
        )),
        Op::WindowPost => {
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["target", "message"])?;
            let target = windowTarget(&input, "target", true)?;
            let message = input.get("message").ok_or_else(|| invalidField("message"))?;
            let encodedLen = serde_json::to_vec(message).map_or(usize::MAX, |bytes| bytes.len());
            if encodedLen > maxWindowMessageBytes {
                return Err(TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "窗口消息过大").into());
            }
            control
                .shell
                .postWindowMessage(target, message.clone())
                .map_err(windowShellError)?;
            Ok(Out::Data(Value::Null))
        }
        Op::MusicPulse
        | Op::StartupGet
        | Op::StartupSet
        | Op::WorkspaceSelectDirectory
        | Op::SaveFile => Err(super::unavailable()),
    }
}

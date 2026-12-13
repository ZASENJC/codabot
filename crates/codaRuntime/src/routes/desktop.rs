//! N4-C：外壳交互（窗口、剪贴板、开发者工具、音乐律动、协议链接、页面就绪、文件与目录对话框、系统通知）。
//! 全部能力经 `Shell` trait 直接调用桌面外壳，不经 Bun。
mod clipboard;
mod startup;

use super::{
    Caller, Control, Fail, ModuleWindowOpen, Out, Shell, WindowBounds, files::fsPath, guard,
    invalidField, isModuleWindowId, queryMap, text,
};
use crate::turn::TurnError;
use axum::{
    body::{Body, to_bytes},
    http::{HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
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
        return Err("安装链接格式错误，应为 coda://install?type=node&url=编码后的下载地址".into());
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
        return Err(format!(
            "下载地址缺少文件名，请提供文件直链，例如 {example}"
        ));
    }
    if fileName.encode_utf16().count() > 128 {
        return Err("插件文件名不能超过 128 个字符".into());
    }
    if !pattern.is_match(&fileName) {
        return Err(if pluginType == "skill" {
            format!("插件文件名或扩展名与 {pluginType} 类型不符；支持 {example}")
        } else {
            format!("插件文件名或扩展名与 {pluginType} 类型不符；须使用小驼峰命名，例如 {example}")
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

/// 模块独立窗口 ID（`work` / `harness` / `science` / `news`）；`allowMain` 时另接受 `"main"`。
fn windowTarget<'a>(
    input: &'a Map<String, Value>,
    key: &str,
    allowMain: bool,
) -> Result<&'a str, Fail> {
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
    super::strictObject(fields, &["x", "y", "width", "height"])
        .map_err(|_| invalidField("bounds"))?;
    let bounds: WindowBounds =
        serde_json::from_value(raw.clone()).map_err(|_| invalidField("bounds"))?;
    let inRange = |v: f64| v.is_finite() && v.abs() <= maxWindowCoordinate;
    let valid = inRange(bounds.x)
        && inRange(bounds.y)
        && inRange(bounds.width)
        && inRange(bounds.height)
        && bounds.width > 0.0
        && bounds.height > 0.0;
    valid
        .then_some(Some(bounds))
        .ok_or_else(|| invalidField("bounds"))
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

fn shellConflict(msg: String) -> Fail {
    TurnError::new(StatusCode::CONFLICT, msg).into()
}

fn optionalBool(input: &Map<String, Value>, key: &str) -> Result<Option<bool>, Fail> {
    match input.get(key) {
        None => Ok(None),
        Some(Value::Bool(v)) => Ok(Some(*v)),
        Some(_) => Err(invalidField(key)),
    }
}

fn musicPulse(shell: &dyn Shell) -> Result<Out, Fail> {
    let Some(rx) = shell.subscribeMusicPulse() else {
        return Err(TurnError::new(StatusCode::CONFLICT, "当前系统不支持音乐律动").into());
    };
    let stream = futures_util::stream::unfold(
        (rx, tokio::time::interval(Duration::from_secs(20)), false),
        |(mut rx, mut heartbeat, started)| async move {
            if !started {
                heartbeat.reset();
                return Some((
                    Ok::<Bytes, std::convert::Infallible>(Bytes::from_static(b": connected\n\n")),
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
    Ok(Out::Raw(response))
}

async fn selectDirectory(shell: &dyn Shell) -> Result<Option<String>, Fail> {
    let failed = || {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "无法打开本机文件夹选择器，请重试",
        )
    };
    let Some(path) = shell.selectDirectory().await.map_err(|_| failed())? else {
        return Ok(None);
    };
    let canonical = tokio::task::spawn_blocking(move || coda_core::path::canonicalizePath(&path))
        .await
        .map_err(|_| super::unavailable())?
        .map_err(|_| failed())?;
    Ok(Some(canonical.to_string_lossy().into_owned()))
}

async fn selectSaveFile(control: &Control, input: Map<String, Value>) -> Result<Out, Fail> {
    let fileName = match input.get("fileName").and_then(Value::as_str) {
        Some(name) if validSaveFileName(name) => name.to_owned(),
        _ => return Err(invalidField("fileName")),
    };
    let _guard = control.saveDialog.lockDialog()?;
    let selected = control
        .shell
        .selectSaveFile(fileName)
        .await
        .map_err(|msg| {
            TurnError::new(StatusCode::BAD_REQUEST, format!("选择保存位置失败：{msg}"))
        })?;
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

async fn saveFile(dialog: &SaveDialog, parts: &Parts, body: Body) -> Result<Out, Fail> {
    let query = queryMap(parts);
    let token = text(&query, "token", 1, 200)?;
    let bytes = saveFileRawBody(parts, body).await?;
    let Some(path) = dialog.consumeToken(token) else {
        return Err(TurnError::bad("保存位置已过期，请重新选择保存位置").into());
    };
    tokio::task::spawn_blocking(move || {
        let _guard = fsPath::writeLock(&[&path])?;
        fsPath::writeAtomicMode(&path, &bytes, false, 0o644)
    })
    .await
    .map_err(|_| super::unavailable())??;
    Ok(Out::Data(json!({ "saved": true })))
}

fn closeWindow(shell: &dyn Shell, input: Map<String, Value>) -> Result<Out, Fail> {
    super::strictObject(&input, &["module", "hold"])?;
    let module = windowTarget(&input, "module", false)?;
    // hold 让页面接手或放弃关闭请求，不直接关闭窗口。
    match optionalBool(&input, "hold")? {
        None => shell.closeModuleWindow(module),
        Some(hold) => shell.holdModuleWindowClose(module, hold),
    }
    .map_err(shellConflict)?;
    Ok(Out::Data(Value::Null))
}

fn postWindowMessage(shell: &dyn Shell, mut input: Map<String, Value>) -> Result<Out, Fail> {
    super::strictObject(&input, &["target", "message"])?;
    let target = windowTarget(&input, "target", true)?.to_owned();
    let message = input
        .remove("message")
        .ok_or_else(|| invalidField("message"))?;
    if message["type"] == "botWorkbench" {
        return Err(TurnError::forbidden("工作台接续通知只由宿主签发").into());
    }
    let encodedLen = serde_json::to_vec(&message).map_or(usize::MAX, |bytes| bytes.len());
    if encodedLen > maxWindowMessageBytes {
        return Err(TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "窗口消息过大").into());
    }
    shell
        .postWindowMessage(&target, message)
        .map_err(shellConflict)?;
    Ok(Out::Data(Value::Null))
}

async fn showNotification(shell: &dyn Shell, input: Map<String, Value>) -> Result<Out, Fail> {
    super::strictObject(&input, &["title", "body", "silent"])?;
    let title = match input.get("title").and_then(Value::as_str).map(str::trim) {
        Some(title) if !title.is_empty() && title.chars().count() <= maxNotificationTitleChars => {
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
    let silent = optionalBool(&input, "silent")?.unwrap_or(true);
    shell
        .showNotification(title, body, silent)
        .await
        .map_err(shellConflict)?;
    Ok(Out::Data(Value::Null))
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    match op {
        Op::MusicPulse => guard::pageRequest(caller)?,
        Op::WorkspaceSelectDirectory => {
            if !caller.localClient {
                return Ok(Out::Data(json!({ "native": false, "directory": null })));
            }
            if !caller.localOwner {
                return Err(TurnError::forbidden("仅允许本机页面选择目录").into());
            }
        }
        _ => guard::desktopPost(caller)?,
    }

    let shell = control.shell.as_ref();
    match op {
        Op::MusicPulse => musicPulse(shell),
        Op::WorkspaceSelectDirectory => Ok(Out::Data(
            json!({ "native": true, "directory": selectDirectory(shell).await? }),
        )),
        Op::SelectDirectory => Ok(Out::Data(
            json!({ "directory": selectDirectory(shell).await? }),
        )),
        Op::SelectSaveFile => selectSaveFile(control, super::input(parts, body).await?).await,
        Op::SaveFile => saveFile(&control.saveDialog, parts, body).await,
        Op::StartupGet | Op::StartupSet => {
            if !caller.localOwner {
                return Err(TurnError::forbidden("仅允许本机客户端管理后台常驻设置").into());
            }
            let _guard = control.startupLock.lock().await;
            let change = if op == Op::StartupSet {
                Some(super::input(parts, body).await?)
            } else {
                None
            };
            startup::handle(control, change).await
        }
        Op::ClipboardRead => clipboard::read(shell, super::input(parts, body).await?).await,
        Op::ClipboardWrite => clipboard::write(shell, super::input(parts, body).await?).await,
        Op::Activate => {
            shell.activateWindow();
            Ok(Out::Data(Value::Null))
        }
        Op::DevTools => {
            shell
                .openDevTools()
                .map_err(|msg| TurnError::forbidden(&msg))?;
            Ok(Out::Raw(StatusCode::NO_CONTENT.into_response()))
        }
        Op::Ready => {
            let input = super::input(parts, body).await?;
            let failed = optionalBool(&input, "failed")?.unwrap_or(false);
            shell
                .pageReady(failed)
                .await
                .map_err(|msg| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, msg))?;
            Ok(Out::Raw(StatusCode::NO_CONTENT.into_response()))
        }
        Op::OpenUrl => {
            let input = super::input(parts, body).await?;
            let url = text(&input, "url", 1, 8192)?;
            let parsed = parseProtocolUrl(url).map_err(|msg| TurnError::bad(&msg))?;
            shell
                .dispatchProtocol(parsed.action, parsed.detail)
                .map_err(|msg| TurnError::bad(&msg))?;
            Ok(Out::Data(Value::Null))
        }
        Op::NotificationPermission => {
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["request"])?;
            let request = optionalBool(&input, "request")?.unwrap_or(false);
            let permission = shell
                .notificationPermission(request)
                .await
                .unwrap_or("unsupported");
            Ok(Out::Data(json!({ "permission": permission })))
        }
        Op::NotificationShow => showNotification(shell, super::input(parts, body).await?).await,
        Op::WindowList => Ok(Out::Data(json!({ "windows": shell.listModuleWindows() }))),
        Op::WindowOpen => {
            let input = super::input(parts, body).await?;
            let request = parseModuleWindowOpen(&input)?;
            shell
                .openModuleWindow(request)
                .await
                .map_err(shellConflict)?;
            Ok(Out::Data(Value::Null))
        }
        Op::WindowFocus => {
            let input = super::input(parts, body).await?;
            super::strictObject(&input, &["module"])?;
            shell
                .focusModuleWindow(windowTarget(&input, "module", true)?)
                .map_err(shellConflict)?;
            Ok(Out::Data(Value::Null))
        }
        Op::WindowClose => closeWindow(shell, super::input(parts, body).await?),
        Op::WindowPost => postWindowMessage(shell, super::input(parts, body).await?),
    }
}

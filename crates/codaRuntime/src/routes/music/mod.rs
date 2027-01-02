//! N4-F：音乐目录、伙伴连接、上传、网易云取词与日文歌词静态资源的原生入口（14 条）。
//! 在线云端请求只经 `coda_core::desktopAccount` 的受信代发；工作区路径、配对来源内部文件保护与写队列锁复用 N4-B。
pub(crate) mod manifest;
mod netease;
mod service;
pub(crate) mod upload;
pub(crate) mod works;

pub(crate) use netease::NeteaseCache;

use super::{
    Caller, Control, Fail, Out,
    files::{fsPath, pairedGuard, sendFile},
    invalidField, text,
};
use crate::{media::service::MusicRequest, request::RequestSource, turnError::TurnError};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
};
use coda_core::oidc::Tenant;
use manifest::{isValidUuid, parseTenant, publicMusicConfig, readProject, safeInt};
use serde_json::{Map, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    BilibiliExtract,
    BilibiliResolve,
    Config,
    ConnectionDisconnect,
    ConnectionStart,
    ConnectionStatus,
    LyricsAsset,
    Prepare,
    Search,
    UploadContent,
    UploadCreate,
    UploadRemove,
    UploadStatus,
    Works,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/ai/music/bilibili/extract" if post => Self::BilibiliExtract,
            "/api/ai/music/bilibili/resolve" if post => Self::BilibiliResolve,
            "/api/ai/music/config" if get => Self::Config,
            "/api/ai/music/connection/disconnect" if post => Self::ConnectionDisconnect,
            "/api/ai/music/connection/start" if post => Self::ConnectionStart,
            "/api/ai/music/connection/status" if get => Self::ConnectionStatus,
            "/api/ai/music/prepare" if post => Self::Prepare,
            "/api/ai/music/search" if get => Self::Search,
            "/api/ai/music/uploads/content" if post => Self::UploadContent,
            "/api/ai/music/uploads/create" if post => Self::UploadCreate,
            "/api/ai/music/uploads/remove" if post => Self::UploadRemove,
            "/api/ai/music/uploads/status" if post => Self::UploadStatus,
            "/api/ai/music/works" if get => Self::Works,
            other if get => {
                let rest = other.strip_prefix("/api/ai/music/lyrics/")?;
                if rest.is_empty() || rest.contains('/') {
                    return None;
                }
                Self::LyricsAsset
            }
            _ => return None,
        })
    }

    /// 除静态歌词词典（`public, max-age=3600`）外，其余 13 条成功时均带 `Cache-Control: no-store`。
    pub(super) fn noStore(self) -> bool {
        self != Self::LyricsAsset
    }
}

fn percentDecode(raw: &str) -> Option<String> {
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

fn optionalTenant(input: &Map<String, Value>) -> Result<Option<Tenant>, Fail> {
    match input.get("siteId") {
        None => Ok(None),
        Some(value) => parseTenant(value)
            .map(Some)
            .ok_or_else(|| invalidField("siteId")),
    }
}

/// 音源要配哪个音乐模型用。归那个模型所属的账号保管，不给时归主账号。
fn optionalModel(input: &Map<String, Value>) -> Result<Option<String>, Fail> {
    match input.get("modelId") {
        None => Ok(None),
        Some(_) => Ok(Some(text(input, "modelId", 1, 256)?.to_owned())),
    }
}

fn requireUuid<'a>(input: &'a Map<String, Value>, key: &str) -> Result<&'a str, Fail> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| isValidUuid(s))
        .ok_or_else(|| invalidField(key))
}

async fn guardPaired(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
    isUploadCreate: bool,
) -> Result<(), Fail> {
    if !matches!(caller.source, RequestSource::Paired(_)) {
        return Ok(());
    }
    let bots = control.bots.clone();
    let data = control.data.clone();
    let caller = caller.clone();
    let input = input.clone();
    tokio::task::spawn_blocking(move || {
        pairedGuard::checkMusic(&bots, &data, &caller, &input, isUploadCreate)
    })
    .await
    .map_err(|_| super::unavailable())?
}

async fn serveLyrics(control: &Control, parts: &Parts) -> Result<Out, Fail> {
    let rawSegment = parts.uri.path().split('/').next_back().unwrap_or_default();
    let decoded = percentDecode(rawSegment).ok_or_else(|| invalidField("asset"))?;
    let asset = match decoded.as_str() {
        "jaHomophones.txt" => "jaHomophones.txt",
        "jaReadingsV1.txt" => "jaReadingsV1.txt",
        "jaCostsV1.bin" => "jaCostsV1.bin",
        _ => return Err(invalidField("asset")),
    };
    let root = control
        .lyricsRoot()
        .ok_or_else(|| fsPath::fail(axum::http::StatusCode::NOT_FOUND, "歌词资源不存在"))?;
    let mut extra = HeaderMap::new();
    extra.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=3600"),
    );
    let response = sendFile::send(root.join(asset), &parts.method, &parts.headers, extra).await?;
    Ok(Out::Raw(response))
}

async fn resolveCanonicalWorkspace(
    control: &Control,
    caller: &Caller,
    directory: &str,
) -> Result<std::path::PathBuf, Fail> {
    let dir = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    tokio::task::spawn_blocking(move || fsPath::canonical(&dir))
        .await
        .map_err(|_| super::unavailable())?
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    if op == Op::LyricsAsset {
        return serveLyrics(control, parts).await;
    }

    let input = super::input(parts, body).await?;
    guardPaired(control, caller, &input, op == Op::UploadCreate).await?;

    let data = match op {
        Op::Search | Op::Prepare => netease::handle(op, control, caller, &input).await?,
        Op::UploadCreate => upload::create(control, caller, &input).await?,
        Op::Config => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let (_manifest, effectiveSite) =
                readProject(&dir, siteId, control.account.as_ref()).await?;
            let sourceUpload = control.media.musicSourceUpload(effectiveSite, None, None)
                .await.unwrap_or(false);
            publicMusicConfig(sourceUpload, service::audioEnabled(&control.data, &control.settings))
        }
        Op::ConnectionStatus
        | Op::ConnectionDisconnect
        | Op::Works
        | Op::BilibiliResolve
        | Op::BilibiliExtract => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let request = match op {
                Op::Works => MusicRequest::Works,
                Op::BilibiliResolve => MusicRequest::BilibiliResolve {
                    input: text(&input, "input", 1, 4096)?.to_owned(),
                    modelId: optionalModel(&input)?,
                },
                Op::BilibiliExtract => MusicRequest::BilibiliExtract {
                    leaseClient: parts.headers.get("x-coda-lease")
                        .and_then(|value| value.to_str().ok()).map(str::to_owned),
                    requestId: requireUuid(&input, "requestId")?.to_owned(),
                    id: text(&input, "id", 1, 256)?.to_owned(),
                    page: input
                        .get("page")
                        .and_then(safeInt)
                        .filter(|&n| n >= 1)
                        .ok_or_else(|| invalidField("page"))?,
                    modelId: optionalModel(&input)?,
                },
                Op::ConnectionStatus | Op::ConnectionDisconnect => MusicRequest::ConnectionStatus,
                _ => return Err(super::unavailable()),
            };
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let tools = (control.data.clone(), control.settings.clone());
            service::execute(dir, siteId, &control.media, Some(&tools), request).await?
        }
        Op::ConnectionStart => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let _ = readProject(&dir, siteId, control.account.as_ref()).await?;
            return Err(
                TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "音乐伙伴连接暂未开放").into(),
            );
        }
        Op::UploadContent | Op::UploadStatus | Op::UploadRemove => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let requestId = requireUuid(&input, "requestId")?.to_owned();
            let dir = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
            let request = if op == Op::UploadRemove {
                MusicRequest::UploadRemove(requestId)
            } else {
                MusicRequest::UploadStatus(requestId)
            };
            service::execute(dir, siteId, &control.media, None, request).await?
        }
        Op::LyricsAsset => return Err(super::unavailable()),
    };

    Ok(Out::Data(data))
}

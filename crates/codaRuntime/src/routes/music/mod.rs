//! N4-F：音乐目录、伙伴连接、上传、网易云取词与日文歌词静态资源的原生入口（14 条）。
//! 旧实现见 `apps/desktop/server/src/routes/ai/music/`、`utils/desktop/music.ts`、`utils/music/` 与 `@coda/music-server`。
//! 在线云端请求只经 `coda_core::desktopAccount` 的受信代发；工作区路径、配对来源内部文件保护与写队列锁复用 N4-B。
pub(crate) mod manifest;
mod netease;
pub(crate) mod upload;
pub(crate) mod works;

pub(crate) use netease::NeteaseCache;

use super::{
    Caller, Control, Fail,
    files::{fsPath, pairedGuard, sendFile},
    invalidField, text,
};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    response::Response,
};
use coda_core::{desktopAccount::WorkbenchCloudAction, oidc::Tenant};
use manifest::{
    ProjectOrigin, accountFail, authority, conflict, isValidUuid, parseTenant, publicMusicConfig,
    readProject, safeInt,
};
use serde_json::{Map, Value, json};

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

pub(super) enum Out {
    Data(Value),
    Raw(Response),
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
            let models = control
                .media
                .listMediaModels(None, Some(effectiveSite), false, false)
                .await;
            let sourceUpload = models.iter().any(|m| {
                m["type"].as_str() == Some("audio")
                    && m.get("customProviderId").is_none()
                    && m["music"]["sources"]["upload"].as_bool() == Some(true)
            });
            publicMusicConfig(sourceUpload)
        }
        Op::ConnectionStatus => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let _ = readProject(&dir, siteId, control.account.as_ref()).await?;
            json!({ "configured": false, "connected": false })
        }
        Op::ConnectionStart => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let _ = readProject(&dir, siteId, control.account.as_ref()).await?;
            return Err(TurnError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "音乐伙伴连接暂未开放",
            )
            .into());
        }
        Op::ConnectionDisconnect => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let _ = readProject(&dir, siteId, control.account.as_ref()).await?;
            json!({ "configured": false, "connected": false })
        }
        Op::Works => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let (manifest, effectiveSite) =
                readProject(&dir, siteId, control.account.as_ref()).await?;
            if manifest.origin == ProjectOrigin::Cloud && manifest.siteId.is_none() {
                return Err(conflict("工程尚未绑定，请先联网准备工程"));
            }
            let _ = authority(control)?.me().await.map_err(accountFail)?;
            let projectId = manifest.projectId;
            tokio::task::spawn_blocking(move || works::list(&dir, &projectId, effectiveSite))
                .await
                .map_err(|_| super::unavailable())??
        }
        Op::BilibiliResolve => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let link = text(&input, "input", 1, 4096)?.to_owned();
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let (manifest, effectiveSite) =
                readProject(&dir, siteId, control.account.as_ref()).await?;
            if manifest.origin == ProjectOrigin::Cloud && manifest.siteId.is_none() {
                return Err(conflict("工程尚未绑定，请先联网准备工程"));
            }
            authority(control)?
                .workbenchCloudJson(
                    effectiveSite,
                    WorkbenchCloudAction::MusicBilibiliResolve,
                    json!({
                        "input": link,
                        "projectId": manifest.projectId,
                    }),
                )
                .await
                .map_err(accountFail)?
        }
        Op::BilibiliExtract => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let requestId = requireUuid(&input, "requestId")?.to_owned();
            let id = text(&input, "id", 1, 256)?.to_owned();
            let page = input
                .get("page")
                .and_then(safeInt)
                .filter(|&n| n >= 1)
                .ok_or_else(|| invalidField("page"))?;
            let dir = resolveCanonicalWorkspace(control, caller, directory).await?;
            let (manifest, effectiveSite) =
                readProject(&dir, siteId, control.account.as_ref()).await?;
            if manifest.origin == ProjectOrigin::Cloud && manifest.siteId.is_none() {
                return Err(conflict("工程尚未绑定，请先联网准备工程"));
            }
            authority(control)?
                .workbenchCloudJson(
                    effectiveSite,
                    WorkbenchCloudAction::MusicBilibiliExtract,
                    json!({
                        "requestId": requestId,
                        "id": id,
                        "page": page,
                        "projectId": manifest.projectId,
                    }),
                )
                .await
                .map_err(accountFail)?
        }
        Op::UploadContent | Op::UploadStatus => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let requestId = requireUuid(&input, "requestId")?.to_owned();
            let dir = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
            upload::statusInDirectory(dir, requestId, siteId, control.account.as_ref()).await?
        }
        Op::UploadRemove => {
            let directory = text(&input, "directory", 1, 4096)?;
            let siteId = optionalTenant(&input)?;
            let requestId = requireUuid(&input, "requestId")?.to_owned();
            let dir = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
            upload::removeInDirectory(dir, requestId, siteId, control.account.as_ref()).await?
        }
        Op::LyricsAsset => return Err(super::unavailable()),
    };

    Ok(Out::Data(data))
}

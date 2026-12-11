//! 通用文档引擎会话路由族 `/api/docs/*`（D0c 最小集：7 条路由）。
//!
//! 受 `#[cfg(feature = "docsSession")]` 门控（`product-bot` / `product-work` / `product-science` 启用，
//! `product-harness` 与移动端精简构建不链接）。
//! 路由与守卫遵循 `docs/codaDocsDesign.md` §4.1 与 `docs/codaDocsCoreDesign.md` §6：
//! - `POST /api/docs/open`：`devicePolicy` + `resolveWorkspace` + `pairedGuard` + `LockKind::Read`；
//! - `POST /api/docs/close`：会话归属校验；
//! - `POST /api/docs/readRange`：会话归属校验；
//! - `GET  /api/docs/asset`：会话归属校验 + 二进制直出 + `nosniff` + 拒绝 SVG/HTML；
//! - `POST /api/docs/patch`：会话归属校验 + 单一写者队列 + `sessionVersion` 乐观校验；
//! - `POST /api/docs/save`：会话归属校验 + `Leases::assertWrite` + `WriteQueue(LockKind::Write)` CAS + 首次原件备份；
//! - `GET  /api/docs/events`：会话归属过滤的多路复用 NDJSON 事件流 + 2 秒外部改盘检测。

use super::{
    Caller, Control, Fail, Out, files, guard, input as parseJsonInput, invalidField, queryMap,
    workspace,
};
use crate::{
    dispatch::RequestSource,
    events::{self, StreamKind},
    turn::TurnError,
};
use axum::{
    body::Body,
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    response::Response,
};
use bytes::Bytes;
use coda_docs::{
    error::DocError,
    session::{
        DocEvent, DocOp, DocSaveMode, DocSource, OpOrigin, OpenWorkspaceInput, PatchSessionInput,
        RenderTileInput, SaveSessionInput, SearchSessionInput,
    },
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;

const maxSessionIdLen: usize = 128;
const maxRelPathLen: usize = 4096;
const maxAssetIdLen: usize = 1024;
const maxPasswordLen: usize = 256;
const maxSearchQueryLen: usize = 512;
const externalChangePollInterval: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Open,
    Close,
    ReadRange,
    Tile,
    Asset,
    Patch,
    Save,
    Search,
    Events,
}

impl Op {
    /// `path` 已由 `Route::lookup` 去掉末尾斜杠并转为小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/docs/open" if post => Self::Open,
            "/api/docs/close" if post => Self::Close,
            "/api/docs/readrange" if post => Self::ReadRange,
            "/api/docs/tile" if get => Self::Tile,
            "/api/docs/asset" if get => Self::Asset,
            "/api/docs/patch" if post => Self::Patch,
            "/api/docs/save" if post => Self::Save,
            "/api/docs/search" if post => Self::Search,
            "/api/docs/events" if get => Self::Events,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        !matches!(self, Self::Events | Self::Asset | Self::Tile)
    }
}

/// 根据已认证 `RequestSource` 派生会话归属键，绝不采信请求头或请求体里的声明身份。
fn callerOwnerKey(caller: &Caller) -> String {
    match &caller.source {
        RequestSource::Local => "local".to_owned(),
        RequestSource::Relay(id) => format!("relay:{id}"),
        RequestSource::Paired(id) => format!("paired:{id}"),
    }
}

fn docFail(err: DocError) -> Fail {
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let data = match err.data.map(|b| *b) {
        Some(Value::Object(mut obj)) => {
            if !err.code.is_empty() {
                obj.entry("code")
                    .or_insert_with(|| Value::String(err.code.clone()));
            }
            Some(Box::new(Value::Object(obj)))
        }
        Some(other) => Some(Box::new(other)),
        None => None,
    };
    Fail {
        error: TurnError {
            status,
            message: err.message,
            code: (!err.code.is_empty()).then_some(err.code),
        },
        data,
    }
}

fn reqString<'a>(map: &'a Map<String, Value>, key: &str, maxLen: usize) -> Result<&'a str, Fail> {
    let Some(Value::String(raw)) = map.get(key) else {
        return Err(invalidField(key));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > maxLen {
        return Err(invalidField(key));
    }
    Ok(trimmed)
}

fn validateSessionId(id: &str) -> Result<&str, Fail> {
    if (1..=maxSessionIdLen).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Ok(id)
    } else {
        Err(invalidField("sessionId"))
    }
}

fn extractLeaseHeader(parts: &Parts) -> Option<String> {
    parts
        .headers
        .get("x-coda-lease")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// 若目标工作区正好是 `~/.coda`，允许回退使用宿主级 `sessionClient`（与 `routes/files` 对齐）。
fn effectiveLeaseClient(
    control: &Control,
    workspaceRoot: Option<&Path>,
    headerLease: Option<String>,
) -> Option<String> {
    if let Some(lease) = headerLease {
        return Some(lease);
    }
    let root = workspaceRoot?;
    if coda_core::path::canonicalizePath(control.botsDir())
        .ok()
        .is_some_and(|home| {
            coda_core::path::isSameOrWithinPath(&home, root)
                && coda_core::path::isSameOrWithinPath(root, &home)
        })
    {
        Some(control.desktopHost.sessionClient().to_owned())
    } else {
        None
    }
}

fn toOut(value: &impl serde::Serialize) -> Result<Out, Fail> {
    serde_json::to_value(value)
        .map(Out::Data)
        .map_err(|_| super::unavailable())
}

pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    if matches!(op, Op::Asset | Op::Tile | Op::Events) {
        guard::pageRequest(caller)?;
    } else {
        guard::appRequest(caller)?;
    }
    if control.desktopHost.isMobile() {
        return Err(docFail(DocError::new(
            400,
            "UNSUPPORTED_PLATFORM",
            "当前平台不支持原生文档会话",
        )));
    }

    let ownerKey = callerOwnerKey(caller);
    let manager = control.docsManager();

    match op {
        Op::Open => {
            let input = parseJsonInput(parts, body).await?;
            let password = match input.get("password") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s.len() <= maxPasswordLen => Some(s.clone()),
                _ => return Err(invalidField("password")),
            };
            let sourceVal = input
                .get("source")
                .cloned()
                .ok_or_else(|| invalidField("source"))?;
            let source: DocSource =
                serde_json::from_value(sourceVal).map_err(|_| invalidField("source"))?;
            match source {
                DocSource::WorkspaceFile { directory, path } => {
                    let relPath = path.trim();
                    if relPath.is_empty() || relPath.len() > maxRelPathLen {
                        return Err(invalidField("source.path"));
                    }
                    let root: PathBuf = workspace::resolveWorkspace(
                        control.dataDir(),
                        control.botsDir(),
                        caller,
                        &directory,
                    )?;
                    workspace::avatarDirectoryGuard(control.botsDir(), caller, &directory)?;
                    files::pairedGuard::checkDocPath(
                        control.botsDir(),
                        control.dataDir(),
                        caller,
                        &directory,
                        relPath,
                        false,
                    )?;
                    let opened = manager
                        .openWorkspaceFile(
                            OpenWorkspaceInput {
                                ownerKey,
                                workspaceRoot: root,
                                relPath: relPath.to_owned(),
                                readOnly: false,
                                readOnlyReason: None,
                                password,
                            },
                            None,
                        )
                        .await
                        .map_err(docFail)?;
                    toOut(&opened)
                }
                DocSource::WorkspaceAttachment {
                    workspaceId,
                    attachmentId,
                } => {
                    openWorkspaceAttachment(
                        control,
                        &manager,
                        ownerKey,
                        &workspaceId,
                        &attachmentId,
                        password,
                    )
                    .await
                }
                DocSource::SciencePaper { directory, slug } => {
                    openSciencePaper(control, caller, &manager, ownerKey, &directory, &slug, password)
                        .await
                }
            }
        }
        Op::Close => {
            let input = parseJsonInput(parts, body).await?;
            let sid = validateSessionId(reqString(&input, "sessionId", maxSessionIdLen)?)?;
            let force = input
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let closed = manager
                .closeSession(&ownerKey, sid, force)
                .await
                .map_err(docFail)?;
            toOut(&closed)
        }
        Op::ReadRange => {
            let input = parseJsonInput(parts, body).await?;
            let sid = validateSessionId(reqString(&input, "sessionId", maxSessionIdLen)?)?;
            let range = input
                .get("range")
                .cloned()
                .unwrap_or_else(|| json!({ "section": "docProps" }));
            let data = manager
                .readRange(&ownerKey, sid, range, None)
                .await
                .map_err(docFail)?;
            Ok(Out::Data(data))
        }
        Op::Tile => {
            let query = queryMap(parts);
            let sid = validateSessionId(reqString(&query, "sessionId", maxSessionIdLen)?)?;
            let page = query
                .get("page")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&p| p >= 1)
                .ok_or_else(|| invalidField("page"))?;
            let zoom = query
                .get("zoom")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|z| z.is_finite() && *z > 0.0)
                .unwrap_or(1.0);
            let dpr = query
                .get("dpr")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(1)
                .clamp(1, 3);
            let tileX = query
                .get("tileX")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let tileY = query
                .get("tileY")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let preview = query
                .get("preview")
                .and_then(Value::as_str)
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let format = query
                .get("format")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            if let Some(ref fmt) = format
                && !matches!(
                    fmt.to_ascii_lowercase().as_str(),
                    "rgba" | "png" | "jpeg" | "jpg"
                )
            {
                return Err(invalidField("format"));
            }

            let tile = manager
                .renderTile(
                    RenderTileInput {
                        ownerKey,
                        sessionId: sid.to_owned(),
                        page,
                        zoom,
                        dpr,
                        tileX,
                        tileY,
                        preview,
                        format,
                    },
                    None,
                )
                .await
                .map_err(docFail)?;

            let mut resp = Response::new(Body::from(tile.bytes));
            *resp.status_mut() = StatusCode::OK;
            let contentType = HeaderValue::from_str(&tile.contentType)
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
            resp.headers_mut().insert(header::CONTENT_TYPE, contentType);
            if let Ok(revVal) = HeaderValue::from_str(&tile.revision) {
                resp.headers_mut().insert(
                    header::HeaderName::from_static("x-doc-revision"),
                    revVal,
                );
            }
            if let Ok(wVal) = HeaderValue::from_str(&tile.width.to_string()) {
                resp.headers_mut().insert(
                    header::HeaderName::from_static("x-tile-width"),
                    wVal,
                );
            }
            if let Ok(hVal) = HeaderValue::from_str(&tile.height.to_string()) {
                resp.headers_mut().insert(
                    header::HeaderName::from_static("x-tile-height"),
                    hVal,
                );
            }
            resp.headers_mut().insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            Ok(Out::Raw(resp))
        }
        Op::Asset => {
            let query = queryMap(parts);
            let sid = validateSessionId(reqString(&query, "sessionId", maxSessionIdLen)?)?;
            let assetId = reqString(&query, "assetId", maxAssetIdLen)?;
            let asset = manager
                .readAsset(&ownerKey, sid, assetId, None)
                .await
                .map_err(docFail)?;

            let mut resp = Response::new(Body::from(asset.bytes));
            *resp.status_mut() = StatusCode::OK;
            let contentType = HeaderValue::from_str(&asset.contentType)
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
            resp.headers_mut().insert(header::CONTENT_TYPE, contentType);
            resp.headers_mut().insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            Ok(Out::Raw(resp))
        }
        Op::Patch => {
            let input = parseJsonInput(parts, body).await?;
            let sid = validateSessionId(reqString(&input, "sessionId", maxSessionIdLen)?)?;
            let sessionVersion = input
                .get("sessionVersion")
                .and_then(Value::as_u64)
                .ok_or_else(|| invalidField("sessionVersion"))?;
            let transaction = match input.get("transaction") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s.len() <= 128 => Some(s.clone()),
                _ => return Err(invalidField("transaction")),
            };
            let opsVal = input.get("ops").cloned().ok_or_else(|| invalidField("ops"))?;
            let ops: Vec<DocOp> =
                serde_json::from_value(opsVal).map_err(|_| invalidField("ops"))?;
            let patched = manager
                .patchSession(
                    PatchSessionInput {
                        ownerKey,
                        sessionId: sid.to_owned(),
                        sessionVersion,
                        transaction,
                        origin: OpOrigin::Human,
                        ops,
                    },
                    None,
                )
                .await
                .map_err(docFail)?;
            toOut(&patched)
        }
        Op::Save => {
            let input = parseJsonInput(parts, body).await?;
            let sid = validateSessionId(reqString(&input, "sessionId", maxSessionIdLen)?)?;
            let modeVal = input
                .get("mode")
                .cloned()
                .unwrap_or_else(|| Value::String("inPlace".to_owned()));
            let mode: DocSaveMode =
                serde_json::from_value(modeVal).map_err(|_| invalidField("mode"))?;
            let targetPath = match input.get("targetPath") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= maxRelPathLen => {
                    Some(s.trim().to_owned())
                }
                _ => return Err(invalidField("targetPath")),
            };
            let overwriteSaveAs = input
                .get("overwrite")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let acceptLossy = input
                .get("acceptLossy")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let headerLease = extractLeaseHeader(parts);
            let wsRoot = manager.workspaceRootForSession(sid, &ownerKey);
            let effectiveTarget = match mode {
                DocSaveMode::InPlace => manager.relPathForSession(sid, &ownerKey),
                DocSaveMode::SaveAs => {
                    if targetPath.is_none() {
                        return Err(invalidField("targetPath"));
                    }
                    targetPath.clone()
                }
            };
            if let (Some(root), Some(target)) = (wsRoot.as_ref(), effectiveTarget.as_deref()) {
                let rootStr = root.to_string_lossy();
                files::pairedGuard::checkDocPath(
                    control.botsDir(),
                    control.dataDir(),
                    caller,
                    &rootStr,
                    target,
                    true,
                )?;
            }
            let leaseClient = effectiveLeaseClient(control, wsRoot.as_deref(), headerLease);
            let saved = manager
                .saveSession(
                    SaveSessionInput {
                        ownerKey,
                        sessionId: sid.to_owned(),
                        mode,
                        targetPath,
                        overwriteSaveAs,
                        acceptLossy,
                        leaseClient,
                    },
                    None,
                )
                .await
                .map_err(docFail)?;
            toOut(&saved)
        }
        Op::Search => {
            let input = parseJsonInput(parts, body).await?;
            let sid = validateSessionId(reqString(&input, "sessionId", maxSessionIdLen)?)?;
            let query = reqString(&input, "query", maxSearchQueryLen)?.to_owned();
            let regex = input
                .get("regex")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let caseSensitive = input
                .get("caseSensitive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let maxHits = input
                .get("maxHits")
                .and_then(Value::as_u64)
                .map(|n| (n as usize).clamp(1, 500))
                .unwrap_or(200);
            let res = manager
                .searchSession(
                    SearchSessionInput {
                        ownerKey,
                        sessionId: sid.to_owned(),
                        query,
                        regex,
                        caseSensitive,
                        maxHits,
                    },
                    None,
                )
                .await
                .map_err(docFail)?;
            Ok(Out::Data(res))
        }
        Op::Events => {
            let (tx, rx) = mpsc::channel::<Bytes>(64);
            let mut sub = manager.eventBus().subscribe();
            let initialOwned: HashSet<String> =
                manager.ownedSessionIds(&ownerKey).into_iter().collect();
            let mgrForTask = Arc::clone(&manager);
            let ownerForTask = ownerKey;
            tokio::spawn(async move {
                let mut knownOwned = initialOwned;
                let mut ticker = tokio::time::interval(externalChangePollInterval);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    tokio::select! {
                        _ = tx.closed() => break,
                        _ = ticker.tick() => {
                            if tx.is_closed() {
                                break;
                            }
                            mgrForTask.pollExternalChanges().await;
                        }
                        recv = sub.recv() => match recv {
                            Ok(event) => {
                                let sid = event.sessionId().to_owned();
                                let ownedNow = mgrForTask.isSessionOwnedBy(&sid, &ownerForTask);
                                if ownedNow {
                                    knownOwned.insert(sid.clone());
                                }
                                let allow = ownedNow
                                    || (matches!(event, DocEvent::Closed { .. })
                                        && knownOwned.remove(&sid));
                                if !allow {
                                    continue;
                                }
                                let Ok(mut line) = serde_json::to_string(&event) else {
                                    continue;
                                };
                                line.push('\n');
                                if tx.send(Bytes::from(line)).await.is_err() {
                                    break;
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            });
            let response = events::pipe(StreamKind::Persistent, rx, || {});
            Ok(Out::Raw(response))
        }
    }
}

#[cfg(feature = "work")]
async fn openWorkspaceAttachment(
    control: &Arc<Control>,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    ownerKey: String,
    workspaceId: &str,
    attachmentId: &str,
    password: Option<String>,
) -> Result<Out, Fail> {
    if workspaceId.trim().is_empty() || workspaceId.len() > 128 {
        return Err(invalidField("source.workspaceId"));
    }
    if attachmentId.trim().is_empty() || attachmentId.len() > 128 {
        return Err(invalidField("source.attachmentId"));
    }
    let hub = control
        .desktopHost
        .workspaceHub()
        .map_err(|_| super::unavailable())?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let (metaFileName, metaMime, bytes) = hub
        .adapter()
        .readAttachmentWithMeta(workspaceId.trim(), attachmentId.trim(), &cancel)
        .await
        .map_err(|err| {
            let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::BAD_REQUEST);
            Fail::from(TurnError {
                status,
                message: err.message,
                code: Some(err.code.to_owned()),
            })
        })?;
    let fileName = resolveAttachmentFileName(attachmentId.trim(), metaFileName, metaMime);
    let opened = manager
        .openReadOnlyAttachment(
            coda_docs::session::OpenAttachmentInput {
                ownerKey,
                attachmentKey: format!("{}:{}", workspaceId.trim(), attachmentId.trim()),
                fileName,
                bytes,
                password,
            },
            None,
        )
        .await
        .map_err(docFail)?;
    toOut(&opened)
}

#[cfg(feature = "work")]
fn resolveAttachmentFileName(
    attachmentId: &str,
    fileName: Option<String>,
    mime: Option<String>,
) -> String {
    if let Some(raw) = fileName
        && let Some(leaf) = Path::new(raw.trim()).file_name().and_then(|s| s.to_str())
        && !leaf.trim().is_empty()
    {
        return leaf.trim().to_owned();
    }
    if let Some(mimeRaw) = mime {
        let norm = coda_docs::format::normalizeMime(&mimeRaw);
        let ext = match norm.as_str() {
            "application/msword" => Some("doc"),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
                Some("docx")
            }
            "application/vnd.openxmlformats-officedocument.wordprocessingml.template" => {
                Some("dotx")
            }
            "application/vnd.ms-word.document.macroenabled.12" => Some("docm"),
            "application/vnd.ms-excel" => Some("xls"),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.template" => Some("xltx"),
            "application/vnd.ms-excel.sheet.macroenabled.12" => Some("xlsm"),
            "application/vnd.ms-excel.sheet.binary.macroenabled.12" => Some("xlsb"),
            "application/vnd.ms-powerpoint" => Some("ppt"),
            "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
                Some("pptx")
            }
            "application/vnd.openxmlformats-officedocument.presentationml.template" => Some("potx"),
            "application/vnd.ms-powerpoint.presentation.macroenabled.12" => Some("pptm"),
            "application/vnd.openxmlformats-officedocument.presentationml.slideshow" => {
                Some("ppsx")
            }
            "application/vnd.ms-powerpoint.slideshow.macroenabled.12" => Some("ppsm"),
            "application/vnd.oasis.opendocument.text" => Some("odt"),
            "application/vnd.oasis.opendocument.spreadsheet" => Some("ods"),
            "application/vnd.oasis.opendocument.presentation" => Some("odp"),
            "application/rtf" | "text/rtf" => Some("rtf"),
            "application/epub+zip" => Some("epub"),
            "text/csv" | "application/csv" => Some("csv"),
            "application/pdf" => Some("pdf"),
            _ => None,
        };
        if let Some(ext) = ext {
            return format!("{attachmentId}.{ext}");
        }
    }
    attachmentId.to_owned()
}

#[cfg(not(feature = "work"))]
async fn openWorkspaceAttachment(
    _control: &Arc<Control>,
    _manager: &Arc<coda_docs::session::DocSessionManager>,
    _ownerKey: String,
    _workspaceId: &str,
    _attachmentId: &str,
    _password: Option<String>,
) -> Result<Out, Fail> {
    Err(docFail(DocError::new(
        400,
        "UNSUPPORTED",
        "当前构建未启用协作空间附件会话",
    )))
}

#[cfg(feature = "science")]
async fn openSciencePaper(
    control: &Arc<Control>,
    caller: &Caller,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    ownerKey: String,
    directory: &str,
    slug: &str,
    password: Option<String>,
) -> Result<Out, Fail> {
    let cleanSlug = slug.trim();
    if cleanSlug.is_empty() || cleanSlug.len() > 96 {
        return Err(invalidField("source.slug"));
    }
    coda_science::workspace::validateSlug(cleanSlug, "slug")
        .map_err(|err| docFail(DocError::bad(err.to_string())))?;
    let root = workspace::resolveWorkspace(control.dataDir(), control.botsDir(), caller, directory)?;
    let rootForMeta = root.clone();
    let slugOwned = cleanSlug.to_owned();
    let meta = tokio::task::spawn_blocking(move || {
        coda_science::workspace::readPaperMeta(&rootForMeta, &slugOwned)
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(|err| docFail(DocError::notFound(err.to_string())))?;

    if let Some(rel) = meta.pdfRelPath.as_deref() {
        files::pairedGuard::checkDocPath(
            control.botsDir(),
            control.dataDir(),
            caller,
            directory,
            rel,
            false,
        )?;
        let opened = manager
            .openWorkspaceFile(
                OpenWorkspaceInput {
                    ownerKey,
                    workspaceRoot: root,
                    relPath: rel.to_owned(),
                    readOnly: true,
                    readOnlyReason: Some("科研文献 PDF 预览为只读模式".to_owned()),
                    password,
                },
                None,
            )
            .await
            .map_err(docFail)?;
        return toOut(&opened);
    }

    if let Some(extPath) = meta.externalPdfPath.as_deref() {
        if !(caller.localOwner && matches!(caller.source, RequestSource::Local)) {
            return Err(docFail(DocError::forbidden(
                "外部 PDF 附件仅限桌面本机访问",
            )));
        }
        let pathBuf = PathBuf::from(extPath.trim());
        if !pathBuf.is_absolute()
            || pathBuf
                .extension()
                .and_then(|s| s.to_str())
                .is_none_or(|e| !e.eq_ignore_ascii_case("pdf"))
        {
            return Err(docFail(DocError::forbidden("外部 PDF 附件路径无效")));
        }
        let fileName = pathBuf
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("paper.pdf")
            .to_owned();
        let opened = manager
            .openReadOnlyPath(
                coda_docs::session::OpenReadOnlyPathInput {
                    ownerKey,
                    sourceKey: format!("science:{}:{cleanSlug}", root.to_string_lossy()),
                    filePath: pathBuf,
                    fileName,
                    readOnlyReason: Some("外部文献 PDF 为只读模式".to_owned()),
                    password,
                },
                None,
            )
            .await
            .map_err(docFail)?;
        return toOut(&opened);
    }

    Err(docFail(DocError::notFound("该文献暂无可用的 PDF 文件")))
}

#[cfg(not(feature = "science"))]
async fn openSciencePaper(
    _control: &Arc<Control>,
    _caller: &Caller,
    _manager: &Arc<coda_docs::session::DocSessionManager>,
    _ownerKey: String,
    _directory: &str,
    _slug: &str,
    _password: Option<String>,
) -> Result<Out, Fail> {
    Err(docFail(DocError::new(
        400,
        "UNSUPPORTED",
        "当前构建未启用科研文献 PDF 会话",
    )))
}

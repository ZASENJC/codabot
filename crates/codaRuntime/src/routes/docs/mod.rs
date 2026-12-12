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
        DocEvent, DocOp, DocRangeOutput, DocSaveMode, DocSource, OpOrigin, OpenWorkspaceInput,
        PatchSessionInput, RenderTileInput, SaveSessionInput, SearchSessionInput,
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
    Create,
    Export,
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
            "/api/docs/create" if post => Self::Create,
            "/api/docs/export" if post => Self::Export,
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
        Some(control.desktopHost.internalClient().to_owned())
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
                    let preview = input.get("preview").and_then(Value::as_bool).unwrap_or(false);
                    let opened = manager
                        .openWorkspaceFile(
                            OpenWorkspaceInput {
                                ownerKey,
                                workspaceRoot: root,
                                relPath: relPath.to_owned(),
                                readOnly: preview,
                                readOnlyReason: preview.then(|| "当前文档以预览方式打开".to_owned()),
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
            let preview = input.get("preview").and_then(Value::as_bool).unwrap_or(false);
            let closed = manager
                .closeSessionRef(&ownerKey, sid, force, preview)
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
            let acceptBin = parts
                .headers
                .get(header::ACCEPT)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.to_ascii_lowercase().contains("application/octet-stream"));
            match manager
                .readRangeWithBinary(&ownerKey, sid, range, acceptBin, None)
                .await
                .map_err(docFail)?
            {
                DocRangeOutput::Json(data) => Ok(Out::Data(data)),
                DocRangeOutput::Binary { contentType, bytes } => {
                    buildBinaryExportResponse(&contentType, bytes)
                }
            }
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
            let mut opsVal = input.get("ops").cloned().ok_or_else(|| invalidField("ops"))?;
            hydratePptWorkspaceImagesInOps(control, caller, &manager, sid, &ownerKey, &mut opsVal)
                .await?;
            let ops: Vec<DocOp> =
                serde_json::from_value(opsVal).map_err(|_| invalidField("ops"))?;
            let patched = manager
                .patchSession(
                    PatchSessionInput {
                        ownerKey,
                        sessionId: sid.to_owned(),
                        sessionVersion,
                        transaction,
                        requireEditor: false,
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
                        expectedSessionVersion: None,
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
        Op::Create => handleCreate(control, caller, parts, body).await,
        Op::Export => handleExport(control, caller, parts, body, &manager, ownerKey).await,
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
    workspace::avatarDirectoryGuard(control.botsDir(), caller, directory)?;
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
        let rawPathBuf = PathBuf::from(extPath.trim());
        if !rawPathBuf.is_absolute() {
            return Err(docFail(DocError::forbidden("外部 PDF 附件路径无效")));
        }
        let pathBuf = tokio::task::spawn_blocking(move || -> Result<PathBuf, DocError> {
            let canon = coda_core::path::canonicalizePath(&rawPathBuf)
                .map_err(|_| DocError::notFound("外部 PDF 附件不存在或无法访问"))?;
            let meta = std::fs::metadata(&canon)
                .map_err(|_| DocError::notFound("外部 PDF 附件不存在或无法访问"))?;
            if !meta.is_file()
                || canon
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_none_or(|e| !e.eq_ignore_ascii_case("pdf"))
            {
                return Err(DocError::forbidden("外部 PDF 附件路径无效或不是普通 .pdf 文件"));
            }
            Ok(canon)
        })
        .await
        .map_err(|_| super::unavailable())?
        .map_err(docFail)?;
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

async fn handleCreate(
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let input = parseJsonInput(parts, body).await?;
    let directory = reqString(&input, "directory", maxRelPathLen)?;
    let relPath = reqString(&input, "path", maxRelPathLen)?;
    let format = input
        .get("format")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Path::new(relPath)
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
        })
        .ok_or_else(|| invalidField("format"))?;
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let markdown = input
        .get("markdown")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let irValue = input.get("ir").cloned();
    let sheetsValue = input.get("sheets").cloned();
    let presentationValue = extractPresentationSpecFromMap(&input);
    let themeName = input
        .get("theme")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let root = workspace::resolveWorkspace(control.dataDir(), control.botsDir(), caller, directory)?;
    workspace::avatarDirectoryGuard(control.botsDir(), caller, directory)?;
    files::pairedGuard::checkDocPath(
        control.botsDir(),
        control.dataDir(),
        caller,
        directory,
        relPath,
        true,
    )?;

    let leaseClient = effectiveLeaseClient(control, Some(&root), extractLeaseHeader(parts));
    let pdfOpts = parsePdfExportOptionsFromMap(&input, title.as_deref());
    let fmtForBuild = format.clone();
    let titleForBuild = title.clone();
    let mdForBuild = markdown.clone();
    let irForBuild = irValue.clone();
    let sheetsForBuild = sheetsValue.clone();
    let presForBuild = presentationValue.clone();
    let themeForBuild = themeName.clone();
    let (bytes, layoutSummary) = tokio::task::spawn_blocking(move || {
        buildDocumentBytesForCreate(
            &fmtForBuild,
            titleForBuild.as_deref(),
            &mdForBuild,
            irForBuild.as_ref(),
            sheetsForBuild.as_ref(),
            presForBuild.as_ref(),
            themeForBuild.as_deref(),
            &pdfOpts,
        )
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(docFail)?;

    let written = writeNewWorkspaceDocExclusive(
        control,
        &root,
        relPath,
        &bytes,
        leaseClient.as_deref(),
        false,
    )
    .await
    .map_err(docFail)?;

    let mut payload = json!({
        "path": written.0,
        "format": format,
        "sizeBytes": bytes.len(),
        "revision": written.1,
    });
    if let Some(summary) = layoutSummary
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("layoutSummary".to_owned(), summary);
    }
    Ok(Out::Data(payload))
}

async fn handleExport(
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    body: Body,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    ownerKey: String,
) -> Result<Out, Fail> {
    let input = parseJsonInput(parts, body).await?;
    let format = reqString(&input, "format", 32)?
        .trim_start_matches('.')
        .to_ascii_lowercase();

    // 模式 C：协作空间无状态 .docx → Markdown + 安全图片附件导入（仅限本机桌面端，阻塞线程池执行）
    if format == "markdownwithassets" {
        guard::strictLocalWith(caller, "无状态 Word 导入仅限本机桌面客户端使用")?;
        return handleStatelessDocxImport(input).await;
    }
    // 模式 D：协作空间调研无状态双表 .xlsx 导出（原始样本 + 公式统计概览）
    if format == "surveyxlsx" {
        guard::strictLocalWith(caller, "无状态调研 Excel 导出仅限本机桌面客户端使用")?;
        let spec: coda_docs::excel::xlsxWriter::SurveyExportSpec =
            serde_json::from_value(Value::Object(input))
                .map_err(|e| docFail(DocError::bad(format!("调研导出参数无效：{e}"))))?;
        let bytes = tokio::task::spawn_blocking(move || {
            coda_docs::excel::xlsxWriter::buildSurveyXlsxExport(&spec)
        })
        .await
        .map_err(|_| super::unavailable())?
        .map_err(docFail)?;
        return buildBinaryExportResponse(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            bytes,
        );
    }
    // 模式 E：协作空间调研无状态 .xlsx 导入解析为表头 + 行数据
    if format == "surveyxlsximport" {
        guard::strictLocalWith(caller, "无状态调研表格导入仅限本机桌面客户端使用")?;
        return handleStatelessSurveyXlsxImport(input).await;
    }
    // 模式 F：PDF 跨文件页面提取 / 拆分 / 合并（产出独立纯净 PDF 文件或二进制下载）
    if format == "pdfextract" {
        return handlePdfExtractExport(control, caller, parts, input, manager, ownerKey).await;
    }
    if format == "pdfsplit" {
        return handlePdfSplitExport(control, caller, parts, input, manager, ownerKey).await;
    }
    if format == "pdfmerge" {
        return handlePdfMergeExport(control, caller, parts, input, manager, ownerKey).await;
    }

    // 模式 A：导出当前打开的活会话（含未保存编辑）
    if let Some(sidRaw) = input.get("sessionId").and_then(Value::as_str)
        && !sidRaw.trim().is_empty()
    {
        let sid = validateSessionId(sidRaw.trim())?;
        let (contentType, bytes) = manager
            .exportSession(&ownerKey, sid, &format, None)
            .await
            .map_err(docFail)?;

        if let Some(targetPath) = input
            .get("targetPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if targetPath.len() > maxRelPathLen {
                return Err(invalidField("targetPath"));
            }
            let wsRoot = manager
                .workspaceRootForSession(sid, &ownerKey)
                .ok_or_else(|| docFail(DocError::bad("该会话未关联工作区，不能直接写入路径")))?;
            let rootStr = wsRoot.to_string_lossy();
            files::pairedGuard::checkDocPath(
                control.botsDir(),
                control.dataDir(),
                caller,
                &rootStr,
                targetPath,
                true,
            )?;
            let overwrite = input
                .get("overwrite")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if overwrite {
                let cleanRel = targetPath.replace('\\', "/").trim_start_matches('/').to_owned();
                let joined = wsRoot.join(&cleanRel);
                let canonTarget = coda_core::path::canonicalizePath(&joined).unwrap_or(joined);
                if manager.hasOpenSessionForPath(&canonTarget) {
                    return Err(docFail(DocError::conflict(
                        "OPEN_SESSION_CONFLICT",
                        "目标路径存在正在打开的文档会话，请先关闭或另存到其他路径",
                    )));
                }
            }
            let leaseClient =
                effectiveLeaseClient(control, Some(&wsRoot), extractLeaseHeader(parts));
            let written = writeNewWorkspaceDocExclusive(
                control,
                &wsRoot,
                targetPath,
                &bytes,
                leaseClient.as_deref(),
                overwrite,
            )
            .await
            .map_err(docFail)?;
            return Ok(Out::Data(json!({
                "path": written.0,
                "format": format,
                "sizeBytes": bytes.len(),
                "revision": written.1,
            })));
        }

        return buildBinaryExportResponse(&contentType, bytes);
    }

    // 模式 B：无状态 Markdown / DocIR / 表格导出为 .docx / .xlsx / .pdf（供协作空间导出与独立导出使用）
    guard::strictLocalWith(caller, "无状态文档导出仅限本机桌面客户端使用")?;
    let markdown = input
        .get("markdown")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let title = input.get("title").and_then(Value::as_str).map(str::to_owned);
    let irValue = input.get("ir").cloned();
    let sheetsValue = input.get("sheets").cloned();
    let presentationValue = extractPresentationSpecFromMap(&input);
    let themeName = input
        .get("theme")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let pdfOpts = parsePdfExportOptionsFromMap(&input, title.as_deref());
    let fmtForBuild = format.clone();
    let (bytes, _) = tokio::task::spawn_blocking(move || {
        buildDocumentBytesForCreate(
            &fmtForBuild,
            title.as_deref(),
            &markdown,
            irValue.as_ref(),
            sheetsValue.as_ref(),
            presentationValue.as_ref(),
            themeName.as_deref(),
            &pdfOpts,
        )
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(docFail)?;
    let contentType = match format.as_str() {
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pdf" => "application/pdf",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "rtf" => "application/rtf",
        "md" | "markdown" => "text/markdown; charset=utf-8",
        _ => "application/octet-stream",
    };
    buildBinaryExportResponse(contentType, bytes)
}

fn parsePdfExportOptionsFromMap(
    input: &Map<String, Value>,
    title: Option<&str>,
) -> coda_docs::pdf::PdfExportOptions {
    let pageSize = input.get("pageSize").and_then(Value::as_str);
    let landscape = input
        .get("landscape")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut opts = coda_docs::pdf::PdfExportOptions::fromPageSize(pageSize, landscape);
    opts.title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(author) = input
        .get("author")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        opts.author = Some(author.to_owned());
    }
    if let Some(subject) = input
        .get("subject")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        opts.subject = Some(subject.to_owned());
    }
    if let Some(keywords) = input
        .get("keywords")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        opts.keywords = Some(keywords.to_owned());
    }
    if let Some(headerText) = input
        .get("headerText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        opts.headerText = Some(headerText.to_owned());
    }
    if let Some(footerText) = input
        .get("footerText")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        opts.footerText = Some(footerText.to_owned());
    }
    if let Some(showPageNumbers) = input.get("showPageNumbers").and_then(Value::as_bool) {
        opts.showPageNumbers = showPageNumbers;
    }
    opts
}

fn extractPresentationSpecFromMap(input: &Map<String, Value>) -> Option<Value> {
    if let Some(p) = input.get("presentation")
        && !p.is_null()
    {
        return Some(p.clone());
    }
    if let Some(slides) = input.get("slides")
        && slides.is_array()
    {
        let mut obj = Map::new();
        obj.insert("slides".to_owned(), slides.clone());
        if let Some(t) = input.get("title") {
            obj.insert("title".to_owned(), t.clone());
        }
        if let Some(s) = input.get("subtitle") {
            obj.insert("subtitle".to_owned(), s.clone());
        }
        if let Some(a) = input.get("author") {
            obj.insert("author".to_owned(), a.clone());
        }
        if let Some(th) = input.get("theme") {
            obj.insert("theme".to_owned(), th.clone());
        }
        return Some(Value::Object(obj));
    }
    None
}

async fn hydratePptWorkspaceImagesInOps(
    control: &Arc<Control>,
    caller: &Caller,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    sid: &str,
    ownerKey: &str,
    opsVal: &mut Value,
) -> Result<(), Fail> {
    const maxOpsPerPatch: usize = 100;
    const maxHydratedImages: usize = 16;
    const maxHydratedTotalBytes: usize = 32 * 1024 * 1024;

    let Some(arr) = opsVal.as_array_mut() else {
        return Ok(());
    };
    if arr.len() > maxOpsPerPatch {
        return Err(docFail(DocError::bad("单次文档编辑操作条数超过上限（100 条）")));
    }
    let mut cachedWsRoot: Option<std::path::PathBuf> = None;
    let mut hydratedCount = 0usize;
    let mut hydratedTotalBytes = 0usize;

    for rawOp in arr.iter_mut() {
        let Some(obj) = rawOp.as_object_mut() else {
            continue;
        };
        let opName = obj.get("op").and_then(Value::as_str).unwrap_or("");
        let targetObj: Option<&mut Map<String, Value>> = if opName == "ppt.replaceImage" {
            Some(obj)
        } else if opName == "ppt.addElement" {
            obj.get_mut("element")
                .and_then(Value::as_object_mut)
                .filter(|el| el.get("kind").and_then(Value::as_str) == Some("image"))
        } else {
            None
        };
        let Some(target) = targetObj else {
            continue;
        };
        let Some(wsPath) = target
            .get("workspacePath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };
        if wsPath.len() > maxRelPathLen {
            return Err(invalidField("workspacePath"));
        }
        hydratedCount += 1;
        if hydratedCount > maxHydratedImages {
            return Err(docFail(DocError::bad("单次请求最多按路径嵌入 16 张工作区图片")));
        }

        let wsRoot = if let Some(ref r) = cachedWsRoot {
            r.clone()
        } else {
            let r = manager
                .workspaceRootForSession(sid, ownerKey)
                .ok_or_else(|| docFail(DocError::bad("该会话未关联工作区，不能按路径读取图片")))?;
            cachedWsRoot = Some(r.clone());
            r
        };

        let rootStr = wsRoot.to_string_lossy().into_owned();
        files::pairedGuard::checkDocPath(
            control.botsDir(),
            control.dataDir(),
            caller,
            &rootStr,
            &wsPath,
            false,
        )?;
        let readRoot = wsRoot.clone();
        let readPath = wsPath.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            let scope = coda_core::storage::ScopedFiles::openUnleased(&readRoot)
                .map_err(|_| DocError::bad("无法打开会话工作区读取图片"))?;
            scope
                .read(&readPath, 16 * 1024 * 1024)
                .map_err(|e| DocError::bad(format!("读取工作区图片失败：{e}")))
        })
        .await
        .map_err(|_| super::unavailable())?
        .map_err(docFail)?;

        hydratedTotalBytes = hydratedTotalBytes.saturating_add(bytes.len());
        if hydratedTotalBytes > maxHydratedTotalBytes {
            return Err(docFail(DocError::tooLarge(
                "单次请求累计嵌入图片超过 32 MiB 上限",
            )));
        }
        #[cfg(feature = "docsPpt")]
        coda_docs::ppt::pptxPatcher::detectSafeImageMagic(&bytes).map_err(docFail)?;

        use base64::{Engine as _, engine::general_purpose::STANDARD as b64Std};
        target.remove("workspacePath");
        target.insert(
            "assetBytesBase64".to_owned(),
            Value::String(b64Std.encode(bytes)),
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn buildDocumentBytesForCreate(
    format: &str,
    title: Option<&str>,
    markdown: &str,
    irValue: Option<&Value>,
    sheetsValue: Option<&Value>,
    presentationValue: Option<&Value>,
    themeName: Option<&str>,
    pdfOpts: &coda_docs::pdf::PdfExportOptions,
) -> Result<(Vec<u8>, Option<Value>), DocError> {
    if format == "pptx" {
        #[cfg(feature = "docsPpt")]
        {
            let (bytes, summary) = coda_docs::ppt::buildPptxFromCreateInput(
                title,
                markdown,
                presentationValue,
                themeName,
            )?;
            let summaryVal = serde_json::to_value(summary).ok();
            return Ok((bytes, summaryVal));
        }
        #[cfg(not(feature = "docsPpt"))]
        {
            let _ = (presentationValue, themeName);
            return Err(DocError::new(
                400,
                "UNSUPPORTED",
                "当前构建档未启用 PPT 演示文稿生成能力",
            ));
        }
    }
    let _ = (presentationValue, themeName);
    let bytes = buildNonPptDocumentBytesForCreate(
        format,
        title,
        markdown,
        irValue,
        sheetsValue,
        pdfOpts,
    )?;
    Ok((bytes, None))
}

fn buildNonPptDocumentBytesForCreate(
    format: &str,
    title: Option<&str>,
    markdown: &str,
    irValue: Option<&Value>,
    sheetsValue: Option<&Value>,
    pdfOpts: &coda_docs::pdf::PdfExportOptions,
) -> Result<Vec<u8>, DocError> {
    if format == "pdf" {
        if let Some(irJson) = irValue
            && !irJson.is_null()
        {
            let ir: coda_docs::word::ir::WordDocumentIr = serde_json::from_value(irJson.clone())
                .map_err(|e| DocError::bad(format!("Word DocIR 格式无效：{e}")))?;
            return coda_docs::pdf::buildPdfFromWordIr(
                &ir,
                title,
                &std::collections::BTreeMap::new(),
                pdfOpts,
            );
        }
        if let Some(sv) = sheetsValue
            && !sv.is_null()
        {
            let sheets: Vec<coda_docs::excel::xlsxWriter::CreateSheetSpec> =
                serde_json::from_value(sv.clone())
                    .map_err(|e| DocError::bad(format!("电子表格 sheets 参数无效：{e}")))?;
            let spec = coda_docs::excel::xlsxWriter::CreateWorkbookSpec { sheets };
            return coda_docs::pdf::buildPdfFromSheetsSpec(&spec, title, pdfOpts);
        }
        return coda_docs::pdf::buildPdfFromMarkdown(markdown, title, pdfOpts);
    }
    if format == "docx" {
        if let Some(irJson) = irValue
            && !irJson.is_null()
        {
            let ir: coda_docs::word::ir::WordDocumentIr = serde_json::from_value(irJson.clone())
                .map_err(|e| DocError::bad(format!("Word DocIR 格式无效：{e}")))?;
            return coda_docs::word::docxWriter::buildDocxFromIr(
                &ir,
                title,
                &std::collections::BTreeMap::new(),
            );
        }
        let (bytes, _, _) =
            coda_docs::word::docxWriter::buildDocxFromMarkdown(markdown, title, &[])?;
        return Ok(bytes);
    }
    if format == "xlsx" {
        let spec = if let Some(sv) = sheetsValue
            && !sv.is_null()
        {
            let sheets: Vec<coda_docs::excel::xlsxWriter::CreateSheetSpec> =
                serde_json::from_value(sv.clone())
                    .map_err(|e| DocError::bad(format!("电子表格 sheets 参数无效：{e}")))?;
            coda_docs::excel::xlsxWriter::CreateWorkbookSpec { sheets }
        } else {
            coda_docs::excel::xlsxWriter::CreateWorkbookSpec { sheets: Vec::new() }
        };
        return coda_docs::excel::xlsxWriter::buildStructuredXlsx(&spec);
    }
    if format == "csv" || format == "tsv" {
        let delim = if format == "tsv" { '\t' } else { ',' };
        if let Some(sv) = sheetsValue
            && let Some(firstSheet) = sv.as_array().and_then(|a| a.first())
        {
            let spec: coda_docs::excel::xlsxWriter::CreateSheetSpec =
                serde_json::from_value(firstSheet.clone())
                    .map_err(|e| DocError::bad(format!("表格参数无效：{e}")))?;
            let mut out = String::new();
            let pushEscapedCsvCell = |buf: &mut String, safe: &str, d: char| {
                if safe.contains(d)
                    || safe.contains('"')
                    || safe.contains('\n')
                    || safe.contains('\r')
                {
                    buf.push('"');
                    buf.push_str(&safe.replace('"', "\"\""));
                    buf.push('"');
                } else {
                    buf.push_str(safe);
                }
            };
            if !spec.headers.is_empty() {
                for (i, h) in spec.headers.iter().enumerate() {
                    if i > 0 {
                        out.push(delim);
                    }
                    let safe = coda_docs::excel::csv::sanitizeCsvFormulaInjection(h, false);
                    pushEscapedCsvCell(&mut out, &safe, delim);
                }
                out.push_str("\r\n");
            }
            for row in &spec.rows {
                for (i, v) in row.iter().enumerate() {
                    if i > 0 {
                        out.push(delim);
                    }
                    let txt = match v {
                        Value::Null => String::new(),
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    let safe = coda_docs::excel::csv::sanitizeCsvFormulaInjection(
                        &txt,
                        v.is_number(),
                    );
                    pushEscapedCsvCell(&mut out, &safe, delim);
                }
                out.push_str("\r\n");
            }
            return Ok(out.into_bytes());
        }
        return Ok(markdown.as_bytes().to_vec());
    }
    if format == "rtf" {
        let ir = coda_docs::word::docxWriter::markdownToWordIr(markdown);
        return Ok(coda_docs::word::compat::buildRtfFromIr(&ir).into_bytes());
    }
    Err(DocError::new(
        400,
        "UNSUPPORTED",
        format!("暂不支持创建或导出 .{format} 文档"),
    ))
}

const maxStatelessImportBytes: usize = 20 * 1024 * 1024;
const maxStatelessImportBase64Len: usize = 28 * 1024 * 1024;
const maxPdfMultiFileBytes: usize = 128 * 1024 * 1024;

/// 跨文件 PDF 变换源定位（统一交由 512 MiB 隔离子进程读取或复用活会话）。
enum ResolvedPdfTransformSource {
    Session {
        sessionId: String,
        wsRoot: Option<PathBuf>,
    },
    File {
        wsRoot: PathBuf,
        canonicalPath: PathBuf,
        password: Option<String>,
    },
}

async fn validateWorkspacePdfSourcePath(
    control: &Arc<Control>,
    caller: &Caller,
    directory: &str,
    relPath: &str,
) -> Result<(PathBuf, PathBuf), Fail> {
    if relPath.is_empty() || relPath.len() > maxRelPathLen {
        return Err(invalidField("path"));
    }
    let root = workspace::resolveWorkspace(control.dataDir(), control.botsDir(), caller, directory)?;
    workspace::avatarDirectoryGuard(control.botsDir(), caller, directory)?;
    files::pairedGuard::checkDocPath(
        control.botsDir(),
        control.dataDir(),
        caller,
        directory,
        relPath,
        false,
    )?;
    let rootForStat = root.clone();
    let relOwned = relPath.to_owned();
    let canonicalPath = tokio::task::spawn_blocking(move || -> Result<PathBuf, DocError> {
        let scope = coda_core::storage::ScopedFiles::openUnleased(&rootForStat)
            .map_err(|_| DocError::bad("无法打开目标工作区目录"))?;
        let meta = scope.stat(&relOwned).map_err(|e| match e.code() {
            "ENOENT" => DocError::notFound("源 PDF 文件不存在"),
            "EFBIG" => DocError::tooLarge("源 PDF 文件超过 128 MiB 处理上限"),
            _ => DocError::forbidden(format!("读取源 PDF 失败：{e}")),
        })?;
        if meta.kind != coda_core::storage::FileKind::File {
            return Err(DocError::forbidden("源路径不是普通文件"));
        }
        if meta.size > maxPdfMultiFileBytes as u64 {
            return Err(DocError::tooLarge("源 PDF 文件超过 128 MiB 处理上限"));
        }
        let cleanRel = relOwned.replace('\\', "/");
        let joined = rootForStat.join(cleanRel.trim_start_matches('/'));
        let canon = coda_core::path::canonicalizePath(&joined).unwrap_or(joined);
        Ok(canon)
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(docFail)?;
    Ok((root, canonicalPath))
}

async fn resolvePdfTransformSource(
    control: &Arc<Control>,
    caller: &Caller,
    input: &Map<String, Value>,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    ownerKey: &str,
) -> Result<ResolvedPdfTransformSource, Fail> {
    let password = input
        .get("password")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .map(str::to_owned);
    if let Some(sidRaw) = input.get("sessionId").and_then(Value::as_str)
        && !sidRaw.trim().is_empty()
    {
        let sid = validateSessionId(sidRaw.trim())?;
        let wsRoot = manager.workspaceRootForSession(sid, ownerKey);
        return Ok(ResolvedPdfTransformSource::Session {
            sessionId: sid.to_owned(),
            wsRoot,
        });
    }
    let directory = reqString(input, "directory", maxRelPathLen)?;
    let relPath = reqString(input, "path", maxRelPathLen)?;
    let (root, canonicalPath) =
        validateWorkspacePdfSourcePath(control, caller, directory, relPath).await?;
    Ok(ResolvedPdfTransformSource::File {
        wsRoot: root,
        canonicalPath,
        password,
    })
}

#[allow(clippy::too_many_arguments)]
async fn writePdfExportTargetOrDownload(
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    wsRoot: Option<PathBuf>,
    targetPath: Option<&str>,
    overwrite: bool,
    bytes: Vec<u8>,
    extraFields: Map<String, Value>,
) -> Result<Out, Fail> {
    if let Some(targetRel) = targetPath.map(str::trim).filter(|s| !s.is_empty()) {
        if targetRel.len() > maxRelPathLen {
            return Err(invalidField("targetPath"));
        }
        let root = wsRoot.ok_or_else(|| {
            docFail(DocError::bad(
                "当前操作未关联工作区目录，请提供 directory 或省略 targetPath 直接下载",
            ))
        })?;
        let rootStr = root.to_string_lossy();
        files::pairedGuard::checkDocPath(
            control.botsDir(),
            control.dataDir(),
            caller,
            &rootStr,
            targetRel,
            true,
        )?;
        if overwrite {
            let cleanRel = targetRel
                .replace('\\', "/")
                .trim_start_matches('/')
                .to_owned();
            let joined = root.join(&cleanRel);
            let canonTarget = coda_core::path::canonicalizePath(&joined).unwrap_or(joined);
            if manager.hasOpenSessionForPath(&canonTarget) {
                return Err(docFail(DocError::conflict(
                    "OPEN_SESSION_CONFLICT",
                    "目标路径存在正在打开的文档会话，请先关闭或另存到其他路径",
                )));
            }
        }
        let leaseClient = effectiveLeaseClient(control, Some(&root), extractLeaseHeader(parts));
        let written = writeNewWorkspaceDocExclusive(
            control,
            &root,
            targetRel,
            &bytes,
            leaseClient.as_deref(),
            overwrite,
        )
        .await
        .map_err(docFail)?;
        let mut resp = extraFields;
        resp.insert("path".to_owned(), Value::String(written.0));
        resp.insert("format".to_owned(), Value::String("pdf".to_owned()));
        resp.insert("sizeBytes".to_owned(), json!(bytes.len()));
        resp.insert("revision".to_owned(), Value::String(written.1));
        return Ok(Out::Data(Value::Object(resp)));
    }
    buildBinaryExportResponse("application/pdf", bytes)
}

async fn handlePdfExtractExport(
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    input: Map<String, Value>,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    ownerKey: String,
) -> Result<Out, Fail> {
    let rawPages = input
        .get("pages")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= 2000)
        .ok_or_else(|| invalidField("pages"))?;
    let mut pages = Vec::with_capacity(rawPages.len());
    for item in rawPages {
        let p = item
            .as_u64()
            .filter(|&n| n >= 1 && n <= u32::MAX as u64)
            .ok_or_else(|| invalidField("pages"))? as u32;
        pages.push(p);
    }
    let source = resolvePdfTransformSource(control, caller, &input, manager, &ownerKey).await?;
    let pageCount = pages.len();
    let (wsRoot, outBytes) = match source {
        ResolvedPdfTransformSource::Session { sessionId, wsRoot } => {
            let bytes = manager
                .extractPdfPagesFromSession(&ownerKey, &sessionId, &pages, None)
                .await
                .map_err(docFail)?;
            (wsRoot, bytes)
        }
        ResolvedPdfTransformSource::File {
            wsRoot,
            canonicalPath,
            password,
        } => {
            let bytes = manager
                .extractPdfPagesFromFile(&canonicalPath, password.as_deref(), &pages, None)
                .await
                .map_err(docFail)?;
            (Some(wsRoot), bytes)
        }
    };

    let targetPath = input.get("targetPath").and_then(Value::as_str);
    let overwrite = input
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut extra = Map::new();
    extra.insert("pageCount".to_owned(), json!(pageCount));
    writePdfExportTargetOrDownload(
        control, caller, parts, manager, wsRoot, targetPath, overwrite, outBytes, extra,
    )
    .await
}

async fn handlePdfSplitExport(
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    input: Map<String, Value>,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    ownerKey: String,
) -> Result<Out, Fail> {
    let rawRanges = input
        .get("ranges")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= 128)
        .ok_or_else(|| invalidField("ranges"))?;
    let rawTargets = input
        .get("targetPaths")
        .and_then(Value::as_array)
        .filter(|a| a.len() == rawRanges.len())
        .ok_or_else(|| invalidField("targetPaths"))?;

    let mut ranges: Vec<Vec<u32>> = Vec::with_capacity(rawRanges.len());
    for group in rawRanges {
        let arr = group
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 2000)
            .ok_or_else(|| invalidField("ranges"))?;
        let mut parsed = Vec::with_capacity(arr.len());
        for item in arr {
            let p = item
                .as_u64()
                .filter(|&n| n >= 1 && n <= u32::MAX as u64)
                .ok_or_else(|| invalidField("ranges"))? as u32;
            parsed.push(p);
        }
        ranges.push(parsed);
    }
    let mut targetPaths: Vec<String> = Vec::with_capacity(rawTargets.len());
    let mut seenTargetNorms = std::collections::HashSet::new();
    for item in rawTargets {
        let p = item
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= maxRelPathLen)
            .ok_or_else(|| invalidField("targetPaths"))?;
        let norm = p
            .replace('\\', "/")
            .split('/')
            .filter(|seg| !seg.is_empty() && *seg != ".")
            .collect::<Vec<_>>()
            .join("/")
            .to_ascii_lowercase();
        if !seenTargetNorms.insert(norm) {
            return Err(docFail(DocError::bad(format!(
                "拆分输出 targetPaths 存在重复路径：{p}"
            ))));
        }
        targetPaths.push(p.to_owned());
    }

    let source = resolvePdfTransformSource(control, caller, &input, manager, &ownerKey).await?;
    let wsRoot = match &source {
        ResolvedPdfTransformSource::Session { wsRoot, .. } => wsRoot.clone(),
        ResolvedPdfTransformSource::File { wsRoot, .. } => Some(wsRoot.clone()),
    }
    .ok_or_else(|| {
        docFail(DocError::bad("拆分 PDF 需要提供所属工作区 directory 或关联工作区的会话"))
    })?;
    let overwrite = input
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // 全部目标路径先做权限与活会话占用预检
    let rootStr = wsRoot.to_string_lossy().into_owned();
    for targetRel in &targetPaths {
        files::pairedGuard::checkDocPath(
            control.botsDir(),
            control.dataDir(),
            caller,
            &rootStr,
            targetRel,
            true,
        )?;
        if overwrite {
            let cleanRel = targetRel
                .replace('\\', "/")
                .trim_start_matches('/')
                .to_owned();
            let joined = wsRoot.join(&cleanRel);
            let canonTarget = coda_core::path::canonicalizePath(&joined).unwrap_or(joined);
            if manager.hasOpenSessionForPath(&canonTarget) {
                return Err(docFail(DocError::conflict(
                    "OPEN_SESSION_CONFLICT",
                    format!("目标路径 {targetRel} 存在正在打开的文档会话，请先关闭或更换路径"),
                )));
            }
        }
    }

    // 在 512 MiB 隔离子进程中逐组提取并立即落盘，避免 128 份结果同时滞留内存
    let leaseClient = effectiveLeaseClient(control, Some(&wsRoot), extractLeaseHeader(parts));
    let mut outputs = Vec::with_capacity(ranges.len());
    match source {
        ResolvedPdfTransformSource::Session { sessionId, .. } => {
            for (idx, group) in ranges.iter().enumerate() {
                let bytes = manager
                    .extractPdfPagesFromSession(&ownerKey, &sessionId, group, None)
                    .await
                    .map_err(docFail)?;
                let targetRel = &targetPaths[idx];
                let written = writeNewWorkspaceDocExclusive(
                    control,
                    &wsRoot,
                    targetRel,
                    &bytes,
                    leaseClient.as_deref(),
                    overwrite,
                )
                .await
                .map_err(docFail)?;
                outputs.push(json!({
                    "path": written.0,
                    "sizeBytes": bytes.len(),
                    "revision": written.1,
                    "pageCount": group.len(),
                }));
            }
        }
        ResolvedPdfTransformSource::File {
            canonicalPath,
            password,
            ..
        } => {
            let mut splitWorker = manager
                .openPdfFileSplitWorker(canonicalPath, password)
                .await
                .map_err(docFail)?;
            let mut loopErr: Option<Fail> = None;
            for (idx, group) in ranges.iter().enumerate() {
                match splitWorker.extractRange(group.clone(), None).await {
                    Ok(bytes) => {
                        let targetRel = &targetPaths[idx];
                        match writeNewWorkspaceDocExclusive(
                            control,
                            &wsRoot,
                            targetRel,
                            &bytes,
                            leaseClient.as_deref(),
                            overwrite,
                        )
                        .await
                        {
                            Ok(written) => outputs.push(json!({
                                "path": written.0,
                                "sizeBytes": bytes.len(),
                                "revision": written.1,
                                "pageCount": group.len(),
                            })),
                            Err(err) => {
                                loopErr = Some(docFail(err));
                                break;
                            }
                        }
                    }
                    Err(err) => {
                        loopErr = Some(docFail(err));
                        break;
                    }
                }
            }
            splitWorker.close().await;
            if let Some(err) = loopErr {
                return Err(err);
            }
        }
    }

    Ok(Out::Data(json!({
        "format": "pdf",
        "outputs": outputs,
    })))
}

async fn handlePdfMergeExport(
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    input: Map<String, Value>,
    manager: &Arc<coda_docs::session::DocSessionManager>,
    ownerKey: String,
) -> Result<Out, Fail> {
    let rawSources = input
        .get("sources")
        .and_then(Value::as_array)
        .filter(|a| a.len() >= 2 && a.len() <= 64)
        .ok_or_else(|| invalidField("sources"))?;
    let directoryOpt = input
        .get("directory")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut wsRootOpt: Option<PathBuf> = if let Some(dir) = directoryOpt {
        if dir.len() > maxRelPathLen {
            return Err(invalidField("directory"));
        }
        let root = workspace::resolveWorkspace(control.dataDir(), control.botsDir(), caller, dir)?;
        workspace::avatarDirectoryGuard(control.botsDir(), caller, dir)?;
        Some(root)
    } else {
        None
    };

    let mut mergeInputs: Vec<coda_docs::session::PdfMergeSourceInput> =
        Vec::with_capacity(rawSources.len());
    for src in rawSources {
        let obj = src.as_object().ok_or_else(|| invalidField("sources"))?;
        let password = obj
            .get("password")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .map(str::to_owned);
        let pages: Option<Vec<u32>> = if let Some(arr) = obj.get("pages").and_then(Value::as_array) {
            let mut list = Vec::with_capacity(arr.len());
            for item in arr {
                let p = item
                    .as_u64()
                    .filter(|&n| n >= 1 && n <= u32::MAX as u64)
                    .ok_or_else(|| invalidField("sources"))? as u32;
                list.push(p);
            }
            if list.is_empty() { None } else { Some(list) }
        } else {
            None
        };

        let sourceRef = if let Some(sidRaw) = obj.get("sessionId").and_then(Value::as_str)
            && !sidRaw.trim().is_empty()
        {
            let sid = validateSessionId(sidRaw.trim())?;
            if wsRootOpt.is_none() {
                wsRootOpt = manager.workspaceRootForSession(sid, &ownerKey);
            }
            coda_docs::session::PdfMergeSourceRef::Session {
                sessionId: sid.to_owned(),
            }
        } else {
            let relPath = obj
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| invalidField("sources"))?;
            let dir = directoryOpt
                .map(str::to_owned)
                .or_else(|| wsRootOpt.as_ref().map(|p| p.to_string_lossy().into_owned()))
                .ok_or_else(|| invalidField("directory"))?;
            let (root, canon) =
                validateWorkspacePdfSourcePath(control, caller, &dir, relPath).await?;
            if wsRootOpt.is_none() {
                wsRootOpt = Some(root);
            }
            coda_docs::session::PdfMergeSourceRef::File { filePath: canon }
        };

        mergeInputs.push(coda_docs::session::PdfMergeSourceInput {
            source: sourceRef,
            password,
            pages,
        });
    }

    let sourceCount = mergeInputs.len();
    let mergedBytes = manager
        .mergePdfSources(&ownerKey, mergeInputs, None)
        .await
        .map_err(docFail)?;

    let targetPath = input.get("targetPath").and_then(Value::as_str);
    let overwrite = input
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut extra = Map::new();
    extra.insert("sourceCount".to_owned(), json!(sourceCount));
    writePdfExportTargetOrDownload(
        control,
        caller,
        parts,
        manager,
        wsRootOpt,
        targetPath,
        overwrite,
        mergedBytes,
        extra,
    )
    .await
}

async fn handleStatelessSurveyXlsxImport(input: Map<String, Value>) -> Result<Out, Fail> {
    let rawB64 = reqString(&input, "xlsxBase64", maxStatelessImportBase64Len)?.to_owned();
    let fileName = input
        .get("fileName")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("survey.xlsx")
        .to_owned();

    let payload = tokio::task::spawn_blocking(move || -> Result<Value, DocError> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(rawB64.as_bytes())
            .map_err(|_| DocError::bad("xlsxBase64 编码无效"))?;
        if bytes.len() > maxStatelessImportBytes {
            return Err(DocError::tooLarge("导入的表格文件不能超过 20 MB"));
        }
        let model = coda_docs::excel::openWorkbookBytes(&bytes, &fileName)?;
        let sheet = model
            .sheets
            .first()
            .ok_or_else(|| DocError::bad("工作簿为空，未包含任何工作表"))?;

        let rowCount = sheet.rowCount().min(10_000);
        let colCount = sheet.colCount().min(200);
        let mut headers = Vec::new();
        let mut rows = Vec::new();
        if rowCount > 0 && colCount > 0 {
            for c in 0..colCount {
                let cell = sheet.getCell(0, c);
                let val = cell.unpack(&model.strings);
                let code = &model.styles.get(cell.style).numFmtCode;
                headers.push(
                    coda_docs::excel::numFmt::formatCellValue(&val, code, model.date1904).text,
                );
            }
            for r in 1..rowCount {
                let mut rowObj = Vec::with_capacity(colCount as usize);
                let mut anyNonEmpty = false;
                for c in 0..colCount {
                    let cell = sheet.getCell(r, c);
                    let val = cell.unpack(&model.strings);
                    let code = &model.styles.get(cell.style).numFmtCode;
                    let text =
                        coda_docs::excel::numFmt::formatCellValue(&val, code, model.date1904).text;
                    if !text.trim().is_empty() {
                        anyNonEmpty = true;
                    }
                    rowObj.push(text);
                }
                if anyNonEmpty {
                    rows.push(rowObj);
                }
            }
        }
        Ok(json!({
            "sheetName": sheet.name,
            "headers": headers,
            "rows": rows,
            "totalRows": rows.len(),
        }))
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(docFail)?;

    Ok(Out::Data(payload))
}

async fn handleStatelessDocxImport(input: Map<String, Value>) -> Result<Out, Fail> {
    let rawB64 = reqString(&input, "docxBase64", maxStatelessImportBase64Len)?.to_owned();
    let payload = tokio::task::spawn_blocking(move || -> Result<Value, DocError> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(rawB64.as_bytes())
            .map_err(|_| DocError::bad("docxBase64 编码无效"))?;
        if bytes.len() > maxStatelessImportBytes {
            return Err(DocError::tooLarge("导入的 Word 文件不能超过 20 MB"));
        }
        let parsed = coda_docs::word::docxReader::parseDocxBytes(&bytes)?;
        let mut placeholderMap = std::collections::BTreeMap::new();
        let mut assetsOut = Vec::new();
        for (assetId, (partPath, mimeType, data)) in &parsed.mediaByAssetId {
            let fileName = Path::new(partPath)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("image.png")
                .to_owned();
            placeholderMap.insert(assetId.clone(), format!("coda-asset://{assetId}"));
            assetsOut.push(json!({
                "assetId": assetId,
                "fileName": fileName,
                "mimeType": mimeType,
                "dataBase64": base64::engine::general_purpose::STANDARD.encode(data),
            }));
        }
        let markdown = coda_docs::word::ir::docIrToMarkdown(&parsed.ir, &placeholderMap);
        Ok(json!({
            "markdown": markdown,
            "assets": assetsOut,
            "blockCount": parsed.ir.blocks.len(),
            "roundtripBlockers": parsed.ir.roundtripBlockers,
        }))
    })
    .await
    .map_err(|_| super::unavailable())?
    .map_err(docFail)?;

    Ok(Out::Data(payload))
}

fn buildBinaryExportResponse(contentType: &str, bytes: Vec<u8>) -> Result<Out, Fail> {
    let mut resp = Response::new(Body::from(Bytes::from(bytes)));
    *resp.status_mut() = StatusCode::OK;
    if let Ok(ct) = HeaderValue::from_str(contentType) {
        resp.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    resp.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    Ok(Out::Raw(resp))
}

async fn writeNewWorkspaceDocExclusive(
    _control: &Arc<Control>,
    workspaceRoot: &Path,
    relPath: &str,
    bytes: &[u8],
    leaseClient: Option<&str>,
    overwrite: bool,
) -> Result<(String, String), DocError> {
    use coda_core::{
        lease::Leases,
        storage::{ScopedFiles, WriteMode},
    };
    use sha2::{Digest, Sha256};

    let cleanRel = relPath
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_owned();
    if cleanRel.is_empty()
        || cleanRel.split('/').any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(DocError::bad("目标相对路径非法"));
    }

    // 校验工程写租约；存在 leaseClient 时绑定租约 ScopedFiles，避免检查与写入之间 TOCTOU
    Leases::assertWrite(workspaceRoot, leaseClient)
        .map_err(|_| DocError::new(409, "leaseLost", "当前窗口未持有该工程的写占用，请重新获取占用"))?;

    let rootOwned = workspaceRoot.to_path_buf();
    let relOwned = cleanRel.clone();
    let leaseClientOwned = leaseClient.filter(|s| !s.is_empty()).map(str::to_owned);
    let data = bytes.to_vec();
    tokio::task::spawn_blocking(move || -> Result<(), DocError> {
        let scope = if let Some(ref client) = leaseClientOwned {
            Leases::open(&rootOwned, client)
                .and_then(|l| l.scope(""))
                .map_err(|_| DocError::new(409, "leaseLost", "当前窗口未持有该工程的写占用，请重新获取占用"))?
        } else {
            ScopedFiles::openUnleased(&rootOwned)
                .map_err(|_| DocError::bad("无法打开目标工作区目录"))?
        };
        if let Some(parent) = Path::new(&relOwned).parent()
            && !parent.as_os_str().is_empty()
        {
            let parentStr = parent.to_string_lossy();
            match scope.mkdir(&parentStr, true) {
                Ok(()) => {}
                Err(ref e) if e.code() == "EEXIST" => {}
                Err(ref e) if e.code() == "leaseLost" => {
                    return Err(DocError::new(409, "leaseLost", "目标工程写占用已失效"));
                }
                Err(_) => return Err(DocError::forbidden("创建目标父目录失败或存在符号链接")),
            }
        }
        let mode = if overwrite {
            WriteMode::Atomic
        } else {
            WriteMode::Exclusive
        };
        scope.write(&relOwned, &data, mode, None).map_err(|e| {
            if e.code() == "EEXIST" {
                DocError::new(409, "EEXIST", "目标文件已存在，请更换路径或显式确认覆盖")
            } else if e.code() == "EBUSY" {
                DocError::new(409, "EBUSY", "目标文件正在被其他写入操作占用，请稍后重试")
            } else if e.code() == "leaseLost" {
                DocError::new(409, "leaseLost", "当前窗口未持有该工程的写占用，请重新获取占用")
            } else {
                DocError::forbidden(format!("写入文档文件失败：{e}"))
            }
        })
    })
    .await
    .map_err(|_| DocError::unavailable())??;

    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok((cleanRel, format!("sha256:{hex}")))
}

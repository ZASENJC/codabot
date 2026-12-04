//! 公开学术信源、订阅收件箱、正反向引文滚雪球、文献入库、PDF 内联分发、分页 OCR 流与课题文献雷达路由。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    candidateToPublicJson, isDesktopLocalOwner, isPageAssetLocalOwner, mapScienceError,
    ndjsonResponse, paperMetaToApiJson, publicItemToCandidate, relayIdentityFor,
    requireAuthorizedWriteLease, requireDesktopLocalOwner, requireDirectoryField,
    requireModelAuthority, resolveAuthorizedDir, resolvePageAssetDir, sendNdjsonEvent,
};
use crate::{
    routes::{Caller, Control, Fail, Out, files::sendFile, invalidField, trimmed, unavailable},
    science::modelBridge::AuthorityScienceVisionClient,
    turn::TurnError,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use coda_core::storage::WriteMode;
use coda_science::{
    feed::{FeedTarget, LiteratureFeedRequest, runLiteratureFeed},
    manuscript::readPaperPageExcerpt,
    ocr::{
        ImportPaperOptions, OcrMode, OcrProgressUpdate, PaperImportServices, PaperImportSource,
        importPaperIntoWorkspace,
    },
    sources::{AcademicSource, SnowballMode, SourceSearchQuery, searchAcademicSources},
    workspace::{
        isSymlinkMeta, nowIsoUtc, readPaperMeta, readWorkspaceText, resolveSafeWorkspacePath,
        validateSlug, writeWorkspaceText,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const sensitivePdfSegments: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".gpg",
    ".aws",
    ".coda",
    ".kube",
    ".azure",
    ".gcloud",
    ".docker",
    ".git",
    ".hg",
    ".svn",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".password-store",
    ".helm",
    ".terraform",
    ".vault-token",
    ".mozilla",
    ".chrome",
    ".env",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TopicRadarConfig {
    directory: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default = "defaultRadarSources")]
    sources: Vec<String>,
    #[serde(default)]
    categories: Vec<String>,
    #[serde(default)]
    lastCheckedAt: Option<String>,
}

fn defaultRadarSources() -> Vec<String> {
    vec!["arxiv".to_owned(), "openalex".to_owned()]
}

fn parseAcademicSource(raw: &str) -> Result<AcademicSource, Fail> {
    AcademicSource::fromStr(raw).ok_or_else(|| invalidField("source"))
}

fn parseAcademicSourcesList(val: Option<&Value>) -> Result<Vec<AcademicSource>, Fail> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(raw) = item.as_str() else {
            return Err(invalidField("sources"));
        };
        let src = parseAcademicSource(raw)?;
        if !out.contains(&src) {
            out.push(src);
        }
    }
    Ok(out)
}

fn validateExternalPdfPath(rawPath: &str) -> Result<PathBuf, Fail> {
    let p = Path::new(rawPath);
    if !p.is_absolute() {
        return Err(TurnError::forbidden("外部 PDF 路径必须是绝对路径").into());
    }
    if p.extension()
        .and_then(|e| e.to_str())
        .is_none_or(|e| !e.eq_ignore_ascii_case("pdf"))
    {
        return Err(TurnError::forbidden("仅允许访问 .pdf 文件").into());
    }
    for comp in p.components() {
        match comp {
            Component::ParentDir => {
                return Err(TurnError::forbidden("PDF 路径禁止包含 ..").into());
            }
            Component::Normal(seg) => {
                let lower = seg.to_string_lossy().to_ascii_lowercase();
                if sensitivePdfSegments.iter().any(|s| *s == lower) || lower.starts_with(".env.") {
                    return Err(TurnError::forbidden("PDF 路径禁止访问敏感目录").into());
                }
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    let meta = fs::symlink_metadata(p).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => TurnError::new(StatusCode::NOT_FOUND, "PDF 文件不存在"),
        _ => TurnError::new(StatusCode::FORBIDDEN, "无法访问 PDF 文件"),
    })?;
    if isSymlinkMeta(&meta) || !meta.is_file() {
        return Err(TurnError::forbidden("PDF 文件不能是符号链接").into());
    }
    coda_core::path::canonicalizePath(p)
        .map_err(|_| TurnError::new(StatusCode::NOT_FOUND, "PDF 文件不存在").into())
}

pub(super) async fn feed(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let mut sources = Vec::new();
    if let Some(arr) = input.get("sources").and_then(Value::as_array) {
        for val in arr {
            if let Some(raw) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                sources.push(parseAcademicSource(raw)?);
            }
        }
    }
    if sources.is_empty() {
        let srcRaw = trimmed(input, "source", 1, 64)?;
        sources.push(parseAcademicSource(srcRaw)?);
    }
    let subscriptionId = input
        .get("subscriptionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let category = input
        .get("category")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let journal = input
        .get("journal")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let query = input
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let cursorOffset = input
        .get("cursor")
        .and_then(Value::as_str)
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1, 50))
        .unwrap_or(25);
    let sinceDays = input
        .get("sinceDays")
        .and_then(Value::as_u64)
        .map(|n| (n as u32).clamp(1, 365))
        .or(Some(14));
    let markSeen = input
        .get("markSeen")
        .and_then(Value::as_bool)
        .unwrap_or(cursorOffset == 0);

    let wsDir = match input
        .get("directory")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(resolveAuthorizedDir(control, caller, raw)?),
        None => None,
    };

    let outbound = control.scienceOutbound()?;
    let cancel = CancellationToken::new();
    let fetchLimit = (limit + cursorOffset).min(50);

    let resp = match wsDir {
        Some(ref dir) => {
            let leaseOwned = if markSeen {
                requireAuthorizedWriteLease(dir, lease)?
            } else {
                None
            };
            let target = FeedTarget::Workspace {
                workspace: dir,
                clientId: leaseOwned.as_deref(),
            };
            runLiteratureFeed(
                &outbound,
                &target,
                LiteratureFeedRequest {
                    subscriptionId,
                    sources,
                    query,
                    category,
                    journal,
                    issn: None,
                    sinceDays,
                    limit: Some(fetchLimit),
                    markSeen,
                },
                &cancel,
            )
            .await
            .map_err(mapScienceError)?
        }
        None => {
            let target = FeedTarget::Host {
                dataRoot: &control.data,
            };
            runLiteratureFeed(
                &outbound,
                &target,
                LiteratureFeedRequest {
                    subscriptionId,
                    sources,
                    query,
                    category,
                    journal,
                    issn: None,
                    sinceDays,
                    limit: Some(fetchLimit),
                    markSeen,
                },
                &cancel,
            )
            .await
            .map_err(mapScienceError)?
        }
    };

    let total = resp.items.len();
    let sliced: Vec<Value> = resp
        .items
        .into_iter()
        .skip(cursorOffset)
        .take(limit)
        .map(|c| candidateToPublicJson(&c))
        .collect();
    let nextCursor = if cursorOffset + sliced.len() < total && total < 50 {
        Some((cursorOffset + sliced.len()).to_string())
    } else {
        None
    };

    Ok(json!({
        "items": sliced,
        "nextCursor": nextCursor,
        "total": total,
        "totalNew": resp.totalNew,
        "filteredSeenCount": resp.filteredSeenCount,
        "subscriptionId": resp.subscriptionId,
    }))
}

pub(super) async fn search(control: &Control, input: &Map<String, Value>) -> Result<Value, Fail> {
    let sources = parseAcademicSourcesList(input.get("sources"))?;
    if sources.is_empty() {
        return Err(invalidField("sources"));
    }
    let query = trimmed(input, "query", 1, 1000)?.to_owned();
    let category = input
        .get("category")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let yearFrom = input
        .get("yearFrom")
        .and_then(Value::as_i64)
        .map(|v| v as i32);
    let yearTo = input.get("yearTo").and_then(Value::as_i64).map(|v| v as i32);
    let limit = input
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, 50));
    let openAccessOnly = input
        .get("openAccessOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let outbound = control.scienceOutbound()?;
    let cancel = CancellationToken::new();
    let res = searchAcademicSources(
        &outbound,
        &SourceSearchQuery {
            sources,
            query: Some(query),
            category,
            yearFrom,
            yearTo,
            limit,
            ..Default::default()
        },
        &cancel,
    )
    .await
    .map_err(mapScienceError)?;

    let items: Vec<Value> = res
        .items
        .into_iter()
        .filter(|c| !openAccessOnly || c.isOpenAccess || c.pdfUrl.is_some() || c.oaUrl.is_some())
        .map(|c| candidateToPublicJson(&c))
        .collect();

    Ok(json!({ "items": items }))
}

pub(super) async fn snowball(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let direction = match input.get("direction").and_then(Value::as_str) {
        Some("citedBy") => SnowballMode::CitedBy,
        Some("references") => SnowballMode::References,
        _ => return Err(invalidField("direction")),
    };
    let mut openAlexId = input
        .get("openAlexId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut doi = input
        .get("doi")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if openAlexId.is_none()
        && doi.is_none()
        && let (Some(rawDir), Some(slug)) = (
            input
                .get("directory")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            input
                .get("paperSlug")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty()),
        )
    {
        validateSlug(slug, "paperSlug").map_err(mapScienceError)?;
        let dir = resolveAuthorizedDir(control, caller, rawDir)?;
        let slugOwned = slug.to_owned();
        let meta = tokio::task::spawn_blocking(move || readPaperMeta(&dir, &slugOwned))
            .await
            .map_err(|_| unavailable())?
            .map_err(mapScienceError)?;
        openAlexId = meta.openalexId;
        doi = meta.doi;
    }

    let targetWorkId = openAlexId.or(doi).ok_or_else(|| {
        TurnError::bad("引文滚雪球需要文献包含 DOI 或 OpenAlex ID")
    })?;

    let outbound = control.scienceOutbound()?;
    let cancel = CancellationToken::new();
    let res = searchAcademicSources(
        &outbound,
        &SourceSearchQuery {
            sources: vec![AcademicSource::Openalex],
            snowballMode: Some(direction),
            targetWorkId: Some(targetWorkId),
            limit: Some(25),
            ..Default::default()
        },
        &cancel,
    )
    .await
    .map_err(mapScienceError)?;

    let items: Vec<Value> = res
        .items
        .into_iter()
        .map(|c| candidateToPublicJson(&c))
        .collect();

    Ok(json!({ "items": items }))
}

pub(super) async fn import(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let source = trimmed(input, "source", 1, 32)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let importSource = match source {
        "public" => {
            let itemVal = input.get("item").ok_or_else(|| invalidField("item"))?;
            PaperImportSource::Candidate(Box::new(publicItemToCandidate(itemVal)?))
        }
        "zotero" => {
            requireDesktopLocalOwner(caller, "仅限桌面本机导入 Zotero 文献")?;
            let itemKey = trimmed(input, "zoteroKey", 1, 64)?.to_owned();
            let zoteroDir = input
                .get("zoteroDataDir")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            PaperImportSource::Zotero {
                zoteroDir,
                itemKey,
                attachmentKey: None,
            }
        }
        "localPdf" => {
            requireDesktopLocalOwner(caller, "仅限桌面本机导入本地 PDF")?;
            let pdfRaw = trimmed(input, "localPdfPath", 1, 4096)?;
            let pdfPath = validateExternalPdfPath(pdfRaw)?;
            PaperImportSource::LocalPdf {
                pdfPath,
                title: None,
                doi: None,
            }
        }
        _ => return Err(invalidField("source")),
    };

    let runOcr = input.get("runOcr").and_then(Value::as_bool).unwrap_or(false);
    let requestedMode = input
        .get("ocrMode")
        .and_then(Value::as_str)
        .and_then(OcrMode::fromStr);
    let visionModelId = input
        .get("visionModelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let ocrLanguage = input
        .get("language")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| crate::routes::ocr::readOcrConfig(&control.settings).ok().map(|c| c.language));

    let (ocrMode, visionClient) = match requestedMode {
        Some(OcrMode::System) => (OcrMode::System, None),
        Some(OcrMode::Vision) if visionModelId.is_some() => {
            let authority = requireModelAuthority(control)?;
            (
                OcrMode::Vision,
                Some(AuthorityScienceVisionClient::new(
                    authority.clone(),
                    dir.clone(),
                    isDesktopLocalOwner(caller),
                    relayIdentityFor(caller),
                )),
            )
        }
        Some(OcrMode::None) => (OcrMode::None, None),
        Some(OcrMode::TextLayer) => (OcrMode::TextLayer, None),
        _ if runOcr && visionModelId.is_some() => {
            let authority = requireModelAuthority(control)?;
            (
                OcrMode::Vision,
                Some(AuthorityScienceVisionClient::new(
                    authority.clone(),
                    dir.clone(),
                    isDesktopLocalOwner(caller),
                    relayIdentityFor(caller),
                )),
            )
        }
        _ if runOcr => (OcrMode::System, None),
        _ => (OcrMode::TextLayer, None),
    };

    let outbound = control.scienceOutbound()?;
    let cancel = CancellationToken::new();
    let result = importPaperIntoWorkspace(
        &dir,
        leaseOwned.as_deref(),
        importSource,
        ImportPaperOptions {
            ocrMode,
            visionModelId,
            systemOcrBin: control.systemOcrBin().map(Path::to_path_buf),
            ocrLanguage,
            ..Default::default()
        },
        PaperImportServices {
            outbound: Some(&outbound),
            visionClient: visionClient
                .as_ref()
                .map(|c| c as &dyn coda_science::ocr::ScienceVisionClient),
            progress: None,
        },
        &cancel,
    )
    .await
    .map_err(mapScienceError)?;

    Ok(json!({
        "paper": paperMetaToApiJson(&result.meta, None),
    }))
}

pub(super) async fn paper(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let slug = trimmed(input, "slug", 1, 96)?.to_owned();
    validateSlug(&slug, "slug").map_err(mapScienceError)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let runs = control.scienceRuns.clone();

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let meta = readPaperMeta(&dir, &slug).map_err(mapScienceError)?;
        let fulltext = readWorkspaceText(&dir, &format!("literature/{slug}/fulltext.md"), 16 * 1024 * 1024).ok();
        let hasPdf = meta.pdfRelPath.is_some() || meta.externalPdfPath.is_some();
        let liveOcr = runs.getOcrStatus(&dir, &slug);
        Ok(json!({
            "paper": paperMetaToApiJson(&meta, liveOcr),
            "fulltext": fulltext,
            "hasPdf": hasPdf,
        }))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn pdf(
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let slug = trimmed(input, "slug", 1, 96)?.to_owned();
    validateSlug(&slug, "slug").map_err(mapScienceError)?;
    let dir = resolvePageAssetDir(control, caller, rawDir)?;
    let isLocal = isPageAssetLocalOwner(caller);

    let meta = tokio::task::spawn_blocking(move || readPaperMeta(&dir, &slug).map(|m| (dir, m)))
        .await
        .map_err(|_| unavailable())?
        .map_err(mapScienceError)?;
    let (dir, meta) = meta;

    let filePath = if let Some(rel) = meta.pdfRelPath.as_deref() {
        resolveSafeWorkspacePath(&dir, rel, false).map_err(mapScienceError)?
    } else if let Some(ext) = meta.externalPdfPath.as_deref() {
        if !isLocal {
            return Err(TurnError::forbidden("外部 PDF 附件仅限桌面本机访问").into());
        }
        validateExternalPdfPath(ext)?
    } else {
        return Err(TurnError::new(StatusCode::NOT_FOUND, "该文献暂无可用的 PDF 文件").into());
    };

    let mut extra = HeaderMap::new();
    extra.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/pdf"));
    extra.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("inline"));
    extra.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    let resp = sendFile::send(filePath, &parts.method, &parts.headers, extra).await?;
    Ok(Out::Raw(resp))
}

pub(super) async fn ocrStream(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let slug = trimmed(input, "slug", 1, 96)?.to_owned();
    validateSlug(&slug, "slug").map_err(mapScienceError)?;
    let requestedMode = input
        .get("ocrMode")
        .and_then(Value::as_str)
        .and_then(OcrMode::fromStr)
        .unwrap_or(OcrMode::Vision);
    let ocrLanguage = input
        .get("language")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| crate::routes::ocr::readOcrConfig(&control.settings).ok().map(|c| c.language));
    let visionModelId = if requestedMode == OcrMode::System {
        None
    } else {
        Some(trimmed(input, "visionModelId", 1, 256)?.to_owned())
    };
    let startPage = input.get("startPage").and_then(Value::as_u64).map(|v| v as u32);
    let endPage = input.get("endPage").and_then(Value::as_u64).map(|v| v as u32);

    let isLocal = isDesktopLocalOwner(caller);
    if visionModelId
        .as_deref()
        .is_some_and(|id| id.starts_with("custom:"))
        && !isLocal
    {
        return Err(TurnError::forbidden("接力或配对连接不可使用本机离线自定义供应商").into());
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let dirMetaCheck = dir.clone();
    let slugMetaCheck = slug.clone();
    let meta = tokio::task::spawn_blocking(move || readPaperMeta(&dirMetaCheck, &slugMetaCheck))
        .await
        .map_err(|_| unavailable())?
        .map_err(mapScienceError)?;
    if meta.pdfRelPath.is_none() && meta.externalPdfPath.is_none() {
        return Err(TurnError::bad("该文献尚未关联 PDF 文件，请先补充或同步 PDF 后再执行 OCR").into());
    }
    if meta.externalPdfPath.is_some() && meta.pdfRelPath.is_none() && !isLocal {
        return Err(TurnError::forbidden("外部关联 PDF 仅限桌面本机执行 OCR").into());
    }

    let authorityOpt = if requestedMode == OcrMode::System {
        None
    } else {
        Some(requireModelAuthority(control)?.clone())
    };
    let totalHint = match (startPage, endPage, meta.pageCount) {
        (Some(s), Some(e), Some(pc)) => e.min(pc).saturating_sub(s.max(1)) + 1,
        (_, _, Some(pc)) => pc,
        _ => 1,
    };

    let cancel = CancellationToken::new();
    let runEntry = control
        .scienceRuns
        .registerOcr(&dir, &slug, cancel.clone(), totalHint)
        .map_err(|msg| TurnError::new(StatusCode::CONFLICT, msg))?;

    let (tx, rx) = mpsc::unbounded_channel();
    let visionClient = authorityOpt.map(|authority| {
        AuthorityScienceVisionClient::new(
            authority,
            dir.clone(),
            isLocal,
            relayIdentityFor(caller),
        )
    });
    let systemOcrBin = control.systemOcrBin().map(Path::to_path_buf);
    let outbound = control.scienceOutbound()?;
    let runs = control.scienceRuns.clone();
    let runUuid = runEntry.runUuid;
    let taskCancel = cancel.clone();

    tokio::spawn(async move {
        struct OcrCleanup {
            runs: Arc<crate::science::ScienceRunRegistry>,
            dir: PathBuf,
            slug: String,
            runUuid: uuid::Uuid,
        }
        impl Drop for OcrCleanup {
            fn drop(&mut self) {
                self.runs.removeOcr(&self.dir, &self.slug, self.runUuid);
            }
        }
        let _cleanup = OcrCleanup {
            runs: runs.clone(),
            dir: dir.clone(),
            slug: slug.clone(),
            runUuid,
        };

        sendNdjsonEvent(
            &tx,
            &json!({
                "type": "progress",
                "currentPage": 0,
                "totalPages": totalHint,
                "status": "running",
            }),
        );

        let txCb = tx.clone();
        let entryCb = runEntry.clone();
        let progressCb: coda_science::ocr::OcrProgressCallback = Arc::new(move |u: OcrProgressUpdate| {
            entryCb.updateProgress(u.completedPages, u.totalPages);
            sendNdjsonEvent(
                &txCb,
                &json!({
                    "type": "progress",
                    "currentPage": u.completedPages,
                    "totalPages": u.totalPages,
                    "status": "running",
                }),
            );
            if let Some(page) = u.latestPage {
                sendNdjsonEvent(
                    &txCb,
                    &json!({
                        "type": "pageDone",
                        "page": page,
                        "totalPages": u.totalPages,
                        "markdownSnippet": u.latestMarkdown,
                    }),
                );
            }
        });

        let result = importPaperIntoWorkspace(
            &dir,
            leaseOwned.as_deref(),
            PaperImportSource::ExistingPaper {
                paperSlug: slug.clone(),
            },
            ImportPaperOptions {
                ocrMode: requestedMode,
                visionModelId,
                systemOcrBin,
                ocrLanguage,
                startPage,
                endPage,
                ..Default::default()
            },
            PaperImportServices {
                outbound: Some(&outbound),
                visionClient: visionClient
                    .as_ref()
                    .map(|c| c as &dyn coda_science::ocr::ScienceVisionClient),
                progress: Some(progressCb),
            },
            &taskCancel,
        )
        .await;

        match result {
            Ok(imported) => {
                let total = imported.meta.pageCount.unwrap_or(totalHint);
                runEntry.updateProgress(total, total);
                runEntry.finish("completed", None);
                let fulltext = imported
                    .fulltextRelPath
                    .as_deref()
                    .and_then(|rel| readWorkspaceText(&dir, rel, 16 * 1024 * 1024).ok());
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "progress",
                        "currentPage": total,
                        "totalPages": total,
                        "status": "completed",
                    }),
                );
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "done",
                        "cancelled": false,
                        "fulltext": fulltext,
                    }),
                );
            }
            Err(err) if taskCancel.is_cancelled() || err.code == "CANCELLED" => {
                runEntry.finish("cancelled", None);
                let snap = runEntry.snapshot();
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "progress",
                        "currentPage": snap.currentPage,
                        "totalPages": snap.totalPages,
                        "status": "cancelled",
                    }),
                );
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "done",
                        "cancelled": true,
                    }),
                );
            }
            Err(err) => {
                runEntry.finish("failed", Some(err.message.clone()));
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "error",
                        "message": err.message,
                    }),
                );
            }
        }
    });

    Ok(Out::Raw(ndjsonResponse(rx, cancel)))
}

pub(super) async fn ocrCancel(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let slug = trimmed(input, "slug", 1, 96)?;
    validateSlug(slug, "slug").map_err(mapScienceError)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let cancelled = control.scienceRuns.cancelOcr(&dir, slug);
    Ok(json!({ "cancelled": cancelled }))
}

fn readRadarConfigFromDisk(dir: &Path) -> Result<TopicRadarConfig, Fail> {
    let dirStr = dir.to_string_lossy().into_owned();
    match readWorkspaceText(dir, ".coda/science/radarConfig.json", 1024 * 1024) {
        Ok(raw) => {
            let mut cfg: TopicRadarConfig = serde_json::from_str(&raw).unwrap_or(TopicRadarConfig {
                directory: dirStr.clone(),
                keywords: Vec::new(),
                sources: defaultRadarSources(),
                categories: Vec::new(),
                lastCheckedAt: None,
            });
            cfg.directory = dirStr;
            if cfg.sources.is_empty() {
                cfg.sources = defaultRadarSources();
            }
            Ok(cfg)
        }
        Err(err) if err.code == "NOT_FOUND" => Ok(TopicRadarConfig {
            directory: dirStr,
            keywords: Vec::new(),
            sources: defaultRadarSources(),
            categories: Vec::new(),
            lastCheckedAt: None,
        }),
        Err(err) => Err(mapScienceError(err)),
    }
}

pub(super) async fn getRadarConfig(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let cfg = readRadarConfigFromDisk(&dir)?;
        Ok(serde_json::to_value(cfg).unwrap_or_else(|_| json!({})))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn saveRadarConfig(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let keywords: Vec<String> = input
        .get("keywords")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let categories: Vec<String> = input
        .get("categories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let sourcesRaw = parseAcademicSourcesList(input.get("sources"))?;
    let sources: Vec<String> = if sourcesRaw.is_empty() {
        defaultRadarSources()
    } else {
        sourcesRaw.into_iter().map(|s| s.asStr().to_owned()).collect()
    };
    let lastCheckedAt = input
        .get("lastCheckedAt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let existing = readRadarConfigFromDisk(&dir)?;
        let cfg = TopicRadarConfig {
            directory: dir.to_string_lossy().into_owned(),
            keywords,
            sources,
            categories,
            lastCheckedAt: lastCheckedAt.or(existing.lastCheckedAt),
        };
        let raw = serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| "{}".into());
        writeWorkspaceText(
            &dir,
            leaseOwned.as_deref(),
            ".coda/science/radarConfig.json",
            &raw,
            WriteMode::Atomic,
            None,
        )
        .map_err(mapScienceError)?;
        Ok(serde_json::to_value(cfg).unwrap_or_else(|_| json!({})))
    })
    .await
    .map_err(|_| unavailable())?
}

pub(super) async fn refreshRadar(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let dirRead = dir.clone();
    let mut cfg = tokio::task::spawn_blocking(move || readRadarConfigFromDisk(&dirRead))
        .await
        .map_err(|_| unavailable())??;
    if cfg.keywords.is_empty() && cfg.categories.is_empty() {
        return Err(TurnError::bad("请先在课题文献雷达中设置关键词或学科分类").into());
    }

    let sources: Vec<AcademicSource> = cfg
        .sources
        .iter()
        .filter_map(|s| AcademicSource::fromStr(s))
        .collect();
    let sources = if sources.is_empty() {
        vec![AcademicSource::Arxiv, AcademicSource::Openalex]
    } else {
        sources
    };

    let outbound = control.scienceOutbound()?;
    let cancel = CancellationToken::new();
    let target = FeedTarget::Workspace {
        workspace: &dir,
        clientId: leaseOwned.as_deref(),
    };

    let queryStr = (!cfg.keywords.is_empty()).then(|| cfg.keywords.join(" OR "));
    let categories: Vec<Option<String>> = if cfg.categories.is_empty() {
        vec![None]
    } else {
        cfg.categories.iter().cloned().map(Some).collect()
    };

    let mut seenCanon = HashSet::new();
    let mut items = Vec::new();
    for cat in categories {
        let res = runLiteratureFeed(
            &outbound,
            &target,
            LiteratureFeedRequest {
                subscriptionId: Some("topic-radar".to_owned()),
                sources: sources.clone(),
                query: queryStr.clone(),
                category: cat,
                journal: None,
                issn: None,
                sinceDays: Some(14),
                limit: Some(25),
                markSeen: true,
            },
            &cancel,
        )
        .await
        .map_err(mapScienceError)?;
        for item in res.items {
            if seenCanon.insert(item.canonicalKey.clone()) {
                items.push(candidateToPublicJson(&item));
            }
        }
    }

    cfg.lastCheckedAt = Some(nowIsoUtc());
    let dirSave = dir.clone();
    let cfgJson = serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| "{}".into());
    let _ = tokio::task::spawn_blocking(move || {
        writeWorkspaceText(
            &dirSave,
            leaseOwned.as_deref(),
            ".coda/science/radarConfig.json",
            &cfgJson,
            WriteMode::Atomic,
            None,
        )
    })
    .await;

    let newCount = items.len();
    Ok(json!({
        "items": items,
        "newCount": newCount,
    }))
}

pub(super) async fn excerpt(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let keyOrSlug = input
        .get("citeKey")
        .or_else(|| input.get("slug"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalidField("citeKey"))?
        .to_owned();
    let parsePageField = |key: &str| -> Option<u32> {
        input.get(key).and_then(|v| {
            v.as_u64()
                .map(|n| n as u32)
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
        })
    };
    let page = parsePageField("page");
    let pageEnd = parsePageField("pageEnd");
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;

    tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let excerpt = readPaperPageExcerpt(&dir, &keyOrSlug, page, pageEnd).map_err(mapScienceError)?;
        Ok(serde_json::to_value(excerpt).map_err(|_| unavailable())?)
    })
    .await
    .map_err(|_| unavailable())?
}

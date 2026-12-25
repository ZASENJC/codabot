//! 原生 `/api/science/*` 科研业务路由：工程管理、Zotero 只读桥接、公开信源检索/雪球/雷达、
//! 多模态分页 OCR、知识卡/文稿防冲突读写、单模型语义研讨流、异构圆桌编排及科研绘图留痕。
#![allow(non_snake_case, non_upper_case_globals)]

mod chat;
mod figures;
mod files;
mod knowledge;
mod literature;
mod manuscript;
mod ocrWorkflow;
mod projects;
mod roundtable;
mod roundtableLookup;
mod sessions;
mod zotero;

use super::{
    Caller, Control, Fail, Out, guard, input as parseJsonInput, resolveWorkspace,
    workspace::avatarDirectoryGuard,
};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::{
    body::Body,
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    response::Response,
};
use bytes::Bytes;
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::{
    lease::Leases,
    oidc::Tenant,
    storage::StorageError,
};
use coda_science::{
    error::ScienceError,
    paperIndex::syncWorkspaceIndex,
    roundtable::PinnedReference,
    sources::PaperCandidate,
    workspace::{
        PaperMeta, ScienceProjectSummary, WorkspaceItemEntry,
        isDirectTextManuscriptExtension, isDirectlyEditableManuscriptExtension,
        isNativeRichManuscriptExtension, readWorkspaceText, splitFrontmatter,
    },
};
use futures_util::stream;
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(crate) const ndjsonHeartbeatInterval: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    ProjectsList,
    ProjectsCreate,
    ProjectsOpen,
    ProjectsRemove,
    WorkspaceTree,
    WorkspaceFiles,
    WorkspaceFile,
    WorkspaceInspect,
    ZoteroStatus,
    ZoteroCollections,
    ZoteroItems,
    ZoteroSync,
    LiteratureFeed,
    LiteratureSearch,
    LiteratureSnowball,
    LiteratureImport,
    LiteraturePaper,
    LiteratureExcerpt,
    LiteraturePdf,
    LiteratureOcr,
    LiteratureOcrCancel,
    RadarConfigGet,
    RadarConfigSave,
    RadarRefresh,
    KnowledgeRead,
    KnowledgeSave,
    KnowledgeSaveCard,
    ManuscriptImport,
    ManuscriptExport,
    ManuscriptApplyTrackChanges,
    ManuscriptUpgradeDocx,
    ManuscriptSuggestionsList,
    ManuscriptSuggestionsResolve,
    SessionsList,
    SessionsCreate,
    SessionsHistory,
    SessionsArchive,
    SessionsRename,
    SessionsDelete,
    ChatStream,
    ChatAnswer,
    ChatStop,
    RoundtableStart,
    RoundtableSteer,
    RoundtableFollowUp,
    RoundtableStop,
    FiguresDetail,
    FiguresAsset,
    FiguresActivate,
    FiguresRerun,
    OcrWorkflowList,
    OcrWorkflowDetail,
    OcrWorkflowRun,
    OcrWorkflowApply,
    OcrWorkflowCancel,
}

impl Op {
    /// `path` 已由 `Route::lookup` 去掉末尾斜杠并转为小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/science/projects" if get => Self::ProjectsList,
            "/api/science/projects/create" if post => Self::ProjectsCreate,
            "/api/science/projects/open" if post => Self::ProjectsOpen,
            "/api/science/projects/remove" if post => Self::ProjectsRemove,
            "/api/science/workspace/tree" if get => Self::WorkspaceTree,
            "/api/science/workspace/files" if get => Self::WorkspaceFiles,
            "/api/science/workspace/file" if get => Self::WorkspaceFile,
            "/api/science/workspace/inspect" if get => Self::WorkspaceInspect,
            "/api/science/zotero/status" if get => Self::ZoteroStatus,
            "/api/science/zotero/collections" if get => Self::ZoteroCollections,
            "/api/science/zotero/items" if get => Self::ZoteroItems,
            "/api/science/zotero/sync" if post => Self::ZoteroSync,
            "/api/science/literature/feed" if post => Self::LiteratureFeed,
            "/api/science/literature/search" if post => Self::LiteratureSearch,
            "/api/science/literature/snowball" if post => Self::LiteratureSnowball,
            "/api/science/literature/import" if post => Self::LiteratureImport,
            "/api/science/literature/paper" if get => Self::LiteraturePaper,
            "/api/science/literature/excerpt" if get => Self::LiteratureExcerpt,
            "/api/science/literature/pdf" if get => Self::LiteraturePdf,
            "/api/science/literature/ocr" if post => Self::LiteratureOcr,
            "/api/science/literature/ocr/cancel" if post => Self::LiteratureOcrCancel,
            "/api/science/radar/config" if get => Self::RadarConfigGet,
            "/api/science/radar/config" if post => Self::RadarConfigSave,
            "/api/science/literature/radar/refresh" if post => Self::RadarRefresh,
            "/api/science/knowledge/read" if get => Self::KnowledgeRead,
            "/api/science/knowledge/save" if post => Self::KnowledgeSave,
            "/api/science/knowledge/savecard" if post => Self::KnowledgeSaveCard,
            "/api/science/manuscript/import" if post => Self::ManuscriptImport,
            "/api/science/manuscript/export" if post => Self::ManuscriptExport,
            "/api/science/manuscript/applytrackchanges" if post => Self::ManuscriptApplyTrackChanges,
            "/api/science/manuscript/upgradedocx" if post => Self::ManuscriptUpgradeDocx,
            "/api/science/manuscript/suggestions" if get => Self::ManuscriptSuggestionsList,
            "/api/science/manuscript/suggestions/resolve" if post => Self::ManuscriptSuggestionsResolve,
            "/api/science/sessions" if get => Self::SessionsList,
            "/api/science/sessions/create" if post => Self::SessionsCreate,
            "/api/science/sessions/history" if get => Self::SessionsHistory,
            "/api/science/sessions/archive" if post => Self::SessionsArchive,
            "/api/science/sessions/rename" if post => Self::SessionsRename,
            "/api/science/sessions/delete" if post => Self::SessionsDelete,
            "/api/science/chat/stream" if post => Self::ChatStream,
            "/api/science/chat/answer" if post => Self::ChatAnswer,
            "/api/science/chat/stop" if post => Self::ChatStop,
            "/api/science/roundtable/start" if post => Self::RoundtableStart,
            "/api/science/roundtable/steer" if post => Self::RoundtableSteer,
            "/api/science/roundtable/followup" if post => Self::RoundtableFollowUp,
            "/api/science/roundtable/stop" if post => Self::RoundtableStop,
            "/api/science/figures/detail" if get => Self::FiguresDetail,
            "/api/science/figures/asset" if get => Self::FiguresAsset,
            "/api/science/figures/activate" if post => Self::FiguresActivate,
            "/api/science/figures/rerun" if post => Self::FiguresRerun,
            "/api/science/ocrworkflow/list" if get => Self::OcrWorkflowList,
            "/api/science/ocrworkflow/detail" if get => Self::OcrWorkflowDetail,
            "/api/science/ocrworkflow/run" if post => Self::OcrWorkflowRun,
            "/api/science/ocrworkflow/apply" if post => Self::OcrWorkflowApply,
            "/api/science/ocrworkflow/cancel" if post => Self::OcrWorkflowCancel,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        !matches!(
            self,
            Self::LiteratureOcr
                | Self::OcrWorkflowRun
                | Self::ChatStream
                | Self::RoundtableStart
                | Self::RoundtableFollowUp
        )
    }

    fn isPageAsset(self) -> bool {
        matches!(self, Self::LiteraturePdf | Self::FiguresAsset)
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    if op.isPageAsset() {
        guard::pageRequest(caller)?;
    } else {
        guard::appRequest(caller)?;
    }
    if matches!(control.scienceState(), crate::profile::ScienceState::Missing) {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "Coda for Science 尚未下载或已删除，请在「设置 → 模块」下载后使用",
        )
        .into());
    }

    let input = parseJsonInput(parts, body).await?;
    let lease = extractLease(parts);

    match op {
        Op::ProjectsList => projects::list(control, caller).await.map(Out::Data),
        Op::ProjectsCreate => projects::create(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::ProjectsOpen => projects::open(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::ProjectsRemove => projects::remove(control, caller, &input)
            .await
            .map(Out::Data),
        Op::WorkspaceTree => projects::tree(control, caller, &input).await.map(Out::Data),
        Op::WorkspaceFiles => files::list(control, caller, &input).await.map(Out::Data),
        Op::WorkspaceFile => files::read(control, caller, &input).await.map(Out::Data),
        Op::WorkspaceInspect => files::inspect(control, caller, &input).await.map(Out::Data),

        Op::ZoteroStatus => zotero::status(caller, &input).await.map(Out::Data),
        Op::ZoteroCollections => zotero::collections(caller, &input).await.map(Out::Data),
        Op::ZoteroItems => zotero::items(caller, &input).await.map(Out::Data),
        Op::ZoteroSync => zotero::sync(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),

        Op::LiteratureFeed => literature::feed(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::LiteratureSearch => literature::search(control, &input).await.map(Out::Data),
        Op::LiteratureSnowball => literature::snowball(control, caller, &input)
            .await
            .map(Out::Data),
        Op::LiteratureImport => literature::import(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::LiteraturePaper => literature::paper(control, caller, &input)
            .await
            .map(Out::Data),
        Op::LiteratureExcerpt => literature::excerpt(control, caller, &input)
            .await
            .map(Out::Data),
        Op::LiteraturePdf => literature::pdf(control, caller, parts, &input).await,
        Op::LiteratureOcr => {
            literature::ocrStream(control, caller, lease.as_deref(), &input).await
        }
        Op::LiteratureOcrCancel => literature::ocrCancel(control, caller, &input)
            .await
            .map(Out::Data),
        Op::RadarConfigGet => literature::getRadarConfig(control, caller, &input)
            .await
            .map(Out::Data),
        Op::RadarConfigSave => {
            literature::saveRadarConfig(control, caller, lease.as_deref(), &input)
                .await
                .map(Out::Data)
        }
        Op::RadarRefresh => literature::refreshRadar(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),

        Op::KnowledgeRead => knowledge::read(control, caller, &input).await.map(Out::Data),
        Op::KnowledgeSave => knowledge::save(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::KnowledgeSaveCard => knowledge::saveCard(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::ManuscriptImport => manuscript::importDoc(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::ManuscriptExport => manuscript::exportDoc(control, caller, &input)
            .await
            .map(Out::Data),
        Op::ManuscriptApplyTrackChanges => {
            manuscript::applyTrackChanges(control, caller, lease.as_deref(), &input)
                .await
                .map(Out::Data)
        }
        Op::ManuscriptUpgradeDocx => {
            manuscript::upgradeDocx(control, caller, lease.as_deref(), &input)
                .await
                .map(Out::Data)
        }
        Op::ManuscriptSuggestionsList => manuscript::listSuggestions(control, caller, &input)
            .await
            .map(Out::Data),
        Op::ManuscriptSuggestionsResolve => {
            manuscript::resolveSuggestions(control, caller, lease.as_deref(), &input)
                .await
                .map(Out::Data)
        }

        Op::SessionsList => sessions::list(control, caller, &input).await.map(Out::Data),
        Op::SessionsCreate => sessions::create(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::SessionsHistory => sessions::history(control, caller, &input)
            .await
            .map(Out::Data),
        Op::SessionsArchive => sessions::archive(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::SessionsRename => sessions::rename(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::SessionsDelete => sessions::delete(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),

        Op::ChatStream => chat::stream(control, caller, lease.as_deref(), &input).await,
        Op::ChatAnswer => chat::answer(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::ChatStop => chat::stop(control, caller, &input).await.map(Out::Data),

        Op::RoundtableStart => roundtable::start(control, caller, lease.as_deref(), &input).await,
        Op::RoundtableSteer => roundtable::steer(control, caller, &input)
            .await
            .map(Out::Data),
        Op::RoundtableFollowUp => {
            roundtable::followUp(control, caller, lease.as_deref(), &input).await
        }
        Op::RoundtableStop => roundtable::stop(control, caller, &input)
            .await
            .map(Out::Data),

        Op::FiguresDetail => figures::detail(control, caller, &input).await.map(Out::Data),
        Op::FiguresAsset => figures::asset(control, caller, parts, &input).await,
        Op::FiguresActivate => figures::activate(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::FiguresRerun => figures::rerun(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::OcrWorkflowList => ocrWorkflow::list(control, caller, &input)
            .await
            .map(Out::Data),
        Op::OcrWorkflowDetail => ocrWorkflow::detail(control, caller, &input)
            .await
            .map(Out::Data),
        Op::OcrWorkflowRun => ocrWorkflow::run(control, caller, lease.as_deref(), &input).await,
        Op::OcrWorkflowApply => ocrWorkflow::apply(control, caller, lease.as_deref(), &input)
            .await
            .map(Out::Data),
        Op::OcrWorkflowCancel => ocrWorkflow::cancel(control, caller, &input)
            .await
            .map(Out::Data),
    }
}

pub(super) fn extractLease(parts: &Parts) -> Option<String> {
    parts
        .headers
        .get("x-coda-lease")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(super) fn mapScienceError(err: ScienceError) -> Fail {
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    TurnError {
        status,
        message: err.message,
        code: Some(err.code.to_owned()),
    }
    .into()
}

pub(super) fn isDesktopLocalOwner(caller: &Caller) -> bool {
    matches!(caller.source, RequestSource::Local) && caller.localClient && caller.localOwner
}

/// 供 `<iframe>` / `<img>` 等无法附加自定义请求头的只读页面资产（已通过 `guard::pageRequest` 同源校验）解析目录。
pub(super) fn isPageAssetLocalOwner(caller: &Caller) -> bool {
    matches!(caller.source, RequestSource::Local) && caller.appPage && caller.localClient
}

pub(super) fn resolvePageAssetDir(
    control: &Control,
    caller: &Caller,
    rawDir: &str,
) -> Result<PathBuf, Fail> {
    let mut effective = caller.clone();
    if !effective.localOwner {
        effective.localOwner = match &effective.source {
            RequestSource::Local => effective.appPage && effective.localClient,
            RequestSource::Relay(_) => true,
            RequestSource::Paired(_) => false,
        };
    }
    resolveAuthorizedDir(control, &effective, rawDir)
}

pub(super) fn requireDesktopLocalOwner(caller: &Caller, msg: &str) -> Result<(), Fail> {
    if !isDesktopLocalOwner(caller) {
        return Err(TurnError::forbidden(msg).into());
    }
    Ok(())
}

pub(super) fn resolveAuthorizedDir(
    control: &Control,
    caller: &Caller,
    rawDir: &str,
) -> Result<PathBuf, Fail> {
    avatarDirectoryGuard(&control.bots, caller, rawDir)?;
    resolveWorkspace(&control.data, &control.bots, caller, rawDir).map_err(Into::into)
}

pub(super) fn requireDirectoryField<'a>(
    input: &'a Map<String, Value>,
    key: &str,
) -> Result<&'a str, Fail> {
    super::trimmed(input, key, 1, 4096)
}

/// 写工作区前由单一权威 `Leases::assertWrite` 校验占用，并返回实际应传给 `coda_science` 的 `clientId`。
pub(super) fn checkWriteLease(dir: &Path, effectiveLease: Option<&str>) -> Result<(), Fail> {
    Leases::assertWrite(dir, effectiveLease).map_err(|err| match err {
        StorageError::Lost | StorageError::Held => TurnError {
            status: StatusCode::CONFLICT,
            message: "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目".into(),
            code: Some("leaseLost".into()),
        }
        .into(),
        _ => TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "工作区占用校验失败").into(),
    })
}

pub(super) fn relayIdentityFor(caller: &Caller) -> Option<(Tenant, String)> {
    let RequestSource::Relay(raw) = &caller.source else {
        return None;
    };
    let (tenantRaw, userId) = raw.split_once(':')?;
    let tenant: Tenant = serde_json::from_value(Value::String(tenantRaw.to_owned())).ok()?;
    (!userId.is_empty()).then(|| (tenant, userId.to_owned()))
}

pub(super) fn requireAuthorizedWriteLease(
    dir: &Path,
    headerLease: Option<&str>,
) -> Result<Option<String>, Fail> {
    let eff = headerLease
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    checkWriteLease(dir, eff.as_deref())?;
    Ok(eff)
}

pub(super) fn requireModelAuthority(
    control: &Control,
) -> Result<&crate::model::ModelAuthority, Fail> {
    control.model.as_ref().ok_or_else(|| {
        TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "模型凭据托管服务尚未就绪").into()
    })
}

pub(super) fn ndjsonResponse(
    rx: mpsc::UnboundedReceiver<Bytes>,
    cancel: CancellationToken,
) -> Response {
    struct DropCancel(CancellationToken);
    impl Drop for DropCancel {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }
    let guard = Arc::new(DropCancel(cancel));
    let ticker = tokio::time::interval(ndjsonHeartbeatInterval);
    let bodyStream = stream::unfold((rx, guard, ticker), |(mut rx, guard, mut ticker)| async move {
        tokio::select! {
            biased;
            maybeChunk = rx.recv() => {
                maybeChunk.map(|chunk| (Ok::<Bytes, std::io::Error>(chunk), (rx, guard, ticker)))
            }
            _ = ticker.tick() => {
                Some((Ok::<Bytes, std::io::Error>(Bytes::from_static(b"\n")), (rx, guard, ticker)))
            }
        }
    });
    let mut resp = Response::new(Body::from_stream(bodyStream));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resp
}

pub(super) fn sendNdjsonEvent(tx: &mpsc::UnboundedSender<Bytes>, value: &Value) {
    if let Ok(mut line) = serde_json::to_vec(value) {
        line.push(b'\n');
        let _ = tx.send(Bytes::from(line));
    }
}

pub(super) fn summaryToApiJson(s: &ScienceProjectSummary) -> Value {
    json!({
        "directory": s.directory,
        "title": s.name,
        "name": s.name,
        "projectId": s.projectId,
        "topicSeed": s.topic,
        "literatureCount": s.paperCount,
        "knowledgeCount": s.knowledgeCount,
        "figureCount": s.figureCount,
        "manuscriptCount": s.manuscriptCount,
        "updatedAt": s.updatedAt,
        "missing": !s.exists,
    })
}

fn mapSourceType(raw: &str) -> &'static str {
    match raw {
        "arxiv" => "arxiv",
        "biorxiv" => "biorxiv",
        "medrxiv" => "medrxiv",
        "pubmed" => "pubmed",
        "openalex" => "openalex",
        "zotero" => "zotero",
        "local" | "localPdf" => "localPdf",
        _ => "manual",
    }
}

pub(super) fn paperMetaToApiJson(
    meta: &PaperMeta,
    ocrProgress: Option<crate::science::OcrRunStatus>,
) -> Value {
    let parseStatus = if ocrProgress
        .as_ref()
        .is_some_and(|p| p.status == "running")
        || meta.status == "processing"
    {
        "ocrRunning"
    } else if meta.status == "ready" {
        "ready"
    } else {
        "metadataOnly"
    };
    let hasPdf = meta.pdfRelPath.is_some() || meta.externalPdfPath.is_some();
    let citeKey = if meta.citeKey.trim().is_empty() {
        meta.paperSlug.as_str()
    } else {
        meta.citeKey.trim()
    };
    json!({
        "slug": meta.paperSlug,
        "citeKey": citeKey,
        "title": meta.title,
        "authors": meta.authors,
        "year": meta.year,
        "venue": meta.venue,
        "doi": meta.doi,
        "arxivId": meta.arxivId,
        "pmid": meta.pmid,
        "pmcid": meta.pmcid,
        "openAlexId": meta.openalexId,
        "sourceType": mapSourceType(&meta.source),
        "abstractText": meta.abstractText,
        "parseStatus": parseStatus,
        "hasPdf": hasPdf,
        "pdfHash": meta.pdfSha256,
        "pageCount": meta.pageCount,
        "ocrProgress": ocrProgress,
        "addedAt": meta.addedAt,
    })
}

pub(super) fn candidateToPublicJson(c: &PaperCandidate) -> Value {
    let source = match c.source.as_str() {
        "arxiv" => "arxiv",
        "biorxiv" => "biorxiv",
        "medrxiv" => "medrxiv",
        "pubmed" => "pubmed",
        _ => "openalex",
    };
    json!({
        "id": c.canonicalKey,
        "source": source,
        "title": c.title,
        "authors": c.authors,
        "year": c.year,
        "publishedAt": c.publishedAt,
        "venue": c.venue,
        "category": c.categories.first(),
        "doi": c.doi,
        "arxivId": c.arxivId,
        "pmid": c.pmid,
        "pmcid": c.pmcid,
        "openAlexId": c.openalexId,
        "citedByCount": c.citationCount,
        "abstractText": c.abstractText,
        "isOpenAccess": c.isOpenAccess,
        "oaUrl": c.pdfUrl.as_ref().or(c.oaUrl.as_ref()),
        "landingUrl": c.landingUrl,
    })
}

pub(super) fn publicItemToCandidate(val: &Value) -> Result<PaperCandidate, Fail> {
    let obj = val
        .as_object()
        .ok_or_else(|| super::invalidField("item"))?;
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| super::invalidField("item.title"))?
        .to_owned();
    let source = obj
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("openalex")
        .to_owned();
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let doi = obj.get("doi").and_then(Value::as_str).map(str::to_owned);
    let arxivId = obj
        .get("arxivId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let pmid = obj.get("pmid").and_then(Value::as_str).map(str::to_owned);
    let pmcid = obj.get("pmcid").and_then(Value::as_str).map(str::to_owned);
    let openalexId = obj
        .get("openAlexId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let oaUrl = obj.get("oaUrl").and_then(Value::as_str).map(str::to_owned);
    let landingUrl = obj
        .get("landingUrl")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let category = obj
        .get("category")
        .and_then(Value::as_str)
        .map(|s| vec![s.to_owned()])
        .unwrap_or_default();
    let authors = obj
        .get("authors")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let canonicalKey = if id.is_empty() {
        coda_science::sources::computeCanonicalKey(
            doi.as_deref(),
            arxivId.as_deref(),
            pmid.as_deref(),
            openalexId.as_deref(),
            &source,
            &title,
        )
    } else {
        id.clone()
    };
    let sourceId = arxivId
        .clone()
        .or_else(|| doi.clone())
        .or_else(|| pmid.clone())
        .or_else(|| openalexId.clone())
        .unwrap_or_else(|| id.clone());
    Ok(PaperCandidate {
        source,
        sourceId,
        canonicalKey,
        arxivId,
        doi,
        pmid,
        pmcid,
        openalexId,
        title,
        abstractText: obj
            .get("abstractText")
            .and_then(Value::as_str)
            .map(str::to_owned),
        authors,
        year: obj.get("year").and_then(Value::as_i64).map(|y| y as i32),
        publishedAt: obj
            .get("publishedAt")
            .and_then(Value::as_str)
            .map(str::to_owned),
        updatedAt: None,
        venue: obj.get("venue").and_then(Value::as_str).map(str::to_owned),
        categories: category,
        citationCount: obj.get("citedByCount").and_then(Value::as_u64),
        referencedWorks: Vec::new(),
        isOpenAccess: obj
            .get("isOpenAccess")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        oaUrl: oaUrl.clone(),
        pdfUrl: oaUrl,
        fulltextXmlUrl: None,
        landingUrl,
    })
}

pub(super) fn parseMarkdownItemFromEntry(
    dir: &Path,
    kind: &str,
    entry: &WorkspaceItemEntry,
) -> Value {
    let ext = Path::new(&entry.name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let stem = Path::new(&entry.name)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&entry.name)
        .to_owned();
    let isDirectText = kind == "knowledge" || isDirectTextManuscriptExtension(&ext);
    let isNativeRich = kind == "manuscript" && isNativeRichManuscriptExtension(&ext);
    let isDirectlyEditable =
        kind == "knowledge" || isDirectlyEditableManuscriptExtension(&ext);
    let raw = if isDirectText {
        readWorkspaceText(dir, &entry.relPath, 2 * 1024 * 1024).unwrap_or_default()
    } else {
        String::new()
    };
    let (fmOpt, _) = splitFrontmatter(&raw);
    let fmVal: Option<Value> = fmOpt.and_then(|y| serde_yaml_ng::from_str::<Value>(y).ok());

    let fmTitle = fmVal
        .as_ref()
        .and_then(|v| v.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let title = fmTitle
        .or_else(|| entry.title.clone())
        .unwrap_or_else(|| stem.clone());
    let createdAt = fmVal
        .as_ref()
        .and_then(|v| v.get("createdAt"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let sourceSessionId = fmVal
        .as_ref()
        .and_then(|v| v.get("sourceSessionId"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let sourceEntryId = fmVal
        .as_ref()
        .and_then(|v| v.get("sourceEntryId"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let citedPapers: Option<Vec<String>> = fmVal
        .as_ref()
        .and_then(|v| v.get("citedPapers"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty());

    let seats = fmVal.as_ref().and_then(|v| {
        if let Some(arr) = v.get("seats").and_then(Value::as_array)
            && !arr.is_empty()
        {
            return Some(Value::Array(arr.clone()));
        }
        let legacy = v.get("roundtableSeats")?.as_array()?;
        let parsed: Vec<Value> = legacy
            .iter()
            .filter_map(|item| item.as_str())
            .filter_map(|s| {
                let (role, model) = s.split_once(':')?;
                Some(json!({ "roleName": role.trim(), "modelId": model.trim() }))
            })
            .collect();
        (!parsed.is_empty()).then_some(Value::Array(parsed))
    });

    let voteSummary = fmVal.as_ref().and_then(|v| match v.get("voteSummary") {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(Value::Array(arr)) if !arr.is_empty() => {
            let joined: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
            (!joined.is_empty()).then(|| joined.join("；"))
        }
        _ => None,
    });

    json!({
        "path": entry.relPath,
        "slug": stem,
        "title": title,
        "kind": kind,
        "format": (!ext.is_empty()).then_some(ext),
        "readOnlyOriginal": kind == "manuscript" && !isDirectlyEditable,
        "nativeRich": isNativeRich,
        "updatedAt": entry.modifiedAt,
        "createdAt": createdAt,
        "citedPapers": citedPapers,
        "sourceSessionId": sourceSessionId,
        "sourceEntryId": sourceEntryId,
        "seats": seats,
        "voteSummary": voteSummary,
    })
}

pub(super) fn syncIndexBestEffort(dir: &Path) {
    let _ = syncWorkspaceIndex(dir);
}

pub(super) fn parseThinkingLevelOpt(
    val: Option<&Value>,
) -> Result<Option<RunOptionsThinkingLevel>, Fail> {
    match val {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value::<RunOptionsThinkingLevel>(v.clone())
            .map(Some)
            .map_err(|_| super::invalidField("thinkingLevel")),
    }
}

pub(super) fn parsePinnedRefs(raw: Option<&Value>) -> (Vec<Value>, Vec<PinnedReference>) {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return (Vec::new(), Vec::new());
    };
    let mut uiItems = Vec::with_capacity(arr.len());
    let mut coreItems = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        uiItems.push(item.clone());
        let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
        let slug = obj
            .get("slug")
            .and_then(Value::as_str)
            .or_else(|| obj.get("paperSlug").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let relPath = obj
            .get("path")
            .and_then(Value::as_str)
            .or_else(|| obj.get("relPath").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let (paperSlug, resolvedRelPath) = if kind == "paper" {
            (slug.or(id).map(str::to_owned), None)
        } else if matches!(kind, "knowledge" | "manuscript") {
            (None, relPath.or(id).map(str::to_owned))
        } else {
            (slug.map(str::to_owned), relPath.map(str::to_owned))
        };

        coreItems.push(PinnedReference {
            paperSlug,
            relPath: resolvedRelPath,
            startPage: obj.get("startPage").and_then(Value::as_u64).map(|v| v as u32),
            endPage: obj.get("endPage").and_then(Value::as_u64).map(|v| v as u32),
            startLine: obj.get("startLine").and_then(Value::as_u64).map(|v| v as u32),
            endLine: obj.get("endLine").and_then(Value::as_u64).map(|v| v as u32),
            snippet: obj
                .get("snippet")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
    }
    (uiItems, coreItems)
}

pub(super) fn parseAttachedQuotes(raw: Option<&Value>) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len().min(12));
    for item in arr.iter().take(12) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(rawText) = obj.get("text").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if rawText.is_empty() {
            continue;
        }
        let kind = match obj.get("kind").and_then(Value::as_str) {
            Some(k @ ("paper" | "knowledge" | "manuscript" | "reply")) => k,
            _ => continue,
        };
        let title: String = obj
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("未命名")
            .chars()
            .take(300)
            .collect();
        let text: String = rawText.chars().take(4200).collect();

        let mut normalized = Map::new();
        normalized.insert("text".into(), Value::String(text));
        normalized.insert("kind".into(), Value::String(kind.to_owned()));
        normalized.insert("title".into(), Value::String(title));

        for (key, maxChars) in [
            ("id", 96usize),
            ("comment", 4000usize),
            ("path", 512),
            ("paperSlug", 128),
            ("sourceMessageId", 128),
        ] {
            if let Some(val) = obj
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                normalized.insert(key.into(), Value::String(val.chars().take(maxChars).collect()));
            }
        }
        for key in ["page", "pageEnd"] {
            if let Some(n) = obj.get(key).and_then(Value::as_u64).filter(|n| *n > 0) {
                normalized.insert(key.into(), Value::Number(n.into()));
            }
        }
        if obj.get("truncated").and_then(Value::as_bool) == Some(true) {
            normalized.insert("truncated".into(), Value::Bool(true));
        }
        out.push(Value::Object(normalized));
    }
    out
}

const multiQuoteDirective: &str = "请按引用编号逐条回应以下每条引用及其绑定的对应评论：";

pub(super) fn deriveSessionTitle(prompt: &str, attachedQuotes: &[Value]) -> String {
    let trimmedPrompt = prompt.trim();
    let head = if let Some(idx) = trimmedPrompt.find("[引用 1]\n>") {
        let before = trimmedPrompt[..idx].trim();
        before
            .strip_suffix(multiQuoteDirective)
            .unwrap_or(before)
            .trim()
    } else {
        trimmedPrompt
    };
    let source = if !head.is_empty() {
        head
    } else if let Some(firstComment) = attachedQuotes.iter().find_map(|item| {
        item.get("comment")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }) {
        firstComment
    } else {
        trimmedPrompt
    };
    source.chars().take(48).collect()
}

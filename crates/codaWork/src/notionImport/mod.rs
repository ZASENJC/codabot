//! Coda for Work 协作空间「从 Notion 导入」双轨引擎：
//! - 轨道 A（Notion API 直连，`Notion-Version: 2025-09-03`）：凭据仅驻留本机 Rust 内存（`Zeroizing<String>`，15 分钟自动过期、导入完成后立即擦除），绝不落盘、绝不入模；
//! - 轨道 B（Notion `Markdown & CSV (.zip)` 导出包）：支持自动解包外层嵌套 ZIP、ZIP64、NFC 路径归一化、`_all.csv` 优先、数据库行页面配对、图片/附件提取与相对内链重写；
//! - 双轨共用统一 `WorkspaceAdapter`，同时兼容离线本地 SQLite 空间与在线 Cloudflare Worker（D1 + 可选 R2，无 R2 自动降级）。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod apiClient;
pub mod mapping;
pub mod zipParser;

use crate::{
    adapter::WorkspaceAdapter,
    error::{WorkError, WorkResult},
    localStore::{CreateDocInput, UpdateDocInput, UpsertSpaceInput, UpsertTodoInput},
    notionImport::{
        apiClient::{
            BlockRenderContext, DiscoveredApiItem, PendingRemoteAttachment,
            discoverNotionApiWorkspace, queryNotionDatabaseRows, renderBlocksToMarkdown,
            resolveNotionApiBase,
        },
        mapping::{
            buildAttachmentReadUrl, buildDocDeepLink, buildExistingDocIndex,
            buildExistingTodoIndex, buildNotionDocMeta, buildPendingNotionDocMeta,
            classifySafeAttachment, detectTodoColumns, isImageMime, mapTodoPriority,
            mapTodoStatus, normalizeNotionId, parseDueDateMs, renderMarkdownTable,
            sanitizeSpaceName, sanitizeTitle, splitTags, truncateContentMd, truncateTodoBodyMd,
        },
        zipParser::{
            ParsedNotionZip, ParsedZipItem, inspectNotionZip, resolveZipRelativeTarget,
            stripDuplicateLeadingTitle,
        },
    },
    remoteClient::RemoteWorkspaceClient,
    types::{DocumentRecord, TodoRecord, WorkspaceMode, WorkspaceRole},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use parking_lot::Mutex;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

pub use zipParser::{maxNotionZipBytes, maxNotionZipEntries};

const sessionTtl: Duration = Duration::from_secs(900);
const maxActiveSessions: usize = 8;
const redactedSentinel: &str = "[REDACTED]";
const maxResultWarnings: usize = 60;
const remoteDocsQueryCap: usize = 300;
const remoteTodosQueryCap: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotionImportSource {
    Api,
    Zip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotionItemKind {
    Page,
    Database,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotionImportTarget {
    Doc,
    Runbook,
    Todo,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum NotionDuplicatePolicy {
    #[default]
    SkipExisting,
    UpdateExisting,
    CreateNew,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionPreviewItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notionId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parentId: Option<String>,
    pub kind: NotionItemKind,
    pub title: String,
    pub path: String,
    pub suggestedTarget: NotionImportTarget,
    pub childCount: usize,
    pub rowCount: usize,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lastEditedAt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionPreviewResponse {
    pub sessionId: String,
    pub source: NotionImportSource,
    pub sourceLabel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspaceName: Option<String>,
    pub items: Vec<NotionPreviewItem>,
    pub attachmentCount: usize,
    pub truncated: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionImportSelection {
    pub id: String,
    pub target: NotionImportTarget,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionImportRequest {
    pub workspaceId: String,
    pub sessionId: String,
    #[serde(default)]
    pub spaceId: Option<String>,
    #[serde(default)]
    pub newSpaceName: Option<String>,
    #[serde(default)]
    pub newSpaceKind: Option<String>,
    #[serde(default)]
    pub selections: Vec<NotionImportSelection>,
    #[serde(default = "defaultTrue")]
    pub importAttachments: bool,
    #[serde(default)]
    pub duplicatePolicy: NotionDuplicatePolicy,
}

fn defaultTrue() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotionImportResult {
    pub spaceId: String,
    pub spaceName: String,
    pub docsCreated: usize,
    pub docsUpdated: usize,
    pub docsSkipped: usize,
    pub runbooksCreated: usize,
    pub runbooksUpdated: usize,
    pub todosCreated: usize,
    pub todosUpdated: usize,
    pub todosSkipped: usize,
    pub attachmentsUploaded: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firstDocId: Option<String>,
}

enum NotionSessionPayload {
    Api(ApiSessionState),
    Zip(ParsedNotionZip),
}

struct ApiSessionState {
    token: Zeroizing<String>,
    apiBase: String,
    items: Vec<DiscoveredApiItem>,
    dbContainerToDataSource: HashMap<String, String>,
}

impl Drop for ApiSessionState {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}

struct NotionSessionEntry {
    createdAt: Instant,
    expiresAt: Instant,
    inFlight: bool,
    payload: NotionSessionPayload,
}

struct InFlightGuard<'a> {
    sessions: &'a Mutex<HashMap<String, NotionSessionEntry>>,
    sessionId: String,
    active: bool,
}

impl<'a> InFlightGuard<'a> {
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.active
            && let Some(entry) = self.sessions.lock().get_mut(&self.sessionId)
        {
            entry.inFlight = false;
        }
    }
}

struct ActiveCancelGuard<'a> {
    activeCancels: &'a Mutex<HashMap<String, CancellationToken>>,
    key: String,
}

impl Drop for ActiveCancelGuard<'_> {
    fn drop(&mut self) {
        self.activeCancels.lock().remove(&self.key);
    }
}

pub struct NotionImporter {
    remote: RemoteWorkspaceClient,
    sessions: Mutex<HashMap<String, NotionSessionEntry>>,
    activeCancels: Mutex<HashMap<String, CancellationToken>>,
}

impl NotionImporter {
    pub fn new(remote: RemoteWorkspaceClient) -> Self {
        Self {
            remote,
            sessions: Mutex::new(HashMap::new()),
            activeCancels: Mutex::new(HashMap::new()),
        }
    }

    fn purgeAndEnforceCap(&self) {
        let now = Instant::now();
        let mut guard = self.sessions.lock();
        guard.retain(|_, s| s.inFlight || s.expiresAt > now);
        while guard.len() >= maxActiveSessions {
            let oldestKey = guard
                .iter()
                .filter(|(_, entry)| !entry.inFlight)
                .min_by_key(|(_, entry)| entry.createdAt)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldestKey {
                guard.remove(&k);
            } else {
                break;
            }
        }
    }

    fn generateSessionId() -> WorkResult<String> {
        let mut raw = [0u8; 18];
        SystemRandom::new()
            .fill(&mut raw)
            .map_err(|_| WorkError::internal("无法生成安全导入会话标识"))?;
        Ok(format!("nsess_{}", URL_SAFE_NO_PAD.encode(raw)))
    }

    pub fn abortSession(&self, sessionId: &str) -> bool {
        self.purgeAndEnforceCap();
        let removedIdle = self.sessions.lock().remove(sessionId).is_some();
        let cancelledActive = if let Some(tok) = self.activeCancels.lock().remove(sessionId) {
            tok.cancel();
            true
        } else {
            false
        };
        removedIdle || cancelledActive
    }

    /// 停用插件时立即清空并擦除全部内存导入会话与 Notion 令牌，并中止所有在途导入/连接任务。
    pub fn clearAllSessions(&self) {
        self.sessions.lock().clear();
        let active: Vec<CancellationToken> =
            self.activeCancels.lock().drain().map(|(_, t)| t).collect();
        for tok in active {
            tok.cancel();
        }
    }

    /// 轨道 A：验证 Notion Integration Token 并扫描可访问的页面与数据库，返回预览树（凭据仅驻留本机内存）。
    pub async fn connectApi(
        &self,
        token: Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> WorkResult<NotionPreviewResponse> {
        self.purgeAndEnforceCap();
        let trimmed = token.trim();
        if trimmed == redactedSentinel {
            return Err(WorkError::bad("Notion Token 不能为 [REDACTED]"));
        }
        if trimmed.is_empty()
            || trimmed.len() > 512
            || trimmed.bytes().any(|b| b.is_ascii_control())
        {
            return Err(WorkError::bad("Notion Integration Token 格式无效"));
        }
        let cleanToken = Zeroizing::new(trimmed.to_owned());
        let apiBase = resolveNotionApiBase();
        let connectKey = format!("connect:{}", Self::generateSessionId()?);
        let runCancel = cancel.child_token();
        self.activeCancels
            .lock()
            .insert(connectKey.clone(), runCancel.clone());
        let _cancelGuard = ActiveCancelGuard {
            activeCancels: &self.activeCancels,
            key: connectKey,
        };

        let discovery =
            discoverNotionApiWorkspace(&self.remote, &apiBase, &cleanToken, &runCancel).await?;
        if runCancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let previewItems = buildApiPreviewItems(&discovery.items);
        let sessionId = Self::generateSessionId()?;
        let now = Instant::now();

        self.sessions.lock().insert(
            sessionId.clone(),
            NotionSessionEntry {
                createdAt: now,
                expiresAt: now + sessionTtl,
                inFlight: false,
                payload: NotionSessionPayload::Api(ApiSessionState {
                    token: cleanToken,
                    apiBase,
                    items: discovery.items,
                    dbContainerToDataSource: discovery.dbContainerToDataSource,
                }),
            },
        );

        Ok(NotionPreviewResponse {
            sessionId,
            source: NotionImportSource::Api,
            sourceLabel: discovery.botName,
            workspaceName: discovery.workspaceName,
            items: previewItems,
            attachmentCount: 0,
            truncated: discovery.truncated,
            warnings: discovery.warnings,
        })
    }

    /// 轨道 B：解析 Notion `Markdown & CSV (.zip)` 导出包并缓存预览会话。
    pub fn inspectZip(
        &self,
        fileName: &str,
        zipBytes: &[u8],
    ) -> WorkResult<NotionPreviewResponse> {
        self.purgeAndEnforceCap();
        let parsed = inspectNotionZip(zipBytes)?;
        let previewItems = buildZipPreviewItems(&parsed.items);
        let attachmentCount = parsed.attachmentCount;
        let warnings = parsed.warnings.clone();
        let cleanName = sanitizeTitle(fileName);
        let sourceLabel = if cleanName.is_empty() {
            "Notion 导出包".to_owned()
        } else {
            cleanName
        };

        let sessionId = Self::generateSessionId()?;
        let now = Instant::now();
        self.sessions.lock().insert(
            sessionId.clone(),
            NotionSessionEntry {
                createdAt: now,
                expiresAt: now + sessionTtl,
                inFlight: false,
                payload: NotionSessionPayload::Zip(parsed),
            },
        );

        Ok(NotionPreviewResponse {
            sessionId,
            source: NotionImportSource::Zip,
            sourceLabel,
            workspaceName: None,
            items: previewItems,
            attachmentCount,
            truncated: false,
            warnings,
        })
    }

    /// 统一执行导入：先完成全部空间/权限/分区校验，再取出并消费会话（可恢复前置校验错误保留会话供用户改选重试）。
    pub async fn executeImport(
        &self,
        adapter: &WorkspaceAdapter,
        req: NotionImportRequest,
        cancel: &CancellationToken,
    ) -> WorkResult<NotionImportResult> {
        self.purgeAndEnforceCap();
        {
            let mut guard = self.sessions.lock();
            let entry = guard.get_mut(&req.sessionId).ok_or_else(|| {
                WorkError::notFound("导入会话已过期或不存在，请重新连接 Notion 或重新选择 ZIP")
            })?;
            if entry.inFlight {
                return Err(WorkError::conflict("CONFLICT", "该导入会话正在执行中，请等待完成"));
            }
            entry.inFlight = true;
        }
        let mut inFlightGuard = InFlightGuard {
            sessions: &self.sessions,
            sessionId: req.sessionId.clone(),
            active: true,
        };
        let runCancel = cancel.child_token();
        self.activeCancels
            .lock()
            .insert(req.sessionId.clone(), runCancel.clone());
        let _cancelGuard = ActiveCancelGuard {
            activeCancels: &self.activeCancels,
            key: req.sessionId.clone(),
        };

        // 前置校验（失败时不销毁会话，前端可修改分区/选项后直接重试）
        let overview = adapter.getOverview(&req.workspaceId, &runCancel).await?;
        if overview.workspace.offlineReadOnly {
            return Err(WorkError::unavailable(
                "当前在线空间处于离线只读缓存模式，网络恢复后才可导入",
            ));
        }
        if overview.workspace.role == WorkspaceRole::Viewer {
            return Err(WorkError::forbidden("只读成员（viewer）无权向协作空间导入数据"));
        }
        let wantsNewSpace = req
            .newSpaceName
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        if overview.workspace.mode == WorkspaceMode::Online
            && wantsNewSpace
            && !matches!(
                overview.workspace.role,
                WorkspaceRole::Owner | WorkspaceRole::Admin
            )
        {
            return Err(WorkError::forbidden(
                "在线空间仅所有者或管理员可新建分区，请改为选择已有分区后重试",
            ));
        }

        let canUploadAttachments = match overview.workspace.mode {
            WorkspaceMode::Local => true,
            WorkspaceMode::Online => overview.workspace.r2Enabled,
        };

        // 确定目标分区（使用现有分区或一键新建分区）
        let (targetSpaceId, targetSpaceName) = resolveTargetSpace(
            adapter,
            &req.workspaceId,
            &overview.spaces,
            req.spaceId.as_deref(),
            req.newSpaceName.as_deref(),
            req.newSpaceKind.as_deref(),
            &runCancel,
        )
        .await?;

        // 严格按目标分区读取现有文档与 TODO 建立去重索引，避免跨分区覆盖或跨分区父子挂载
        let existingDocs = adapter
            .listDocs(&req.workspaceId, Some(&targetSpaceId), None, &runCancel)
            .await?;
        let existingTodos = adapter
            .listTodos(
                &req.workspaceId,
                Some(&targetSpaceId),
                None,
                None,
                None,
                &runCancel,
            )
            .await?;

        let mut warnings = Vec::new();
        if overview.workspace.mode == WorkspaceMode::Online
            && req.duplicatePolicy != NotionDuplicatePolicy::CreateNew
        {
            if existingDocs.len() >= remoteDocsQueryCap {
                warnings.push(format!(
                    "当前在线分区文档数已达单次列表上限（{remoteDocsQueryCap}），超出部分的去重可能无法自动命中"
                ));
            }
            if existingTodos.len() >= remoteTodosQueryCap {
                warnings.push(format!(
                    "当前在线分区 TODO 数已达单次列表上限（{remoteTodosQueryCap}），超出部分的去重可能无法自动命中"
                ));
            }
        }
        if req.importAttachments && !canUploadAttachments {
            warnings.push(
                "当前在线空间未配置 Cloudflare R2，已自动跳过二进制附件上传（仅导入纯文本与外链）"
                    .to_owned(),
            );
        }

        // 所有前置校验通过，正式取出并消费会话（结束后凭据/缓存字节立即释放并清零）
        if runCancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let session = self
            .sessions
            .lock()
            .remove(&req.sessionId)
            .ok_or_else(|| {
                WorkError::notFound("导入会话已被中止或过期，请重新连接 Notion 或重新选择 ZIP")
            })?;
        inFlightGuard.disarm();

        let selectionMap: HashMap<String, NotionImportTarget> = req
            .selections
            .iter()
            .map(|s| (s.id.clone(), s.target))
            .collect();

        let existingDocIndex = buildExistingDocIndex(&existingDocs);
        let existingTodoIndex = buildExistingTodoIndex(&existingTodos, &targetSpaceId);

        let mut ctx = ImportRunContext {
            adapter,
            workspaceId: &req.workspaceId,
            spaceId: &targetSpaceId,
            importAttachments: req.importAttachments,
            canUploadAttachments,
            duplicatePolicy: req.duplicatePolicy,
            existingDocIndex,
            existingTodoIndex,
            consumedExistingTodoKeys: HashSet::new(),
            result: NotionImportResult {
                spaceId: targetSpaceId.clone(),
                spaceName: targetSpaceName.clone(),
                docsCreated: 0,
                docsUpdated: 0,
                docsSkipped: 0,
                runbooksCreated: 0,
                runbooksUpdated: 0,
                todosCreated: 0,
                todosUpdated: 0,
                todosSkipped: 0,
                attachmentsUploaded: 0,
                warnings,
                firstDocId: None,
            },
        };

        match session.payload {
            NotionSessionPayload::Api(apiState) => {
                runApiImport(&self.remote, &apiState, &selectionMap, &mut ctx, &runCancel).await?;
            }
            NotionSessionPayload::Zip(parsedZip) => {
                runZipImport(&parsedZip, &selectionMap, &mut ctx, &runCancel).await?;
            }
        }

        if ctx.result.warnings.len() > maxResultWarnings {
            let omitted = ctx.result.warnings.len() - maxResultWarnings;
            ctx.result.warnings.truncate(maxResultWarnings);
            ctx.result
                .warnings
                .push(format!("另有 {omitted} 条提醒已省略"));
        }

        Ok(ctx.result)
    }
}

fn buildApiPreviewItems(items: &[DiscoveredApiItem]) -> Vec<NotionPreviewItem> {
    let mut childCounts: HashMap<String, usize> = HashMap::new();
    for item in items {
        if let Some(ref pid) = item.parentId {
            *childCounts.entry(pid.clone()).or_insert(0) += 1;
        }
    }
    items
        .iter()
        .map(|item| NotionPreviewItem {
            id: item.id.clone(),
            notionId: Some(item.notionId.clone()),
            parentId: item.parentId.clone(),
            kind: if item.isDatabase {
                NotionItemKind::Database
            } else {
                NotionItemKind::Page
            },
            title: item.title.clone(),
            path: item.displayPath.clone(),
            suggestedTarget: if item.isDatabase && item.suggestedTodo {
                NotionImportTarget::Todo
            } else {
                NotionImportTarget::Doc
            },
            childCount: childCounts.get(&item.id).copied().unwrap_or(0),
            rowCount: 0,
            columns: item.columns.clone(),
            lastEditedAt: item.lastEditedAt.clone(),
        })
        .collect()
}

fn buildZipPreviewItems(items: &[ParsedZipItem]) -> Vec<NotionPreviewItem> {
    let mut childCounts: HashMap<String, usize> = HashMap::new();
    for item in items {
        if let Some(ref pid) = item.parentId {
            *childCounts.entry(pid.clone()).or_insert(0) += 1;
        }
    }
    items
        .iter()
        .map(|item| NotionPreviewItem {
            id: item.id.clone(),
            notionId: item.notionId.clone(),
            parentId: item.parentId.clone(),
            kind: if item.isDatabase {
                NotionItemKind::Database
            } else {
                NotionItemKind::Page
            },
            title: item.title.clone(),
            path: item.displayPath.clone(),
            suggestedTarget: if item.isDatabase && item.suggestedTodo {
                NotionImportTarget::Todo
            } else {
                NotionImportTarget::Doc
            },
            childCount: childCounts.get(&item.id).copied().unwrap_or(0),
            rowCount: item.rowCount,
            columns: item.columns.clone(),
            lastEditedAt: None,
        })
        .collect()
}

async fn resolveTargetSpace(
    adapter: &WorkspaceAdapter,
    workspaceId: &str,
    existingSpaces: &[crate::types::SpaceRecord],
    spaceId: Option<&str>,
    newSpaceName: Option<&str>,
    newSpaceKind: Option<&str>,
    cancel: &CancellationToken,
) -> WorkResult<(String, String)> {
    if let Some(nameRaw) = newSpaceName.map(str::trim).filter(|s| !s.is_empty()) {
        let cleanName = sanitizeSpaceName(nameRaw);
        let kind = match newSpaceKind.unwrap_or("docs") {
            "general" | "docs" | "opsKb" | "research" => newSpaceKind.unwrap_or("docs"),
            _ => "docs",
        };
        let created = adapter
            .upsertSpace(
                workspaceId,
                UpsertSpaceInput {
                    id: None,
                    name: cleanName,
                    kind: kind.to_owned(),
                    description: Some("从 Notion 导入".to_owned()),
                    sortOrder: None,
                },
                cancel,
            )
            .await?;
        return Ok((created.id, created.name));
    }

    if let Some(sid) = spaceId.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = existingSpaces.iter().find(|s| s.id == sid) {
            return Ok((found.id.clone(), found.name.clone()));
        }
        return Err(WorkError::notFound(format!("目标分区不存在：{sid}")));
    }

    if let Some(first) = existingSpaces.first() {
        return Ok((first.id.clone(), first.name.clone()));
    }
    Ok(("sp-general".to_owned(), "通用空间".to_owned()))
}

struct ImportRunContext<'a> {
    adapter: &'a WorkspaceAdapter,
    workspaceId: &'a str,
    spaceId: &'a str,
    importAttachments: bool,
    canUploadAttachments: bool,
    duplicatePolicy: NotionDuplicatePolicy,
    existingDocIndex: HashMap<String, DocumentRecord>,
    existingTodoIndex: HashMap<String, TodoRecord>,
    consumedExistingTodoKeys: HashSet<String>,
    result: NotionImportResult,
}

impl<'a> ImportRunContext<'a> {
    fn recordFirstDoc(&mut self, docId: &str) {
        if self.result.firstDocId.is_none() {
            self.result.firstDocId = Some(docId.to_owned());
        }
    }

    fn recordDocStat(&mut self, docType: &str, created: bool) {
        match (docType, created) {
            ("runbook", true) => self.result.runbooksCreated += 1,
            ("runbook", false) => self.result.runbooksUpdated += 1,
            (_, true) => self.result.docsCreated += 1,
            (_, false) => self.result.docsUpdated += 1,
        }
    }

    /// 尝试回滚新建但阶段 2 正文写入失败的空占位文档，避免空间残留空壳。
    async fn cleanupFailedPlaceholder(&mut self, docId: &str, rev: i64, cancel: &CancellationToken) {
        let _ = self
            .adapter
            .deleteDoc(self.workspaceId, docId, rev, cancel)
            .await;
    }

    /// 安全提交阶段 2 正文更新（遇到单文档 409 / 网络错误时记录告警而不中断整批任务）。
    #[allow(clippy::too_many_arguments)]
    async fn finalizeDocUpdate(
        &mut self,
        docId: &str,
        expectedRev: i64,
        docType: &str,
        isCreated: bool,
        title: &str,
        contentMd: String,
        meta: serde_json::Value,
        changeSummary: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        match self
            .adapter
            .updateDoc(
                self.workspaceId,
                docId,
                UpdateDocInput {
                    expectedRevision: expectedRev,
                    title: Some(title.to_owned()),
                    contentMd: Some(contentMd),
                    contentJson: None,
                    meta: Some(meta),
                    changeSummary: Some(changeSummary.to_owned()),
                    authorId: None,
                },
                cancel,
            )
            .await
        {
            Ok(saved) => {
                if let Some(nid) = saved
                    .meta
                    .get("notion")
                    .and_then(|v| v.get("notionId"))
                    .and_then(serde_json::Value::as_str)
                    .map(normalizeNotionId)
                    .filter(|s| !s.is_empty())
                {
                    self.existingDocIndex.insert(nid, saved.clone());
                }
                self.recordFirstDoc(&saved.id);
                self.recordDocStat(docType, isCreated);
                Ok(())
            }
            Err(err) => {
                if err.isCancelled() || cancel.is_cancelled() {
                    return Err(WorkError::cancelled());
                }
                if isCreated {
                    self.cleanupFailedPlaceholder(docId, expectedRev, cancel)
                        .await;
                }
                self.result.warnings.push(format!(
                    "写入文档「{title}」失败（{}），已跳过此篇并继续其余导入",
                    err.message
                ));
                Ok(())
            }
        }
    }
}

enum DocSlot {
    Created { docId: String, revision: i64, docType: String },
    ExistingUpdate { docId: String, revision: i64, docType: String },
    Skipped,
}

fn targetForItem(
    selectionMap: &HashMap<String, NotionImportTarget>,
    itemId: &str,
    defaultTarget: NotionImportTarget,
) -> NotionImportTarget {
    if selectionMap.is_empty() {
        defaultTarget
    } else {
        selectionMap
            .get(itemId)
            .copied()
            .unwrap_or(NotionImportTarget::Skip)
    }
}

fn docTypeFromTarget(target: NotionImportTarget) -> Option<&'static str> {
    match target {
        NotionImportTarget::Doc => Some("doc"),
        NotionImportTarget::Runbook => Some("runbook"),
        NotionImportTarget::Todo | NotionImportTarget::Skip => None,
    }
}

async fn uploadPendingRemoteAttachments(
    ctx: &mut ImportRunContext<'_>,
    docId: &str,
    title: &str,
    mut markdown: String,
    pendingUploads: Vec<PendingRemoteAttachment>,
    cancel: &CancellationToken,
) -> WorkResult<String> {
    for att in pendingUploads {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        match ctx
            .adapter
            .saveAttachment(
                ctx.workspaceId,
                Some(ctx.spaceId),
                "doc",
                docId,
                &att.fileName,
                att.mime,
                &att.bytes,
                cancel,
            )
            .await
        {
            Ok(saved) => {
                let readUrl = buildAttachmentReadUrl(ctx.workspaceId, &saved.id);
                markdown = markdown.replace(&att.placeholder, &readUrl);
                ctx.result.attachmentsUploaded += 1;
            }
            Err(err) => {
                if err.isCancelled() || cancel.is_cancelled() {
                    return Err(WorkError::cancelled());
                }
                ctx.result.warnings.push(format!(
                    "保存页面「{title}」附件「{}」失败：{}",
                    att.fileName, err.message
                ));
                let fallback = format!("[附件上传失败：{}]", att.alt);
                markdown = markdown.replace(
                    &format!("![{}]({})", att.alt, att.placeholder),
                    &fallback,
                );
                markdown =
                    markdown.replace(&format!("[{}]({})", att.alt, att.placeholder), &fallback);
            }
        }
    }
    Ok(markdown)
}

// ============================================================================
// 轨道 A：Notion API 执行导入
// ============================================================================
async fn runApiImport(
    remote: &RemoteWorkspaceClient,
    state: &ApiSessionState,
    selectionMap: &HashMap<String, NotionImportTarget>,
    ctx: &mut ImportRunContext<'_>,
    cancel: &CancellationToken,
) -> WorkResult<()> {
    // 阶段 1：为所有选中的文档/知识库/文档型数据库按拓扑顺序创建临时占位或定位已有文档（占位不写正式 notionId）
    let mut itemToDocId: HashMap<String, String> = HashMap::new();
    let mut itemSlots: HashMap<String, DocSlot> = HashMap::new();
    let mut pageLinkMap: HashMap<String, (String, String)> = HashMap::new();

    for item in &state.items {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let defaultTarget = if item.isDatabase && item.suggestedTodo {
            NotionImportTarget::Todo
        } else {
            NotionImportTarget::Doc
        };
        let target = targetForItem(selectionMap, &item.id, defaultTarget);
        let Some(docType) = docTypeFromTarget(target) else {
            continue;
        };

        let parentDocId = item
            .parentId
            .as_ref()
            .and_then(|pid| itemToDocId.get(pid))
            .cloned();

        if let Some(existing) = ctx.existingDocIndex.get(&item.notionId).cloned() {
            match ctx.duplicatePolicy {
                NotionDuplicatePolicy::SkipExisting => {
                    let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &existing.docType);
                    pageLinkMap.insert(item.notionId.clone(), (existing.title.clone(), link));
                    itemToDocId.insert(item.id.clone(), existing.id);
                    itemSlots.insert(item.id.clone(), DocSlot::Skipped);
                    ctx.result.docsSkipped += 1;
                    continue;
                }
                NotionDuplicatePolicy::UpdateExisting => {
                    // 保留文档实际 docType（UpdateDocInput 不变更 docType），保证深链与统计口径一致
                    let actualDocType = existing.docType.clone();
                    let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &actualDocType);
                    pageLinkMap.insert(item.notionId.clone(), (item.title.clone(), link));
                    itemToDocId.insert(item.id.clone(), existing.id.clone());
                    itemSlots.insert(
                        item.id.clone(),
                        DocSlot::ExistingUpdate {
                            docId: existing.id,
                            revision: existing.revision,
                            docType: actualDocType,
                        },
                    );
                    continue;
                }
                NotionDuplicatePolicy::CreateNew => {}
            }
        }

        let pendingMeta = buildPendingNotionDocMeta("api", Some(&item.notionId));
        match ctx
            .adapter
            .createDoc(
                ctx.workspaceId,
                CreateDocInput {
                    spaceId: ctx.spaceId.to_owned(),
                    parentId: parentDocId,
                    docType: docType.to_owned(),
                    title: item.title.clone(),
                    contentMd: String::new(),
                    contentJson: None,
                    meta: Some(pendingMeta),
                    authorId: None,
                },
                cancel,
            )
            .await
        {
            Ok(created) => {
                let link = buildDocDeepLink(ctx.workspaceId, &created.id, &created.docType);
                pageLinkMap.insert(item.notionId.clone(), (created.title.clone(), link));
                itemToDocId.insert(item.id.clone(), created.id.clone());
                itemSlots.insert(
                    item.id.clone(),
                    DocSlot::Created {
                        docId: created.id,
                        revision: created.revision,
                        docType: created.docType,
                    },
                );
            }
            Err(err) => {
                if err.isCancelled() || cancel.is_cancelled() {
                    return Err(WorkError::cancelled());
                }
                ctx.result.warnings.push(format!(
                    "创建文档「{}」失败（{}），已跳过",
                    item.title, err.message
                ));
            }
        }
    }

    // 阶段 2：先处理数据库（以便行子文档也加入 pageLinkMap 供普通页面引用），再写入普通页面
    for item in &state.items {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        if !item.isDatabase {
            continue;
        }
        let defaultTarget = if item.suggestedTodo {
            NotionImportTarget::Todo
        } else {
            NotionImportTarget::Doc
        };
        let target = targetForItem(selectionMap, &item.id, defaultTarget);
        if target == NotionImportTarget::Skip {
            continue;
        }

        let (columns, rows) = match queryNotionDatabaseRows(
            remote,
            &state.apiBase,
            &state.token,
            item,
            &mut ctx.result.warnings,
            cancel,
        )
        .await
        {
            Ok(pair) => pair,
            Err(err) => {
                if err.isCancelled() || cancel.is_cancelled() {
                    return Err(WorkError::cancelled());
                }
                ctx.result.warnings.push(format!(
                    "读取 Notion 数据库「{}」失败：{}",
                    item.title, err.message
                ));
                if let Some(DocSlot::Created { docId, revision, .. }) = itemSlots.get(&item.id) {
                    ctx.cleanupFailedPlaceholder(docId, *revision, cancel).await;
                }
                continue;
            }
        };

        if target == NotionImportTarget::Todo {
            for row in rows {
                if cancel.is_cancelled() {
                    return Err(WorkError::cancelled());
                }
                let key = row.title.trim().to_ascii_lowercase();
                let matchedExisting = if !key.is_empty()
                    && !ctx.consumedExistingTodoKeys.contains(&key)
                {
                    ctx.existingTodoIndex.get(&key).cloned()
                } else {
                    None
                };

                if ctx.duplicatePolicy == NotionDuplicatePolicy::SkipExisting
                    && matchedExisting.is_some()
                {
                    ctx.consumedExistingTodoKeys.insert(key);
                    ctx.result.todosSkipped += 1;
                    continue;
                }

                let mut pending = Vec::new();
                let rawBody = {
                    let mut renderCtx = BlockRenderContext {
                        remote,
                        apiBase: &state.apiBase,
                        token: &state.token,
                        pageLinkMap: &pageLinkMap,
                        dbContainerToDataSource: &state.dbContainerToDataSource,
                        importAttachments: false,
                        canUploadAttachments: false,
                        pendingUploads: &mut pending,
                        downloadedAttachmentBytes: 0,
                        warnings: &mut ctx.result.warnings,
                        visitedBlocks: HashSet::new(),
                    };
                    match renderBlocksToMarkdown(&mut renderCtx, &row.pageId, 0, cancel).await {
                        Ok(md) => md,
                        Err(err) if err.isCancelled() || cancel.is_cancelled() => {
                            return Err(WorkError::cancelled());
                        }
                        Err(_) => String::new(),
                    }
                };
                let bodyMd = truncateTodoBodyMd(&rawBody, &mut ctx.result.warnings, &row.title);

                let status = row
                    .statusValue
                    .as_deref()
                    .map(mapTodoStatus)
                    .unwrap_or("todo");
                let priority = row
                    .priorityValue
                    .as_deref()
                    .map(mapTodoPriority)
                    .unwrap_or("medium");

                let updateTarget = if ctx.duplicatePolicy == NotionDuplicatePolicy::UpdateExisting {
                    matchedExisting
                } else {
                    None
                };
                let isUpdate = updateTarget.is_some();

                match ctx
                    .adapter
                    .upsertTodo(
                        ctx.workspaceId,
                        UpsertTodoInput {
                            id: updateTarget.as_ref().map(|t| t.id.clone()),
                            expectedRevision: updateTarget.as_ref().map(|t| t.revision),
                            spaceId: Some(ctx.spaceId.to_owned()),
                            title: Some(row.title.clone()),
                            bodyMd: Some(bodyMd),
                            status: Some(status.to_owned()),
                            priority: Some(priority.to_owned()),
                            assigneeId: None,
                            assigneeName: None,
                            tags: Some(row.tags),
                            dueAt: row.dueAt.filter(|&ms| ms >= 0).map(Some),
                            linkedDocId: None,
                            sortOrder: None,
                        },
                        cancel,
                    )
                    .await
                {
                    Ok(_) => {
                        if isUpdate {
                            ctx.consumedExistingTodoKeys.insert(key);
                            ctx.result.todosUpdated += 1;
                        } else {
                            ctx.result.todosCreated += 1;
                        }
                    }
                    Err(err) => {
                        if err.isCancelled() || cancel.is_cancelled() {
                            return Err(WorkError::cancelled());
                        }
                        ctx.result.warnings.push(format!(
                            "写入 TODO「{}」失败：{}",
                            row.title, err.message
                        ));
                    }
                }
            }
            continue;
        }

        // 数据库导入为文档/知识库：同时拉取各行页面正文建子文档并把汇总表首列链接指向子文档
        let Some(slot) = itemSlots.get(&item.id) else {
            continue;
        };
        let (dbDocId, dbRev, dbDocType, isCreated) = match slot {
            DocSlot::Created { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), true)
            }
            DocSlot::ExistingUpdate { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), false)
            }
            DocSlot::Skipped => continue,
        };

        let mut rowLinksByNid: HashMap<String, String> = HashMap::new();
        for row in &rows {
            if cancel.is_cancelled() {
                return Err(WorkError::cancelled());
            }
            // 先查去重策略
            let existingRowDoc = ctx.existingDocIndex.get(&row.notionId).cloned();
            if ctx.duplicatePolicy == NotionDuplicatePolicy::SkipExisting
                && let Some(ref existing) = existingRowDoc
            {
                let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &existing.docType);
                pageLinkMap.insert(row.notionId.clone(), (existing.title.clone(), link.clone()));
                rowLinksByNid.insert(row.notionId.clone(), link);
                ctx.result.docsSkipped += 1;
                continue;
            }

            let mut pendingUploads: Vec<PendingRemoteAttachment> = Vec::new();
            let rowMd = {
                let mut renderCtx = BlockRenderContext {
                    remote,
                    apiBase: &state.apiBase,
                    token: &state.token,
                    pageLinkMap: &pageLinkMap,
                    dbContainerToDataSource: &state.dbContainerToDataSource,
                    importAttachments: ctx.importAttachments,
                    canUploadAttachments: ctx.canUploadAttachments,
                    pendingUploads: &mut pendingUploads,
                    downloadedAttachmentBytes: 0,
                    warnings: &mut ctx.result.warnings,
                    visitedBlocks: HashSet::new(),
                };
                match renderBlocksToMarkdown(&mut renderCtx, &row.pageId, 0, cancel).await {
                    Ok(md) => md,
                    Err(err) => {
                        if err.isCancelled() || cancel.is_cancelled() {
                            return Err(WorkError::cancelled());
                        }
                        ctx.result.warnings.push(format!(
                            "拉取数据库行页面「{}」正文失败：{}",
                            row.title, err.message
                        ));
                        String::new()
                    }
                }
            };
            if rowMd.trim().is_empty() && pendingUploads.is_empty() {
                continue;
            }

            let rowMeta = buildNotionDocMeta(
                "api",
                Some(&row.notionId),
                row.url.as_deref(),
                row.lastEditedAt.as_deref(),
                &row.tags,
            );

            if ctx.duplicatePolicy == NotionDuplicatePolicy::UpdateExisting
                && let Some(existing) = existingRowDoc
            {
                let finalMd = uploadPendingRemoteAttachments(
                    ctx,
                    &existing.id,
                    &row.title,
                    rowMd,
                    pendingUploads,
                    cancel,
                )
                .await?;
                let bounded = truncateContentMd(&finalMd, &mut ctx.result.warnings, &row.title);
                let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &existing.docType);
                pageLinkMap.insert(row.notionId.clone(), (row.title.clone(), link.clone()));
                rowLinksByNid.insert(row.notionId.clone(), link);
                ctx.finalizeDocUpdate(
                    &existing.id,
                    existing.revision,
                    &existing.docType,
                    false,
                    &row.title,
                    bounded,
                    rowMeta,
                    "Notion API 同步更新",
                    cancel,
                )
                .await?;
            } else {
                let pendingMeta = buildPendingNotionDocMeta("api", Some(&row.notionId));
                match ctx
                    .adapter
                    .createDoc(
                        ctx.workspaceId,
                        CreateDocInput {
                            spaceId: ctx.spaceId.to_owned(),
                            parentId: Some(dbDocId.clone()),
                            docType: dbDocType.clone(),
                            title: row.title.clone(),
                            contentMd: String::new(),
                            contentJson: None,
                            meta: Some(pendingMeta),
                            authorId: None,
                        },
                        cancel,
                    )
                    .await
                {
                    Ok(createdRow) => {
                        let finalMd = uploadPendingRemoteAttachments(
                            ctx,
                            &createdRow.id,
                            &row.title,
                            rowMd,
                            pendingUploads,
                            cancel,
                        )
                        .await?;
                        let bounded =
                            truncateContentMd(&finalMd, &mut ctx.result.warnings, &row.title);
                        let link =
                            buildDocDeepLink(ctx.workspaceId, &createdRow.id, &createdRow.docType);
                        pageLinkMap
                            .insert(row.notionId.clone(), (row.title.clone(), link.clone()));
                        rowLinksByNid.insert(row.notionId.clone(), link);
                        ctx.finalizeDocUpdate(
                            &createdRow.id,
                            createdRow.revision,
                            &createdRow.docType,
                            true,
                            &row.title,
                            bounded,
                            rowMeta,
                            "Notion API 导入",
                            cancel,
                        )
                        .await?;
                    }
                    Err(err) => {
                        if err.isCancelled() || cancel.is_cancelled() {
                            return Err(WorkError::cancelled());
                        }
                        ctx.result.warnings.push(format!(
                            "创建数据库行子文档「{}」失败：{}",
                            row.title, err.message
                        ));
                    }
                }
            }
        }

        let mut tableRows = Vec::with_capacity(rows.len());
        for row in &rows {
            let mut line = Vec::with_capacity(columns.len());
            for (cIdx, col) in columns.iter().enumerate() {
                let val = row.cells.get(col).cloned().unwrap_or_default();
                if cIdx == 0 {
                    let display = if val.is_empty() { row.title.clone() } else { val };
                    if let Some(link) = rowLinksByNid.get(&row.notionId) {
                        line.push(format!("[{display}]({link})"));
                    } else {
                        line.push(display);
                    }
                } else {
                    line.push(val);
                }
            }
            tableRows.push(line);
        }
        let mdRaw = if columns.is_empty() {
            format!("> 空数据库（来自 Notion：{}）", item.title)
        } else {
            renderMarkdownTable(&columns, &tableRows)
        };
        let finalMd = truncateContentMd(&mdRaw, &mut ctx.result.warnings, &item.title);
        let meta = buildNotionDocMeta(
            "api",
            Some(&item.notionId),
            item.url.as_deref(),
            item.lastEditedAt.as_deref(),
            &[],
        );
        ctx.finalizeDocUpdate(
            &dbDocId,
            dbRev,
            &dbDocType,
            isCreated,
            &item.title,
            finalMd,
            meta,
            if isCreated { "Notion API 导入" } else { "Notion API 同步更新" },
            cancel,
        )
        .await?;
    }

    // 阶段 3：拉取普通页面正文、上传附件并写入最终 Markdown
    for item in &state.items {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        if item.isDatabase {
            continue;
        }
        let Some(slot) = itemSlots.get(&item.id) else {
            continue;
        };
        let (docId, docRev, docType, isCreated) = match slot {
            DocSlot::Created { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), true)
            }
            DocSlot::ExistingUpdate { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), false)
            }
            DocSlot::Skipped => continue,
        };

        let mut pendingUploads: Vec<PendingRemoteAttachment> = Vec::new();
        let mdRendered = {
            let mut renderCtx = BlockRenderContext {
                remote,
                apiBase: &state.apiBase,
                token: &state.token,
                pageLinkMap: &pageLinkMap,
                dbContainerToDataSource: &state.dbContainerToDataSource,
                importAttachments: ctx.importAttachments,
                canUploadAttachments: ctx.canUploadAttachments,
                pendingUploads: &mut pendingUploads,
                downloadedAttachmentBytes: 0,
                warnings: &mut ctx.result.warnings,
                visitedBlocks: HashSet::new(),
            };
            match renderBlocksToMarkdown(&mut renderCtx, &item.rawObjectId, 0, cancel).await {
                Ok(md) => md,
                Err(err) => {
                    if err.isCancelled() || cancel.is_cancelled() {
                        return Err(WorkError::cancelled());
                    }
                    ctx.result.warnings.push(format!(
                        "拉取页面「{}」正文块失败：{}",
                        item.title, err.message
                    ));
                    if isCreated {
                        ctx.cleanupFailedPlaceholder(&docId, docRev, cancel).await;
                    }
                    continue;
                }
            }
        };

        let finalMd = uploadPendingRemoteAttachments(
            ctx,
            &docId,
            &item.title,
            mdRendered,
            pendingUploads,
            cancel,
        )
        .await?;
        let boundedMd = truncateContentMd(&finalMd, &mut ctx.result.warnings, &item.title);
        let meta = buildNotionDocMeta(
            "api",
            Some(&item.notionId),
            item.url.as_deref(),
            item.lastEditedAt.as_deref(),
            &[],
        );
        ctx.finalizeDocUpdate(
            &docId,
            docRev,
            &docType,
            isCreated,
            &item.title,
            boundedMd,
            meta,
            if isCreated { "Notion API 导入" } else { "Notion API 同步更新" },
            cancel,
        )
        .await?;
    }

    Ok(())
}

// ============================================================================
// 轨道 B：Notion ZIP 导出包执行导入
// ============================================================================
async fn runZipImport(
    parsed: &ParsedNotionZip,
    selectionMap: &HashMap<String, NotionImportTarget>,
    ctx: &mut ImportRunContext<'_>,
    cancel: &CancellationToken,
) -> WorkResult<()> {
    // 阶段 1：按拓扑顺序创建临时占位或定位已有文档（占位不写正式 notionId），建立内链映射表
    let mut itemToDocId: HashMap<String, String> = HashMap::new();
    let mut itemSlots: HashMap<String, DocSlot> = HashMap::new();
    let mut zipPathToLink: HashMap<String, (String, String)> = HashMap::new();

    for item in &parsed.items {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let defaultTarget = if item.isDatabase && item.suggestedTodo {
            NotionImportTarget::Todo
        } else {
            NotionImportTarget::Doc
        };
        let target = targetForItem(selectionMap, &item.id, defaultTarget);
        let Some(docType) = docTypeFromTarget(target) else {
            continue;
        };

        let parentDocId = item
            .parentId
            .as_ref()
            .and_then(|pid| itemToDocId.get(pid))
            .cloned();

        if let Some(ref nid) = item.notionId
            && let Some(existing) = ctx.existingDocIndex.get(&normalizeNotionId(nid)).cloned()
        {
            match ctx.duplicatePolicy {
                NotionDuplicatePolicy::SkipExisting => {
                    let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &existing.docType);
                    zipPathToLink.insert(item.zipPath.clone(), (existing.title.clone(), link));
                    itemToDocId.insert(item.id.clone(), existing.id);
                    itemSlots.insert(item.id.clone(), DocSlot::Skipped);
                    ctx.result.docsSkipped += 1;
                    continue;
                }
                NotionDuplicatePolicy::UpdateExisting => {
                    let actualDocType = existing.docType.clone();
                    let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &actualDocType);
                    zipPathToLink.insert(item.zipPath.clone(), (item.title.clone(), link));
                    itemToDocId.insert(item.id.clone(), existing.id.clone());
                    itemSlots.insert(
                        item.id.clone(),
                        DocSlot::ExistingUpdate {
                            docId: existing.id,
                            revision: existing.revision,
                            docType: actualDocType,
                        },
                    );
                    continue;
                }
                NotionDuplicatePolicy::CreateNew => {}
            }
        }

        let pendingMeta = buildPendingNotionDocMeta("zip", item.notionId.as_deref());
        match ctx
            .adapter
            .createDoc(
                ctx.workspaceId,
                CreateDocInput {
                    spaceId: ctx.spaceId.to_owned(),
                    parentId: parentDocId,
                    docType: docType.to_owned(),
                    title: item.title.clone(),
                    contentMd: String::new(),
                    contentJson: None,
                    meta: Some(pendingMeta),
                    authorId: None,
                },
                cancel,
            )
            .await
        {
            Ok(created) => {
                let link = buildDocDeepLink(ctx.workspaceId, &created.id, &created.docType);
                zipPathToLink.insert(item.zipPath.clone(), (created.title.clone(), link));
                itemToDocId.insert(item.id.clone(), created.id.clone());
                itemSlots.insert(
                    item.id.clone(),
                    DocSlot::Created {
                        docId: created.id,
                        revision: created.revision,
                        docType: created.docType,
                    },
                );
            }
            Err(err) => {
                if err.isCancelled() || cancel.is_cancelled() {
                    return Err(WorkError::cancelled());
                }
                ctx.result.warnings.push(format!(
                    "创建文档「{}」失败（{}），已跳过",
                    item.title, err.message
                ));
            }
        }
    }

    // 阶段 2：先处理数据库（含行子文档去重与内链登记），再写入普通页面正文
    for item in &parsed.items {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        if !item.isDatabase {
            continue;
        }
        let defaultTarget = if item.suggestedTodo {
            NotionImportTarget::Todo
        } else {
            NotionImportTarget::Doc
        };
        let target = targetForItem(selectionMap, &item.id, defaultTarget);
        if target == NotionImportTarget::Skip {
            continue;
        }

        if target == NotionImportTarget::Todo {
            importZipDatabaseAsTodos(parsed, item, &zipPathToLink, ctx, cancel).await?;
            continue;
        }

        let Some(slot) = itemSlots.get(&item.id) else {
            continue;
        };
        let (dbDocId, dbRev, dbDocType, isCreated) = match slot {
            DocSlot::Created { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), true)
            }
            DocSlot::ExistingUpdate { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), false)
            }
            DocSlot::Skipped => continue,
        };

        // 处理数据库行子文档（同样遵守 duplicatePolicy，避免重复导入复制全部行页面）
        let mut rowDocLinks: HashMap<String, String> = HashMap::new();
        for rowPage in &item.rowPages {
            if cancel.is_cancelled() {
                return Err(WorkError::cancelled());
            }
            if rowPage.bodyMd.trim().is_empty() {
                continue;
            }
            let existingRowDoc = rowPage
                .notionId
                .as_deref()
                .map(normalizeNotionId)
                .and_then(|nid| ctx.existingDocIndex.get(&nid).cloned());

            if ctx.duplicatePolicy == NotionDuplicatePolicy::SkipExisting
                && let Some(existing) = existingRowDoc
            {
                let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &existing.docType);
                zipPathToLink.insert(rowPage.zipPath.clone(), (existing.title.clone(), link.clone()));
                rowDocLinks.insert(rowPage.title.trim().to_ascii_lowercase(), link);
                ctx.result.docsSkipped += 1;
                continue;
            }

            let rowMeta = buildNotionDocMeta("zip", rowPage.notionId.as_deref(), None, None, &[]);
            if ctx.duplicatePolicy == NotionDuplicatePolicy::UpdateExisting
                && let Some(existing) = existingRowDoc
            {
                let rowMd = rewriteZipMarkdown(
                    parsed,
                    &rowPage.zipPath,
                    &rowPage.bodyMd,
                    &existing.id,
                    &zipPathToLink,
                    ctx,
                    cancel,
                )
                .await?;
                let bounded = truncateContentMd(&rowMd, &mut ctx.result.warnings, &rowPage.title);
                let link = buildDocDeepLink(ctx.workspaceId, &existing.id, &existing.docType);
                zipPathToLink.insert(rowPage.zipPath.clone(), (rowPage.title.clone(), link.clone()));
                rowDocLinks.insert(rowPage.title.trim().to_ascii_lowercase(), link);
                ctx.finalizeDocUpdate(
                    &existing.id,
                    existing.revision,
                    &existing.docType,
                    false,
                    &rowPage.title,
                    bounded,
                    rowMeta,
                    "Notion ZIP 同步更新",
                    cancel,
                )
                .await?;
            } else {
                let pendingMeta = buildPendingNotionDocMeta("zip", rowPage.notionId.as_deref());
                match ctx
                    .adapter
                    .createDoc(
                        ctx.workspaceId,
                        CreateDocInput {
                            spaceId: ctx.spaceId.to_owned(),
                            parentId: Some(dbDocId.clone()),
                            docType: dbDocType.clone(),
                            title: rowPage.title.clone(),
                            contentMd: String::new(),
                            contentJson: None,
                            meta: Some(pendingMeta),
                            authorId: None,
                        },
                        cancel,
                    )
                    .await
                {
                    Ok(createdRow) => {
                        let rowMd = rewriteZipMarkdown(
                            parsed,
                            &rowPage.zipPath,
                            &rowPage.bodyMd,
                            &createdRow.id,
                            &zipPathToLink,
                            ctx,
                            cancel,
                        )
                        .await?;
                        let bounded =
                            truncateContentMd(&rowMd, &mut ctx.result.warnings, &rowPage.title);
                        let link =
                            buildDocDeepLink(ctx.workspaceId, &createdRow.id, &createdRow.docType);
                        zipPathToLink
                            .insert(rowPage.zipPath.clone(), (rowPage.title.clone(), link.clone()));
                        rowDocLinks.insert(rowPage.title.trim().to_ascii_lowercase(), link);
                        ctx.finalizeDocUpdate(
                            &createdRow.id,
                            createdRow.revision,
                            &createdRow.docType,
                            true,
                            &rowPage.title,
                            bounded,
                            rowMeta,
                            "Notion ZIP 导入",
                            cancel,
                        )
                        .await?;
                    }
                    Err(err) => {
                        if err.isCancelled() || cancel.is_cancelled() {
                            return Err(WorkError::cancelled());
                        }
                        ctx.result.warnings.push(format!(
                            "创建数据库行子文档「{}」失败：{}",
                            rowPage.title, err.message
                        ));
                    }
                }
            }
        }

        let mapping = detectTodoColumns(&item.columns);
        let mut renderedRows = Vec::with_capacity(item.csvRows.len());
        for row in &item.csvRows {
            let mut cloned = row.clone();
            if let Some(titleCell) = cloned.get_mut(mapping.titleIdx) {
                let key = sanitizeTitle(titleCell).to_ascii_lowercase();
                if let Some(link) = rowDocLinks.get(&key) {
                    *titleCell = format!("[{}]({link})", titleCell.trim());
                }
            }
            renderedRows.push(cloned);
        }
        let mdRaw = renderMarkdownTable(&item.columns, &renderedRows);
        let bounded = truncateContentMd(&mdRaw, &mut ctx.result.warnings, &item.title);
        let meta = buildNotionDocMeta("zip", item.notionId.as_deref(), None, None, &[]);
        ctx.finalizeDocUpdate(
            &dbDocId,
            dbRev,
            &dbDocType,
            isCreated,
            &item.title,
            bounded,
            meta,
            if isCreated { "Notion ZIP 导入" } else { "Notion ZIP 同步更新" },
            cancel,
        )
        .await?;
    }

    // 阶段 3：写入普通 Markdown 页面正文并提取图片/附件
    for item in &parsed.items {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        if item.isDatabase {
            continue;
        }
        let Some(slot) = itemSlots.get(&item.id) else {
            continue;
        };
        let (docId, docRev, docType, isCreated) = match slot {
            DocSlot::Created { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), true)
            }
            DocSlot::ExistingUpdate { docId, revision, docType } => {
                (docId.clone(), *revision, docType.clone(), false)
            }
            DocSlot::Skipped => continue,
        };

        let rawMd = item.rawMarkdown.as_deref().unwrap_or("");
        let stripped = stripDuplicateLeadingTitle(rawMd, &item.title);
        let rewritten = rewriteZipMarkdown(
            parsed,
            &item.zipPath,
            &stripped,
            &docId,
            &zipPathToLink,
            ctx,
            cancel,
        )
        .await?;
        let bounded = truncateContentMd(&rewritten, &mut ctx.result.warnings, &item.title);
        let meta = buildNotionDocMeta("zip", item.notionId.as_deref(), None, None, &[]);

        ctx.finalizeDocUpdate(
            &docId,
            docRev,
            &docType,
            isCreated,
            &item.title,
            bounded,
            meta,
            if isCreated { "Notion ZIP 导入" } else { "Notion ZIP 同步更新" },
            cancel,
        )
        .await?;
    }

    Ok(())
}

async fn importZipDatabaseAsTodos(
    parsed: &ParsedNotionZip,
    item: &ParsedZipItem,
    zipPathToLink: &HashMap<String, (String, String)>,
    ctx: &mut ImportRunContext<'_>,
    cancel: &CancellationToken,
) -> WorkResult<()> {
    let cols = detectTodoColumns(&item.columns);
    let mut rowBodyByTitle: HashMap<String, (&str, &str)> = HashMap::new();
    for rp in &item.rowPages {
        let key = sanitizeTitle(&rp.title).to_ascii_lowercase();
        rowBodyByTitle.insert(key, (&rp.zipPath, &rp.bodyMd));
    }

    for row in &item.csvRows {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let rawTitle = row
            .get(cols.titleIdx)
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        let title = sanitizeTitle(rawTitle);
        if title.is_empty() {
            continue;
        }
        let key = title.to_ascii_lowercase();
        let matchedExisting = if !ctx.consumedExistingTodoKeys.contains(&key) {
            ctx.existingTodoIndex.get(&key).cloned()
        } else {
            None
        };

        if ctx.duplicatePolicy == NotionDuplicatePolicy::SkipExisting && matchedExisting.is_some() {
            ctx.consumedExistingTodoKeys.insert(key);
            ctx.result.todosSkipped += 1;
            continue;
        }

        let status = cols
            .statusIdx
            .and_then(|i| row.get(i))
            .map(|s| mapTodoStatus(s))
            .unwrap_or("todo");
        let priority = cols
            .priorityIdx
            .and_then(|i| row.get(i))
            .map(|s| mapTodoPriority(s))
            .unwrap_or("medium");
        let tags = cols
            .tagsIdx
            .and_then(|i| row.get(i))
            .map(|s| splitTags(s))
            .unwrap_or_default();
        let dueAt = cols
            .dueIdx
            .and_then(|i| row.get(i))
            .and_then(|s| parseDueDateMs(s))
            .filter(|&ms| ms >= 0);

        let mut bodyParts = Vec::new();
        if let Some((rpPath, rpBody)) = rowBodyByTitle.get(&key)
            && !rpBody.trim().is_empty()
        {
            let rewritten = rewriteZipMarkdownLinksOnly(parsed, rpPath, rpBody, zipPathToLink);
            bodyParts.push(rewritten);
        }
        let mappedIndices: HashSet<usize> = [
            Some(cols.titleIdx),
            cols.statusIdx,
            cols.priorityIdx,
            cols.tagsIdx,
            cols.dueIdx,
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut extraProps = Vec::new();
        for (idx, colName) in item.columns.iter().enumerate() {
            if mappedIndices.contains(&idx) {
                continue;
            }
            let val = row.get(idx).map(String::as_str).unwrap_or("").trim();
            if !val.is_empty() {
                extraProps.push(format!("- **{colName}**: {val}"));
            }
        }
        if !extraProps.is_empty() {
            bodyParts.push(extraProps.join("\n"));
        }
        let bodyMd = truncateTodoBodyMd(&bodyParts.join("\n\n"), &mut ctx.result.warnings, &title);

        let updateTarget = if ctx.duplicatePolicy == NotionDuplicatePolicy::UpdateExisting {
            matchedExisting
        } else {
            None
        };
        let isUpdate = updateTarget.is_some();

        match ctx
            .adapter
            .upsertTodo(
                ctx.workspaceId,
                UpsertTodoInput {
                    id: updateTarget.as_ref().map(|t| t.id.clone()),
                    expectedRevision: updateTarget.as_ref().map(|t| t.revision),
                    spaceId: Some(ctx.spaceId.to_owned()),
                    title: Some(title.clone()),
                    bodyMd: Some(bodyMd),
                    status: Some(status.to_owned()),
                    priority: Some(priority.to_owned()),
                    assigneeId: None,
                    assigneeName: None,
                    tags: Some(tags),
                    dueAt: dueAt.map(Some),
                    linkedDocId: None,
                    sortOrder: None,
                },
                cancel,
            )
            .await
        {
            Ok(_) => {
                if isUpdate {
                    ctx.consumedExistingTodoKeys.insert(key);
                    ctx.result.todosUpdated += 1;
                } else {
                    ctx.result.todosCreated += 1;
                }
            }
            Err(err) => {
                if err.isCancelled() || cancel.is_cancelled() {
                    return Err(WorkError::cancelled());
                }
                ctx.result.warnings.push(format!(
                    "写入 TODO「{title}」失败：{}",
                    err.message
                ));
            }
        }
    }

    Ok(())
}

/// 扫描 Markdown 正文（跳过围栏代码块与行内代码），重写相对页面内链并上传 ZIP 内图片/附件。
async fn rewriteZipMarkdown(
    parsed: &ParsedNotionZip,
    fromZipPath: &str,
    markdown: &str,
    ownerDocId: &str,
    zipPathToLink: &HashMap<String, (String, String)>,
    ctx: &mut ImportRunContext<'_>,
    cancel: &CancellationToken,
) -> WorkResult<String> {
    let mut uploadedCache: HashMap<String, String> = HashMap::new();
    let mut out = String::with_capacity(markdown.len());
    let mut inFence = false;

    for (lineIdx, line) in markdown.lines().enumerate() {
        if lineIdx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            inFence = !inFence;
            out.push_str(line);
            continue;
        }
        if inFence {
            out.push_str(line);
            continue;
        }

        let rewrittenLine = rewriteMarkdownLine(
            parsed,
            fromZipPath,
            line,
            Some(ownerDocId),
            zipPathToLink,
            &mut uploadedCache,
            ctx,
            cancel,
        )
        .await?;
        out.push_str(&rewrittenLine);
    }

    Ok(out)
}

fn rewriteZipMarkdownLinksOnly(
    parsed: &ParsedNotionZip,
    fromZipPath: &str,
    markdown: &str,
    zipPathToLink: &HashMap<String, (String, String)>,
) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut inFence = false;
    for (lineIdx, line) in markdown.lines().enumerate() {
        if lineIdx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            inFence = !inFence;
            out.push_str(line);
            continue;
        }
        if inFence {
            out.push_str(line);
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`'
                && let Some(end) = line[i + 1..].find('`')
            {
                out.push_str(&line[i..=i + 1 + end]);
                i += end + 2;
                continue;
            }
            if bytes[i] == b'['
                && (i == 0 || bytes[i - 1] != b'!')
                && let Some((label, href, nextIdx)) = parseMarkdownLinkAt(line, i)
                && let Some(resolved) =
                    resolveZipRelativeTarget(fromZipPath, href, &parsed.nfcPathMap)
                && let Some((_, url)) = zipPathToLink.get(&resolved)
            {
                out.push_str(&format!("[{label}]({url})"));
                i = nextIdx;
                continue;
            }
            let ch = line[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn isNotionPageOrCsvEntry(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".csv")
}

#[allow(clippy::too_many_arguments)]
async fn rewriteMarkdownLine(
    parsed: &ParsedNotionZip,
    fromZipPath: &str,
    line: &str,
    ownerDocId: Option<&str>,
    zipPathToLink: &HashMap<String, (String, String)>,
    uploadedCache: &mut HashMap<String, String>,
    ctx: &mut ImportRunContext<'_>,
    cancel: &CancellationToken,
) -> WorkResult<String> {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'`'
            && let Some(end) = line[i + 1..].find('`')
        {
            out.push_str(&line[i..=i + 1 + end]);
            i += end + 2;
            continue;
        }

        let isImage = bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[');
        let bracketPos = if isImage { i + 1 } else { i };
        if (isImage || bytes[i] == b'[')
            && let Some((label, href, nextIdx)) = parseMarkdownLinkAt(line, bracketPos)
            && let Some(resolved) = resolveZipRelativeTarget(fromZipPath, href, &parsed.nfcPathMap)
        {
            // 1. 指向其他已导入的文档或数据库
            if !isImage && let Some((_, url)) = zipPathToLink.get(&resolved) {
                out.push_str(&format!("[{label}]({url})"));
                i = nextIdx;
                continue;
            }

            // 2. 指向被跳过/未导入的 Notion `.md` 页面或 `.csv` 数据表时绝不当作附件泄露上传，退回纯文本标签
            if isNotionPageOrCsvEntry(&resolved) {
                out.push_str(label);
                i = nextIdx;
                continue;
            }

            // 3. 指向 ZIP 内图片或附件
            if let Some(docId) = ownerDocId
                && let Some(fileBytes) = parsed.entries.get(&resolved)
            {
                if let Some(cachedUrl) = uploadedCache.get(&resolved) {
                    if isImage {
                        out.push_str(&format!("![{label}]({cachedUrl})"));
                    } else {
                        out.push_str(&format!("[{label}]({cachedUrl})"));
                    }
                    i = nextIdx;
                    continue;
                }

                if !ctx.importAttachments || !ctx.canUploadAttachments {
                    out.push_str(&format!("[附件未上传：{label}]"));
                    i = nextIdx;
                    continue;
                }

                if let Some((safeName, safeMime)) =
                    classifySafeAttachment(&resolved, None, fileBytes)
                {
                    match ctx
                        .adapter
                        .saveAttachment(
                            ctx.workspaceId,
                            Some(ctx.spaceId),
                            "doc",
                            docId,
                            &safeName,
                            safeMime,
                            fileBytes,
                            cancel,
                        )
                        .await
                    {
                        Ok(saved) => {
                            let url = buildAttachmentReadUrl(ctx.workspaceId, &saved.id);
                            uploadedCache.insert(resolved.clone(), url.clone());
                            ctx.result.attachmentsUploaded += 1;
                            if isImage && isImageMime(safeMime) {
                                out.push_str(&format!("![{label}]({url})"));
                            } else {
                                out.push_str(&format!("[{label}]({url})"));
                            }
                            i = nextIdx;
                            continue;
                        }
                        Err(err) => {
                            if err.isCancelled() || cancel.is_cancelled() {
                                return Err(WorkError::cancelled());
                            }
                            ctx.result.warnings.push(format!(
                                "上传 ZIP 附件「{safeName}」失败：{}",
                                err.message
                            ));
                        }
                    }
                } else {
                    ctx.result.warnings.push(format!(
                        "跳过不受支持或超限的 ZIP 附件「{resolved}」"
                    ));
                }
                out.push_str(&format!("[附件已跳过：{label}]"));
                i = nextIdx;
                continue;
            }
        }

        let ch = line[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }

    Ok(out)
}

/// 解析位于 `bracketPos`（`[` 处）的 Markdown 链接 `[label](href)`，支持 href 内成对括号与 `<...>` 包装。
fn parseMarkdownLinkAt(line: &str, bracketPos: usize) -> Option<(&str, &str, usize)> {
    let bytes = line.as_bytes();
    if bytes.get(bracketPos) != Some(&b'[') {
        return None;
    }
    let closeBracket = line[bracketPos + 1..].find(']')? + bracketPos + 1;
    if bytes.get(closeBracket + 1) != Some(&b'(') {
        return None;
    }
    let hrefStart = closeBracket + 2;
    let mut depth = 1usize;
    let mut pos = hrefStart;
    while pos < bytes.len() {
        match bytes[pos] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    let label = &line[bracketPos + 1..closeBracket];
                    let href = &line[hrefStart..pos];
                    return Some((label, href, pos + 1));
                }
            }
            _ => {}
        }
        pos += 1;
    }
    None
}

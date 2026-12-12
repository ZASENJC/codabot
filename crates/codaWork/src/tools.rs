//! Coda for Work 协作空间工具包的唯一执行器（设计 workWorkspaceToolkitDesign §3）。
//! Coda Bot 回合、本机 MCP（全局令牌 / `coda_wst_` 授权会话）与 ACP 注入共用这一个执行器：
//! 执行器只认 [`WorkspaceCallerBridge`]（调用方标签、空间范围、主人授权卡通道、本机文件读取），
//! 强制授权卡（删除、历史覆盖恢复、公开分享、开启调研、CSV 导入、本机文件上传）在这里统一弹，调用方没有授权通道即拒绝。
//! 只给真人的操作（审稿发布驳回、成员与邀请、Agent Token、原始 IP、空间增删与归档、CF 凭据）没有任何工具入口。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    adapter::WorkspaceAdapter,
    cfDeployer::{CfDeployParams, CfDeployResult, CfDeployer, CfPreflightResult},
    error::{WorkError, WorkResult},
    localStore::{
        CreateDocInput, KbProposeInput, UpdateDocInput, UpsertSpaceInput, UpsertSurveyInput,
        UpsertTodoInput, maxAttachmentBytes,
    },
    toolCatalog::{WorkspaceToolCatalogMode, WorkspaceToolRisk, workspaceToolDescriptorsForMode, workspaceToolSpec},
    types::{SurveyIpExportMode, SurveySummary},
};
use async_trait::async_trait;
use base64::Engine as _;
use chrono::DateTime;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const workspaceToolTimeout: Duration = Duration::from_secs(120);
const workspaceCfPreflightTimeout: Duration = Duration::from_secs(930);
const workspaceCfDeployTimeout: Duration = Duration::from_secs(240);
/// 等主人授权卡的工具：卡片最长等 15 分钟，再留执行余量。
const ownerCardTimeout: Duration = Duration::from_secs(960);
/// CSV 导入上限（与 `/api/workspace/surveys/importCsv` 一致）。
const maxCsvBytes: usize = 20 * 1024 * 1024;
/// 导出 CSV 进模型上下文的上限，超出截断并标 `truncated`。
const maxCsvToolChars: usize = 1_000_000;
const maxAttachmentTextBytes: usize = 512 * 1024;
const maxAttachmentImageBytes: usize = 4 * 1024 * 1024;
const maxAttachmentDocPageLines: usize = 2000;
const maxAttachmentDocPageBytes: usize = 50 * 1024;

#[async_trait]
pub trait WorkspacePageOpener: Send + Sync {
    async fn openWorkspace(
        &self,
        workspaceId: &str,
        docId: Option<&str>,
        section: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<()>;
}

#[async_trait]
pub trait CfDeployCardBridge: Send + Sync {
    async fn runPreflightCard(
        &self,
        deployer: &CfDeployer,
        optionalAccountId: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<CfPreflightResult>;

    async fn confirmAndDeploy(
        &self,
        deployer: &CfDeployer,
        adapter: &WorkspaceAdapter,
        sessionId: &str,
        params: CfDeployParams,
        cancel: &CancellationToken,
    ) -> WorkResult<CfDeployResult>;
}

/// 一张主人授权卡：Coda 回合进本回合提问通道，外部来源进 Coda 桌面的协作空间外部授权收件箱。
#[derive(Debug, Clone)]
pub struct WorkspaceOwnerCard {
    pub toolName: String,
    pub title: String,
    pub question: String,
    pub toolArgs: Value,
}

/// 授权卡的两个选项（收件箱与回合提问通道共用）。
pub const ownerCardAllow: &str = "允许";
pub const ownerCardDeny: &str = "拒绝";

/// 调用方读到的一个本机文件。
pub struct WorkspaceLocalFile {
    pub fileName: String,
    pub bytes: Vec<u8>,
}

/// 协作空间工具的调用方（设计 §3）。实现在 `crates/codaRuntime/src/workspaceToolkit/caller.rs`。
#[async_trait]
pub trait WorkspaceCallerBridge: Send + Sync {
    /// 来源标签（授权卡、锁持有者与修订说明里显示），如「Coda Bot」「本机 MCP · 授权名」「agy 会话」。
    fn label(&self) -> String;
    /// 稳定的调用方标识（软锁持有者 ID）。
    fn actorId(&self) -> String;
    /// 外部来源（本机 MCP、授权会话、ACP 注入）；Coda 回合为 `false`。
    fn isExternal(&self) -> bool;
    /// 该空间是否在调用方的授权范围内。
    fn workspaceAllowed(&self, _workspaceId: &str) -> bool {
        true
    }
    /// 弹主人授权卡并等待作答：允许 `Ok(true)`、拒绝 `Ok(false)`；没有授权通道或主人不在时返回错误。
    async fn confirmOwner(&self, card: WorkspaceOwnerCard, cancel: &CancellationToken) -> WorkResult<bool>;
    /// 读调用方允许范围内的本机文件（绝对路径、解析符号链接后仍在范围内）。
    async fn readLocalFile(&self, path: &str, maxBytes: usize, cancel: &CancellationToken) -> WorkResult<WorkspaceLocalFile>;
    /// 刚读取了外部可写入的不可信内容（外部授权据此标污点）。
    fn noteUntrusted(&self, _toolName: &str) {}
}

#[derive(Clone)]
pub struct WorkspaceToolContext {
    pub adapter: Arc<WorkspaceAdapter>,
    pub deployer: Arc<CfDeployer>,
    pub defaultWorkspaceId: Option<String>,
    pub allowLocalOwnerActions: bool,
    pub allowOwnerNavigation: bool,
    pub workModuleEnabled: bool,
    pub openWorkspaceHandler: Option<Arc<dyn WorkspacePageOpener>>,
    pub cfCardBridge: Option<Arc<dyn CfDeployCardBridge>>,
    /// 调用方；为 `None` 时一切强制授权卡工具与本机文件读取都拒绝。
    pub caller: Option<Arc<dyn WorkspaceCallerBridge>>,
}

impl WorkspaceToolContext {
    fn callerLabel(&self) -> String {
        self.caller.as_ref().map_or_else(|| "Coda Bot".to_owned(), |c| c.label())
    }

    fn callerActor(&self) -> String {
        self.caller.as_ref().map_or_else(|| "codaBot".to_owned(), |c| c.actorId())
    }

    fn isExternal(&self) -> bool {
        self.caller.as_ref().is_some_and(|c| c.isExternal())
    }

    /// 执行器统一的强制授权卡：没有授权通道即拒绝；主人拒绝返回 403，调用方不得换方式重试。
    async fn requireOwner(
        &self,
        toolName: &str,
        title: &str,
        question: String,
        args: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let caller = self
            .caller
            .as_ref()
            .ok_or_else(|| WorkError::forbidden("当前入口没有主人授权通道，该操作必须由主人在 Coda 桌面确认"))?;
        let card = WorkspaceOwnerCard {
            toolName: toolName.to_owned(),
            title: title.to_owned(),
            question: format!("来源：{}\n{question}", caller.label()),
            toolArgs: args.clone(),
        };
        if caller.confirmOwner(card, cancel).await? {
            Ok(())
        } else {
            Err(WorkError::new(403, "OWNER_DENIED", "主人拒绝了该操作，请不要换方式重试"))
        }
    }

    async fn readLocal(&self, path: &str, maxBytes: usize, cancel: &CancellationToken) -> WorkResult<WorkspaceLocalFile> {
        let caller = self
            .caller
            .as_ref()
            .ok_or_else(|| WorkError::forbidden("当前入口不允许读取本机文件"))?;
        caller.readLocalFile(path, maxBytes, cancel).await
    }
}

fn validatorsFor(mode: WorkspaceToolCatalogMode) -> &'static HashMap<String, jsonschema::Validator> {
    static botVals: LazyLock<HashMap<String, jsonschema::Validator>> =
        LazyLock::new(|| compileValidators(WorkspaceToolCatalogMode::BotGroup));
    static uiVals: LazyLock<HashMap<String, jsonschema::Validator>> =
        LazyLock::new(|| compileValidators(WorkspaceToolCatalogMode::WorkUi));
    static localMcpVals: LazyLock<HashMap<String, jsonschema::Validator>> =
        LazyLock::new(|| compileValidators(WorkspaceToolCatalogMode::LocalMcp));
    static remoteMcpVals: LazyLock<HashMap<String, jsonschema::Validator>> =
        LazyLock::new(|| compileValidators(WorkspaceToolCatalogMode::RemoteMcp));

    match mode {
        WorkspaceToolCatalogMode::BotGroup => &botVals,
        WorkspaceToolCatalogMode::WorkUi => &uiVals,
        WorkspaceToolCatalogMode::LocalMcp => &localMcpVals,
        WorkspaceToolCatalogMode::RemoteMcp => &remoteMcpVals,
    }
}

fn compileValidators(mode: WorkspaceToolCatalogMode) -> HashMap<String, jsonschema::Validator> {
    let mut map = HashMap::new();
    for desc in workspaceToolDescriptorsForMode(mode) {
        if let Ok(schemaVal) = serde_json::to_value(&desc.parameters)
            && let Ok(val) = jsonschema::draft7::new(&schemaVal)
        {
            map.insert(desc.name.to_string(), val);
        }
    }
    map
}

fn resolveWorkspaceId(ctx: &WorkspaceToolContext, args: &Value) -> WorkResult<String> {
    let id = args
        .get("workspaceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| ctx.defaultWorkspaceId.clone())
        .ok_or_else(|| WorkError::bad("缺少 workspaceId 参数，请先调用 workspaceList 选择协作空间"))?;
    if let Some(caller) = &ctx.caller
        && !caller.workspaceAllowed(&id)
    {
        return Err(WorkError::forbidden("该协作空间不在本次授权的空间范围内"));
    }
    Ok(id)
}

fn argStr<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn reqArg<'a>(args: &'a Value, key: &str) -> WorkResult<&'a str> {
    argStr(args, key).ok_or_else(|| WorkError::bad(format!("缺少 {key} 参数")))
}

fn reqI64(args: &Value, key: &str) -> WorkResult<i64> {
    args.get(key).and_then(Value::as_i64).ok_or_else(|| WorkError::bad(format!("缺少 {key} 参数")))
}

/// `Some(None)` 表示显式传 `null`（清空），`None` 表示未传（保持）。
fn nullableStr(args: &Value, key: &str) -> Option<Option<String>> {
    args.get(key).map(|v| v.as_str().map(str::to_owned))
}

fn nullableI64(args: &Value, key: &str) -> Option<Option<i64>> {
    args.get(key).map(Value::as_i64)
}

fn stripKeys(mut value: Value, keys: &[&str]) -> Value {
    if let Some(obj) = value.as_object_mut() {
        for key in keys {
            obj.remove(*key);
        }
    }
    value
}

/// 空间名称与模式（授权卡上显示，让主人知道写到哪里、是否会出本机）。
async fn workspaceLabel(ctx: &WorkspaceToolContext, workspaceId: &str, cancel: &CancellationToken) -> String {
    match ctx.adapter.listWorkspaces(cancel).await {
        Ok(list) => list
            .into_iter()
            .find(|w| w.workspaceId == workspaceId)
            .map(|w| {
                let mode = if w.mode == crate::types::WorkspaceMode::Local { "本地离线空间" } else { "在线空间（自托管 Worker）" };
                format!("「{}」· {mode}", w.name)
            })
            .unwrap_or_else(|| workspaceId.to_owned()),
        Err(_) => workspaceId.to_owned(),
    }
}

/// 调研字段的结构约束（schema 之外的语义校验）：字段 ID 唯一，选择题有选项，评分范围 1–10。
fn validateSurveyFields(fields: &Value) -> WorkResult<()> {
    let Some(items) = fields.as_array() else {
        return Err(WorkError::bad("fields 必须是数组"));
    };
    let mut ids = HashSet::new();
    for field in items {
        let id = field["id"].as_str().unwrap_or_default();
        if !ids.insert(id.to_owned()) {
            return Err(WorkError::bad(format!("字段 ID 重复：{id}")));
        }
        let kind = field["type"].as_str().unwrap_or_default();
        if matches!(kind, "singleSelect" | "multiSelect")
            && field["options"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(WorkError::bad(format!("选择题字段 {id} 至少需要一个选项")));
        }
        if kind == "rating" {
            let min = field["min"].as_f64().unwrap_or(1.0);
            let max = field["max"].as_f64().unwrap_or(5.0);
            if !(1.0..=10.0).contains(&min) || !(1.0..=10.0).contains(&max) || min >= max {
                return Err(WorkError::bad(format!("评分字段 {id} 的范围须在 1–10 之间且 min < max")));
            }
        }
    }
    Ok(())
}

fn sniffImageMime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn guessMime(fileName: &str) -> &'static str {
    let ext = fileName.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

pub async fn executeWorkspaceTool(
    ctx: &WorkspaceToolContext,
    mode: WorkspaceToolCatalogMode,
    name: &str,
    args: &Value,
    cancel: &CancellationToken,
) -> WorkResult<Value> {
    if cancel.is_cancelled() {
        return Err(WorkError::cancelled());
    }
    let Some(validator) = validatorsFor(mode).get(name) else {
        return Err(WorkError::notFound(format!("当前模式未开放协作空间工具：{name}")));
    };
    if let Err(err) = validator.validate(args) {
        return Err(WorkError::bad(format!("工具参数校验失败：{err}")));
    }
    let spec = workspaceToolSpec(name).ok_or_else(|| WorkError::notFound(format!("未知协作空间工具：{name}")))?;

    let limit = match (name, spec.risk) {
        ("workspaceCfPreflight", _) => workspaceCfPreflightTimeout,
        ("workspaceCfDeploy", _) => workspaceCfDeployTimeout,
        (_, WorkspaceToolRisk::OwnerCard | WorkspaceToolRisk::Guarded) => ownerCardTimeout,
        _ => workspaceToolTimeout,
    };
    let fut = executeInner(ctx, mode, name, args, cancel);
    let result = match timeout(limit, fut).await {
        Ok(res) => res,
        Err(_) => Err(WorkError::timeout(if name == "workspaceCfPreflight" {
            "Cloudflare 安全预检卡等待已超过 15 分钟，如需继续请重新打开预检卡".to_owned()
        } else {
            format!("协作空间工具执行超时：{name}")
        })),
    };
    if spec.untrusted
        && result.is_ok()
        && let Some(caller) = &ctx.caller
    {
        caller.noteUntrusted(name);
    }
    result
}

async fn executeInner(
    ctx: &WorkspaceToolContext,
    mode: WorkspaceToolCatalogMode,
    name: &str,
    args: &Value,
    cancel: &CancellationToken,
) -> WorkResult<Value> {
    match name {
        "workspaceList" => {
            let items: Vec<_> = ctx
                .adapter
                .listWorkspaces(cancel)
                .await?
                .into_iter()
                .filter(|w| ctx.caller.as_ref().is_none_or(|c| c.workspaceAllowed(&w.workspaceId)))
                .collect();
            Ok(json!({ "workspaces": items }))
        }
        "workspaceOverview" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            Ok(serde_json::to_value(ctx.adapter.getOverview(&wsId, cancel).await?)?)
        }
        "workspaceSearch" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let query = reqArg(args, "query")?;
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15) as usize;
            let hits = ctx
                .adapter
                .search(&wsId, query, argStr(args, "spaceId"), argStr(args, "docType"), limit, cancel)
                .await?;
            Ok(json!({ "hits": hits }))
        }
        "workspaceDocList" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docs = ctx.adapter.listDocs(&wsId, argStr(args, "spaceId"), argStr(args, "docType"), cancel).await?;
            let docs: Vec<Value> = docs
                .into_iter()
                .filter_map(|d| serde_json::to_value(d).ok())
                .map(|d| stripKeys(d, &["contentMd", "contentJson"]))
                .collect();
            Ok(json!({ "docs": docs }))
        }
        "workspaceDocRead" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let doc = ctx.adapter.getDoc(&wsId, reqArg(args, "docId")?, cancel).await?;
            Ok(serde_json::to_value(doc)?)
        }
        "workspaceDocRevisions" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let includeContent = args.get("includeContent").and_then(Value::as_bool).unwrap_or(false);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(30) as usize;
            let mut revisions = ctx.adapter.listDocRevisions(&wsId, reqArg(args, "docId")?, cancel).await?;
            revisions.sort_by_key(|r| std::cmp::Reverse(r.revision));
            let revisions: Vec<Value> = revisions
                .into_iter()
                .take(limit)
                .filter_map(|r| serde_json::to_value(r).ok())
                .map(|r| if includeContent { r } else { stripKeys(r, &["contentMd"]) })
                .collect();
            Ok(json!({ "revisions": revisions }))
        }
        "workspaceKbSearch" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let serviceName = argStr(args, "serviceName").or_else(|| argStr(args, "service"));
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15) as usize;
            let items = ctx
                .adapter
                .kbSearch(&wsId, argStr(args, "query"), serviceName, argStr(args, "environment"), argStr(args, "tag"), limit, cancel)
                .await?;
            Ok(json!({ "items": items }))
        }
        "workspaceKbProposals" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let status = argStr(args, "status").unwrap_or("pending");
            let proposals = ctx.adapter.kbListProposals(&wsId, argStr(args, "spaceId"), Some(status), cancel).await?;
            Ok(json!({ "proposals": proposals, "reviewNote": "审稿发布与驳回只给真人，请提醒有权限的成员在 Work 审稿箱处理" }))
        }
        "workspaceKbPropose" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            // 外部来源的来源标记由执行器写定，不能自称 manual / codaBot。
            let (sourceKind, sourceDetail) = if ctx.isExternal() {
                ("localMcp".to_owned(), Some(ctx.callerLabel()))
            } else {
                (
                    argStr(args, "sourceKind").unwrap_or(match mode {
                        WorkspaceToolCatalogMode::LocalMcp => "localMcp",
                        WorkspaceToolCatalogMode::RemoteMcp => "remoteMcp",
                        _ => "codaBot",
                    }).to_owned(),
                    argStr(args, "sourceDetail").map(str::to_owned),
                )
            };
            let input = KbProposeInput {
                spaceId: argStr(args, "spaceId").unwrap_or_default().to_owned(),
                targetDocId: argStr(args, "targetDocId").map(str::to_owned),
                baseRevision: args.get("baseRevision").and_then(Value::as_i64),
                proposedTitle: argStr(args, "proposedTitle").unwrap_or_default().to_owned(),
                proposedMd: args["proposedMd"].as_str().unwrap_or_default().to_owned(),
                meta: args.get("meta").cloned(),
                sourceKind,
                sourceDetail,
                submittedBy: None,
            };
            Ok(serde_json::to_value(ctx.adapter.kbPropose(&wsId, input, cancel).await?)?)
        }
        "workspaceTodoList" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let items = ctx
                .adapter
                .listTodos(&wsId, argStr(args, "spaceId"), argStr(args, "status"), argStr(args, "assigneeId"), argStr(args, "tag"), cancel)
                .await?;
            Ok(json!({ "todos": items }))
        }
        "workspaceTodoUpsert" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let dueAt = parseOptionalEpochMs(args.get("dueAt"))?;
            let tags = args.get("tags").and_then(Value::as_array).map(|arr| {
                arr.iter().filter_map(Value::as_str).map(str::to_owned).collect()
            });
            let input = UpsertTodoInput {
                id: argStr(args, "todoId").map(str::to_owned),
                expectedRevision: args.get("expectedRevision").and_then(Value::as_i64),
                spaceId: argStr(args, "spaceId").map(str::to_owned),
                title: argStr(args, "title").map(str::to_owned),
                bodyMd: args.get("bodyMd").and_then(Value::as_str).map(str::to_owned),
                status: argStr(args, "status").map(str::to_owned),
                priority: argStr(args, "priority").map(str::to_owned),
                assigneeId: nullableStr(args, "assigneeId"),
                assigneeName: None,
                tags,
                dueAt,
                linkedDocId: nullableStr(args, "linkedDocId"),
                sortOrder: args.get("sortOrder").and_then(Value::as_i64),
            };
            Ok(serde_json::to_value(ctx.adapter.upsertTodo(&wsId, input, cancel).await?)?)
        }
        "workspaceSurveyList" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let surveys = ctx.adapter.listSurveys(&wsId, argStr(args, "spaceId"), cancel).await?;
            let surveys: Vec<Value> = surveys
                .into_iter()
                .filter_map(|s| serde_json::to_value(s).ok())
                .map(|s| stripKeys(s, &["introJson", "fields", "turnstileSiteKey"]))
                .collect();
            Ok(json!({ "surveys": surveys }))
        }
        "workspaceSurveyRead" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let survey = ctx.adapter.getSurvey(&wsId, reqArg(args, "surveyId")?, cancel).await?;
            Ok(stripKeys(serde_json::to_value(survey)?, &["introJson", "turnstileSiteKey"]))
        }
        "workspaceSurveySummary" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let summary: SurveySummary = ctx.adapter.getSurveySummary(&wsId, reqArg(args, "surveyId")?, cancel).await?;
            // SurveySummary 结构本身不含 submitterIp / submitterIpHash，保证原始 IP 永不进入模型上下文。
            Ok(serde_json::to_value(summary)?)
        }
        "workspaceSurveyResponses" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100).min(500) as usize;
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let includeInvalid = args.get("includeInvalid").and_then(Value::as_bool).unwrap_or(true);
            let rows = ctx.adapter.listSurveyResponses(&wsId, reqArg(args, "surveyId")?, limit, offset, cancel).await?;
            // 分页按全部样本计；排除无效样本是在本页内过滤，返回条数可能少于 limit，翻页以 nextOffset / hasMore 为准。
            let scanned = rows.len();
            // 物理剥离原始 IP、IP 哈希与 UA：这些字段不进模型上下文。
            let responses: Vec<Value> = rows
                .into_iter()
                .filter(|r| includeInvalid || !r.flaggedInvalid)
                .filter_map(|r| serde_json::to_value(r).ok())
                .map(|r| stripKeys(r, &["submitterIp", "submitterIpHash", "userAgent"]))
                .collect();
            Ok(json!({
                "responses": responses,
                "limit": limit,
                "offset": offset,
                "nextOffset": offset + scanned,
                "hasMore": scanned >= limit,
                "untrusted": true,
            }))
        }
        "workspaceSurveyExportCsv" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let ipMode = match argStr(args, "ipMode").unwrap_or("none") {
                "hash" => SurveyIpExportMode::Hash,
                _ => SurveyIpExportMode::None,
            };
            let csv = ctx.adapter.exportSurveyCsv(&wsId, reqArg(args, "surveyId")?, ipMode, cancel).await?;
            let totalChars = csv.chars().count();
            let truncated = totalChars > maxCsvToolChars;
            let text: String = if truncated { csv.chars().take(maxCsvToolChars).collect() } else { csv };
            Ok(json!({ "csv": text, "truncated": truncated, "totalChars": totalChars, "untrusted": true }))
        }
        "workspaceAttachmentRead" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let attachmentId = reqArg(args, "attachmentId")?;
            let rawOffset = optUsize(args, "offset")?;
            let rawLimit = optUsize(args, "limit")?;
            if rawOffset == Some(0) {
                return Err(WorkError::bad("offset 须为大于等于 1 的整数"));
            }
            if rawLimit == Some(0) {
                return Err(WorkError::bad("limit 须为大于等于 1 的整数"));
            }
            let hasPaging = rawOffset.is_some() || rawLimit.is_some();
            let offset = rawOffset.unwrap_or(1);
            let limit = rawLimit.unwrap_or(maxAttachmentDocPageLines).min(maxAttachmentDocPageLines);

            let (fileNameOpt, mimeOpt, bytes) = ctx
                .adapter
                .readAttachmentWithMeta(&wsId, attachmentId, cancel)
                .await?;
            let sizeBytes = bytes.len();
            if let Some(mime) = sniffImageMime(&bytes) {
                if sizeBytes > maxAttachmentImageBytes {
                    return Ok(json!({ "attachmentId": attachmentId, "kind": "binary", "mime": mime, "sizeBytes": sizeBytes, "note": "图片超过 4 MiB，未内联", "untrusted": true }));
                }
                let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return Ok(json!({ "attachmentId": attachmentId, "kind": "image", "mime": mime, "sizeBytes": sizeBytes, "imageBase64": data, "untrusted": true }));
            }
            let fileName = fileNameOpt.as_deref().unwrap_or(attachmentId);
            let declaredMime = mimeOpt.as_deref().unwrap_or("");
            if let Some(docFormat) =
                coda_docs::format::detectBinaryDocument(fileName, declaredMime, &bytes)
            {
                let resolvedMime = if !declaredMime.is_empty()
                    && declaredMime != "application/octet-stream"
                {
                    declaredMime.to_owned()
                } else {
                    docFormat.defaultMime().to_owned()
                };
                match coda_docs::extract::extractDocumentText(
                    fileName,
                    bytes,
                    docFormat,
                    Some(cancel),
                )
                .await
                {
                    Ok(extracted) => {
                        let page = pageAttachmentText(
                            &extracted,
                            offset,
                            limit,
                            maxAttachmentDocPageBytes,
                        )?;
                        let mut out = json!({
                            "attachmentId": attachmentId,
                            "kind": "document",
                            "format": docFormat.formatName(),
                            "mime": resolvedMime,
                            "sizeBytes": sizeBytes,
                            "text": page.text,
                            "offset": offset,
                            "returnedLines": page.returnedLines,
                            "totalLines": page.totalLines,
                            "truncated": page.truncated,
                            "untrusted": true,
                        });
                        if let Some(nextOffset) = page.nextOffset
                            && let Some(obj) = out.as_object_mut()
                        {
                            obj.insert("nextOffset".into(), json!(nextOffset));
                        }
                        return Ok(out);
                    }
                    Err(err) if err.code == "CANCELLED" => return Err(WorkError::cancelled()),
                    Err(err) => {
                        return Ok(json!({
                            "attachmentId": attachmentId,
                            "kind": "binary",
                            "format": docFormat.formatName(),
                            "mime": resolvedMime,
                            "sizeBytes": sizeBytes,
                            "note": err.message,
                            "untrusted": true,
                        }));
                    }
                }
            }
            if sizeBytes <= maxAttachmentTextBytes
                && !bytes.contains(&0)
                && let Ok(text) = std::str::from_utf8(&bytes)
            {
                if hasPaging {
                    let page =
                        pageAttachmentText(text, offset, limit, maxAttachmentDocPageBytes)?;
                    let mut out = json!({
                        "attachmentId": attachmentId,
                        "kind": "text",
                        "sizeBytes": sizeBytes,
                        "text": page.text,
                        "offset": offset,
                        "returnedLines": page.returnedLines,
                        "totalLines": page.totalLines,
                        "truncated": page.truncated,
                        "untrusted": true,
                    });
                    if let Some(nextOffset) = page.nextOffset
                        && let Some(obj) = out.as_object_mut()
                    {
                        obj.insert("nextOffset".into(), json!(nextOffset));
                    }
                    return Ok(out);
                }
                return Ok(json!({ "attachmentId": attachmentId, "kind": "text", "sizeBytes": sizeBytes, "text": text, "truncated": false, "untrusted": true }));
            }
            let mime = if !declaredMime.is_empty() {
                declaredMime
            } else if bytes.starts_with(b"%PDF-") {
                "application/pdf"
            } else {
                "application/octet-stream"
            };
            Ok(json!({ "attachmentId": attachmentId, "kind": "binary", "mime": mime, "sizeBytes": sizeBytes, "note": "二进制附件只返回元数据", "untrusted": true }))
        }
        "workspaceMemberList" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            Ok(json!({ "members": ctx.adapter.listMembers(&wsId, cancel).await? }))
        }
        "workspaceCacheSync" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            Ok(serde_json::to_value(ctx.adapter.syncOfflineCache(&wsId, cancel).await?)?)
        }
        "workspaceDocDraft" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let input = CreateDocInput {
                spaceId: argStr(args, "spaceId").unwrap_or_default().to_owned(),
                parentId: argStr(args, "parentId").map(str::to_owned),
                docType: argStr(args, "docType").unwrap_or("doc").to_owned(),
                title: argStr(args, "title").unwrap_or_default().to_owned(),
                contentMd: args["contentMd"].as_str().unwrap_or_default().to_owned(),
                contentJson: None,
                meta: args.get("meta").cloned(),
                authorId: None,
            };
            Ok(serde_json::to_value(ctx.adapter.createDoc(&wsId, input, cancel).await?)?)
        }
        "workspaceDocSave" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = reqArg(args, "docId")?;
            let current = ctx.adapter.getDoc(&wsId, docId, cancel).await?;
            if current.docType == "runbook" {
                return Err(WorkError::forbidden("已发布的运维 Runbook 只能经 workspaceKbPropose 提交修订提案、由真人审稿发布（W-D5）"));
            }
            let summary = argStr(args, "changeSummary").unwrap_or("更新文档");
            let input = UpdateDocInput {
                expectedRevision: reqI64(args, "expectedRevision")?,
                title: argStr(args, "title").map(str::to_owned),
                contentMd: args.get("contentMd").and_then(Value::as_str).map(str::to_owned),
                contentJson: None,
                meta: args.get("meta").cloned(),
                changeSummary: Some(format!("{}：{summary}", ctx.callerLabel())),
                authorId: None,
            };
            Ok(serde_json::to_value(ctx.adapter.updateDoc(&wsId, docId, input, cancel).await?)?)
        }
        "workspaceDocLock" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = reqArg(args, "docId")?;
            let holderId = ctx.callerActor();
            if argStr(args, "action") == Some("release") {
                let acquiredAt = reqI64(args, "acquiredAt")?;
                let released = ctx.adapter.releaseDocLock(&wsId, docId, &holderId, acquiredAt, cancel).await?;
                return Ok(json!({ "released": released, "docId": docId }));
            }
            let ttl = args.get("ttlSeconds").and_then(Value::as_i64).unwrap_or(120);
            let acquiredAt = args.get("acquiredAt").map(|_| reqI64(args, "acquiredAt")).transpose()?;
            let lock = ctx.adapter.acquireDocLock(&wsId, docId, &holderId, &ctx.callerLabel(), ttl, false, acquiredAt, cancel).await?;
            Ok(serde_json::to_value(lock)?)
        }
        "workspaceDocVerify" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let doc = ctx
                .adapter
                .verifyDoc(&wsId, reqArg(args, "docId")?, args.get("expectedRevision").and_then(Value::as_i64), cancel)
                .await?;
            Ok(serde_json::to_value(doc)?)
        }
        "workspaceSpaceUpsert" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let input = UpsertSpaceInput {
                id: argStr(args, "spaceId").map(str::to_owned),
                name: reqArg(args, "name")?.to_owned(),
                kind: reqArg(args, "kind")?.to_owned(),
                description: args.get("description").and_then(Value::as_str).map(str::to_owned),
                sortOrder: args.get("sortOrder").and_then(Value::as_i64),
            };
            Ok(serde_json::to_value(ctx.adapter.upsertSpace(&wsId, input, cancel).await?)?)
        }
        "workspaceSurveyUpsert" => executeSurveyUpsert(ctx, name, args, cancel).await,
        "workspaceSurveyValidity" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let isInvalid = args.get("isInvalid").and_then(Value::as_bool).ok_or_else(|| WorkError::bad("缺少 isInvalid 参数"))?;
            let row = ctx
                .adapter
                .setSurveyResponseValidity(&wsId, reqArg(args, "surveyId")?, reqArg(args, "responseId")?, isInvalid, cancel)
                .await?;
            Ok(stripKeys(serde_json::to_value(row)?, &["submitterIp", "submitterIpHash", "userAgent"]))
        }
        "workspaceDocDelete" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = reqArg(args, "docId")?;
            let expectedRevision = reqI64(args, "expectedRevision")?;
            let doc = ctx.adapter.getDoc(&wsId, docId, cancel).await?;
            let place = workspaceLabel(ctx, &wsId, cancel).await;
            ctx.requireOwner(
                name,
                "删除协作空间文档",
                format!("空间：{place}\n文档：「{}」（{}，版本 {}）\n删除后团队成员将看不到这篇文档。", doc.title, doc.docType, doc.revision),
                args,
                cancel,
            )
            .await?;
            ctx.adapter.deleteDoc(&wsId, docId, expectedRevision, cancel).await?;
            Ok(json!({ "deleted": true, "docId": docId }))
        }
        "workspaceDocRestore" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = reqArg(args, "docId")?;
            let targetRevision = reqI64(args, "targetRevision")?;
            let expectedRevision = reqI64(args, "expectedRevision")?;
            let doc = ctx.adapter.getDoc(&wsId, docId, cancel).await?;
            let place = workspaceLabel(ctx, &wsId, cancel).await;
            ctx.requireOwner(
                name,
                "用历史版本覆盖文档",
                format!("空间：{place}\n文档：「{}」当前版本 {}\n将用第 {targetRevision} 版内容覆盖当前正文（生成新版本，旧版本仍保留在历史里）。", doc.title, doc.revision),
                args,
                cancel,
            )
            .await?;
            Ok(serde_json::to_value(ctx.adapter.restoreDocRevision(&wsId, docId, &json!(targetRevision), expectedRevision, cancel).await?)?)
        }
        "workspaceDocShare" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = reqArg(args, "docId")?;
            let enabled = args.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            let mut body = Map::new();
            body.insert("enabled".into(), json!(enabled));
            if enabled {
                let isLocal = ctx
                    .adapter
                    .listWorkspaces(cancel)
                    .await?
                    .iter()
                    .any(|w| w.workspaceId == wsId && w.mode == crate::types::WorkspaceMode::Local);
                if isLocal {
                    return Err(WorkError::bad("离线本地空间不支持公开网页分享，请先部署或连接在线 Worker"));
                }
                let doc = ctx.adapter.getDoc(&wsId, docId, cancel).await?;
                let place = workspaceLabel(ctx, &wsId, cancel).await;
                let expiry = args.get("expiresAt").and_then(Value::as_i64).map_or_else(|| "不过期".to_owned(), |t| format!("到期时间戳 {t}"));
                ctx.requireOwner(
                    name,
                    "开启文档公开分享",
                    format!(
                        "空间：{place}\n文档：「{}」（{}）\n开启后任何拿到链接的人都能在公网查看全文（{expiry}）。分享密码只能由真人在 Work 界面设置。",
                        doc.title, doc.docType
                    ),
                    args,
                    cancel,
                )
                .await?;
                if let Some(slug) = argStr(args, "slug") {
                    body.insert("slug".into(), json!(slug));
                }
                if let Some(expiresAt) = args.get("expiresAt") {
                    body.insert("expiresAt".into(), expiresAt.clone());
                }
                body.insert("noindex".into(), json!(args.get("noindex").and_then(Value::as_bool).unwrap_or(true)));
            }
            Ok(serde_json::to_value(ctx.adapter.shareDoc(&wsId, docId, &Value::Object(body), cancel).await?)?)
        }
        "workspaceTodoDelete" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let todoId = reqArg(args, "todoId")?;
            let todos = ctx.adapter.listTodos(&wsId, None, None, None, None, cancel).await?;
            let todo = todos.iter().find(|t| t.id == todoId).ok_or_else(|| WorkError::notFound("TODO 不存在或已删除"))?;
            let place = workspaceLabel(ctx, &wsId, cancel).await;
            ctx.requireOwner(
                name,
                "删除 TODO 便签",
                format!("空间：{place}\nTODO：「{}」（{}，版本 {}）", todo.title, todo.status, todo.revision),
                args,
                cancel,
            )
            .await?;
            ctx.adapter.deleteTodo(&wsId, todoId, args.get("expectedRevision").and_then(Value::as_i64), cancel).await?;
            Ok(json!({ "deleted": true, "todoId": todoId }))
        }
        "workspaceSurveyImportCsv" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let surveyId = reqArg(args, "surveyId")?;
            let (csvText, source) = match (args.get("csvText").and_then(Value::as_str), argStr(args, "localPath")) {
                (Some(text), None) => (text.to_owned(), "对话内联 CSV 文本".to_owned()),
                (None, Some(path)) => {
                    let file = ctx.readLocal(path, maxCsvBytes, cancel).await?;
                    let text = String::from_utf8(file.bytes).map_err(|_| WorkError::bad("CSV 文件不是 UTF-8 文本"))?;
                    (text, format!("本机文件 {path}"))
                }
                _ => return Err(WorkError::bad("csvText 与 localPath 须且只能提供一个")),
            };
            if csvText.len() > maxCsvBytes {
                return Err(WorkError::tooLarge("CSV 内容超过 20 MiB"));
            }
            let survey = ctx.adapter.getSurvey(&wsId, surveyId, cancel).await?;
            let rows = csvText.lines().filter(|l| !l.trim().is_empty()).count().saturating_sub(1);
            let place = workspaceLabel(ctx, &wsId, cancel).await;
            ctx.requireOwner(
                name,
                "导入调研样本 CSV",
                format!("空间：{place}\n调研：「{}」\n来源：{source}\n约 {rows} 行样本将写入该调研。", survey.title),
                &stripKeys(args.clone(), &["csvText"]),
                cancel,
            )
            .await?;
            let imported = ctx.adapter.importSurveyCsv(&wsId, surveyId, &csvText).await?;
            Ok(json!({ "imported": imported, "surveyId": surveyId }))
        }
        "workspaceAttachmentUpload" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let path = reqArg(args, "localPath")?;
            let ownerType = reqArg(args, "ownerType")?;
            let ownerId = reqArg(args, "ownerId")?;
            let file = ctx.readLocal(path, maxAttachmentBytes, cancel).await?;
            let fileName = argStr(args, "fileName").map_or_else(|| file.fileName.clone(), str::to_owned);
            let mime = argStr(args, "mime").map_or_else(|| guessMime(&fileName).to_owned(), str::to_owned);
            let place = workspaceLabel(ctx, &wsId, cancel).await;
            ctx.requireOwner(
                name,
                "上传本机文件为协作空间附件",
                format!(
                    "空间：{place}\n本机文件：{path}（{} 字节）\n挂到：{ownerType} {ownerId}\n在线空间的附件会上传到你的 Worker 存储，团队成员可见。",
                    file.bytes.len()
                ),
                args,
                cancel,
            )
            .await?;
            let record = ctx
                .adapter
                .saveAttachment(&wsId, argStr(args, "spaceId"), ownerType, ownerId, &fileName, &mime, &file.bytes, cancel)
                .await?;
            Ok(serde_json::to_value(record)?)
        }
        "workspaceCfPreflight" => {
            if !ctx.allowLocalOwnerActions || mode == WorkspaceToolCatalogMode::RemoteMcp {
                return Err(WorkError::forbidden("Cloudflare 部署预检仅允许本机主人会话执行"));
            }
            let bridge = ctx
                .cfCardBridge
                .as_ref()
                .ok_or_else(|| WorkError::unavailable("当前环境未挂载 Cloudflare 安全交互卡桥接器"))?;
            let res = bridge.runPreflightCard(&ctx.deployer, argStr(args, "accountId"), cancel).await?;
            Ok(serde_json::to_value(res)?)
        }
        "workspaceCfDeploy" => {
            if !ctx.allowLocalOwnerActions || mode == WorkspaceToolCatalogMode::RemoteMcp {
                return Err(WorkError::forbidden("Cloudflare Worker 部署仅允许本机主人会话执行"));
            }
            let sessionId = reqArg(args, "sessionId")?;
            let params = CfDeployParams {
                workspaceName: argStr(args, "workspaceName").unwrap_or_default().to_owned(),
                workerName: argStr(args, "workerName").unwrap_or_default().to_owned(),
                enableR2: args.get("enableR2").and_then(Value::as_bool).unwrap_or(false),
                ownerDisplayName: argStr(args, "ownerDisplayName").map(str::to_owned),
                d1DatabaseName: argStr(args, "d1DatabaseName").map(str::to_owned),
                r2BucketName: argStr(args, "r2BucketName").map(str::to_owned),
            };
            let res = if let Some(bridge) = &ctx.cfCardBridge {
                bridge.confirmAndDeploy(&ctx.deployer, &ctx.adapter, sessionId, params, cancel).await?
            } else {
                ctx.deployer.deploy(&ctx.adapter, sessionId, params, cancel).await?
            };
            Ok(serde_json::to_value(res)?)
        }
        "openInWorkspace" => {
            if !ctx.allowOwnerNavigation || !ctx.workModuleEnabled || mode == WorkspaceToolCatalogMode::RemoteMcp {
                return Err(WorkError::forbidden("openInWorkspace 仅在 Work 模块启用且本机/同账号主人会话下可用"));
            }
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = argStr(args, "docId");
            let section = argStr(args, "section");
            let opener = ctx
                .openWorkspaceHandler
                .as_ref()
                .ok_or_else(|| WorkError::unavailable("当前界面未注册协作空间页面跳转处理器"))?;
            opener.openWorkspace(&wsId, docId, section, cancel).await?;
            Ok(json!({ "opened": true, "workspaceId": wsId, "docId": docId, "section": section }))
        }
        _ => Err(WorkError::notFound(format!("未知协作空间工具：{name}"))),
    }
}

/// 调研表单新建 / 编辑：新建默认未开放草稿；开启收集或改动已开放调研时强制主人授权卡，单纯关闭收集不弹卡。
async fn executeSurveyUpsert(
    ctx: &WorkspaceToolContext,
    name: &str,
    args: &Value,
    cancel: &CancellationToken,
) -> WorkResult<Value> {
    let wsId = resolveWorkspaceId(ctx, args)?;
    let surveyId = argStr(args, "surveyId");
    if let Some(fields) = args.get("fields") {
        validateSurveyFields(fields)?;
    }
    let wantsOpen = args.get("isOpen").and_then(Value::as_bool);
    let existing = match surveyId {
        Some(id) => Some(ctx.adapter.getSurvey(&wsId, id, cancel).await?),
        None => None,
    };
    if existing.is_some() && args.get("expectedRevision").is_none() {
        return Err(WorkError::bad("编辑已有调研须传 expectedRevision"));
    }
    let onlyClosing = wantsOpen == Some(false)
        && args
            .as_object()
            .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "workspaceId" | "surveyId" | "expectedRevision" | "isOpen")));
    let liveEdit = existing.as_ref().is_some_and(|s| s.isOpen) && !onlyClosing;
    if wantsOpen == Some(true) || liveEdit {
        let place = workspaceLabel(ctx, &wsId, cancel).await;
        let title = argStr(args, "title")
            .map(str::to_owned)
            .or_else(|| existing.as_ref().map(|s| s.title.clone()))
            .unwrap_or_default();
        let reason = if wantsOpen == Some(true) && !existing.as_ref().is_some_and(|s| s.isOpen) {
            "开启后公网任何人都能通过公开链接提交样本。"
        } else {
            "该调研正在公开收集，改动会立即影响公网受访者看到的表单。"
        };
        ctx.requireOwner(name, "公开调研表单", format!("空间：{place}\n调研：「{title}」\n{reason}"), args, cancel).await?;
    }
    let input = UpsertSurveyInput {
        id: surveyId.map(str::to_owned),
        expectedRevision: args.get("expectedRevision").and_then(Value::as_i64),
        spaceId: argStr(args, "spaceId").map(str::to_owned),
        title: argStr(args, "title").map(str::to_owned),
        introMd: args.get("introMd").and_then(Value::as_str).map(str::to_owned),
        introJson: None,
        fields: args.get("fields").cloned(),
        publicSlug: nullableStr(args, "publicSlug"),
        // 新建默认未开放草稿。
        isOpen: wantsOpen.or(if existing.is_none() { Some(false) } else { None }),
        startsAt: nullableI64(args, "startsAt"),
        endsAt: nullableI64(args, "endsAt"),
        limitPerIp: args.get("limitPerIp").and_then(Value::as_i64),
        privacyNotice: args.get("privacyNotice").and_then(Value::as_str).map(str::to_owned),
        allowAttachment: args.get("allowAttachment").and_then(Value::as_bool),
        maxFileBytes: args.get("maxFileBytes").and_then(Value::as_i64),
        turnstileSiteKey: None,
        linkedReportDocId: nullableStr(args, "linkedReportDocId"),
    };
    let survey = ctx.adapter.upsertSurvey(&wsId, input, cancel).await?;
    Ok(stripKeys(serde_json::to_value(survey)?, &["introJson", "turnstileSiteKey"]))
}

fn parseOptionalEpochMs(val: Option<&Value>) -> WorkResult<Option<Option<i64>>> {
    let Some(v) = val else {
        return Ok(None);
    };
    match v {
        Value::Null => Ok(Some(None)),
        Value::Number(n) => Ok(Some(n.as_i64())),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Some(None));
            }
            if let Ok(ms) = trimmed.parse::<i64>() {
                return Ok(Some(Some(ms)));
            }
            let dt = DateTime::parse_from_rfc3339(trimmed)
                .map_err(|_| WorkError::bad("dueAt 时间格式无效，请使用 Unix 毫秒或 RFC3339 字符串"))?;
            Ok(Some(Some(dt.timestamp_millis())))
        }
        _ => Err(WorkError::bad("dueAt 参数类型无效")),
    }
}

fn optUsize(args: &Value, key: &str) -> WorkResult<Option<usize>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| WorkError::bad(format!("{key} 须为非负整数"))),
    }
}

struct AttachmentTextPage {
    text: String,
    returnedLines: usize,
    totalLines: usize,
    truncated: bool,
    nextOffset: Option<usize>,
}

fn pageAttachmentText(
    content: &str,
    offset: usize,
    limit: usize,
    maxBytes: usize,
) -> WorkResult<AttachmentTextPage> {
    let lines: Vec<&str> = content.split('\n').collect();
    let totalLines = lines.len();
    let start = offset.saturating_sub(1);
    if start >= totalLines {
        return Err(WorkError::bad(format!(
            "offset ({offset}) 超出附件总行数（{totalLines}）"
        )));
    }
    let end = start.saturating_add(limit).min(totalLines);
    let mut out = String::new();
    let mut count = 0usize;
    let mut clippedLine = false;
    for &line in &lines[start..end] {
        let sep = usize::from(count > 0);
        if out.len() + sep + line.len() > maxBytes {
            if count == 0 {
                let mut cut = maxBytes.min(line.len());
                while cut > 0 && !line.is_char_boundary(cut) {
                    cut -= 1;
                }
                out.push_str(&line[..cut]);
                count = 1;
                clippedLine = true;
            }
            break;
        }
        if count > 0 {
            out.push('\n');
        }
        out.push_str(line);
        count += 1;
    }
    let nextIdx = start.saturating_add(count);
    let truncated = nextIdx < totalLines || clippedLine;
    let nextOffset = (nextIdx < totalLines).then_some(nextIdx + 1);
    Ok(AttachmentTextPage {
        text: out,
        returnedLines: count,
        totalLines,
        truncated,
        nextOffset,
    })
}

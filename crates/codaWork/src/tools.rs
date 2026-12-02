use crate::{
    adapter::WorkspaceAdapter,
    cfDeployer::{CfDeployParams, CfDeployResult, CfDeployer, CfPreflightResult},
    error::{WorkError, WorkResult},
    localStore::{CreateDocInput, CreateTodoInput, KbProposeInput, UpdateTodoInput},
    types::SurveySummary,
};
use async_trait::async_trait;
use coda_contracts::ToolDescriptor;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const workspaceToolTimeout: Duration = Duration::from_secs(120);

pub fn opsKbSkillMarkdown() -> &'static str {
    include_str!("opsKbSkill.md")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkspaceToolCatalogMode {
    BotGroup,
    WorkUi,
    LocalMcp,
    RemoteMcp,
}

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

#[derive(Clone)]
pub struct WorkspaceToolContext {
    pub adapter: Arc<WorkspaceAdapter>,
    pub deployer: Arc<CfDeployer>,
    pub defaultWorkspaceId: Option<String>,
    pub allowLocalOwnerActions: bool,
    pub workModuleEnabled: bool,
    pub openWorkspaceHandler: Option<Arc<dyn WorkspacePageOpener>>,
    pub cfCardBridge: Option<Arc<dyn CfDeployCardBridge>>,
}

fn buildDescriptor(name: &str, description: &str, parameters: Value) -> ToolDescriptor {
    serde_json::from_value(json!({
        "name": name,
        "description": description,
        "parameters": parameters,
    }))
    .expect("static workspace tool descriptor must be valid")
}

fn workspaceListDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceList",
        "List configured local and remote Coda for Work collaboration workspaces (metadata only, never exposes credentials).",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
    )
}

fn workspaceSearchDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceSearch",
        "Full-text FTS5 search across documents, ops runbooks, and reports in a workspace.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "query": { "type": "string", "minLength": 1, "maxLength": 500 },
                "spaceId": { "type": "string", "maxLength": 128 },
                "docType": { "type": "string", "enum": ["doc", "runbook", "report"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 15 }
            },
            "required": ["query"],
            "additionalProperties": false
        }),
    )
}

fn workspaceDocReadDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceDocRead",
        "Read the full Markdown content, revision, and metadata of a workspace document or ops runbook by docId.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "docId": { "type": "string", "minLength": 1, "maxLength": 128 }
            },
            "required": ["docId"],
            "additionalProperties": false
        }),
    )
}

fn workspaceKbSearchDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceKbSearch",
        "Search published ops knowledge base runbooks by service, environment, tags, and keywords.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "query": { "type": "string", "maxLength": 500 },
                "service": { "type": "string", "maxLength": 128 },
                "environment": { "type": "string", "maxLength": 64 },
                "tag": { "type": "string", "maxLength": 64 },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 15 }
            },
            "additionalProperties": false
        }),
    )
}

fn workspaceKbProposeDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceKbPropose",
        "Submit a new ops runbook or revision proposal to the mandatory review inbox (runs Secret Scanner; never publishes directly).",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "spaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "targetDocId": { "type": "string", "maxLength": 128 },
                "baseRevision": { "type": "integer", "minimum": 1 },
                "proposedTitle": { "type": "string", "minLength": 1, "maxLength": 240 },
                "proposedMd": { "type": "string", "minLength": 1, "maxLength": 200000 },
                "meta": { "type": "object" },
                "sourceKind": { "type": "string", "enum": ["codaBot", "localMcp", "remoteMcp", "manual"], "default": "codaBot" },
                "sourceDetail": { "type": "string", "maxLength": 500 }
            },
            "required": ["spaceId", "proposedTitle", "proposedMd"],
            "additionalProperties": false
        }),
    )
}

fn workspaceTodoListDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceTodoList",
        "List workspace TODO sticky notes filtered by space, status, assignee, or tag.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "spaceId": { "type": "string", "maxLength": 128 },
                "status": { "type": "string", "enum": ["todo", "doing", "done", "archived"] },
                "assigneeId": { "type": "string", "maxLength": 128 },
                "tag": { "type": "string", "maxLength": 64 }
            },
            "additionalProperties": false
        }),
    )
}

fn workspaceTodoUpsertDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceTodoUpsert",
        "Create a new TODO sticky note or update an existing one with expectedRevision optimistic CAS (returns 409 on conflict).",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "todoId": { "type": "string", "maxLength": 128 },
                "expectedRevision": { "type": "integer", "minimum": 1 },
                "spaceId": { "type": "string", "maxLength": 128 },
                "title": { "type": "string", "minLength": 1, "maxLength": 240 },
                "bodyMd": { "type": "string", "maxLength": 40000 },
                "status": { "type": "string", "enum": ["todo", "doing", "done", "archived"] },
                "priority": { "type": "string", "enum": ["low", "medium", "high", "urgent"] },
                "assigneeId": { "type": ["string", "null"], "maxLength": 128 },
                "tags": { "type": "array", "items": { "type": "string", "maxLength": 64 }, "maxItems": 20 },
                "dueAt": { "type": ["string", "null"], "maxLength": 64 },
                "linkedDocId": { "type": ["string", "null"], "maxLength": 128 },
                "sortOrder": { "type": "integer" }
            },
            "additionalProperties": false
        }),
    )
}

fn workspaceSurveySummaryDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceSurveySummary",
        "Retrieve survey schema, aggregate response statistics, and anonymized sample answers (raw submitter IP is strictly stripped).",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "surveyId": { "type": "string", "minLength": 1, "maxLength": 128 }
            },
            "required": ["surveyId"],
            "additionalProperties": false
        }),
    )
}

fn workspaceDocDraftDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceDocDraft",
        "Create a new document or survey analysis report draft inside a workspace space.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "spaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "parentId": { "type": "string", "maxLength": 128 },
                "docType": { "type": "string", "enum": ["doc", "report"], "default": "doc" },
                "title": { "type": "string", "minLength": 1, "maxLength": 240 },
                "contentMd": { "type": "string", "maxLength": 400000 },
                "meta": { "type": "object" }
            },
            "required": ["spaceId", "title", "contentMd"],
            "additionalProperties": false
        }),
    )
}

fn workspaceCfPreflightDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceCfPreflight",
        "Invoke the local native secure card (cfDeployCard) to accept a Cloudflare API Token in Rust memory only and return sanitized account, workers.dev subdomain, D1, and R2 preflight diagnostics.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "accountId": { "type": "string", "maxLength": 128 }
            },
            "additionalProperties": false
        }),
    )
}

fn workspaceCfDeployDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "workspaceCfDeploy",
        "Deploy the bundled Cloudflare Worker (apps/workspace), provision D1 and optional private R2, run /api/bootstrap, seal the Owner token in the OS keychain, and wipe the CF API Token from memory.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "sessionId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "workspaceName": { "type": "string", "minLength": 1, "maxLength": 120 },
                "workerName": { "type": "string", "minLength": 3, "maxLength": 54, "pattern": "^[a-z0-9][a-z0-9-]{1,52}[a-z0-9]$" },
                "enableR2": { "type": "boolean", "default": false },
                "ownerDisplayName": { "type": "string", "maxLength": 80 },
                "d1DatabaseName": { "type": "string", "maxLength": 80 },
                "r2BucketName": { "type": "string", "maxLength": 80 }
            },
            "required": ["sessionId", "workspaceName", "workerName"],
            "additionalProperties": false
        }),
    )
}

fn openInWorkspaceDescriptor() -> ToolDescriptor {
    buildDescriptor(
        "openInWorkspace",
        "Render the workspace jump card and navigate the desktop Work view to /workspace/:id.",
        json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "workspaceId": { "type": "string", "minLength": 1, "maxLength": 128 },
                "docId": { "type": "string", "maxLength": 128 },
                "section": { "type": "string", "enum": ["todos", "docs", "opsKb", "surveys", "settings"] }
            },
            "required": ["workspaceId"],
            "additionalProperties": false
        }),
    )
}

pub fn workspaceToolDescriptors() -> Vec<ToolDescriptor> {
    workspaceToolDescriptorsForMode(WorkspaceToolCatalogMode::BotGroup)
}

pub fn workspaceToolDescriptorsForMode(mode: WorkspaceToolCatalogMode) -> Vec<ToolDescriptor> {
    let mut list = vec![
        workspaceSearchDescriptor(),
        workspaceDocReadDescriptor(),
        workspaceKbSearchDescriptor(),
        workspaceKbProposeDescriptor(),
        workspaceTodoListDescriptor(),
        workspaceTodoUpsertDescriptor(),
        workspaceSurveySummaryDescriptor(),
        workspaceDocDraftDescriptor(),
    ];
    if mode != WorkspaceToolCatalogMode::RemoteMcp {
        list.insert(0, workspaceListDescriptor());
        list.push(workspaceCfPreflightDescriptor());
        list.push(workspaceCfDeployDescriptor());
        list.push(openInWorkspaceDescriptor());
    }
    list
}

pub fn workspaceBotToolGroupEntry() -> Value {
    json!({
        "name": "workspace",
        "label": "协作空间（Workspace）",
        "description": "检索协作空间文档与运维知识库、提交脱敏待审 Runbook 提案、管理 TODO 便签、分析调研汇总并安全引导部署自定义 Cloudflare Worker。",
        "tools": [
            "workspaceList",
            "workspaceSearch",
            "workspaceDocRead",
            "workspaceKbSearch",
            "workspaceKbPropose",
            "workspaceTodoList",
            "workspaceTodoUpsert",
            "workspaceSurveySummary",
            "workspaceDocDraft",
            "workspaceCfPreflight",
            "workspaceCfDeploy",
            "openInWorkspace"
        ],
        "guidelines": [
            "提交运维知识库提案（workspaceKbPropose）前，必须先调用 workspaceKbSearch 检索已有词条避免重复新建。",
            "严禁要求用户在聊天窗口中直接粘贴 Cloudflare API Token、ADMIN_SECRET 或成员令牌；部署预检必须通过 workspaceCfPreflight 唤起安全交互卡提交。",
            "所有 workspaceKbPropose 内容一律进入审稿箱（pending），不可直接发布到正式知识库。"
        ]
    })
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
    args.get("workspaceId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| ctx.defaultWorkspaceId.clone())
        .ok_or_else(|| WorkError::bad("缺少 workspaceId 参数，请先调用 workspaceList 选择协作空间"))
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

    let fut = executeInner(ctx, mode, name, args, cancel);
    match timeout(workspaceToolTimeout, fut).await {
        Ok(res) => res,
        Err(_) => Err(WorkError::timeout(format!("协作空间工具执行超时：{name}"))),
    }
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
            let items = ctx.adapter.listWorkspaces(cancel).await?;
            Ok(json!({ "workspaces": items }))
        }
        "workspaceSearch" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let query = args["query"]
                .as_str()
                .ok_or_else(|| WorkError::bad("缺少 query 参数"))?;
            let spaceId = args.get("spaceId").and_then(Value::as_str);
            let docType = args.get("docType").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15) as usize;
            let hits = ctx
                .adapter
                .search(&wsId, query, spaceId, docType, limit, cancel)
                .await?;
            Ok(json!({ "hits": hits }))
        }
        "workspaceDocRead" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = args["docId"]
                .as_str()
                .ok_or_else(|| WorkError::bad("缺少 docId 参数"))?;
            let doc = ctx.adapter.getDoc(&wsId, docId, cancel).await?;
            Ok(serde_json::to_value(doc)?)
        }
        "workspaceKbSearch" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let query = args.get("query").and_then(Value::as_str);
            let service = args.get("service").and_then(Value::as_str);
            let environment = args.get("environment").and_then(Value::as_str);
            let tag = args.get("tag").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15) as usize;
            let items = ctx
                .adapter
                .kbSearch(&wsId, query, service, environment, tag, limit, cancel)
                .await?;
            Ok(json!({ "items": items }))
        }
        "workspaceKbPropose" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let sourceKind = args
                .get("sourceKind")
                .and_then(Value::as_str)
                .unwrap_or(match mode {
                    WorkspaceToolCatalogMode::LocalMcp => "localMcp",
                    WorkspaceToolCatalogMode::RemoteMcp => "remoteMcp",
                    _ => "codaBot",
                })
                .to_owned();
            let input = KbProposeInput {
                spaceId: args["spaceId"].as_str().unwrap_or("").to_owned(),
                targetDocId: args
                    .get("targetDocId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                baseRevision: args.get("baseRevision").and_then(Value::as_i64),
                proposedTitle: args["proposedTitle"].as_str().unwrap_or("").to_owned(),
                proposedMd: args["proposedMd"].as_str().unwrap_or("").to_owned(),
                meta: args.get("meta").cloned(),
                sourceKind,
                sourceDetail: args
                    .get("sourceDetail")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                submittedBy: None,
            };
            let prop = ctx.adapter.kbPropose(&wsId, input, cancel).await?;
            Ok(serde_json::to_value(prop)?)
        }
        "workspaceTodoList" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let items = ctx
                .adapter
                .listTodos(
                    &wsId,
                    args.get("spaceId").and_then(Value::as_str),
                    args.get("status").and_then(Value::as_str),
                    args.get("assigneeId").and_then(Value::as_str),
                    args.get("tag").and_then(Value::as_str),
                    cancel,
                )
                .await?;
            Ok(json!({ "todos": items }))
        }
        "workspaceTodoUpsert" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            if let Some(todoId) = args
                .get("todoId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let expectedRevision = args
                    .get("expectedRevision")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| WorkError::bad("更新现有 TODO 时必须传入 expectedRevision"))?;
                let input = UpdateTodoInput {
                    expectedRevision,
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    bodyMd: args
                        .get("bodyMd")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    status: args
                        .get("status")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    priority: args
                        .get("priority")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    assigneeId: args
                        .get("assigneeId")
                        .map(|v| v.as_str().map(str::to_owned)),
                    tags: args.get("tags").and_then(Value::as_array).map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    }),
                    dueAt: args.get("dueAt").map(|v| v.as_str().map(str::to_owned)),
                    linkedDocId: args
                        .get("linkedDocId")
                        .map(|v| v.as_str().map(str::to_owned)),
                    sortOrder: args.get("sortOrder").and_then(Value::as_i64),
                };
                let todo = ctx.adapter.updateTodo(&wsId, todoId, input, cancel).await?;
                Ok(serde_json::to_value(todo)?)
            } else {
                let spaceId = args
                    .get("spaceId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| WorkError::bad("新建 TODO 时必须传入 spaceId"))?
                    .to_owned();
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| WorkError::bad("新建 TODO 时必须传入 title"))?
                    .to_owned();
                let input = CreateTodoInput {
                    spaceId,
                    title,
                    bodyMd: args
                        .get("bodyMd")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    status: args
                        .get("status")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    priority: args
                        .get("priority")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    assigneeId: args
                        .get("assigneeId")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    tags: args.get("tags").and_then(Value::as_array).map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    }),
                    dueAt: args.get("dueAt").and_then(Value::as_str).map(str::to_owned),
                    linkedDocId: args
                        .get("linkedDocId")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    sortOrder: args.get("sortOrder").and_then(Value::as_i64),
                };
                let todo = ctx.adapter.createTodo(&wsId, input, cancel).await?;
                Ok(serde_json::to_value(todo)?)
            }
        }
        "workspaceSurveySummary" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let surveyId = args["surveyId"]
                .as_str()
                .ok_or_else(|| WorkError::bad("缺少 surveyId 参数"))?;
            let summary: SurveySummary = ctx
                .adapter
                .getSurveySummary(&wsId, surveyId, cancel)
                .await?;
            // SurveySummary 结构本身不含 submitterIp / submitterIpHash，保证原始 IP 永不进入模型上下文。
            Ok(serde_json::to_value(summary)?)
        }
        "workspaceDocDraft" => {
            let wsId = resolveWorkspaceId(ctx, args)?;
            let input = CreateDocInput {
                spaceId: args["spaceId"].as_str().unwrap_or("").to_owned(),
                parentId: args
                    .get("parentId")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                docType: args
                    .get("docType")
                    .and_then(Value::as_str)
                    .unwrap_or("doc")
                    .to_owned(),
                title: args["title"].as_str().unwrap_or("").to_owned(),
                contentMd: args["contentMd"].as_str().unwrap_or("").to_owned(),
                contentJson: None,
                meta: args.get("meta").cloned(),
                authorId: None,
            };
            let doc = ctx.adapter.createDoc(&wsId, input, cancel).await?;
            Ok(serde_json::to_value(doc)?)
        }
        "workspaceCfPreflight" => {
            if !ctx.allowLocalOwnerActions || mode == WorkspaceToolCatalogMode::RemoteMcp {
                return Err(WorkError::forbidden(
                    "Cloudflare 部署预检仅允许本机主人会话执行",
                ));
            }
            let bridge = ctx.cfCardBridge.as_ref().ok_or_else(|| {
                WorkError::unavailable("当前环境未挂载 Cloudflare 安全交互卡桥接器")
            })?;
            let accountId = args.get("accountId").and_then(Value::as_str);
            let res = bridge
                .runPreflightCard(&ctx.deployer, accountId, cancel)
                .await?;
            Ok(serde_json::to_value(res)?)
        }
        "workspaceCfDeploy" => {
            if !ctx.allowLocalOwnerActions || mode == WorkspaceToolCatalogMode::RemoteMcp {
                return Err(WorkError::forbidden(
                    "Cloudflare Worker 部署仅允许本机主人会话执行",
                ));
            }
            let sessionId = args["sessionId"]
                .as_str()
                .ok_or_else(|| WorkError::bad("缺少 sessionId"))?;
            let params = CfDeployParams {
                workspaceName: args["workspaceName"].as_str().unwrap_or("").to_owned(),
                workerName: args["workerName"].as_str().unwrap_or("").to_owned(),
                enableR2: args
                    .get("enableR2")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                ownerDisplayName: args
                    .get("ownerDisplayName")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                d1DatabaseName: args
                    .get("d1DatabaseName")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                r2BucketName: args
                    .get("r2BucketName")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            };
            let res = if let Some(bridge) = &ctx.cfCardBridge {
                bridge
                    .confirmAndDeploy(&ctx.deployer, &ctx.adapter, sessionId, params, cancel)
                    .await?
            } else {
                ctx.deployer
                    .deploy(&ctx.adapter, sessionId, params, cancel)
                    .await?
            };
            Ok(serde_json::to_value(res)?)
        }
        "openInWorkspace" => {
            if !ctx.allowLocalOwnerActions
                || !ctx.workModuleEnabled
                || mode == WorkspaceToolCatalogMode::RemoteMcp
            {
                return Err(WorkError::forbidden(
                    "openInWorkspace 仅在 Work 模块启用且本机/同账号主人会话下可用",
                ));
            }
            let wsId = resolveWorkspaceId(ctx, args)?;
            let docId = args.get("docId").and_then(Value::as_str);
            let section = args.get("section").and_then(Value::as_str);
            let opener = ctx.openWorkspaceHandler.as_ref().ok_or_else(|| {
                WorkError::unavailable("当前界面未注册协作空间页面跳转处理器")
            })?;
            opener.openWorkspace(&wsId, docId, section, cancel).await?;
            Ok(json!({
                "opened": true,
                "workspaceId": wsId,
                "docId": docId,
                "section": section,
            }))
        }
        _ => Err(WorkError::notFound(format!("未知协作空间工具：{name}"))),
    }
}

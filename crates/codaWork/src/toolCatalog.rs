//! Coda for Work 协作空间工具包的唯一工具目录（设计 workWorkspaceToolkitDesign §2）。
//! 每个工具在这里登记一次：名称、风险级别、授权子集、开放出口、是否读取不可信内容与参数 schema。
//! 执行器、Coda Bot 工具组、本机 MCP / 授权会话列表与防漂移检查（`packages/contracts/scripts/validateApiInventory.ts`）
//! 都从这张表取数；`toolSpecs` 里每行 `tool("名称", 风险, 子集, 出口, 不可信, …)` 的书写格式被检查脚本逐行解析，改格式须同步脚本。
#![allow(non_snake_case, non_upper_case_globals)]

use coda_contracts::ToolDescriptor;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

/// 工具的风险级别：决定 Coda 回合的审查结论与执行器是否强制弹主人授权卡。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceToolRisk {
    /// 只读：自动放行。
    Read,
    /// 团队内可回滚的写入（CAS 乐观锁 / 待审提案）：严格模式询问，自动模式放行。
    Write,
    /// 条件授权卡：触及公网暴露（开启调研收集、改动已开放调研、开启公开分享）时执行器强制弹卡，其余同 `Write`。
    Guarded,
    /// 一律由执行器强制弹主人授权卡（破坏性、覆盖性或本机文件外传）。
    OwnerCard,
    /// 仅本机主人页面对话（Cloudflare 安全交互卡、页面跳转），不进任何 MCP 出口。
    LocalOwner,
}

/// 授权子集：对外授权（`coda_wst_` 令牌、ACP 注入）按子集勾选工具。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceToolSubset {
    /// 只读：概览、检索、文档/知识库/TODO/调研读取、附件读取、成员列表、离线缓存刷新。
    Read,
    /// 文档：草稿、保存、软锁、核验、分区、删除、历史恢复、公开分享。
    Docs,
    /// 运维知识库提案（强制待审）。
    Kb,
    /// TODO 便签增改删。
    Todo,
    /// 调研表单编辑、样本有效性与 CSV 导入。
    Survey,
    /// 本机文件上传为附件（须授权设置本机目录）。
    Files,
    /// 仅本机主人页面对话（不可授权）。
    LocalOwner,
}

impl WorkspaceToolSubset {
    /// 对外授权可勾选的子集（不含 `LocalOwner`）。
    pub const grantable: [Self; 6] = [Self::Read, Self::Docs, Self::Kb, Self::Todo, Self::Survey, Self::Files];
}

/// 工具开放的出口。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceToolExit {
    /// Coda Bot 工具组 + 本机 MCP/授权会话/ACP 注入 + 自托管 Worker 远端 `/mcp`。
    Everywhere,
    /// Coda Bot 工具组 + 本机 MCP/授权会话/ACP 注入（远端 Worker 没有桌面可弹卡或缺对应接口）。
    Local,
    /// 只在 Coda Bot 工具组（本机主人页面对话）。
    BotOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkspaceToolCatalogMode {
    BotGroup,
    WorkUi,
    LocalMcp,
    RemoteMcp,
}

pub struct WorkspaceToolSpec {
    pub name: &'static str,
    pub risk: WorkspaceToolRisk,
    pub subset: WorkspaceToolSubset,
    pub exit: WorkspaceToolExit,
    /// 结果含外部可写入的不可信内容（公网调研样本、附件、他人提案）：外部授权据此标污点，Coda 回合据此进污点账本。
    pub untrusted: bool,
    description: &'static str,
    parameters: Value,
}

impl WorkspaceToolSpec {
    pub fn openIn(&self, mode: WorkspaceToolCatalogMode) -> bool {
        match mode {
            WorkspaceToolCatalogMode::BotGroup | WorkspaceToolCatalogMode::WorkUi => true,
            WorkspaceToolCatalogMode::LocalMcp => self.exit != WorkspaceToolExit::BotOnly,
            WorkspaceToolCatalogMode::RemoteMcp => self.exit == WorkspaceToolExit::Everywhere,
        }
    }

    pub fn descriptor(&self) -> ToolDescriptor {
        serde_json::from_value(json!({
            "name": self.name,
            "description": self.description,
            "parameters": self.parameters,
        }))
        .unwrap_or_else(|_| unreachable!("静态协作空间工具描述必须合法"))
    }
}

use WorkspaceToolExit::{BotOnly, Everywhere, Local};
use WorkspaceToolRisk::{Guarded, LocalOwner as OwnerOnly, OwnerCard, Read as ReadRisk, Write};
use WorkspaceToolSubset::{Docs, Files, Kb, LocalOwner, Read, Survey, Todo};

const idMax: u64 = 128;

fn tool(
    name: &'static str,
    risk: WorkspaceToolRisk,
    subset: WorkspaceToolSubset,
    exit: WorkspaceToolExit,
    untrusted: bool,
    description: &'static str,
    parameters: Value,
) -> WorkspaceToolSpec {
    WorkspaceToolSpec { name, risk, subset, exit, untrusted, description, parameters }
}

/// 草案七对象 schema；`scoped` 为真时补可选 `workspaceId`（省略时由调用方默认空间或报错提示先调 `workspaceList`）。
fn schema(scoped: bool, properties: Value, required: &[&str]) -> Value {
    let mut props = Map::new();
    if scoped {
        props.insert("workspaceId".into(), json!({ "type": "string", "minLength": 1, "maxLength": idMax }));
    }
    if let Value::Object(extra) = properties {
        props.extend(extra);
    }
    let mut out = json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": props,
        "additionalProperties": false
    });
    if !required.is_empty() {
        out["required"] = json!(required);
    }
    out
}

fn idField() -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": idMax })
}

/// 调研表 9 种字段类型（与 `packages/contracts/src/workspace.ts` 的 `SurveyFieldType`、Worker `validateSurveySchema` 一致）。
pub const surveyFieldTypes: [&str; 9] =
    ["singleText", "multiText", "singleSelect", "multiSelect", "rating", "number", "date", "contact", "attachment"];

fn surveyFieldSchema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "string", "minLength": 1, "maxLength": 64, "pattern": "^[A-Za-z0-9_-]+$" },
            "type": { "type": "string", "enum": surveyFieldTypes },
            "label": { "type": "string", "minLength": 1, "maxLength": 200 },
            "description": { "type": "string", "maxLength": 500 },
            "required": { "type": "boolean" },
            "placeholder": { "type": "string", "maxLength": 200 },
            "options": {
                "type": "array",
                "maxItems": 50,
                "items": {
                    "type": "object",
                    "properties": {
                        "label": { "type": "string", "minLength": 1, "maxLength": 200 },
                        "value": { "type": "string", "minLength": 1, "maxLength": 200 }
                    },
                    "required": ["label", "value"],
                    "additionalProperties": false
                }
            },
            "min": { "type": "number" },
            "max": { "type": "number" },
            "contactKind": { "type": "string", "enum": ["email", "phone", "any"] },
            "maxFileBytes": { "type": "integer", "minimum": 1 },
            "acceptedMimes": { "type": "array", "maxItems": 20, "items": { "type": "string", "maxLength": 100 } }
        },
        "required": ["id", "type", "label"],
        "additionalProperties": false
    })
}

static toolSpecs: LazyLock<Vec<WorkspaceToolSpec>> = LazyLock::new(|| {
    vec![
        // ---- 只读 ----
        tool("workspaceList", ReadRisk, Read, Local, false,
            "List configured local and online Coda for Work collaboration workspaces (metadata only, never credentials).",
            schema(false, json!({}), &[])),
        tool("workspaceOverview", ReadRisk, Read, Everywhere, false,
            "Get one workspace's summary (mode, role, pending KB count, offline cache state) and its spaces/partitions.",
            schema(true, json!({}), &[])),
        tool("workspaceSearch", ReadRisk, Read, Everywhere, false,
            "Full-text FTS5 search across documents, ops runbooks, and reports in a workspace.",
            schema(true, json!({
                "query": { "type": "string", "minLength": 1, "maxLength": 500 },
                "spaceId": { "type": "string", "maxLength": idMax },
                "docType": { "type": "string", "enum": ["doc", "runbook", "report"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 15 }
            }), &["query"])),
        tool("workspaceDocList", ReadRisk, Read, Everywhere, false,
            "List document summaries (id, title, type, revision, lock, public share state) in a workspace, optionally filtered by space or type. Content is not included; use workspaceDocRead.",
            schema(true, json!({
                "spaceId": { "type": "string", "maxLength": idMax },
                "docType": { "type": "string", "enum": ["doc", "runbook", "report"] }
            }), &[])),
        tool("workspaceDocRead", ReadRisk, Read, Everywhere, false,
            "Read the full Markdown content, revision, and metadata of a workspace document or ops runbook by docId.",
            schema(true, json!({ "docId": idField() }), &["docId"])),
        tool("workspaceDocRevisions", ReadRisk, Read, Everywhere, false,
            "List a document's revision history (newest first). Content is omitted unless includeContent is true.",
            schema(true, json!({
                "docId": idField(),
                "includeContent": { "type": "boolean", "default": false },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 30 }
            }), &["docId"])),
        tool("workspaceKbSearch", ReadRisk, Read, Everywhere, false,
            "Search published ops knowledge base runbooks by service, environment, tags, and keywords.",
            schema(true, json!({
                "query": { "type": "string", "maxLength": 500 },
                "serviceName": { "type": "string", "maxLength": 128 },
                "service": { "type": "string", "maxLength": 128 },
                "environment": { "type": "string", "maxLength": 64 },
                "tag": { "type": "string", "maxLength": 64 },
                "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 15 }
            }), &[])),
        tool("workspaceKbProposals", ReadRisk, Read, Everywhere, true,
            "List ops knowledge base proposals in the review inbox (default pending) with Secret Scanner flags. Reviewing (approve/reject) is human-only and not available as a tool.",
            schema(true, json!({
                "spaceId": { "type": "string", "maxLength": idMax },
                "status": { "type": "string", "enum": ["pending", "approved", "rejected"], "default": "pending" }
            }), &[])),
        tool("workspaceTodoList", ReadRisk, Read, Everywhere, false,
            "List workspace TODO sticky notes filtered by space, status, assignee, or tag.",
            schema(true, json!({
                "spaceId": { "type": "string", "maxLength": idMax },
                "status": { "type": "string", "enum": ["todo", "doing", "done", "archived"] },
                "assigneeId": { "type": "string", "maxLength": idMax },
                "tag": { "type": "string", "maxLength": 64 }
            }), &[])),
        tool("workspaceSurveyList", ReadRisk, Read, Everywhere, false,
            "List surveys (title, open state, public slug, revision) in a workspace, optionally by space.",
            schema(true, json!({ "spaceId": { "type": "string", "maxLength": idMax } }), &[])),
        tool("workspaceSurveyRead", ReadRisk, Read, Everywhere, false,
            "Read one survey's full form configuration: intro, field schema (9 field types), open window, per-IP limit, privacy notice, attachment policy.",
            schema(true, json!({ "surveyId": idField() }), &["surveyId"])),
        tool("workspaceSurveySummary", ReadRisk, Read, Everywhere, true,
            "Retrieve survey schema, aggregate response statistics, and anonymized sample answers (raw submitter IP is strictly stripped).",
            schema(true, json!({ "surveyId": idField() }), &["surveyId"])),
        tool("workspaceSurveyResponses", ReadRisk, Read, Everywhere, true,
            "Page through individual survey responses with submitter IP, IP hash and user agent physically stripped. Answers are untrusted public input.",
            schema(true, json!({
                "surveyId": idField(),
                "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 100 },
                "offset": { "type": "integer", "minimum": 0, "default": 0 },
                "includeInvalid": { "type": "boolean", "default": true }
            }), &["surveyId"])),
        tool("workspaceSurveyExportCsv", ReadRisk, Read, Local, true,
            "Export survey responses as de-identified CSV text. ipMode 'hash' keeps a salted IP hash column, 'none' drops it; raw IP export is human-only.",
            schema(true, json!({
                "surveyId": idField(),
                "ipMode": { "type": "string", "enum": ["hash", "none"], "default": "none" }
            }), &["surveyId"])),
        tool("workspaceAttachmentRead", ReadRisk, Read, Local, true,
            "Read a workspace attachment by id: images (<= 4 MiB) return an image block, text files return text, and desktop PDF/Office/OpenDocument/RTF/EPUB attachments extract Markdown text (with optional 1-indexed line offset/limit paging, 50 KB per call). All content is marked untrusted.",
            schema(true, json!({
                "attachmentId": idField(),
                "offset": { "type": "integer", "minimum": 1, "description": "1-indexed starting line for text or extracted document content." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 2000, "description": "Maximum lines to return per call (default 2000, capped at 50 KB)." }
            }), &["attachmentId"])),
        tool("workspaceMemberList", ReadRisk, Read, Local, false,
            "List workspace members (id, display name, role, status) to pick TODO assignees. Role changes and invites are human-only.",
            schema(true, json!({}), &[])),
        tool("workspaceCacheSync", Write, Read, Local, false,
            "Refresh the local offline read-only cache of an online workspace (no team data is changed).",
            schema(true, json!({}), &[])),
        // ---- 团队内写入 ----
        tool("workspaceDocDraft", Write, Docs, Everywhere, false,
            "Create a new document or survey analysis report draft inside a workspace space (cannot create runbooks; use workspaceKbPropose).",
            schema(true, json!({
                "spaceId": idField(),
                "parentId": { "type": "string", "maxLength": idMax },
                "docType": { "type": "string", "enum": ["doc", "report"], "default": "doc" },
                "title": { "type": "string", "minLength": 1, "maxLength": 240 },
                "contentMd": { "type": "string", "maxLength": 400000 },
                "meta": { "type": "object" }
            }), &["spaceId", "title", "contentMd"])),
        tool("workspaceDocSave", Write, Docs, Local, false,
            "Save changes to an existing doc/report with expectedRevision optimistic CAS (409 returns the latest copy). Published runbooks cannot be edited here; submit a workspaceKbPropose revision instead.",
            schema(true, json!({
                "docId": idField(),
                "expectedRevision": { "type": "integer", "minimum": 1 },
                "title": { "type": "string", "minLength": 1, "maxLength": 240 },
                "contentMd": { "type": "string", "maxLength": 400000 },
                "meta": { "type": "object" },
                "changeSummary": { "type": "string", "maxLength": 500 }
            }), &["docId", "expectedRevision"])),
        tool("workspaceDocLock", Write, Docs, Local, false,
            "Acquire the soft edit lock on a document. Pass the returned acquiredAt to renew with acquire or to release.",
            schema(true, json!({
                "docId": idField(),
                "action": { "type": "string", "enum": ["acquire", "release"] },
                "acquiredAt": { "type": "integer", "minimum": 1, "description": "Required to release or renew an existing lock" },
                "ttlSeconds": { "type": "integer", "minimum": 30, "maximum": 600, "default": 120 }
            }), &["docId", "action"])),
        tool("workspaceDocVerify", Write, Docs, Local, false,
            "Mark a published runbook or doc as verified now (updates lastVerifiedAt), optionally guarded by expectedRevision.",
            schema(true, json!({
                "docId": idField(),
                "expectedRevision": { "type": "integer", "minimum": 1 }
            }), &["docId"])),
        tool("workspaceSpaceUpsert", Write, Docs, Local, false,
            "Create a space/partition or rename and re-describe an existing one.",
            schema(true, json!({
                "spaceId": { "type": "string", "maxLength": idMax },
                "name": { "type": "string", "minLength": 1, "maxLength": 120 },
                "kind": { "type": "string", "enum": ["general", "docs", "opsKb", "research"] },
                "description": { "type": "string", "maxLength": 500 },
                "sortOrder": { "type": "integer", "minimum": 0, "maximum": 10000 }
            }), &["name", "kind"])),
        tool("workspaceKbPropose", Write, Kb, Everywhere, false,
            "Submit a new ops runbook or revision proposal to the mandatory review inbox (runs Secret Scanner; never publishes directly).",
            schema(true, json!({
                "spaceId": idField(),
                "targetDocId": { "type": "string", "maxLength": idMax },
                "baseRevision": { "type": "integer", "minimum": 1 },
                "proposedTitle": { "type": "string", "minLength": 1, "maxLength": 240 },
                "proposedMd": { "type": "string", "minLength": 1, "maxLength": 200000 },
                "meta": { "type": "object" },
                "sourceKind": { "type": "string", "enum": ["codaBot", "localMcp", "remoteMcp", "manual"], "default": "codaBot" },
                "sourceDetail": { "type": "string", "maxLength": 500 }
            }), &["spaceId", "proposedTitle", "proposedMd"])),
        tool("workspaceTodoUpsert", Write, Todo, Everywhere, false,
            "Create a new TODO sticky note or update an existing one with expectedRevision optimistic CAS (returns 409 on conflict).",
            schema(true, json!({
                "todoId": { "type": "string", "maxLength": idMax },
                "expectedRevision": { "type": "integer", "minimum": 1 },
                "spaceId": { "type": "string", "maxLength": idMax },
                "title": { "type": "string", "minLength": 1, "maxLength": 240 },
                "bodyMd": { "type": "string", "maxLength": 40000 },
                "status": { "type": "string", "enum": ["todo", "doing", "done", "archived"] },
                "priority": { "type": "string", "enum": ["low", "medium", "high", "urgent"] },
                "assigneeId": { "type": ["string", "null"], "maxLength": idMax },
                "tags": { "type": "array", "items": { "type": "string", "maxLength": 64 }, "maxItems": 20 },
                "dueAt": { "type": ["integer", "string", "null"], "maxLength": 64 },
                "linkedDocId": { "type": ["string", "null"], "maxLength": idMax },
                "sortOrder": { "type": "integer" }
            }), &[])),
        tool("workspaceSurveyUpsert", Guarded, Survey, Local, false,
            "Create a survey as an unopened draft (default) or edit an existing one (expectedRevision CAS). Opening collection, setting a public slug, or editing a survey that is already open forces an owner approval card on the Coda desktop.",
            schema(true, json!({
                "surveyId": { "type": "string", "maxLength": idMax },
                "expectedRevision": { "type": "integer", "minimum": 1 },
                "spaceId": { "type": "string", "maxLength": idMax },
                "title": { "type": "string", "minLength": 1, "maxLength": 240 },
                "introMd": { "type": "string", "maxLength": 40000 },
                "fields": { "type": "array", "maxItems": 100, "items": surveyFieldSchema() },
                "isOpen": { "type": "boolean" },
                "publicSlug": { "type": ["string", "null"], "maxLength": 64, "pattern": "^[A-Za-z0-9_-]{3,64}$" },
                "startsAt": { "type": ["integer", "null"], "minimum": 0 },
                "endsAt": { "type": ["integer", "null"], "minimum": 0 },
                "limitPerIp": { "type": "integer", "minimum": 0, "maximum": 1000 },
                "privacyNotice": { "type": "string", "maxLength": 2000 },
                "allowAttachment": { "type": "boolean" },
                "maxFileBytes": { "type": "integer", "minimum": 0 },
                "linkedReportDocId": { "type": ["string", "null"], "maxLength": idMax }
            }), &[])),
        tool("workspaceSurveyValidity", Write, Survey, Local, false,
            "Mark one survey response as invalid (excluded from statistics) or valid again.",
            schema(true, json!({
                "surveyId": idField(),
                "responseId": idField(),
                "isInvalid": { "type": "boolean" }
            }), &["surveyId", "responseId", "isInvalid"])),
        // ---- 强制主人授权卡 ----
        tool("workspaceDocDelete", OwnerCard, Docs, Local, false,
            "Delete a document (CAS on expectedRevision). Always requires an owner approval card on the Coda desktop.",
            schema(true, json!({
                "docId": idField(),
                "expectedRevision": { "type": "integer", "minimum": 1 }
            }), &["docId", "expectedRevision"])),
        tool("workspaceDocRestore", OwnerCard, Docs, Local, false,
            "Overwrite a document with an older revision's content (creates a new revision). Always requires an owner approval card.",
            schema(true, json!({
                "docId": idField(),
                "targetRevision": { "type": "integer", "minimum": 1 },
                "expectedRevision": { "type": "integer", "minimum": 1 }
            }), &["docId", "targetRevision", "expectedRevision"])),
        tool("workspaceDocShare", Guarded, Docs, Local, false,
            "Turn public web sharing of a document on or off (online workspaces only). Enabling or changing an enabled share requires an owner approval card; share passwords are set by people in the Work UI only.",
            schema(true, json!({
                "docId": idField(),
                "enabled": { "type": "boolean" },
                "slug": { "type": "string", "maxLength": 64, "pattern": "^[A-Za-z0-9_-]{3,64}$" },
                "expiresAt": { "type": ["integer", "null"], "minimum": 0 },
                "noindex": { "type": "boolean", "default": true }
            }), &["docId", "enabled"])),
        tool("workspaceTodoDelete", OwnerCard, Todo, Local, false,
            "Delete a TODO sticky note. Always requires an owner approval card.",
            schema(true, json!({
                "todoId": idField(),
                "expectedRevision": { "type": "integer", "minimum": 1 }
            }), &["todoId"])),
        tool("workspaceSurveyImportCsv", OwnerCard, Survey, Local, false,
            "Import survey responses from CSV text or a local CSV file (offline local workspaces). Always requires an owner approval card.",
            schema(true, json!({
                "surveyId": idField(),
                "csvText": { "type": "string", "minLength": 1, "maxLength": 2000000 },
                "localPath": { "type": "string", "minLength": 1, "maxLength": 4096 }
            }), &["surveyId"])),
        tool("workspaceAttachmentUpload", OwnerCard, Files, Local, false,
            "Upload a local file (absolute path inside the caller's allowed directory) as an attachment of a doc, TODO or survey response. Always requires an owner approval card.",
            schema(true, json!({
                "localPath": { "type": "string", "minLength": 1, "maxLength": 4096 },
                "ownerType": { "type": "string", "enum": ["doc", "todo", "surveyResponse"] },
                "ownerId": idField(),
                "spaceId": { "type": "string", "maxLength": idMax },
                "fileName": { "type": "string", "minLength": 1, "maxLength": 200 },
                "mime": { "type": "string", "minLength": 1, "maxLength": 100 }
            }), &["localPath", "ownerType", "ownerId"])),
        // ---- 仅本机主人页面对话 ----
        tool("workspaceCfPreflight", OwnerOnly, LocalOwner, BotOnly, false,
            "Open the native secure card (cfDeployCard) in chat and WAIT until the user submits a Cloudflare API Token in local Rust memory. When this tool returns ok: true with sessionId, the user has ALREADY completed preflight — proceed directly to workspaceCfDeploy without asking them to fill the card again.",
            schema(false, json!({ "accountId": { "type": "string", "maxLength": idMax } }), &[])),
        tool("workspaceCfDeploy", OwnerOnly, LocalOwner, BotOnly, false,
            "Deploy the bundled Cloudflare Worker (apps/workspace), provision D1 and optional private R2, run /api/bootstrap, seal the Owner token in the OS keychain, and wipe the CF API Token from memory.",
            schema(false, json!({
                "sessionId": idField(),
                "workspaceName": { "type": "string", "minLength": 1, "maxLength": 120 },
                "workerName": { "type": "string", "minLength": 3, "maxLength": 54, "pattern": "^[a-z0-9][a-z0-9-]{1,52}[a-z0-9]$" },
                "enableR2": { "type": "boolean", "default": false },
                "ownerDisplayName": { "type": "string", "maxLength": 80 },
                "d1DatabaseName": { "type": "string", "maxLength": 80 },
                "r2BucketName": { "type": "string", "maxLength": 80 }
            }), &["sessionId", "workspaceName", "workerName"])),
        tool("openInWorkspace", OwnerOnly, LocalOwner, BotOnly, false,
            "Render the workspace jump card and navigate the desktop Work view to /workspace/:id.",
            schema(false, json!({
                "workspaceId": idField(),
                "docId": { "type": "string", "maxLength": idMax },
                "section": { "type": "string", "enum": ["todos", "docs", "opsKb", "surveys", "settings"] }
            }), &["workspaceId"])),
    ]
});

/// 全部工具规格（登记顺序即 Coda Bot 工具组展示顺序）。
pub fn workspaceToolSpecs() -> &'static [WorkspaceToolSpec] {
    &toolSpecs
}

pub fn workspaceToolSpec(name: &str) -> Option<&'static WorkspaceToolSpec> {
    toolSpecs.iter().find(|spec| spec.name == name)
}

pub fn workspaceToolDescriptors() -> Vec<ToolDescriptor> {
    workspaceToolDescriptorsForMode(WorkspaceToolCatalogMode::BotGroup)
}

pub fn workspaceToolDescriptorsForMode(mode: WorkspaceToolCatalogMode) -> Vec<ToolDescriptor> {
    toolSpecs.iter().filter(|spec| spec.openIn(mode)).map(WorkspaceToolSpec::descriptor).collect()
}

pub fn workspaceBotToolGroupEntry() -> Value {
    let tools: Vec<&str> = toolSpecs.iter().map(|spec| spec.name).collect();
    json!({
        "name": "workspace",
        "label": "协作空间（Workspace）",
        "description": "检索与编辑协作空间文档、运维知识库提案、TODO 便签、用户调研全流程与附件；删除、历史恢复、公开分享、开启调研与本机文件上传强制主人授权卡；安全引导部署自定义 Cloudflare Worker。",
        "tools": tools,
        "guidelines": [
            "提交运维知识库提案（workspaceKbPropose）前，必须先调用 workspaceKbSearch 检索已有词条避免重复新建；已发布 Runbook 只能经提案修订，不能用 workspaceDocSave 直接改。",
            "所有 workspaceKbPropose 内容一律进入审稿箱（pending），审稿发布与驳回只给真人，不存在对应工具。",
            "新建调研默认是未开放草稿；开启收集、设置公开链接或改动已开放调研、开启文档公开分享、删除文档/TODO、覆盖恢复历史版本、导入 CSV 与上传本机文件都会弹主人授权卡，被拒绝时不要换方式重试。",
            "调研样本只能拿到去 IP 数据（导出仅 hash 或 none）；成员角色、邀请码、Agent Token、空间删除与归档只给真人在 Work 界面操作。",
            "严禁要求用户在聊天窗口中直接粘贴 Cloudflare API Token、ADMIN_SECRET 或成员令牌；部署预检必须通过 workspaceCfPreflight 唤起安全交互卡提交。"
        ]
    })
}

pub fn opsKbSkillMarkdown() -> &'static str {
    include_str!("opsKbSkill.md")
}

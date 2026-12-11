//! Coda for Work 协作空间原生路由（57 条业务路由 + 6 条工具包管理路由，受 `#[cfg(feature = "work")]` 门控）：
//! - 空间注册/连接、Cloudflare 预检与一键部署（强制 `localClient` 守卫，Token 仅存内存并在部署/中止后立即清零）；
//! - 概览/分区、在线文档与软锁/CAS 乐观锁（409 返回 `{ conflict: true, latest }`）、全文与知识库审稿箱；
//! - TODO 便签、用户调研与 CSV 导入导出、成员/邀请/Agent Token、附件流与离线只读缓存同步；
//! - 工具包管理（外部授权收件箱事件流与作答、`coda_wst_` 授权签发列表吊销，设计 workWorkspaceToolkitDesign §4–§5）。
//!
//! [`routeTable`] 是路由的唯一登记表，[`Op::binding`] 把每条路由归入「对应工具」或「只给真人」（无通配分支，
//! 新增路由不归类即编译失败）；`packages/contracts/scripts/validateApiInventory.ts` 逐行解析这两处与工具目录、
//! `frontendApi.json`、`packages/bot`、标签与保留名单交叉核对，改书写格式须同步脚本。
#![allow(non_snake_case, non_upper_case_globals)]

mod docs;
mod kbTodos;
mod membersArchive;
mod notion;
mod spaces;
mod surveys;
mod toolkit;

use super::{Caller, Control, Fail, Out, guard, input as parseJsonInput, invalidField};
use crate::{dispatch::RequestSource, profile::Workbench, turn::TurnError};
use axum::{
    Json,
    body::Body,
    http::{Method, StatusCode, request::Parts},
    response::IntoResponse,
};
use coda_work::WorkError;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::routes) enum Op {
    List,
    CreateLocal,
    OpenLocal,
    ConnectOnline,
    SwitchOrigin,
    Remove,
    CfPreflight,
    CfDeploy,
    CfAbort,
    Overview,
    SpacesList,
    SpacesUpsert,
    DocsList,
    DocsGet,
    DocsCreate,
    DocsSave,
    DocsDelete,
    DocsLock,
    DocsUnlock,
    DocsRevisions,
    DocsRestore,
    DocsShare,
    DocsVerify,
    Search,
    KbSearch,
    KbProposals,
    KbPropose,
    KbReview,
    TodosList,
    TodosUpsert,
    TodosDelete,
    SurveysList,
    SurveysGet,
    SurveysUpsert,
    SurveysDelete,
    SurveysResponses,
    SurveysValidity,
    SurveysSummary,
    SurveysImportCsv,
    SurveysExportCsv,
    MembersList,
    MembersUpdate,
    InvitesList,
    InvitesCreate,
    InvitesRevoke,
    AgentTokensList,
    AgentTokensCreate,
    AgentTokensRevoke,
    AttachmentsUpload,
    AttachmentsRead,
    ArchiveExport,
    ArchiveImport,
    CacheSync,
    NotionApiConnect,
    NotionZipInspect,
    NotionImport,
    NotionAbort,
    ToolkitEvents,
    ToolkitApprovalsList,
    ToolkitApprovalsAnswer,
    ToolkitGrantsList,
    ToolkitGrantsCreate,
    ToolkitGrantsRevoke,
}

/// 协作空间路由的唯一登记表：`(方法, 路径, Op)`，路径大小写与 `packages/contracts/frontendApi.json` 一致。
const routeTable: &[(&str, &str, Op)] = &[
    ("GET", "/api/workspace/list", Op::List),
    ("POST", "/api/workspace/createLocal", Op::CreateLocal),
    ("POST", "/api/workspace/openLocal", Op::OpenLocal),
    ("POST", "/api/workspace/connectOnline", Op::ConnectOnline),
    ("POST", "/api/workspace/switchOrigin", Op::SwitchOrigin),
    ("POST", "/api/workspace/remove", Op::Remove),
    ("POST", "/api/workspace/cf/preflight", Op::CfPreflight),
    ("POST", "/api/workspace/cf/deploy", Op::CfDeploy),
    ("POST", "/api/workspace/cf/abort", Op::CfAbort),
    ("POST", "/api/workspace/overview", Op::Overview),
    ("POST", "/api/workspace/spaces/list", Op::SpacesList),
    ("POST", "/api/workspace/spaces/upsert", Op::SpacesUpsert),
    ("POST", "/api/workspace/docs/list", Op::DocsList),
    ("POST", "/api/workspace/docs/get", Op::DocsGet),
    ("POST", "/api/workspace/docs/create", Op::DocsCreate),
    ("POST", "/api/workspace/docs/save", Op::DocsSave),
    ("POST", "/api/workspace/docs/delete", Op::DocsDelete),
    ("POST", "/api/workspace/docs/lock", Op::DocsLock),
    ("POST", "/api/workspace/docs/unlock", Op::DocsUnlock),
    ("POST", "/api/workspace/docs/revisions", Op::DocsRevisions),
    ("POST", "/api/workspace/docs/restore", Op::DocsRestore),
    ("POST", "/api/workspace/docs/share", Op::DocsShare),
    ("POST", "/api/workspace/docs/verify", Op::DocsVerify),
    ("POST", "/api/workspace/search", Op::Search),
    ("POST", "/api/workspace/kb/search", Op::KbSearch),
    ("POST", "/api/workspace/kb/proposals", Op::KbProposals),
    ("POST", "/api/workspace/kb/propose", Op::KbPropose),
    ("POST", "/api/workspace/kb/review", Op::KbReview),
    ("POST", "/api/workspace/todos/list", Op::TodosList),
    ("POST", "/api/workspace/todos/upsert", Op::TodosUpsert),
    ("POST", "/api/workspace/todos/delete", Op::TodosDelete),
    ("POST", "/api/workspace/surveys/list", Op::SurveysList),
    ("POST", "/api/workspace/surveys/get", Op::SurveysGet),
    ("POST", "/api/workspace/surveys/upsert", Op::SurveysUpsert),
    ("POST", "/api/workspace/surveys/delete", Op::SurveysDelete),
    ("POST", "/api/workspace/surveys/responses", Op::SurveysResponses),
    ("POST", "/api/workspace/surveys/validity", Op::SurveysValidity),
    ("POST", "/api/workspace/surveys/summary", Op::SurveysSummary),
    ("POST", "/api/workspace/surveys/importCsv", Op::SurveysImportCsv),
    ("POST", "/api/workspace/surveys/exportCsv", Op::SurveysExportCsv),
    ("POST", "/api/workspace/members/list", Op::MembersList),
    ("POST", "/api/workspace/members/update", Op::MembersUpdate),
    ("POST", "/api/workspace/invites/list", Op::InvitesList),
    ("POST", "/api/workspace/invites/create", Op::InvitesCreate),
    ("POST", "/api/workspace/invites/revoke", Op::InvitesRevoke),
    ("POST", "/api/workspace/agentTokens/list", Op::AgentTokensList),
    ("POST", "/api/workspace/agentTokens/create", Op::AgentTokensCreate),
    ("POST", "/api/workspace/agentTokens/revoke", Op::AgentTokensRevoke),
    ("POST", "/api/workspace/attachments/upload", Op::AttachmentsUpload),
    ("GET", "/api/workspace/attachments/read", Op::AttachmentsRead),
    ("POST", "/api/workspace/archive/export", Op::ArchiveExport),
    ("POST", "/api/workspace/archive/import", Op::ArchiveImport),
    ("POST", "/api/workspace/cache/sync", Op::CacheSync),
    ("POST", "/api/workspace/notion/api/connect", Op::NotionApiConnect),
    ("POST", "/api/workspace/notion/zip/inspect", Op::NotionZipInspect),
    ("POST", "/api/workspace/notion/import", Op::NotionImport),
    ("POST", "/api/workspace/notion/abort", Op::NotionAbort),
    ("GET", "/api/workspace/toolkit/events", Op::ToolkitEvents),
    ("POST", "/api/workspace/toolkit/approvals/list", Op::ToolkitApprovalsList),
    ("POST", "/api/workspace/toolkit/approvals/answer", Op::ToolkitApprovalsAnswer),
    ("POST", "/api/workspace/toolkit/grants/list", Op::ToolkitGrantsList),
    ("POST", "/api/workspace/toolkit/grants/create", Op::ToolkitGrantsCreate),
    ("POST", "/api/workspace/toolkit/grants/revoke", Op::ToolkitGrantsRevoke),
];

/// 一条路由在工具包里的归属（设计 workWorkspaceToolkitDesign §2.2 / §2.3）。
#[derive(Clone, Copy, Debug)]
pub(in crate::routes) enum RouteBinding {
    /// 由这些协作空间工具覆盖（工具直接调用同一 `WorkspaceAdapter`，不经 HTTP）。
    Tools(&'static [&'static str]),
    /// 只给真人：绝不做成工具，任何 MCP 出口都看不到；附理由。
    HumanOnly(&'static str),
}

impl Op {
    /// `path` 已由 `Route::lookup` 去掉末尾斜杠并转为小写。
    pub(in crate::routes) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        routeTable
            .iter()
            .find(|(m, p, _)| p.eq_ignore_ascii_case(path) && ((*m == "GET" && get) || (*m == "POST" && post)))
            .map(|(_, _, op)| *op)
    }

    /// 路由 → 工具 / 只给真人的归类；无通配分支，新增 `Op` 不归类即编译失败。
    pub(in crate::routes) fn binding(self) -> RouteBinding {
        use RouteBinding::{HumanOnly, Tools};
        match self {
            Op::List => Tools(&["workspaceList"]),
            Op::CreateLocal => HumanOnly("新建本地空间会在本机目录落盘并登记，属于空间增删管理"),
            Op::OpenLocal => HumanOnly("打开本机目录为空间需要真人选择目录，属于空间增删管理"),
            Op::ConnectOnline => HumanOnly("连接在线空间要提交邀请码或成员令牌等凭据，凭据只走真人界面"),
            Op::SwitchOrigin => HumanOnly("切换 Worker 地址改变全部数据去向，属于高危管理操作"),
            Op::Remove => HumanOnly("移除整个协作空间属于高危管理操作"),
            Op::CfPreflight => Tools(&["workspaceCfPreflight"]),
            Op::CfDeploy => Tools(&["workspaceCfDeploy"]),
            Op::CfAbort => HumanOnly("中止部署由安全交互卡上的真人按钮触发"),
            Op::Overview => Tools(&["workspaceOverview"]),
            Op::SpacesList => Tools(&["workspaceOverview"]),
            Op::SpacesUpsert => Tools(&["workspaceSpaceUpsert"]),
            Op::DocsList => Tools(&["workspaceDocList"]),
            Op::DocsGet => Tools(&["workspaceDocRead"]),
            Op::DocsCreate => Tools(&["workspaceDocDraft"]),
            Op::DocsSave => Tools(&["workspaceDocSave"]),
            Op::DocsDelete => Tools(&["workspaceDocDelete"]),
            Op::DocsLock => Tools(&["workspaceDocLock"]),
            Op::DocsUnlock => Tools(&["workspaceDocLock"]),
            Op::DocsRevisions => Tools(&["workspaceDocRevisions"]),
            Op::DocsRestore => Tools(&["workspaceDocRestore"]),
            Op::DocsShare => Tools(&["workspaceDocShare"]),
            Op::DocsVerify => Tools(&["workspaceDocVerify"]),
            Op::Search => Tools(&["workspaceSearch"]),
            Op::KbSearch => Tools(&["workspaceKbSearch"]),
            Op::KbProposals => Tools(&["workspaceKbProposals"]),
            Op::KbPropose => Tools(&["workspaceKbPropose"]),
            Op::KbReview => HumanOnly("运维知识库审稿发布与驳回必须由有权限的真人核验（W-D5）"),
            Op::TodosList => Tools(&["workspaceTodoList"]),
            Op::TodosUpsert => Tools(&["workspaceTodoUpsert"]),
            Op::TodosDelete => Tools(&["workspaceTodoDelete"]),
            Op::SurveysList => Tools(&["workspaceSurveyList"]),
            Op::SurveysGet => Tools(&["workspaceSurveyRead"]),
            Op::SurveysUpsert => Tools(&["workspaceSurveyUpsert"]),
            Op::SurveysDelete => HumanOnly("删除调研会连同全部回复样本（含原始 IP）与受访者附件永久删除，只给真人"),
            Op::SurveysResponses => Tools(&["workspaceSurveyResponses"]),
            Op::SurveysValidity => Tools(&["workspaceSurveyValidity"]),
            Op::SurveysSummary => Tools(&["workspaceSurveySummary"]),
            Op::SurveysImportCsv => Tools(&["workspaceSurveyImportCsv"]),
            Op::SurveysExportCsv => Tools(&["workspaceSurveyExportCsv"]),
            Op::MembersList => Tools(&["workspaceMemberList"]),
            Op::MembersUpdate => HumanOnly("成员角色升降与停用只给真人"),
            Op::InvitesList => HumanOnly("邀请码属于成员准入凭据，签发、查看与吊销只给真人"),
            Op::InvitesCreate => HumanOnly("邀请码签发只给真人"),
            Op::InvitesRevoke => HumanOnly("邀请码吊销只给真人"),
            Op::AgentTokensList => HumanOnly("Agent Token 管理只给真人"),
            Op::AgentTokensCreate => HumanOnly("Agent Token 签发只给真人"),
            Op::AgentTokensRevoke => HumanOnly("Agent Token 吊销只给真人"),
            Op::AttachmentsUpload => Tools(&["workspaceAttachmentUpload"]),
            Op::AttachmentsRead => Tools(&["workspaceAttachmentRead"]),
            Op::ArchiveExport => HumanOnly("整空间归档导出会带出全部数据与原始 IP，只给真人"),
            Op::ArchiveImport => HumanOnly("整空间归档导入会覆盖团队数据，只给真人"),
            Op::CacheSync => Tools(&["workspaceCacheSync"]),
            Op::NotionApiConnect => HumanOnly("连接 Notion API 需要提交个人 Integration Token，凭据只走本机真人界面"),
            Op::NotionZipInspect => HumanOnly("解析本机 Notion 导出 ZIP 需要真人选定本地文件"),
            Op::NotionImport => HumanOnly("从 Notion 批量导入文档、知识库、TODO 与附件属于批量写入操作，只给本机真人"),
            Op::NotionAbort => HumanOnly("中止 Notion 导入会话并擦除内存令牌只由本机真人界面触发"),
            Op::ToolkitEvents => HumanOnly("外部授权收件箱只在 Coda 桌面给主人看"),
            Op::ToolkitApprovalsList => HumanOnly("外部授权收件箱只在 Coda 桌面给主人看"),
            Op::ToolkitApprovalsAnswer => HumanOnly("主人授权卡只能由主人作答，外部客户端不能自批"),
            Op::ToolkitGrantsList => HumanOnly("协作空间工具包授权管理只给真人"),
            Op::ToolkitGrantsCreate => HumanOnly("协作空间工具包授权签发只给真人"),
            Op::ToolkitGrantsRevoke => HumanOnly("协作空间工具包授权吊销只给真人"),
        }
    }

    pub(in crate::routes) fn noStore(self) -> bool {
        true
    }

    fn isPageAsset(self) -> bool {
        matches!(self, Self::AttachmentsRead)
    }

    fn isLocalClientOnly(self) -> bool {
        matches!(
            self,
            Self::CreateLocal
                | Self::OpenLocal
                | Self::ConnectOnline
                | Self::SwitchOrigin
                | Self::Remove
                | Self::CfPreflight
                | Self::CfDeploy
                | Self::CfAbort
                | Self::AgentTokensCreate
                | Self::AgentTokensRevoke
                | Self::ArchiveExport
                | Self::ArchiveImport
                | Self::NotionApiConnect
                | Self::NotionZipInspect
                | Self::NotionImport
                | Self::NotionAbort
                | Self::ToolkitEvents
                | Self::ToolkitApprovalsList
                | Self::ToolkitApprovalsAnswer
                | Self::ToolkitGrantsList
                | Self::ToolkitGrantsCreate
                | Self::ToolkitGrantsRevoke
        )
    }
}

/// 工具包目录（授权对话框展示）：工具规格与只给真人的路由清单，均取自 Rust 唯一登记处。
pub(super) fn toolkitCatalog() -> Value {
    let tools: Vec<Value> = coda_work::workspaceToolSpecs()
        .iter()
        .map(|spec| {
            let routes: Vec<&str> = routeTable
                .iter()
                .filter(|(_, _, op)| matches!(op.binding(), RouteBinding::Tools(names) if names.contains(&spec.name)))
                .map(|(_, path, _)| *path)
                .collect();
            json!({ "name": spec.name, "risk": spec.risk, "subset": spec.subset, "routes": routes })
        })
        .collect();
    let humanOnly: Vec<Value> = routeTable
        .iter()
        .filter_map(|(method, path, op)| match op.binding() {
            RouteBinding::HumanOnly(reason) => Some(json!({ "method": method, "path": path, "reason": reason })),
            RouteBinding::Tools(_) => None,
        })
        .collect();
    json!({ "tools": tools, "humanOnly": humanOnly })
}

pub(super) fn ok<T: Serialize>(data: T) -> Result<Out, Fail> {
    Ok(Out::Raw(
        Json(json!({
            "code": 0,
            "data": data,
            "message": "ok",
        }))
        .into_response(),
    ))
}

pub(super) fn mapWorkError(err: WorkError) -> Fail {
    let status = StatusCode::from_u16(err.status).unwrap_or(StatusCode::BAD_GATEWAY);
    let error = TurnError {
        status,
        message: err.message,
        code: Some(err.code.to_owned()),
    };
    Fail {
        error,
        data: err.conflictData.map(Box::new),
    }
}

fn requireLocalClient(caller: &Caller, message: &str) -> Result<(), Fail> {
    if !matches!(caller.source, RequestSource::Local)
        || !caller.appPage
        || !caller.workspacePage
        || !caller.localClient
        || !caller.localOwner
    {
        return Err(TurnError::forbidden(message).into());
    }
    Ok(())
}

pub(super) fn reqStr<'a>(
    input: &'a Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<&'a str, Fail> {
    super::trimmed(input, key, 1, max)
}

pub(super) fn reqRawStr<'a>(
    input: &'a Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<&'a str, Fail> {
    super::text(input, key, min, max)
}

pub(super) fn optStr<'a>(
    input: &'a Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<&'a str>, Fail> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed.encode_utf16().count() > max {
                return Err(invalidField(key));
            }
            Ok(Some(trimmed))
        }
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn optRawStr<'a>(
    input: &'a Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<&'a str>, Fail> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            if s.encode_utf16().count() > max {
                return Err(invalidField(key));
            }
            Ok(Some(s.as_str()))
        }
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn optNullStr(
    input: &Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<Option<String>>, Fail> {
    match input.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Some(None));
            }
            if trimmed.encode_utf16().count() > max {
                return Err(invalidField(key));
            }
            Ok(Some(Some(trimmed.to_owned())))
        }
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn reqI64(input: &Map<String, Value>, key: &str) -> Result<i64, Fail> {
    match input.get(key) {
        Some(Value::Number(n)) => n.as_i64().ok_or_else(|| invalidField(key)),
        _ => Err(invalidField(key)),
    }
}

pub(super) fn optI64(input: &Map<String, Value>, key: &str) -> Result<Option<i64>, Fail> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_i64().map(Some).ok_or_else(|| invalidField(key)),
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn optNullI64(
    input: &Map<String, Value>,
    key: &str,
) -> Result<Option<Option<i64>>, Fail> {
    match input.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(|v| Some(Some(v)))
            .ok_or_else(|| invalidField(key)),
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn reqBool(input: &Map<String, Value>, key: &str) -> Result<bool, Fail> {
    match input.get(key) {
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(invalidField(key)),
    }
}

pub(super) fn optBool(input: &Map<String, Value>, key: &str) -> Result<Option<bool>, Fail> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn optStrVec(
    input: &Map<String, Value>,
    key: &str,
    maxLen: usize,
) -> Result<Option<Vec<String>>, Fail> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            if items.len() > maxLen {
                return Err(invalidField(key));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(s) = item.as_str() else {
                    return Err(invalidField(key));
                };
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
            }
            Ok(Some(out))
        }
        Some(_) => Err(invalidField(key)),
    }
}

pub(super) fn reqWorkspaceId(input: &Map<String, Value>) -> Result<String, Fail> {
    Ok(reqStr(input, "workspaceId", 128)?.to_owned())
}

pub(in crate::routes) async fn handle(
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
    if control.desktopHost.isMobile() {
        return Err(TurnError::forbidden("移动端暂不支持本机 Workspace 协作空间接口").into());
    }
    if matches!(
        control.desktopHost.workbench().map_err(|_| super::unavailable())?,
        Workbench::Missing
    ) {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "Coda for Work 模块尚未下载或已删除，请在「设置 → 模块」下载后使用",
        )
        .into());
    }
    if op.isLocalClientOnly() {
        requireLocalClient(caller, "请在电脑本机客户端完成该协作空间配置操作")?;
    }

    let mut input = parseJsonInput(parts, body).await?;
    let hub = control.desktopHost.workspaceHub().map_err(mapWorkError)?;
    let cancel = CancellationToken::new();

    match op {
        Op::List
        | Op::CreateLocal
        | Op::OpenLocal
        | Op::ConnectOnline
        | Op::SwitchOrigin
        | Op::Remove
        | Op::CfPreflight
        | Op::CfDeploy
        | Op::CfAbort
        | Op::Overview
        | Op::SpacesList
        | Op::SpacesUpsert => spaces::handle(op, control, caller, &hub, &mut input, &cancel).await,

        Op::DocsList
        | Op::DocsGet
        | Op::DocsCreate
        | Op::DocsSave
        | Op::DocsDelete
        | Op::DocsLock
        | Op::DocsUnlock
        | Op::DocsRevisions
        | Op::DocsRestore
        | Op::DocsShare
        | Op::DocsVerify => docs::handle(op, &hub, &input, &cancel).await,

        Op::Search
        | Op::KbSearch
        | Op::KbProposals
        | Op::KbPropose
        | Op::KbReview
        | Op::TodosList
        | Op::TodosUpsert
        | Op::TodosDelete => kbTodos::handle(op, &hub, &input, &cancel).await,

        Op::SurveysList
        | Op::SurveysGet
        | Op::SurveysUpsert
        | Op::SurveysDelete
        | Op::SurveysResponses
        | Op::SurveysValidity
        | Op::SurveysSummary
        | Op::SurveysImportCsv
        | Op::SurveysExportCsv => surveys::handle(op, &hub, &input, &cancel).await,

        Op::MembersList
        | Op::MembersUpdate
        | Op::InvitesList
        | Op::InvitesCreate
        | Op::InvitesRevoke
        | Op::AgentTokensList
        | Op::AgentTokensCreate
        | Op::AgentTokensRevoke
        | Op::AttachmentsUpload
        | Op::AttachmentsRead
        | Op::ArchiveExport
        | Op::ArchiveImport
        | Op::CacheSync => membersArchive::handle(op, control, caller, &hub, &input, &cancel).await,

        Op::NotionApiConnect
        | Op::NotionZipInspect
        | Op::NotionImport
        | Op::NotionAbort => notion::handle(op, control, caller, &hub, &mut input, &cancel).await,

        Op::ToolkitEvents
        | Op::ToolkitApprovalsList
        | Op::ToolkitApprovalsAnswer
        | Op::ToolkitGrantsList
        | Op::ToolkitGrantsCreate
        | Op::ToolkitGrantsRevoke => toolkit::handle(op, control, &hub, &input, &cancel).await,
    }
}

//! Coda for Work 协作空间原生业务路由（52 条，受 `#[cfg(feature = "work")]` 门控）：
//! - 空间注册/连接、Cloudflare 预检与一键部署（强制 `localClient` 守卫，Token 仅存内存并在部署/中止后立即清零）；
//! - 概览/分区、在线文档与软锁/CAS 乐观锁（409 返回 `{ conflict: true, latest }`）、全文与知识库审稿箱；
//! - TODO 便签、用户调研与 CSV 导入导出、成员/邀请/Agent Token、附件流与离线只读缓存同步。
#![allow(non_snake_case, non_upper_case_globals)]

mod docs;
mod kbTodos;
mod membersArchive;
mod spaces;
mod surveys;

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

#[derive(Clone, Copy, PartialEq, Eq)]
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
}

impl Op {
    /// `path` 已由 `Route::lookup` 去掉末尾斜杠并转为小写。
    pub(in crate::routes) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/workspace/list" if get => Self::List,
            "/api/workspace/createlocal" if post => Self::CreateLocal,
            "/api/workspace/openlocal" if post => Self::OpenLocal,
            "/api/workspace/connectonline" if post => Self::ConnectOnline,
            "/api/workspace/switchorigin" if post => Self::SwitchOrigin,
            "/api/workspace/remove" if post => Self::Remove,
            "/api/workspace/cf/preflight" if post => Self::CfPreflight,
            "/api/workspace/cf/deploy" if post => Self::CfDeploy,
            "/api/workspace/cf/abort" if post => Self::CfAbort,
            "/api/workspace/overview" if post => Self::Overview,
            "/api/workspace/spaces/list" if post => Self::SpacesList,
            "/api/workspace/spaces/upsert" if post => Self::SpacesUpsert,
            "/api/workspace/docs/list" if post => Self::DocsList,
            "/api/workspace/docs/get" if post => Self::DocsGet,
            "/api/workspace/docs/create" if post => Self::DocsCreate,
            "/api/workspace/docs/save" if post => Self::DocsSave,
            "/api/workspace/docs/delete" if post => Self::DocsDelete,
            "/api/workspace/docs/lock" if post => Self::DocsLock,
            "/api/workspace/docs/unlock" if post => Self::DocsUnlock,
            "/api/workspace/docs/revisions" if post => Self::DocsRevisions,
            "/api/workspace/docs/restore" if post => Self::DocsRestore,
            "/api/workspace/docs/share" if post => Self::DocsShare,
            "/api/workspace/docs/verify" if post => Self::DocsVerify,
            "/api/workspace/search" if post => Self::Search,
            "/api/workspace/kb/search" if post => Self::KbSearch,
            "/api/workspace/kb/proposals" if post => Self::KbProposals,
            "/api/workspace/kb/propose" if post => Self::KbPropose,
            "/api/workspace/kb/review" if post => Self::KbReview,
            "/api/workspace/todos/list" if post => Self::TodosList,
            "/api/workspace/todos/upsert" if post => Self::TodosUpsert,
            "/api/workspace/todos/delete" if post => Self::TodosDelete,
            "/api/workspace/surveys/list" if post => Self::SurveysList,
            "/api/workspace/surveys/get" if post => Self::SurveysGet,
            "/api/workspace/surveys/upsert" if post => Self::SurveysUpsert,
            "/api/workspace/surveys/responses" if post => Self::SurveysResponses,
            "/api/workspace/surveys/validity" if post => Self::SurveysValidity,
            "/api/workspace/surveys/summary" if post => Self::SurveysSummary,
            "/api/workspace/surveys/importcsv" if post => Self::SurveysImportCsv,
            "/api/workspace/surveys/exportcsv" if post => Self::SurveysExportCsv,
            "/api/workspace/members/list" if post => Self::MembersList,
            "/api/workspace/members/update" if post => Self::MembersUpdate,
            "/api/workspace/invites/list" if post => Self::InvitesList,
            "/api/workspace/invites/create" if post => Self::InvitesCreate,
            "/api/workspace/invites/revoke" if post => Self::InvitesRevoke,
            "/api/workspace/agenttokens/list" if post => Self::AgentTokensList,
            "/api/workspace/agenttokens/create" if post => Self::AgentTokensCreate,
            "/api/workspace/agenttokens/revoke" if post => Self::AgentTokensRevoke,
            "/api/workspace/attachments/upload" if post => Self::AttachmentsUpload,
            "/api/workspace/attachments/read" if get => Self::AttachmentsRead,
            "/api/workspace/archive/export" if post => Self::ArchiveExport,
            "/api/workspace/archive/import" if post => Self::ArchiveImport,
            "/api/workspace/cache/sync" if post => Self::CacheSync,
            _ => return None,
        })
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
        )
    }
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
    }
}

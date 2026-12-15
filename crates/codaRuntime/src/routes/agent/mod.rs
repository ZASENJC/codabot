//! N4-G1：Work 提及来源、工作区技能与旧会话批量转换原生路由（3 条）。
//!
//! 其余 13 条 `/api/agent/*` 与 `/api/singleAgent/*` 路由已由 N1 `NativeDispatch` 原生接管。
#![allow(non_snake_case, non_upper_case_globals)]
mod convertHistories;
mod mentionSource;
pub(super) mod skills;

use super::{Caller, Control, Fail, Out, files::fsPath, guard, workspace};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::{
    body::Body,
    http::{Method, request::Parts},
};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    MentionSource,
    Skills,
    ConvertHistories,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/agent/mentionsource" if get => Self::MentionSource,
            "/api/agent/skills" if get => Self::Skills,
            "/api/desktop/converthistories" if post => Self::ConvertHistories,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        true
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    match op {
        Op::MentionSource => mentionSource::handle(control, caller, parts).await,
        Op::Skills => skills::handle(control, caller, parts).await,
        Op::ConvertHistories => convertHistories::handle(control, caller, parts, body).await,
    }
}

/// 校验 Work Agent 路由的工作目录授权，并复刻 `restrictedDeviceWorkspace` 对配对设备的 Coda 内部目录拦截。
pub(super) fn resolveAgentWorkspace(
    control: &Control,
    caller: &Caller,
    directory: &str,
) -> Result<PathBuf, Fail> {
    guard::appRequest(caller)?;
    workspace::avatarDirectoryGuard(&control.bots, caller, directory)?;
    let cwd = workspace::resolveWorkspace(&control.data, &control.bots, caller, directory)?;
    if matches!(caller.source, RequestSource::Paired(_))
        && coda_core::path::canonicalizePath(&control.bots)
            .is_ok_and(|home| fsPath::isWithin(&home, &cwd))
    {
        return Err(TurnError::forbidden("共享连接不能在 Coda 内部目录运行 Agent").into());
    }
    Ok(cwd)
}

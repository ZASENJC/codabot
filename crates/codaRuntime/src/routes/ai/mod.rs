//! N4-E1：文本生成、模型目录、媒体生成与任务管理、每日与年度用量共 11 条原生路由。
//!
//! 路由清单：
//! - `POST /api/ai/generate`
//! - `GET /api/ai/models`
//! - `GET /api/ai/media/models`
//! - `POST /api/ai/media/price`
//! - `POST /api/ai/media/generate`
//! - `GET /api/ai/media/tasks/list`
//! - `POST /api/ai/media/tasks/status`
//! - `POST /api/ai/media/tasks/recover`
//! - `POST /api/ai/media/tasks/cancel`
//! - `GET /api/usage/daily`
//! - `GET /api/usage/activity`
#![allow(non_snake_case, non_upper_case_globals)]
mod generate;
mod mediaRoutes;
mod models;

use super::{Caller, Control, Fail, Out, usage};
use axum::{
    body::Body,
    http::{Method, request::Parts},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Generate,
    Models,
    MediaModels,
    MediaPrice,
    MediaGenerate,
    TasksList,
    TasksStatus,
    TasksRecover,
    TasksCancel,
    UsageDaily,
    UsageActivity,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/ai/generate" if post => Self::Generate,
            "/api/ai/models" if get => Self::Models,
            "/api/ai/media/models" if get => Self::MediaModels,
            "/api/ai/media/price" if post => Self::MediaPrice,
            "/api/ai/media/generate" if post => Self::MediaGenerate,
            "/api/ai/media/tasks/list" if get => Self::TasksList,
            "/api/ai/media/tasks/status" if post => Self::TasksStatus,
            "/api/ai/media/tasks/recover" if post => Self::TasksRecover,
            "/api/ai/media/tasks/cancel" if post => Self::TasksCancel,
            "/api/usage/daily" if get => Self::UsageDaily,
            "/api/usage/activity" if get => Self::UsageActivity,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        !matches!(self, Self::Generate | Self::TasksCancel)
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let input = super::input(parts, body).await?;
    match op {
        Op::Generate => generate::handle(control, caller, &input).await,
        Op::Models => models::handle(control, caller, &input).await,
        Op::MediaModels => mediaRoutes::handleModels(control, caller, &input).await,
        Op::MediaPrice => mediaRoutes::handlePrice(control, caller, &input).await,
        Op::MediaGenerate => mediaRoutes::handleGenerate(control, caller, &input).await,
        Op::TasksList => mediaRoutes::handleTasksList(control, caller, &input).await,
        Op::TasksStatus => mediaRoutes::handleTasksStatus(control, caller, &input).await,
        Op::TasksRecover => mediaRoutes::handleTasksRecover(control, caller, &input).await,
        Op::TasksCancel => mediaRoutes::handleTasksCancel(control, caller, &input).await,
        Op::UsageDaily => usage::handleDaily(control, caller, &input)
            .await
            .map(|(data, _)| Out::Data(data)),
        Op::UsageActivity => usage::handleActivity(control, caller, &input)
            .await
            .map(|(data, _)| Out::Data(data)),
    }
}

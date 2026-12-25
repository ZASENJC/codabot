//! 设备屏幕路由（`/api/deviceScreen/*`），仅限本机桌面客户端。
use super::{Caller, Control, Fail, Out, guard, unavailable};
use crate::{deviceScreen::Patch, turn::TurnError};
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode},
};
use coda_device_screen::protocol::Command;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const maxBodyBytes: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Get,
    Settings,
    Action,
    Driver,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DriverChange {
    install: bool,
}

impl Op {
    /// `path` 已去除末尾 `/` 并转为全小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        match path {
            "/api/devicescreen" if *method == Method::GET => Some(Self::Get),
            "/api/devicescreen/settings" if *method == Method::POST => Some(Self::Settings),
            "/api/devicescreen/action" if *method == Method::POST => Some(Self::Action),
            "/api/devicescreen/driver" if *method == Method::POST => Some(Self::Driver),
            _ => None,
        }
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端管理设备屏幕。")?;
    let manager = control.deviceScreen().clone();
    match op {
        Op::Get => data(&manager.view()),
        Op::Settings => {
            let patch: Patch = json(body).await?;
            // 关闭时要等工作进程撤屏。
            let view = tokio::task::spawn_blocking(move || manager.update(patch))
                .await
                .map_err(|_| unavailable())?
                .map_err(|message| TurnError::bad(&message))?;
            data(&view)
        }
        Op::Action => {
            let command: Command = json(body).await?;
            if matches!(command, Command::Configure { .. }) {
                return Err(TurnError::bad("参数错误").into());
            }
            let reply = manager
                .run(command)
                .await
                .map_err(|message| TurnError::new(StatusCode::CONFLICT, message))?;
            data(&reply)
        }
        Op::Driver => {
            let DriverChange { install } = json(body).await?;
            // 其间会等待用户在系统弹窗中授权。
            let view = tokio::task::spawn_blocking(move || manager.changeDriver(install))
                .await
                .map_err(|_| unavailable())?
                .map_err(|message| TurnError::new(StatusCode::CONFLICT, message))?;
            data(&view)
        }
    }
}

async fn json<T: DeserializeOwned>(body: Body) -> Result<T, Fail> {
    let bytes = to_bytes(body, maxBodyBytes).await.map_err(|_| TurnError::bad("参数错误"))?;
    serde_json::from_slice(&bytes).map_err(|_| TurnError::bad("参数错误").into())
}

fn data(value: &impl Serialize) -> Result<Out, Fail> {
    serde_json::to_value(value).map(Out::Data).map_err(|_| unavailable())
}

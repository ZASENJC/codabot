//! 无主持实时共享群聊路由：`POST /api/bot/group/send`、`GET /api/bot/group/events`、`POST /api/bot/group/stop`。
//!
//! 守卫边界（`botGroupChatDesign` §4.8.2）：
//! - `/api/bot/group` 列入 `routes/guard.rs` `pairedLocalOnly`（`Paired` 一律 403）；
//! - 移动端本机（`Platform::Phone`）拒绝访问；
//! - 仅允许向已登记的群聊会话文件发送或订阅事件流。
#![allow(non_snake_case, non_upper_case_globals)]

use super::super::{Caller, Control, Fail, Out};
use crate::{
    groupRoom::{GroupSendRequest, GroupStopRequest},
    turn::TurnError,
};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};

fn ensureDesktopGroupEnabled(control: &Control) -> Result<(), Fail> {
    if control.desktopHost.isMobile() {
        return Err(Fail::from(TurnError::bad(
            "移动端本机不支持群聊，请连接电脑使用",
        )));
    }
    Ok(())
}

fn requireGroupFile(control: &Control, file: &str) -> Result<String, Fail> {
    let trimmed = file.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || !trimmed.ends_with(".jsonl")
    {
        return Err(Fail::from(TurnError::bad("群聊会话文件名无效")));
    }
    if !control.desktopHost.isGroupBotFile(trimmed) {
        return Err(Fail::from(TurnError::new(
            StatusCode::BAD_REQUEST,
            "目标会话不是群聊",
        )));
    }
    Ok(trimmed.to_owned())
}

pub(super) async fn send(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    ensureDesktopGroupEnabled(control)?;
    let req: GroupSendRequest = serde_json::from_value(Value::Object(input.clone()))
        .map_err(|_| Fail::from(TurnError::bad("群聊发送参数无效")))?;
    let file = requireGroupFile(control, &req.sessionFile)?;
    let room = control
        .desktopHost
        .groupRooms()
        .getOrOpen(&file)
        .map_err(Fail::from)?;
    let (messageId, seq) = room
        .sendOwnerMessage(req, caller.source.clone(), caller.localClient)
        .map_err(Fail::from)?;
    Ok(Out::Data(json!({
        "messageId": messageId,
        "seq": seq,
    })))
}

pub(super) async fn events(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    ensureDesktopGroupEnabled(control)?;
    let rawFile = input
        .get("file")
        .or_else(|| input.get("sessionFile"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let file = requireGroupFile(control, rawFile)?;
    let sinceSeq = input.get("sinceSeq").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
    });
    let room = control
        .desktopHost
        .groupRooms()
        .getOrOpen(&file)
        .map_err(Fail::from)?;
    Ok(Out::Raw(
        room.openEventStream(sinceSeq, caller.source.clone()),
    ))
}

pub(super) async fn stop(
    control: &Control,
    _caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    ensureDesktopGroupEnabled(control)?;
    let req: GroupStopRequest = serde_json::from_value(Value::Object(input.clone()))
        .map_err(|_| Fail::from(TurnError::bad("群聊停止参数无效")))?;
    let file = requireGroupFile(control, &req.sessionFile)?;
    let room = control
        .desktopHost
        .groupRooms()
        .getOrOpen(&file)
        .map_err(Fail::from)?;
    room.stop(req.memberFile.as_deref()).await;
    Ok(Out::Data(json!({ "stopped": true })))
}

//! 协作空间工具包管理路由（设计 workWorkspaceToolkitDesign §4、§5）：外部授权收件箱的事件流、列表与作答，
//! 以及对外 MCP 授权（`coda_wst_`）的签发、列表与吊销。全部只给本机桌面主人（`isLocalClientOnly`），令牌明文只在签发响应里出现一次。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{Op, mapWorkError, ok, optStr, reqBool, reqStr, toolkitCatalog};
use crate::{
    routes::{Control, Fail, Out},
    turn::TurnError,
    workspaceCollab::WorkspaceHub,
    workspaceToolkit::{ClientGrantSpec, GrantView, tokenEnv},
};
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use bytes::Bytes;
use coda_work::WorkspaceToolSubset;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

const maxNameChars: usize = 60;
const maxWorkspaces: usize = 64;

fn bad(message: &str) -> Fail {
    TurnError { status: StatusCode::BAD_REQUEST, message: message.to_owned(), code: Some("INVALID_INPUT".to_owned()) }.into()
}

fn conflict(message: String) -> Fail {
    TurnError { status: StatusCode::CONFLICT, message, code: Some("CONFLICT".to_owned()) }.into()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    /// 当前 `/mcp` 地址（端口随 Coda 重启变化，HTTP 客户端需重新填写；stdio 方式不受影响）。
    url: Option<String>,
    command: Option<String>,
    args: Vec<String>,
    tokenEnv: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GrantIssued {
    grant: GrantView,
    token: String,
    connection: Connection,
}

pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    hub: &Arc<WorkspaceHub>,
    input: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<Out, Fail> {
    match op {
        Op::ToolkitEvents => Ok(events(hub)),
        Op::ToolkitApprovalsList => ok(hub.approvals().list()),
        Op::ToolkitApprovalsAnswer => {
            let approvalId = reqStr(input, "approvalId", 64)?;
            let choice = reqStr(input, "choice", 40)?;
            hub.approvals().answer(approvalId, choice).map_err(mapWorkError)?;
            ok(json!({ "answered": true }))
        }
        Op::ToolkitGrantsList => {
            let toolkit = control.workspaceToolkit();
            let (command, args) = toolkit.stdioEntry().map_or((None, Vec::new()), |(c, a)| (Some(c), a));
            ok(json!({
                "grants": toolkit.grants().listClients(),
                "catalog": toolkitCatalog(),
                "connection": Connection { url: toolkit.endpointUrl(), command, args, tokenEnv },
            }))
        }
        Op::ToolkitGrantsCreate => create(control, hub, input, cancel).await,
        Op::ToolkitGrantsRevoke => {
            let grantId = reqStr(input, "grantId", 80)?;
            let removed = control.workspaceToolkit().grants().revoke(grantId).map_err(conflict)?;
            if !removed {
                return Err(TurnError { status: StatusCode::NOT_FOUND, message: "授权不存在或已吊销".to_owned(), code: Some("NOT_FOUND".to_owned()) }.into());
            }
            ok(json!({ "revoked": true }))
        }
        _ => Err(TurnError::new(StatusCode::NOT_FOUND, "未知的协作空间工具包接口").into()),
    }
}

async fn create(
    control: &Arc<Control>,
    hub: &Arc<WorkspaceHub>,
    input: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<Out, Fail> {
    let name = reqStr(input, "name", maxNameChars)?.to_owned();
    if name.chars().any(char::is_control) {
        return Err(bad("授权名称须为 1～60 个可见字符"));
    }
    if !reqBool(input, "acceptRisk")? {
        return Err(bad("请先确认剩余风险说明"));
    }
    let subsets: BTreeSet<WorkspaceToolSubset> = match input.get("subsets") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| serde_json::from_value::<WorkspaceToolSubset>(item.clone()).map_err(|_| bad("工具子集无效")))
            .collect::<Result<_, _>>()?,
        _ => return Err(bad("至少选择一个工具子集")),
    };
    if subsets.is_empty() || !subsets.iter().all(|s| WorkspaceToolSubset::grantable.contains(s)) {
        return Err(bad("至少选择一个可授权的工具子集"));
    }
    let workspaces = match input.get("workspaces") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => {
            let known: BTreeSet<String> = hub
                .adapter()
                .listWorkspaces(cancel)
                .await
                .map_err(mapWorkError)?
                .into_iter()
                .map(|w| w.workspaceId)
                .collect();
            let picked: BTreeSet<String> = items.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            if picked.is_empty() || picked.len() > maxWorkspaces || !picked.iter().all(|id| known.contains(id)) {
                return Err(bad("空间范围须是已登记空间中的至少一个"));
            }
            Some(picked.into_iter().collect())
        }
        Some(_) => return Err(bad("空间范围格式无效")),
    };
    let localRoot = match optStr(input, "directory", 4096)? {
        None => None,
        Some(dir) => {
            let path = std::path::Path::new(dir);
            let canonical = std::fs::canonicalize(path).ok().filter(|p| path.is_absolute() && p.is_dir());
            Some(canonical.ok_or_else(|| bad("本机目录须是存在的绝对路径"))?)
        }
    };
    if subsets.contains(&WorkspaceToolSubset::Files) && localRoot.is_none() {
        return Err(bad("勾选「本机文件上传」时须指定本机目录"));
    }
    let toolkit = control.workspaceToolkit();
    let (grant, token) = toolkit
        .grants()
        .issueClient(ClientGrantSpec { name, subsets: subsets.into_iter().collect(), workspaces, localRoot })
        .map_err(conflict)?;
    let view = toolkit
        .grants()
        .listClients()
        .into_iter()
        .find(|g| g.grantId == grant.grantId)
        .ok_or_else(|| conflict("授权已签发但读取失败，请刷新列表".to_owned()))?;
    let (command, args) = toolkit.stdioEntry().map_or((None, Vec::new()), |(c, a)| (Some(c), a));
    ok(GrantIssued {
        grant: view,
        token: token.to_string(),
        connection: Connection { url: toolkit.endpointUrl(), command, args, tokenEnv },
    })
}

/// 外部授权收件箱事件流（SSE）：首帧为当前全部待批，之后推送 `approval` / `approvalResolved`；连接即「主人在线」。
fn events(hub: &Arc<WorkspaceHub>) -> Out {
    let approvals = hub.approvals().clone();
    let (guard, rx, pending) = approvals.subscribe();
    let snapshot = json!({ "type": "snapshot", "approvals": pending });
    let stream = futures_util::stream::unfold(
        (guard, rx, tokio::time::interval(Duration::from_secs(20)), Some(snapshot), approvals),
        |(guard, mut rx, mut heartbeat, first, approvals)| async move {
            if let Some(frame) = first {
                heartbeat.reset();
                return Some((
                    Ok::<Bytes, std::convert::Infallible>(Bytes::from(format!("data: {frame}\n\n"))),
                    (guard, rx, heartbeat, None, approvals),
                ));
            }
            loop {
                tokio::select! {
                    _ = heartbeat.tick() => {
                        return Some((Ok(Bytes::from_static(b": keepalive\n\n")), (guard, rx, heartbeat, None, approvals)));
                    }
                    next = rx.recv() => match next {
                        Ok(frame) => {
                            return Some((Ok(Bytes::from(format!("data: {frame}\n\n"))), (guard, rx, heartbeat, None, approvals)));
                        }
                        // 页面读得慢、事件被挤掉时补发一帧当前快照，页面以快照为准，不漏卡也不留已撤的卡。
                        Err(RecvError::Lagged(_)) => {
                            let frame = json!({ "type": "snapshot", "approvals": approvals.list() });
                            return Some((Ok(Bytes::from(format!("data: {frame}\n\n"))), (guard, rx, heartbeat, None, approvals)));
                        }
                        Err(RecvError::Closed) => return None,
                    }
                }
            }
        },
    );
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Out::Raw(response)
}

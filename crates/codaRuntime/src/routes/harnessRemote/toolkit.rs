//! 远程工具包对外开放的路由（设计 harnessRemoteToolkitDesign §4、§5）：外部授权收件箱的作答，与对外 MCP 授权的签发、列表与吊销。
//! 与其他远程路由一样先过 `devicePolicy` 与严格本机守卫；令牌明文只在签发响应里出现一次。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{Control, Fail, Out, data, invalidBody, ok, remoteFail};
use crate::{
    harnessToolkit::{ClientGrantSpec, GrantView, Subset},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_harness::remote::RemoteHub;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const maxNameChars: usize = 60;
const maxHosts: usize = 64;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ApprovalReply {
    choice: String,
}

pub(super) fn answer(hub: &RemoteHub, approvalId: &str, reply: ApprovalReply) -> Result<Out, Fail> {
    hub.toolkitApprovals().answer(approvalId, &reply.choice).map_err(remoteFail)?;
    ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GrantCreate {
    name: String,
    subsets: Vec<Subset>,
    /// 主机范围；省略或 `null` 为全部主机。
    #[serde(default)]
    hosts: Option<Vec<String>>,
    /// 本机工程目录（上传、附加文件与下载落点的范围）。
    directory: String,
    /// 主人已勾选剩余风险说明（外部 Agent 自己的本机工具不归 Coda 管）。
    acceptRisk: bool,
}

/// 外部客户端的接入方式（不含令牌；令牌另在 `token` 字段，只出现这一次）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    /// 当前 `/mcp` 地址（端口随 Coda 重启变化，HTTP 客户端需重新填写；stdio 方式不受影响）。
    url: Option<String>,
    /// stdio 桥：可执行文件与参数（经运行信息文件找到当前端口，令牌从 `tokenEnv` 环境变量读）。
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

fn bad(message: &str) -> Fail {
    TurnError { status: StatusCode::BAD_REQUEST, message: message.to_owned(), code: Some("INVALID_INPUT".to_owned()) }.into()
}

fn conflict(message: String) -> Fail {
    TurnError { status: StatusCode::CONFLICT, message, code: Some("CONFLICT".to_owned()) }.into()
}

fn view(control: &Control, grantId: &str) -> Option<GrantView> {
    control.harnessToolkit().grants().listClients().into_iter().find(|g| g.grantId == grantId)
}

pub(super) fn list(control: &Control) -> Result<Out, Fail> {
    data(&control.harnessToolkit().grants().listClients())
}

pub(super) async fn create(control: &Control, hub: &RemoteHub, request: GrantCreate) -> Result<Out, Fail> {
    let name = request.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > maxNameChars || name.chars().any(char::is_control) {
        return Err(bad("授权名称须为 1～60 个字符"));
    }
    if !request.acceptRisk {
        return Err(bad("请先确认剩余风险说明"));
    }
    let subsets: Vec<Subset> = request.subsets.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
    if subsets.is_empty() {
        return Err(bad("至少选择一个工具子集"));
    }
    let hosts = match request.hosts {
        None => None,
        Some(list) => {
            let known: BTreeSet<String> = hub.listHosts().await.map_err(remoteFail)?.hosts.into_iter().map(|h| h.hostId).collect();
            let picked: BTreeSet<String> = list.into_iter().collect();
            if picked.is_empty() || picked.len() > maxHosts || !picked.iter().all(|h| known.contains(h)) {
                return Err(bad("主机范围须是已保存主机中的至少一台"));
            }
            Some(picked.into_iter().collect())
        }
    };
    let localRoot = coda_harness::validateCodingDirectory(&request.directory).map_err(|_| bad("工程目录须是存在的本机绝对路径"))?;
    let toolkit = control.harnessToolkit();
    let (grant, token) = toolkit
        .grants()
        .issueClient(ClientGrantSpec { name, subsets, hosts, localRoot })
        .map_err(conflict)?;
    let grant = view(control, &grant.grantId).ok_or_else(invalidBody)?;
    let (command, args) = toolkit.stdioEntry().map_or((None, Vec::new()), |(c, a)| (Some(c), a));
    data(&GrantIssued {
        grant,
        token: token.to_string(),
        connection: Connection { url: toolkit.endpointUrl(), command, args, tokenEnv: crate::harnessToolkit::tokenEnv },
    })
}

pub(super) fn revoke(control: &Control, grantId: &str) -> Result<Out, Fail> {
    let removed = control.harnessToolkit().grants().revoke(grantId).map_err(conflict)?;
    if !removed {
        return Err(TurnError { status: StatusCode::NOT_FOUND, message: "授权不存在或已吊销".to_owned(), code: Some("NOT_FOUND".to_owned()) }.into());
    }
    ok()
}

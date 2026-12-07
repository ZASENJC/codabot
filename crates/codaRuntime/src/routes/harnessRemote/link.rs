//! 远程联调路由（设计 harnessRemoteLinkDesign §3、§9）：`/link` 与 `/sync/bindings/:bindingId/link*`，
//! 以及宿主为联调提供的能力（[`RuntimeLinkHost`]：本机命令执行与密钥特征扫描）。

use super::{Fail, Op, Out, data, ok, remoteFail, required};
use axum::{body::Body, http::request::Parts};
use coda_harness::remote::{
    LinkHost, LinkRunOutcome, LinkRunRequest, RemoteHub,
    linkApi::{LinkEnableRequest, LinkSettings},
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopRunRequest {
    reqId: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MessageRequest {
    messageId: String,
}

/// `GET /link`：全部开启中的联调与来信（页面挂载时补齐）。
pub(super) fn list(hub: &RemoteHub) -> Result<Out, Fail> {
    data(&json!({ "links": hub.linkList(), "messages": hub.linkMessages() }))
}

/// `/sync/bindings/:bindingId/link*`。
pub(super) async fn handle(op: Op, hub: &RemoteHub, id: &str, parts: &Parts, body: Body) -> Result<Out, Fail> {
    match op {
        Op::LinkStatus => data(&hub.linkStatus(id)),
        Op::LinkAudit => data(&hub.linkAudit(id)),
        Op::LinkEnable => {
            let request: LinkEnableRequest = required(op, parts, body).await?;
            data(&hub.linkEnable(id, request).await.map_err(remoteFail)?)
        }
        Op::LinkUpdate => {
            let settings: LinkSettings = required(op, parts, body).await?;
            data(&hub.linkUpdate(id, settings).map_err(remoteFail)?)
        }
        Op::LinkDisable => {
            hub.linkDisable(id).await.map_err(remoteFail)?;
            ok()
        }
        Op::LinkResume => {
            hub.linkResume(id).map_err(remoteFail)?;
            ok()
        }
        Op::LinkStopRun => {
            let request: StopRunRequest = required(op, parts, body).await?;
            hub.linkStopRun(id, &request.reqId).map_err(remoteFail)?;
            ok()
        }
        Op::LinkDeleteMessage => {
            let request: MessageRequest = required(op, parts, body).await?;
            hub.linkDeleteMessage(id, &request.messageId).map_err(remoteFail)?;
            ok()
        }
        _ => Err(super::invalidBody()),
    }
}

/// 宿主为远程联调提供的能力：远端触发的本机命令与 Work 回合的终端命令同一套进程组与环境清理，并计入全机后台进程上限。
pub(crate) struct RuntimeLinkHost;

impl LinkHost for RuntimeLinkHost {
    fn secretHits(&self, text: &str) -> Vec<String> {
        crate::harnessToolkit::secretHits([text])
    }

    fn run(&self, request: LinkRunRequest, output: &mut dyn FnMut(&[u8]), cancelled: &dyn Fn() -> bool) -> LinkRunOutcome {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            use crate::shell::StreamEnd;
            let _slot = match crate::shell::services::reserveExternal() {
                Ok(slot) => slot,
                Err(message) => return LinkRunOutcome::Failed(message),
            };
            match crate::shell::runStream(&request.command, &request.cwd, request.timeoutSecs, output, cancelled) {
                Ok(StreamEnd::Exited(code)) => LinkRunOutcome::Exited(code),
                Ok(StreamEnd::TimedOut(secs)) => LinkRunOutcome::TimedOut(secs),
                Ok(StreamEnd::Idle) => LinkRunOutcome::Idle,
                Ok(StreamEnd::Cancelled) => LinkRunOutcome::Cancelled,
                Err(error) => LinkRunOutcome::Failed(error.to_string()),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        {
            let _ = (request, output, cancelled);
            LinkRunOutcome::Failed("这个平台不支持执行本机命令".to_owned())
        }
    }
}

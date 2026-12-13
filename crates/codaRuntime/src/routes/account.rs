//! 账号：登录发起、轮询、状态、退出与权益。令牌与刷新都在 `DesktopAccountAuthority` 内，不经过本模块。
use super::{Control, Fail, Reply, Shared, strictObject};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::http::StatusCode;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountError, PollOutcome},
    oidc::Tenant,
};
use serde_json::{Map, Value};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Status,
    Start,
    Poll,
    Me,
    Logout,
    Entitlement,
}

pub(super) fn fail(error: DesktopAccountError) -> Fail {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    TurnError {
        status,
        message: if status.is_server_error() {
            "服务暂时不可用，请稍后再试".into()
        } else {
            error.message().to_owned()
        },
        code: Some(error.code().into()),
    }
    .into()
}

fn authority(control: &Control) -> Result<&Arc<DesktopAccountAuthority>, Fail> {
    control.account.as_ref().ok_or_else(|| {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "客户端 SSO 服务地址不能为空",
        )
        .into()
    })
}

fn tenant(input: &Map<String, Value>) -> Result<Option<Tenant>, Fail> {
    strictObject(input, &["siteId"])?;
    match input.get("siteId") {
        None => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|_| super::invalidField("siteId")),
    }
}

fn view<T: serde::Serialize>(value: &T) -> Result<Value, Fail> {
    serde_json::to_value(value).map_err(|_| super::unavailable())
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    shared: &Shared<'_>,
    input: &Map<String, Value>,
) -> Reply {
    let hint = tenant(input)?;
    let account = authority(control)?;
    // 状态查询覆盖已有登录的升级场景，登录回调覆盖首次授权。认领失败不能覆盖旧归属。
    let data = match op {
        Op::Status => view(&account.status().await.map_err(fail)?)?,
        Op::Start => view(&account.start(hint).await.map_err(fail)?)?,
        Op::Me => view(&account.me().await.map_err(fail)?)?,
        Op::Poll => {
            let outcome = account.poll().await.map_err(fail)?;
            if let PollOutcome::Pending { completing } = outcome {
                let progress = coda_contracts::ClientLoginProgress {
                    state: "pending".into(),
                    completing: Some(completing),
                    message: None,
                };
                return Ok((view(&progress)?, "成功"));
            }
            if matches!(
                outcome,
                PollOutcome::Authenticated {
                    completed: Some(true),
                    ..
                }
            ) {
                #[cfg(feature = "harness")]
                { control.harnessRelay.reset(); control.botRelay.reset(); }
                control.shell.activateWindow();
                control.shell.accountChanged().await;
                if let Some(rc) = control.remoteClient() {
                    rc.onAccountChanged();
                }
            }
            view(&outcome)?
        }
        Op::Logout => {
            #[cfg(feature = "harness")]
            { control.harnessRelay.reset(); control.botRelay.reset(); }
            let result = account.logout().await;
            control.shell.accountChanged().await;
            if let Some(rc) = control.remoteClient() {
                rc.onAccountChanged();
            }
            view(&result.map_err(fail)?)?
        }
        Op::Entitlement => {
            // 接力与配对设备只看自己登录的租户，不能指定站点。
            let site = matches!(shared.context.source, RequestSource::Local)
                .then_some(hint)
                .flatten();
            view(
                &account
                    .siteEntitlement(site)
                    .await
                    .map_err(fail)?
                    .entitlement,
            )?
        }
    };
    if control.nativeBot
        && (matches!(op, Op::Status) && data["signedIn"] == true
            || matches!(op, Op::Poll) && data["state"] == "authenticated")
        && let Ok(view) = account.currentAccount().await
        && let Some(snapshot) = view.snapshot {
        let _ = crate::continuity::claim(&control.data, &snapshot);
    }
    Ok((data, "成功"))
}

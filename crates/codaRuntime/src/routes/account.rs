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
    Space,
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
    let account = authority(control)?;
    let localOwner = !shared.context.agentOperation
        && super::guard::strictLocalWith(shared.context, "仅本机主人可切换空间").is_ok();
    let hint = if op == Op::Space { None } else { tenant(input)? };
    // 状态查询覆盖已有登录的升级场景，登录回调覆盖首次授权。认领失败不能覆盖旧归属。
    let mut data = match op {
        Op::Status => view(&account.status().await.map_err(fail)?)?,
        Op::Space => {
            let Some(space) = control.botSpace.as_ref().filter(|_| localOwner) else {
                return Err(TurnError::forbidden("仅本机主人可切换空间").into());
            };
            strictObject(input, &["revision"])?;
            let request: coda_contracts::ClientBotSpaceChange =
                serde_json::from_value(Value::Object(input.clone())).map_err(|_| super::invalidField("revision"))?;
            let current = account.currentAccount().await.map_err(fail)?;
            let snapshot = current.snapshot.as_ref();
            if space.state(snapshot, Some(&request.revision))?.is_none() {
                return Err(TurnError::new(StatusCode::CONFLICT, "请重新打开账号设置后再选择空间").into());
            }
            return Ok((view(&space.state(snapshot, None)?)?, "成功"));
        }
        Op::Start => view(&account.start(hint).await.map_err(fail)?)?,
        Op::Me => view(&account.me().await.map_err(fail)?)?,
        Op::Poll => {
            let outcome = account.poll().await.map_err(fail)?;
            if let PollOutcome::Pending { completing } = outcome {
                let progress = coda_contracts::ClientLoginProgress {
                    state: "pending".into(),
                    completing: Some(completing),
                    message: None,
                    bot_ownership: None,
                    bot_space: None,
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
        && (op == Op::Status || op == Op::Poll && data["state"] == "authenticated")
        && let Ok(view) = account.currentAccount().await
    {
        // 账号状态也允许接力及配对设备读取。归属提示只给本机真人，且与这次返回的账号一致。
        let snapshot = view.snapshot.as_ref().filter(|s| {
            data["user"]["id"] == s.userId && data["user"]["tenant"] == s.tenant.asStr()
        });
        if let Some(snapshot) = snapshot
            && let Some(owner) = crate::continuity::loginOwnership(
                &control.data, snapshot, view.user.as_ref().filter(|_| localOwner),
            )
        {
            data["botOwnership"] = serde_json::json!(owner);
        }
        if localOwner && (snapshot.is_some() || data["signedIn"] == false && !view.signedIn)
            && let Some(space) = &control.botSpace
            && let Ok(Some(state)) = space.state(snapshot, None)
        {
            data["botSpace"] = serde_json::json!(state);
        }
    }
    Ok((data, "成功"))
}

//! 工作区占用：认领、续期与释放。占用表是进程内唯一权威（`coda_core::lease`），本模块只做 HTTP 适配。
use super::{Control, Fail, Reply, Shared, strictObject, workspace};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::http::StatusCode;
use coda_core::{
    lease::{LeaseOutcome, Leases},
    storage::StorageError,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Claim,
    Heartbeat,
    Release,
}

fn conflict(code: &str, message: String) -> Fail {
    TurnError {
        status: StatusCode::CONFLICT,
        message,
        code: Some(code.into()),
    }
    .into()
}

fn storage(error: StorageError) -> Fail {
    TurnError {
        status: StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        message: "工作区占用校验失败".into(),
        code: Some(error.code().into()),
    }
    .into()
}

// 续约时读写 `.coda/lease.{lock,json}` 出错只说明这一拍没续上，不说明占用已丢：回 503，页面忽略并在下一拍重试。
// ACT: 服务端不重试（杀软或网盘同步短暂占用 `lease.json` 致 Windows `winRenameAt` 改名失败、睡眠唤醒后网络盘未就绪、取锁失败等都直接回 503）；
// 连续续不上超过 90 秒有效期后他端可直接领取，本端下一拍按对方占用失去。
fn renewUnavailable(error: StorageError) -> Fail {
    TurnError {
        status: StatusCode::SERVICE_UNAVAILABLE,
        message: "暂时无法续约项目占用，稍后自动重试".into(),
        code: Some(error.code().into()),
    }
    .into()
}

fn label(source: &RequestSource) -> &'static str {
    match source {
        RequestSource::Relay(_) => "线上 Web 接力",
        RequestSource::Paired(_) => "设备互联的其他设备",
        RequestSource::Local => "本机桌面客户端",
    }
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    shared: &Shared<'_>,
    input: &Map<String, Value>,
) -> Reply {
    strictObject(
        input,
        if op == Op::Claim {
            &["directory", "clientId", "force"]
        } else {
            &["directory", "clientId"]
        },
    )?;
    let directory = super::text(input, "directory", 1, 4096)?;
    let client = super::text(input, "clientId", 36, 36)?;
    if Uuid::parse_str(client).is_err() || client.len() != 36 {
        return Err(super::invalidField("clientId"));
    }
    let force = match input.get("force") {
        None => false,
        Some(Value::Bool(value)) if op == Op::Claim => *value,
        Some(_) => return Err(super::invalidField("force")),
    };
    super::guard::appRequest(shared.context)?;
    workspace::avatarDirectoryGuard(&control.bots, shared.context, directory)?;
    let (data, bots) = (control.data.clone(), control.bots.clone());
    let (context, directory, client) = (
        shared.context.clone(),
        directory.to_owned(),
        client.to_owned(),
    );
    let name = label(&shared.context.source);
    let dir = tokio::task::spawn_blocking(move || {
        workspace::resolveWorkspace(&data, &bots, &context, &directory)
    })
    .await
    .map_err(|_| storage(StorageError::Invalid))??;

    match op {
        Op::Claim => {
            let turns = control.turns().cloned();
            tokio::task::spawn_blocking(move || -> Reply {
                let lease = Leases::openWithLabel(&dir, &client, name).map_err(storage)?;
                match lease.claimDetailed(force).map_err(storage)? {
                    LeaseOutcome::Granted { expiresAt } => {
                        if let Some(turns) = turns.as_ref() {
                            turns.revokeWorkspace(&dir, &client);
                        }
                        Ok((json!({"expiresAt": expiresAt}), "成功"))
                    }
                    LeaseOutcome::Held { holderLabel } => Err(conflict(
                        "leaseHeld",
                        holderLabel.map_or("项目正在其他客户端中打开".into(), |l| {
                            format!("项目正在“{l}”中打开")
                        }),
                    )),
                    LeaseOutcome::Lost { .. } => Err(storage(StorageError::Lost)),
                }
            })
            .await
            .map_err(|_| storage(StorageError::Invalid))?
        }
        Op::Heartbeat => tokio::task::spawn_blocking(move || -> Reply {
            match Leases::open(&dir, &client)
                .map_err(storage)?
                .renewDetailed()
                .map_err(renewUnavailable)?
            {
                LeaseOutcome::Granted { expiresAt } => {
                    Ok((json!({"expiresAt": expiresAt}), "成功"))
                }
                // `holderLabel` 为空表示没有可显示的持有方：本端被吊销、占用被清除，或被无标签身份领走。
                // ACT: 未带 `x-coda-lease` 的后台请求以宿主 `sessionClient` 在页面占用过期后静默领取同一目录时也落在这里，不在本次修复范围。
                LeaseOutcome::Lost { holderLabel } => Err(conflict(
                    "leaseLost",
                    holderLabel.map_or(
                        "项目占用已失效，请重新打开项目".into(),
                        |l| format!("项目已在“{l}”中打开，本端已停止编辑"),
                    ),
                )),
                LeaseOutcome::Held { .. } => Err(storage(StorageError::Held)),
            }
        })
        .await
        .map_err(|_| storage(StorageError::Invalid))?,
        Op::Release => {
            if let Some(turns) = control.turns() {
                turns.detachWorkspace(&dir, &client).await;
            }
            tokio::task::spawn_blocking(move || -> Reply {
                Leases::open(&dir, &client).map_err(storage)?.release();
                Ok((json!({"released": true}), "成功"))
            })
            .await
            .map_err(|_| storage(StorageError::Invalid))?
        }
    }
}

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
    let desktopHost = control.desktopHost.clone();
    let reqSource = shared.context.source.clone();
    let name = label(&shared.context.source);
    tokio::task::spawn_blocking(move || -> Reply {
        let dir = workspace::resolveWorkspace(&data, &bots, &context, &directory)?;
        match op {
            Op::Claim => {
                let lease = Leases::openWithLabel(&dir, &client, name).map_err(storage)?;
                match lease.claimDetailed(force) {
                    LeaseOutcome::Granted { expiresAt } => {
                        desktopHost.recordClaimedLease(&dir, &reqSource, &client);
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
            }
            Op::Heartbeat => match Leases::open(&dir, &client)
                .map_err(storage)?
                .renewDetailed()
            {
                LeaseOutcome::Granted { expiresAt } => {
                    desktopHost.recordClaimedLease(&dir, &reqSource, &client);
                    Ok((json!({"expiresAt": expiresAt}), "成功"))
                }
                LeaseOutcome::Lost { holderLabel } => Err(conflict(
                    "leaseLost",
                    holderLabel.map_or(
                        "项目占用已失效，请重新打开项目".into(),
                        |l| format!("项目已在“{l}”中打开，本端已停止编辑"),
                    ),
                )),
                LeaseOutcome::Held { .. } => Err(storage(StorageError::Held)),
            },
            Op::Release => {
                Leases::open(&dir, &client).map_err(storage)?.release();
                desktopHost.clearClaimedLease(&dir, &reqSource, &client);
                Ok((json!({"released": true}), "成功"))
            }
        }
    })
    .await
    .map_err(|_| storage(StorageError::Invalid))?
}

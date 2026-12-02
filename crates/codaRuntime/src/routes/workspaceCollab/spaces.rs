use super::{
    Op, mapWorkError, ok, optBool, optI64, optRawStr, optStr, reqBool, reqStr, reqWorkspaceId,
};
use crate::{
    routes::{Caller, Control, Fail, Out, invalidField, resolveWorkspace, workspace::avatarDirectoryGuard},
    turn::TurnError,
    workspaceCollab::WorkspaceHub,
};
use coda_work::{CfDeployParams, UpsertSpaceInput};
use serde_json::{Map, Value, json};
use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

fn resolveCreateTargetDir(
    control: &Control,
    caller: &Caller,
    rawDir: &str,
) -> Result<PathBuf, Fail> {
    let target = Path::new(rawDir);
    if !target.is_absolute() {
        return Err(invalidField("directory"));
    }
    avatarDirectoryGuard(&control.bots, caller, rawDir)?;
    let mut cur = target;
    while !cur.exists() {
        cur = cur
            .parent()
            .ok_or_else(|| TurnError::bad("目标目录缺少已存在的父文件夹"))?;
    }
    let authAnchor = resolveWorkspace(&control.data, &control.bots, caller, &cur.to_string_lossy())?;
    let tail = target
        .strip_prefix(cur)
        .map_err(|_| TurnError::bad("目录路径解析失败"))?;
    for c in tail.components() {
        match c {
            Component::Normal(_) => {}
            _ => return Err(TurnError::bad("子目录名不能包含非法路径段").into()),
        }
    }
    Ok(authAnchor.join(tail))
}

pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    caller: &Caller,
    hub: &Arc<WorkspaceHub>,
    input: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<Out, Fail> {
    let adapter = hub.adapter();
    match op {
        Op::List => {
            let workspaces = adapter.listWorkspaces(cancel).await.map_err(mapWorkError)?;
            ok(json!({ "workspaces": workspaces }))
        }
        Op::CreateLocal => {
            let dirRaw = reqStr(input, "directory", 4096)?;
            let name = reqStr(input, "name", 120)?;
            let targetDir = resolveCreateTargetDir(control, caller, dirRaw)?;
            let workspace = adapter
                .createLocalWorkspace(&targetDir, name)
                .map_err(mapWorkError)?;
            ok(json!({ "workspace": workspace }))
        }
        Op::OpenLocal => {
            let dirRaw = reqStr(input, "directory", 4096)?;
            avatarDirectoryGuard(&control.bots, caller, dirRaw)?;
            let canon = resolveWorkspace(&control.data, &control.bots, caller, dirRaw)?;
            let workspace = adapter.openLocalWorkspace(&canon).map_err(mapWorkError)?;
            ok(json!({ "workspace": workspace }))
        }
        Op::ConnectOnline => {
            let workerOrigin = reqStr(input, "workerOrigin", 512)?;
            let mode = reqStr(input, "mode", 32)?;
            let workspace = match mode {
                "invite" => {
                    let inviteCode = reqRawStrOrTrim(input, "inviteCode", 512)?;
                    let displayName = optStr(input, "displayName", 80)?.unwrap_or("成员");
                    adapter
                        .connectRemoteByInvite(
                            workerOrigin,
                            Zeroizing::new(inviteCode),
                            displayName,
                            cancel,
                        )
                        .await
                        .map_err(mapWorkError)?
                }
                "token" => {
                    let memberToken = reqRawStrOrTrim(input, "memberToken", 1024)?;
                    adapter
                        .connectRemoteByToken(workerOrigin, Zeroizing::new(memberToken), cancel)
                        .await
                        .map_err(mapWorkError)?
                }
                "bootstrap" => {
                    let adminSecret = reqRawStrOrTrim(input, "adminSecret", 1024)?;
                    let workspaceName = reqStr(input, "workspaceName", 120)?;
                    let displayName = optStr(input, "displayName", 80)?.unwrap_or("所有者");
                    let rotateOwnerToken = optBool(input, "rotateOwnerToken")?.unwrap_or(false);
                    adapter
                        .bootstrapAndSaveRemoteWithRotate(
                            workerOrigin,
                            Zeroizing::new(adminSecret),
                            workspaceName,
                            displayName,
                            rotateOwnerToken,
                            cancel,
                        )
                        .await
                        .map_err(mapWorkError)?
                }
                _ => return Err(invalidField("mode")),
            };
            ok(json!({ "workspace": workspace }))
        }
        Op::SwitchOrigin => {
            let wsId = reqWorkspaceId(input)?;
            let newOrigin = reqStr(input, "newWorkerOrigin", 512)?;
            let workspace = adapter
                .switchRemoteWorkerOrigin(&wsId, newOrigin, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "workspace": workspace }))
        }
        Op::Remove => {
            let wsId = reqWorkspaceId(input)?;
            let removed = adapter.removeWorkspace(&wsId).map_err(mapWorkError)?;
            ok(json!({ "removed": removed }))
        }
        Op::CfPreflight => {
            let token = reqRawStrOrTrim(input, "cfApiToken", 512)?;
            let accountId = optStr(input, "accountId", 128)?;
            let cardRequestId = optStr(input, "cardRequestId", 128)?;
            let res = hub
                .deployer()
                .preflight(Zeroizing::new(token), accountId, cancel)
                .await
                .map_err(mapWorkError)?;
            if res.ok
                && let Some(cardId) = cardRequestId
            {
                let _ = hub.cfCards().resolve(cardId, Ok(res.clone()));
            }
            ok(res)
        }
        Op::CfDeploy => {
            let sessionId = reqStr(input, "sessionId", 128)?;
            let workspaceName = reqStr(input, "workspaceName", 120)?;
            let workerName = reqStr(input, "workerName", 64)?;
            let enableR2 = reqBool(input, "enableR2")?;
            let ownerDisplayName = optStr(input, "ownerDisplayName", 80)?.map(str::to_owned);
            let d1DatabaseName = optStr(input, "d1DatabaseName", 80)?.map(str::to_owned);
            let r2BucketName = optStr(input, "r2BucketName", 80)?.map(str::to_owned);
            let cardRequestId = optStr(input, "cardRequestId", 128)?;
            let params = CfDeployParams {
                workspaceName: workspaceName.to_owned(),
                workerName: workerName.to_owned(),
                enableR2,
                ownerDisplayName,
                d1DatabaseName,
                r2BucketName,
            };
            let res = hub
                .deployer()
                .deploy(adapter, sessionId, params, cancel)
                .await
                .map_err(mapWorkError)?;
            if let Some(cardId) = cardRequestId {
                hub.cfCards().remove(cardId);
            }
            ok(res)
        }
        Op::CfAbort => {
            let sessionId = optStr(input, "sessionId", 128)?;
            let cardRequestId = optStr(input, "cardRequestId", 128)?;
            let mut aborted = false;
            if let Some(sid) = sessionId {
                aborted |= hub.deployer().abortSession(sid);
            }
            if let Some(cid) = cardRequestId {
                aborted |= hub.cfCards().abort(cid);
            }
            ok(json!({ "aborted": aborted }))
        }
        Op::Overview => {
            let wsId = reqWorkspaceId(input)?;
            let overview = adapter.getOverview(&wsId, cancel).await.map_err(mapWorkError)?;
            ok(overview)
        }
        Op::SpacesList => {
            let wsId = reqWorkspaceId(input)?;
            let spaces = adapter.listSpaces(&wsId, cancel).await.map_err(mapWorkError)?;
            ok(json!({ "spaces": spaces }))
        }
        Op::SpacesUpsert => {
            let wsId = reqWorkspaceId(input)?;
            let id = optStr(input, "id", 128)?.map(str::to_owned);
            let name = reqStr(input, "name", 120)?.to_owned();
            let kind = reqStr(input, "kind", 32)?.to_owned();
            let description = optRawStr(input, "description", 500)?.map(str::to_owned);
            let sortOrder = optI64(input, "sortOrder")?;
            let space = adapter
                .upsertSpace(
                    &wsId,
                    UpsertSpaceInput {
                        id,
                        name,
                        kind,
                        description,
                        sortOrder,
                    },
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "space": space }))
        }
        _ => Err(TurnError::bad("不支持的空间操作").into()),
    }
}

fn reqRawStrOrTrim(input: &Map<String, Value>, key: &str, max: usize) -> Result<String, Fail> {
    let raw = super::reqRawStr(input, key, 1, max)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalidField(key));
    }
    Ok(trimmed.to_owned())
}

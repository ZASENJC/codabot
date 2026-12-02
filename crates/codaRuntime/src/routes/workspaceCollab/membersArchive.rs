use super::{
    Op, mapWorkError, ok, optI64, optStr, optStrVec, reqStr, reqWorkspaceId,
};
use crate::{
    routes::{Caller, Control, Fail, Out, invalidField, workspace::avatarDirectoryGuard},
    turn::TurnError,
    workspaceCollab::WorkspaceHub,
};
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_work::WorkspaceRole;
use serde_json::{Map, Value, json};
use std::{path::Path, sync::Arc};
use tokio_util::sync::CancellationToken;

fn sniffAttachmentMime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"%PDF-") {
        return "application/pdf";
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return "image/png";
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return "image/jpeg";
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "image/gif";
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    "application/octet-stream"
}

fn safeAttachmentFilename(id: &str) -> String {
    let clean: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    if clean.is_empty() {
        "attachment.bin".to_owned()
    } else {
        clean
    }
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
        Op::MembersList => {
            let wsId = reqWorkspaceId(input)?;
            let members = adapter.listMembers(&wsId, cancel).await.map_err(mapWorkError)?;
            ok(json!({ "members": members }))
        }
        Op::MembersUpdate => {
            let wsId = reqWorkspaceId(input)?;
            let memberId = optStr(input, "id", 128)?
                .or(optStr(input, "memberId", 128)?)
                .ok_or_else(|| invalidField("id"))?;
            let role = match optStr(input, "role", 32)? {
                Some(raw) => Some(WorkspaceRole::parse(raw).ok_or_else(|| invalidField("role"))?),
                None => None,
            };
            let status = optStr(input, "status", 32)?;
            let displayName = optStr(input, "displayName", 80)?;
            let member = adapter
                .updateMember(&wsId, memberId, role, status, displayName, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "member": member }))
        }
        Op::InvitesList => {
            let wsId = reqWorkspaceId(input)?;
            let invites = adapter.listInvites(&wsId, cancel).await.map_err(mapWorkError)?;
            ok(json!({ "invites": invites }))
        }
        Op::InvitesCreate => {
            let wsId = reqWorkspaceId(input)?;
            let roleStr = reqStr(input, "role", 32)?;
            let role = WorkspaceRole::parse(roleStr).ok_or_else(|| invalidField("role"))?;
            let maxUses = optI64(input, "maxUses")?.unwrap_or(1).clamp(1, 1000);
            let expiresInHours = optI64(input, "expiresInHours")?
                .or(optI64(input, "expiresHours")?)
                .map(|v| v.clamp(1, 24 * 365));
            let val = adapter
                .createInvite(&wsId, role, maxUses, expiresInHours, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(val)
        }
        Op::InvitesRevoke => {
            let wsId = reqWorkspaceId(input)?;
            let id = optStr(input, "id", 128)?
                .or(optStr(input, "inviteId", 128)?)
                .ok_or_else(|| invalidField("id"))?;
            adapter
                .revokeInvite(&wsId, id, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "revoked": true }))
        }
        Op::AgentTokensList => {
            let wsId = reqWorkspaceId(input)?;
            let agentTokens = adapter
                .listAgentTokens(&wsId, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "agentTokens": agentTokens }))
        }
        Op::AgentTokensCreate => {
            let wsId = reqWorkspaceId(input)?;
            let name = reqStr(input, "name", 100)?;
            let scopes = optStrVec(input, "scopes", 16)?.ok_or_else(|| invalidField("scopes"))?;
            if scopes.is_empty() {
                return Err(invalidField("scopes"));
            }
            let val = adapter
                .createAgentToken(&wsId, name, &scopes, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(val)
        }
        Op::AgentTokensRevoke => {
            let wsId = reqWorkspaceId(input)?;
            let id = optStr(input, "id", 128)?
                .or(optStr(input, "tokenId", 128)?)
                .ok_or_else(|| invalidField("id"))?;
            adapter
                .revokeAgentToken(&wsId, id, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "revoked": true }))
        }
        Op::AttachmentsUpload => {
            let wsId = reqWorkspaceId(input)?;
            let spaceId = optStr(input, "spaceId", 128)?.unwrap_or("sp-general");
            let ownerType = reqStr(input, "ownerType", 32)?;
            let ownerId = reqStr(input, "ownerId", 128)?;
            let fileName = reqStr(input, "fileName", 240)?;
            let mime = reqStr(input, "mime", 120)?;
            let dataBase64 = super::reqRawStr(
                input,
                "dataBase64",
                1,
                coda_work::localStore::maxAttachmentBytes.div_ceil(3) * 4 + 32,
            )?;
            let bytes = STANDARD
                .decode(dataBase64.trim())
                .map_err(|_| invalidField("dataBase64"))?;
            let attachment = adapter
                .saveAttachment(
                    &wsId,
                    Some(spaceId),
                    ownerType,
                    ownerId,
                    fileName,
                    mime,
                    &bytes,
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "attachment": attachment }))
        }
        Op::AttachmentsRead => {
            let wsId = reqWorkspaceId(input)?;
            let attachmentId = reqStr(input, "attachmentId", 128)?;
            let bytes = adapter
                .readAttachment(&wsId, attachmentId, cancel)
                .await
                .map_err(mapWorkError)?;
            let mime = sniffAttachmentMime(&bytes);
            let safeName = safeAttachmentFilename(attachmentId);
            let mut resp = Response::new(Body::from(bytes));
            *resp.status_mut() = StatusCode::OK;
            resp.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
            resp.headers_mut().insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            let disp = if mime == "application/octet-stream" {
                format!("attachment; filename=\"{safeName}\"")
            } else {
                format!("inline; filename=\"{safeName}\"")
            };
            if let Ok(val) = HeaderValue::from_str(&disp) {
                resp.headers_mut().insert(header::CONTENT_DISPOSITION, val);
            }
            Ok(Out::Raw(resp))
        }
        Op::ArchiveExport => {
            let wsId = reqWorkspaceId(input)?;
            let bytes = adapter
                .exportPortableZip(&wsId, cancel)
                .await
                .map_err(mapWorkError)?;
            let safeWs: String = wsId
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .collect();
            let fileName = format!(
                "{}.codaWorkspace.zip",
                if safeWs.is_empty() { "workspace" } else { &safeWs }
            );
            if let Some(outputPath) = optStr(input, "outputPath", 4096)? {
                let target = Path::new(outputPath);
                if !target.is_absolute() {
                    return Err(invalidField("outputPath"));
                }
                avatarDirectoryGuard(&control.bots, caller, outputPath)?;
                coda_work::writeZipAtomic(target, &bytes).map_err(mapWorkError)?;
                ok(json!({
                    "savedPath": outputPath,
                    "fileName": fileName,
                }))
            } else {
                ok(json!({
                    "zipBase64": STANDARD.encode(&bytes),
                    "fileName": fileName,
                }))
            }
        }
        Op::ArchiveImport => {
            let targetWsId = optStr(input, "targetWorkspaceId", 128)?
                .or(optStr(input, "workspaceId", 128)?);
            let createLocalDir = optStr(input, "createLocalDir", 4096)?
                .or(optStr(input, "directory", 4096)?);
            let createLocalName = optStr(input, "createLocalName", 120)?
                .or(optStr(input, "name", 120)?);
            if targetWsId.is_none() && createLocalDir.is_none() {
                return Err(TurnError::bad("必须指定 targetWorkspaceId 或 createLocalDir").into());
            }
            let bytes = if let Some(b64) = optStr(
                input,
                "zipBase64",
                coda_work::maxArchiveBytes.div_ceil(3) * 4 + 32,
            )? {
                let decoded = STANDARD
                    .decode(b64)
                    .map_err(|_| invalidField("zipBase64"))?;
                if decoded.len() > coda_work::maxArchiveBytes {
                    return Err(TurnError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "归档包大小超过上限",
                    )
                    .into());
                }
                decoded
            } else if let Some(zipPath) = optStr(input, "zipPath", 4096)? {
                let p = Path::new(zipPath);
                if !p.is_absolute() {
                    return Err(invalidField("zipPath"));
                }
                avatarDirectoryGuard(&control.bots, caller, zipPath)?;
                coda_work::readZipBounded(p).map_err(mapWorkError)?
            } else {
                return Err(TurnError::bad("必须提供 zipBase64 或 zipPath").into());
            };

            if let Some(tid) = targetWsId {
                let imported = adapter
                    .importPortableZipIntoRemote(tid, &bytes, cancel)
                    .await
                    .map_err(mapWorkError)?;
                let overview = adapter.getOverview(tid, cancel).await.map_err(mapWorkError)?;
                ok(json!({
                    "workspace": overview.workspace,
                    "imported": imported,
                }))
            } else {
                let dirRaw = createLocalDir.expect("checked above");
                let dir = Path::new(dirRaw);
                if !dir.is_absolute() {
                    return Err(invalidField("createLocalDir"));
                }
                avatarDirectoryGuard(&control.bots, caller, dirRaw)?;
                let workspace = adapter
                    .importPortableZipIntoLocal(dir, createLocalName, &bytes)
                    .map_err(mapWorkError)?;
                ok(json!({
                    "workspace": workspace,
                    "imported": { "mode": "local" },
                }))
            }
        }
        Op::CacheSync => {
            let wsId = reqWorkspaceId(input)?;
            let workspace = adapter
                .syncOfflineCache(&wsId, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({
                "syncedAt": coda_work::nowEpochMs(),
                "workspace": workspace,
            }))
        }
        _ => Err(TurnError::bad("不支持的成员、归档或缓存操作").into()),
    }
}

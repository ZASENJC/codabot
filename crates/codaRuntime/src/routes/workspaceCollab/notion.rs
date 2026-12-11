use super::{Op, mapWorkError, ok, optBool, optStr, reqStr, reqWorkspaceId};
use crate::{
    routes::{Caller, Control, Fail, Out, invalidField, workspace::avatarDirectoryGuard},
    turn::TurnError,
    workspaceCollab::WorkspaceHub,
};
use axum::http::StatusCode;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_work::{
    NotionDuplicatePolicy, NotionImportRequest, NotionImportSelection, NotionImportTarget,
    maxNotionZipBytes,
};
use serde_json::{Map, Value, json};
use std::{path::Path, sync::Arc};
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

const maxNotionSelections: usize = 5000;

fn takeZeroizingToken(input: &mut Map<String, Value>, key: &str, max: usize) -> Result<Zeroizing<String>, Fail> {
    let mut raw = match input.remove(key) {
        Some(Value::String(s)) => s,
        _ => return Err(invalidField(key)),
    };
    let trimmed = raw.trim();
    let count = trimmed.encode_utf16().count();
    if count < 1 || count > max {
        raw.zeroize();
        return Err(invalidField(key));
    }
    let out = Zeroizing::new(trimmed.to_owned());
    raw.zeroize();
    Ok(out)
}

fn parseTarget(raw: &str) -> Option<NotionImportTarget> {
    match raw {
        "doc" => Some(NotionImportTarget::Doc),
        "runbook" => Some(NotionImportTarget::Runbook),
        "todo" => Some(NotionImportTarget::Todo),
        "skip" => Some(NotionImportTarget::Skip),
        _ => None,
    }
}

fn parseDuplicatePolicy(raw: Option<&str>) -> Result<NotionDuplicatePolicy, Fail> {
    match raw {
        None | Some("skipExisting") => Ok(NotionDuplicatePolicy::SkipExisting),
        Some("updateExisting") => Ok(NotionDuplicatePolicy::UpdateExisting),
        Some("createNew") => Ok(NotionDuplicatePolicy::CreateNew),
        Some(_) => Err(invalidField("duplicatePolicy")),
    }
}

fn parseSelections(input: &Map<String, Value>) -> Result<Vec<NotionImportSelection>, Fail> {
    let Some(val) = input.get("selections") else {
        return Ok(Vec::new());
    };
    let Some(arr) = val.as_array() else {
        return Err(invalidField("selections"));
    };
    if arr.len() > maxNotionSelections {
        return Err(invalidField("selections"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else {
            return Err(invalidField("selections"));
        };
        let Some(id) = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 256)
        else {
            return Err(invalidField("selections"));
        };
        let Some(targetRaw) = obj.get("target").and_then(Value::as_str) else {
            return Err(invalidField("selections"));
        };
        let Some(target) = parseTarget(targetRaw) else {
            return Err(invalidField("selections"));
        };
        out.push(NotionImportSelection {
            id: id.to_owned(),
            target,
        });
    }
    Ok(out)
}

pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    caller: &Caller,
    hub: &Arc<WorkspaceHub>,
    input: &mut Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<Out, Fail> {
    let adapter = hub.adapter();
    let notion = hub.notion();
    if op != Op::NotionAbort && !crate::builtinTools::isEnabled(&control.data, "notionImport") {
        return Err(TurnError::forbidden(
            "Notion 导入插件已停用，请在「设置 → 插件与 MCP → 插件市场」或 Coda for Work 设置中开启",
        )
        .into());
    }
    match op {
        Op::NotionApiConnect => {
            let token = takeZeroizingToken(input, "token", 512)?;
            let preview = notion
                .connectApi(token, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(preview)
        }
        Op::NotionZipInspect => {
            let fileName = optStr(input, "fileName", 240)?.unwrap_or("notionExport.zip");
            let bytes = if let Some(b64) = optStr(
                input,
                "zipBase64",
                maxNotionZipBytes.div_ceil(3) * 4 + 32,
            )? {
                let decoded = STANDARD
                    .decode(b64)
                    .map_err(|_| invalidField("zipBase64"))?;
                if decoded.len() > maxNotionZipBytes {
                    return Err(TurnError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "Notion ZIP 归档包超过 64 MiB 上限",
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
            let preview = notion
                .inspectZip(fileName, &bytes)
                .map_err(mapWorkError)?;
            ok(preview)
        }
        Op::NotionImport => {
            let wsId = reqWorkspaceId(input)?;
            let sessionId = reqStr(input, "sessionId", 128)?.to_owned();
            let spaceId = optStr(input, "spaceId", 128)?.map(str::to_owned);
            let newSpaceName = optStr(input, "newSpaceName", 80)?.map(str::to_owned);
            let newSpaceKind = optStr(input, "newSpaceKind", 32)?.map(str::to_owned);
            let selections = parseSelections(input)?;
            let importAttachments = optBool(input, "importAttachments")?.unwrap_or(true);
            let duplicatePolicy = parseDuplicatePolicy(optStr(input, "duplicatePolicy", 32)?)?;

            let req = NotionImportRequest {
                workspaceId: wsId.clone(),
                sessionId,
                spaceId,
                newSpaceName,
                newSpaceKind,
                selections,
                importAttachments,
                duplicatePolicy,
            };
            let result = notion
                .executeImport(adapter, req, cancel)
                .await
                .map_err(mapWorkError)?;
            let overview = adapter.getOverview(&wsId, cancel).await.map_err(mapWorkError)?;
            ok(json!({
                "result": result,
                "workspace": overview.workspace,
                "spaces": overview.spaces,
            }))
        }
        Op::NotionAbort => {
            let sessionId = optStr(input, "sessionId", 128)?;
            let aborted = sessionId.is_some_and(|sid| notion.abortSession(sid));
            ok(json!({ "aborted": aborted }))
        }
        _ => Err(TurnError::bad("不支持的 Notion 导入操作").into()),
    }
}

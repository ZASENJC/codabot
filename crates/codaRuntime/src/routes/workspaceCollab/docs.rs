use super::{
    Op, mapWorkError, ok, optBool, optI64, optNullI64, optNullStr, optRawStr, optStr, reqBool,
    reqI64, reqStr, reqWorkspaceId,
};
use crate::{
    routes::{Fail, Out, invalidField},
    turn::TurnError,
    workspaceCollab::WorkspaceHub,
};
use coda_work::{CreateDocInput, UpdateDocInput};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) async fn handle(
    op: Op,
    hub: &Arc<WorkspaceHub>,
    input: &Map<String, Value>,
    cancel: &CancellationToken,
) -> Result<Out, Fail> {
    let adapter = hub.adapter();
    let wsId = reqWorkspaceId(input)?;
    match op {
        Op::DocsList => {
            let spaceId = optStr(input, "spaceId", 128)?;
            let docType = optStr(input, "docType", 32)?;
            let docs = adapter
                .listDocs(&wsId, spaceId, docType, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "docs": docs }))
        }
        Op::DocsGet => {
            let docId = reqStr(input, "docId", 128)?;
            let doc = adapter.getDoc(&wsId, docId, cancel).await.map_err(mapWorkError)?;
            ok(json!({ "doc": doc }))
        }
        Op::DocsCreate => {
            let spaceId = reqStr(input, "spaceId", 128)?.to_owned();
            let parentId = optStr(input, "parentId", 128)?.map(str::to_owned);
            let docType = optStr(input, "docType", 32)?.unwrap_or("doc").to_owned();
            let title = reqStr(input, "title", 240)?.to_owned();
            let contentMd = optRawStr(input, "contentMd", 1_500_000)?
                .unwrap_or("")
                .to_owned();
            let contentJson = input.get("contentJson").filter(|v| !v.is_null()).cloned();
            let meta = input.get("meta").filter(|v| !v.is_null()).cloned();
            let doc = adapter
                .createDoc(
                    &wsId,
                    CreateDocInput {
                        spaceId,
                        parentId,
                        docType,
                        title,
                        contentMd,
                        contentJson,
                        meta,
                        authorId: None,
                    },
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "doc": doc }))
        }
        Op::DocsSave => {
            let docId = reqStr(input, "docId", 128)?;
            let expectedRevision = reqI64(input, "expectedRevision")?;
            let title = optStr(input, "title", 240)?.map(str::to_owned);
            let contentMd = optRawStr(input, "contentMd", 1_500_000)?.map(str::to_owned);
            let contentJson = input.get("contentJson").filter(|v| !v.is_null()).cloned();
            let meta = input.get("meta").filter(|v| !v.is_null()).cloned();
            let changeSummary = optStr(input, "changeSummary", 200)?.map(str::to_owned);
            let doc = adapter
                .updateDoc(
                    &wsId,
                    docId,
                    UpdateDocInput {
                        expectedRevision,
                        title,
                        contentMd,
                        contentJson,
                        meta,
                        changeSummary,
                        authorId: None,
                    },
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "doc": doc }))
        }
        Op::DocsDelete => {
            let docId = reqStr(input, "docId", 128)?;
            let expectedRevision = reqI64(input, "expectedRevision")?;
            adapter
                .deleteDoc(&wsId, docId, expectedRevision, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "deleted": true }))
        }
        Op::DocsLock => {
            let docId = reqStr(input, "docId", 128)?;
            let force = optBool(input, "force")?.unwrap_or(false);
            let acquiredAt = optI64(input, "acquiredAt")?;
            if acquiredAt.is_some_and(|at| at <= 0 || force) {
                return Err(invalidField("acquiredAt"));
            }
            let lock = adapter
                .acquireDocLock(&wsId, docId, "localOwner", "本地所有者", 120, force, acquiredAt, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "lock": lock }))
        }
        Op::DocsUnlock => {
            let docId = reqStr(input, "docId", 128)?;
            let acquiredAt = reqI64(input, "acquiredAt")?;
            if acquiredAt <= 0 {
                return Err(invalidField("acquiredAt"));
            }
            let unlocked = adapter
                .releaseDocLock(&wsId, docId, "localOwner", acquiredAt, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "unlocked": unlocked }))
        }
        Op::DocsRevisions => {
            let docId = reqStr(input, "docId", 128)?;
            let revisions = adapter
                .listDocRevisions(&wsId, docId, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "revisions": revisions }))
        }
        Op::DocsRestore => {
            let docId = reqStr(input, "docId", 128)?;
            let expectedRevision = reqI64(input, "expectedRevision")?;
            // 快照 ID（含数字字符串）必须原样传递。只有旧客户端的数值参数按版本号查找。
            let target = match input.get("revisionId") {
                Some(value @ Value::String(id)) if !id.trim().is_empty() && id.encode_utf16().count() <= 100 => value,
                Some(value @ Value::Number(n)) if n.as_i64().is_some_and(|v| v > 0) => value,
                _ => return Err(invalidField("revisionId")),
            };
            let doc = adapter
                .restoreDocRevision(&wsId, docId, target, expectedRevision, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "doc": doc }))
        }
        Op::DocsShare => {
            let docId = reqStr(input, "docId", 128)?;
            let enabled = reqBool(input, "enabled")?;
            let mut body = Map::new();
            body.insert("enabled".into(), json!(enabled));
            if let Some(slug) = optNullStr(input, "publicSlug", 64)? {
                body.insert("slug".into(), json!(slug));
                body.insert("publicSlug".into(), json!(slug));
            }
            if let Some(pw) = optRawStr(input, "password", 128)?
                && !pw.is_empty()
            {
                body.insert("password".into(), json!(pw));
            }
            if let Some(clear) = optBool(input, "clearPassword")? {
                body.insert("clearPassword".into(), json!(clear));
            }
            if let Some(exp) = optNullI64(input, "expiresAt")? {
                body.insert("expiresAt".into(), json!(exp));
            }
            if let Some(noindex) = optBool(input, "noindex")? {
                body.insert("noindex".into(), json!(noindex));
            }
            let doc = adapter
                .shareDoc(&wsId, docId, &Value::Object(body), cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "doc": doc }))
        }
        Op::DocsVerify => {
            let docId = reqStr(input, "docId", 128)?;
            let expectedRevision = optI64(input, "expectedRevision")?;
            let doc = adapter
                .verifyDoc(&wsId, docId, expectedRevision, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "doc": doc }))
        }
        _ => Err(TurnError::bad("不支持的文档操作").into()),
    }
}

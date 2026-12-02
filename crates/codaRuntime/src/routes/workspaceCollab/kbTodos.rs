use super::{
    Op, mapWorkError, ok, optBool, optI64, optNullI64, optNullStr, optRawStr, optStr, optStrVec,
    reqStr, reqWorkspaceId,
};
use crate::{
    routes::{Fail, Out, invalidField},
    turn::TurnError,
    workspaceCollab::WorkspaceHub,
};
use coda_work::{KbProposeInput, KbReviewInput, UpsertTodoInput};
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
        Op::Search => {
            let q = reqStr(input, "q", 500)?;
            let spaceId = optStr(input, "spaceId", 128)?;
            let docType = optStr(input, "docType", 32)?;
            let limit = optI64(input, "limit")?.unwrap_or(20).clamp(1, 50) as usize;
            let hits = adapter
                .search(&wsId, q, spaceId, docType, limit, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "hits": hits }))
        }
        Op::KbSearch => {
            let q = optStr(input, "q", 500)?;
            let serviceName = optStr(input, "serviceName", 128)?;
            let environment = optStr(input, "environment", 64)?;
            let tag = optStr(input, "tag", 64)?;
            let limit = optI64(input, "limit")?.unwrap_or(20).clamp(1, 50) as usize;
            let runbooks = adapter
                .kbSearch(&wsId, q, serviceName, environment, tag, limit, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "runbooks": runbooks }))
        }
        Op::KbProposals => {
            let spaceId = optStr(input, "spaceId", 128)?;
            let status = optStr(input, "status", 32)?;
            let proposals = adapter
                .kbListProposals(&wsId, spaceId, status, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "proposals": proposals }))
        }
        Op::KbPropose => {
            let spaceId = match optStr(input, "spaceId", 128)? {
                Some(id) => id.to_owned(),
                None => {
                    let spaces = adapter.listSpaces(&wsId, cancel).await.map_err(mapWorkError)?;
                    spaces
                        .into_iter()
                        .find(|s| s.kind == "opsKb" || s.id == "sp-ops-kb")
                        .map(|s| s.id)
                        .unwrap_or_else(|| "sp-general".to_owned())
                }
            };
            let targetDocId = optStr(input, "targetDocId", 128)?.map(str::to_owned);
            let baseRevision = optI64(input, "baseRevision")?;
            let proposedTitle = reqStr(input, "proposedTitle", 240)?.to_owned();
            let proposedMd = super::reqRawStr(input, "proposedMd", 1, 1_500_000)?.to_owned();
            let meta = input.get("meta").filter(|v| !v.is_null()).cloned();
            let sourceKind = optStr(input, "sourceKind", 32)?
                .unwrap_or("manual")
                .to_owned();
            let sourceDetail = optStr(input, "sourceDetail", 300)?.map(str::to_owned);
            let proposal = adapter
                .kbPropose(
                    &wsId,
                    KbProposeInput {
                        spaceId,
                        targetDocId,
                        baseRevision,
                        proposedTitle,
                        proposedMd,
                        meta,
                        sourceKind,
                        sourceDetail,
                        submittedBy: None,
                    },
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "proposal": proposal }))
        }
        Op::KbReview => {
            let proposalId = reqStr(input, "proposalId", 128)?;
            let rawAction = reqStr(input, "action", 32)?;
            let action = match rawAction {
                "approve" | "approveEdited" => "approve".to_owned(),
                "reject" => "reject".to_owned(),
                _ => return Err(invalidField("action")),
            };
            let reviewNote = optStr(input, "reviewNote", 1000)?.map(str::to_owned);
            let editedTitle = optStr(input, "editedTitle", 240)?.map(str::to_owned);
            let editedMd = optRawStr(input, "editedMd", 1_500_000)?.map(str::to_owned);
            let editedMeta = input.get("editedMeta").filter(|v| !v.is_null()).cloned();
            let confirmHighRiskSecrets =
                optBool(input, "confirmHighRiskSecrets")?.unwrap_or(false);
            let val = adapter
                .kbReview(
                    &wsId,
                    proposalId,
                    KbReviewInput {
                        action,
                        reviewerId: None,
                        reviewNote,
                        editedTitle,
                        editedMd,
                        editedMeta,
                        confirmHighRiskSecrets,
                    },
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            let mut res = Map::new();
            if let Some(p) = val.get("proposal") {
                res.insert("proposal".into(), p.clone());
            }
            if let Some(doc) = val.get("document").filter(|v| !v.is_null()) {
                res.insert("doc".into(), doc.clone());
            }
            ok(Value::Object(res))
        }
        Op::TodosList => {
            let spaceId = optStr(input, "spaceId", 128)?;
            let status = optStr(input, "status", 32)?;
            let assigneeId = optStr(input, "assigneeId", 128)?;
            let tag = optStr(input, "tag", 64)?;
            let todos = adapter
                .listTodos(&wsId, spaceId, status, assigneeId, tag, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "todos": todos }))
        }
        Op::TodosUpsert => {
            let id = optStr(input, "id", 128)?.map(str::to_owned);
            let expectedRevision = optI64(input, "expectedRevision")?;
            let spaceId = optStr(input, "spaceId", 128)?.map(str::to_owned);
            let title = optStr(input, "title", 240)?.map(str::to_owned);
            let bodyMd = optRawStr(input, "bodyMd", 100_000)?.map(str::to_owned);
            let status = optStr(input, "status", 32)?.map(str::to_owned);
            let priority = optStr(input, "priority", 32)?.map(str::to_owned);
            let assigneeId = optNullStr(input, "assigneeId", 128)?;
            let assigneeName = optNullStr(input, "assigneeName", 80)?
                .map(|opt| opt.unwrap_or_default());
            let tags = optStrVec(input, "tags", 20)?;
            let dueAt = optNullI64(input, "dueAt")?;
            let linkedDocId = optNullStr(input, "linkedDocId", 128)?;
            let sortOrder = optI64(input, "sortOrder")?;
            let todo = adapter
                .upsertTodo(
                    &wsId,
                    UpsertTodoInput {
                        id,
                        expectedRevision,
                        spaceId,
                        title,
                        bodyMd,
                        status,
                        priority,
                        assigneeId,
                        assigneeName,
                        tags,
                        dueAt,
                        linkedDocId,
                        sortOrder,
                    },
                    cancel,
                )
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "todo": todo }))
        }
        Op::TodosDelete => {
            let todoId = reqStr(input, "todoId", 128)?;
            let expectedRevision = optI64(input, "expectedRevision")?;
            adapter
                .deleteTodo(&wsId, todoId, expectedRevision, cancel)
                .await
                .map_err(mapWorkError)?;
            ok(json!({ "deleted": true }))
        }
        _ => Err(TurnError::bad("不支持的知识库或待办操作").into()),
    }
}

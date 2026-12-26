//! 可自由编排的 OCR 审校与三审三校工作流路由（5 条）：
//! `list`、`detail`、`run`（NDJSON 流式进度）、`apply`（批注采纳/导出定稿）、`cancel`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    isDesktopLocalOwner, mapScienceError, ndjsonResponse, relayIdentityFor,
    requireAuthorizedWriteLease, requireDirectoryField, requireModelAuthority, resolveAuthorizedDir,
    sendNdjsonEvent,
};
use crate::{
    routes::{
        Caller, Control, Fail, Out, invalidField, ocr::readOcrConfig, trimmed, unavailable,
    },
    science::modelBridge::{AuthorityScienceChatClient, AuthorityScienceVisionClient},
};
use coda_contracts::RunOptionsThinkingLevel;
use coda_science::ocrWorkflow::{
    AnnotationStatus, ConsensusRule, OcrWorkflowApplyAction, OcrWorkflowEvent,
    OcrWorkflowRunRequest, OcrWorkflowServices, ThreePassSeatConfig, WorkflowSourceKind,
    applyOcrWorkflowAction, listOcrWorkflows, loadOcrWorkflow, runOcrWorkflow,
};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn parseThinkingLevel(raw: Option<&str>) -> Option<RunOptionsThinkingLevel> {
    match raw?.trim() {
        "off" => Some(RunOptionsThinkingLevel::Off),
        "minimal" => Some(RunOptionsThinkingLevel::Minimal),
        "low" => Some(RunOptionsThinkingLevel::Low),
        "medium" => Some(RunOptionsThinkingLevel::Medium),
        "high" => Some(RunOptionsThinkingLevel::High),
        "xhigh" => Some(RunOptionsThinkingLevel::Xhigh),
        _ => None,
    }
}

pub(super) async fn list(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let items = tokio::task::spawn_blocking(move || listOcrWorkflows(&dir))
        .await
        .map_err(|_| unavailable())?
        .map_err(mapScienceError)?;
    Ok(json!({ "workflows": items }))
}

pub(super) async fn detail(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let workflowId = trimmed(input, "workflowId", 1, 80)?.to_owned();
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let rec = tokio::task::spawn_blocking(move || loadOcrWorkflow(&dir, &workflowId))
        .await
        .map_err(|_| unavailable())?
        .map_err(mapScienceError)?;
    Ok(json!({ "workflow": rec }))
}

pub(super) async fn run(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;
    let savedCfg = readOcrConfig(&control.settings).unwrap_or_default();

    let sourceKind = match input.get("sourceKind").and_then(Value::as_str).unwrap_or("paper") {
        "paper" => WorkflowSourceKind::Paper,
        "markdown" => WorkflowSourceKind::Markdown,
        "pdf" => WorkflowSourceKind::Pdf,
        "text" => WorkflowSourceKind::Text,
        _ => return Err(invalidField("sourceKind")),
    };
    let workflowIdOpt = input
        .get("workflowId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let paperSlug = input
        .get("paperSlug")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let relativePath = input
        .get("relativePath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let baseText = input
        .get("baseText")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let startPage = input.get("startPage").and_then(Value::as_u64).map(|v| v as u32);
    let endPage = input.get("endPage").and_then(Value::as_u64).map(|v| v as u32);
    let language = input
        .get("language")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| Some(savedCfg.language.clone()));
    let runSystemOcr = input
        .get("runSystemOcr")
        .and_then(Value::as_bool)
        .unwrap_or(
            cfg!(not(target_os = "linux"))
                && matches!(sourceKind, WorkflowSourceKind::Paper | WorkflowSourceKind::Pdf),
        );
    let writePaperFulltext = input
        .get("writePaperFulltext")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let runMultimodalProofread = input
        .get("runMultimodalProofread")
        .and_then(Value::as_bool)
        .unwrap_or(savedCfg.proofreadEnabled);
    let visionModelId = if input.contains_key("visionModelId") {
        input
            .get("visionModelId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    } else {
        savedCfg.visionModelId.clone()
    };
    let visionCustomProviderId = if input.contains_key("visionCustomProviderId") {
        input
            .get("visionCustomProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    } else {
        savedCfg.visionCustomProviderId.clone()
    };
    let runThreePassReview = input
        .get("runThreePassReview")
        .and_then(Value::as_bool)
        .unwrap_or(savedCfg.threePassEnabled);
    let consensusRule = match input
        .get("consensusRule")
        .and_then(Value::as_str)
        .unwrap_or(savedCfg.consensusRule.as_str())
    {
        "unanimous" => ConsensusRule::Unanimous,
        _ => ConsensusRule::Majority,
    };
    let useProofreadBase = input
        .get("useProofreadBase")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let defaultRoles = ["一审·校勘忠实", "二审·遣词逻辑", "三审·终审统一"];
    let threePassSeats: Vec<ThreePassSeatConfig> = if let Some(arr) =
        input.get("threePassSeats").and_then(Value::as_array)
    {
        arr.iter()
            .enumerate()
            .filter_map(|(i, item)| {
                let obj = item.as_object()?;
                let modelId = obj.get("modelId")?.as_str()?.trim().to_owned();
                if modelId.is_empty() {
                    return None;
                }
                Some(ThreePassSeatConfig {
                    seatId: obj
                        .get("seatId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("pass{}", i + 1)),
                    role: obj
                        .get("role")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            defaultRoles.get(i).copied().unwrap_or("审校席位").to_owned()
                        }),
                    modelId,
                    customProviderId: obj
                        .get("customProviderId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    thinkingLevel: parseThinkingLevel(
                        obj.get("thinkingLevel").and_then(Value::as_str),
                    ),
                })
            })
            .collect()
    } else {
        savedCfg
            .threePassSeats
            .iter()
            .filter(|s| !s.modelId.trim().is_empty())
            .map(|s| ThreePassSeatConfig {
                seatId: s.seatId.clone(),
                role: s.role.clone(),
                modelId: s.modelId.clone(),
                customProviderId: s.customProviderId.clone(),
                thinkingLevel: None,
            })
            .collect()
    };

    let needsModel = (runMultimodalProofread && visionModelId.is_some())
        || (runThreePassReview && threePassSeats.len() == 3);
    let authorityOpt = if needsModel {
        Some(requireModelAuthority(control)?.clone())
    } else {
        control.model.clone()
    };

    let localOwner = isDesktopLocalOwner(caller);
    let relayId = relayIdentityFor(caller);
    let systemOcrBin = control.systemOcrBin().map(std::path::Path::to_path_buf);
    let runs = control.scienceRuns.clone();
    let runKey = workflowIdOpt
        .clone()
        .unwrap_or_else(|| format!("wf-{}", uuid::Uuid::new_v4().simple()));

    let cancel = CancellationToken::new();
    let entry = runs
        .registerOcr(&dir, &format!("wf:{runKey}"), cancel.clone(), 1)
        .map_err(|msg| crate::turn::TurnError::new(axum::http::StatusCode::CONFLICT, msg))?;
    let runUuid = entry.runUuid;

    let (tx, rx) = mpsc::unbounded_channel();
    let taskCancel = cancel.clone();
    let req = OcrWorkflowRunRequest {
        workflowId: workflowIdOpt,
        title,
        sourceKind,
        paperSlug,
        relativePath,
        localPdfPath: None,
        baseText,
        startPage,
        endPage,
        language,
        runSystemOcr,
        writePaperFulltext,
        runMultimodalProofread,
        visionModelId,
        visionCustomProviderId,
        runThreePassReview,
        threePassSeats,
        consensusRule,
        useProofreadBase,
    };

    tokio::spawn(async move {
        let visionClient = authorityOpt.as_ref().map(|auth| {
            AuthorityScienceVisionClient::new(auth.clone(), dir.clone(), localOwner, relayId.clone())
        });
        let chatClient = authorityOpt.as_ref().map(|auth| {
            AuthorityScienceChatClient::new(auth.clone(), dir.clone(), localOwner, relayId.clone())
        });
        let txCb = tx.clone();
        let onEvent = Arc::new(move |ev: OcrWorkflowEvent| {
            if let Ok(val) = serde_json::to_value(&ev) {
                sendNdjsonEvent(&txCb, &val);
            }
        });

        let result = runOcrWorkflow(
            &dir,
            leaseOwned.as_deref(),
            req,
            OcrWorkflowServices {
                systemOcrBin: systemOcrBin.as_deref(),
                vision: visionClient
                    .as_ref()
                    .map(|c| c as &dyn coda_science::ocr::ScienceVisionClient),
                chat: chatClient
                    .as_ref()
                    .map(|c| c as &dyn coda_science::roundtable::ScienceChatClient),
            },
            Some(onEvent),
            &taskCancel,
        )
        .await;

        match result {
            Ok(_) => {
                entry.finish("completed", None);
            }
            Err(err) => {
                entry.finish("error", Some(err.message.clone()));
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "error",
                        "code": err.code,
                        "message": err.message,
                    }),
                );
            }
        }
        runs.removeOcr(&dir, &format!("wf:{runKey}"), runUuid);
    });

    Ok(Out::Raw(ndjsonResponse(rx, cancel)))
}

pub(super) async fn apply(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let workflowId = trimmed(input, "workflowId", 1, 80)?.to_owned();
    let actionName = trimmed(input, "action", 1, 48)?.to_owned();
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let action = match actionName.as_str() {
        "setAnnotationStatus" => {
            let annotationId = trimmed(input, "annotationId", 1, 64)?.to_owned();
            let status = match trimmed(input, "status", 1, 24)? {
                "accepted" => AnnotationStatus::Accepted,
                "rejected" => AnnotationStatus::Rejected,
                "pending" => AnnotationStatus::Pending,
                _ => return Err(invalidField("status")),
            };
            OcrWorkflowApplyAction::SetAnnotationStatus {
                annotationId,
                status,
            }
        }
        "acceptAllProofread" => {
            let redOnly = input
                .get("redOnly")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            OcrWorkflowApplyAction::AcceptAllProofread { redOnly }
        }
        "setProposalApplied" => {
            let proposalId = trimmed(input, "proposalId", 1, 64)?.to_owned();
            let applied = input
                .get("applied")
                .and_then(Value::as_bool)
                .ok_or_else(|| invalidField("applied"))?;
            OcrWorkflowApplyAction::SetProposalApplied {
                proposalId,
                applied,
            }
        }
        "export" => {
            let version = trimmed(input, "version", 1, 24)?.to_owned();
            let target = trimmed(input, "target", 1, 24)?.to_owned();
            let slug = input
                .get("slug")
                .and_then(Value::as_str)
                .map(str::to_owned);
            OcrWorkflowApplyAction::Export {
                version,
                target,
                slug,
            }
        }
        _ => return Err(invalidField("action")),
    };

    let res = tokio::task::spawn_blocking(move || {
        applyOcrWorkflowAction(&dir, leaseOwned.as_deref(), &workflowId, action)
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(mapScienceError)?;

    Ok(serde_json::to_value(res).map_err(|_| unavailable())?)
}

pub(super) async fn cancel(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let workflowId = trimmed(input, "workflowId", 1, 80)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let cancelled = control
        .scienceRuns
        .cancelOcr(&dir, &format!("wf:{workflowId}"));
    Ok(json!({ "cancelled": cancelled }))
}

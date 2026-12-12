//! Science 异构多模型圆桌流式编排、中途插话（Steering）、定向席位追问与中止路由。
//! 盲答、互评与 `@席位` 续答经 `RoundtableChatClient` 让席位只读查阅当前论文工作区（见 `roundtableLookup.rs`）。
//! 严格对齐 `packages/science/src/api.ts` 中 `RoundtableStreamEvent` 与 `ScienceChatMessage.roundtable` 结构。
#![allow(non_snake_case, non_upper_case_globals)]

mod events;

use super::{
    chat::SessionTurn,
    isDesktopLocalOwner, mapScienceError, ndjsonResponse, parseAttachedQuotes, parsePinnedRefs,
    parseThinkingLevelOpt, relayIdentityFor, requireAuthorizedWriteLease, requireDirectoryField,
    requireModelAuthority, resolveAuthorizedDir,
    roundtableLookup::{RoundtableChatClient, RoundtableLookupEnv},
    sendNdjsonEvent,
    sessions::{loadOrCreateStoredSession, saveStoredSession, validateSessionId},
};
use crate::{
    routes::{Caller, Control, Fail, Out, invalidField, trimmed},
    science::ScienceRunRegistry,
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_contracts::RunOptionsThinkingLevel;
use coda_science::{
    error::ScienceResult,
    roundtable::{
        ModeratorConfig, PeerVoteItem, RoundtableCoordinator, RoundtableEvent,
        RoundtableOpeningMode, RoundtableRoundRecord, RoundtableRunRequest, RoundtableSeatConfig,
        SeatOutputRecord, VoteStance, maxRoundtableIterations, maxWorkflowInstructionsChars,
        roundtablePresets, validateRoundtableConfig,
    },
    workspace::nowIsoUtc,
};
use events::PartialTurnTrack;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn stripListMarker(line: &str) -> String {
    let t = line.trim();
    if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        return rest.trim().to_owned();
    }
    if let Some((prefix, rest)) = t.split_once(". ")
        && !prefix.is_empty()
        && prefix.chars().all(|c| c.is_ascii_digit())
    {
        return rest.trim().to_owned();
    }
    if let Some((prefix, rest)) = t.split_once("、")
        && !prefix.is_empty()
        && prefix.chars().all(|c| c.is_ascii_digit())
    {
        return rest.trim().to_owned();
    }
    t.to_owned()
}

fn isMarkdownTableSep(cells: &[&str]) -> bool {
    !cells.is_empty()
        && cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

fn parseDivergenceLines(lines: &[&str]) -> Option<Vec<Value>> {
    let mut items = Vec::new();
    let mut headerSkipped = false;
    for raw in lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let cells: Vec<&str> = trimmed
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .collect();
            if cells.is_empty() || isMarkdownTableSep(&cells) {
                headerSkipped = true;
                continue;
            }
            if !headerSkipped {
                headerSkipped = true;
                continue;
            }
            let topic = cells.first().copied().unwrap_or("").to_owned();
            if topic.is_empty() {
                continue;
            }
            let (positions, assessment) = if cells.len() >= 3 {
                let mid = cells[1..cells.len() - 1]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .map(|s| (*s).to_owned())
                    .collect::<Vec<_>>();
                let last = cells.last().copied().unwrap_or("").trim().to_owned();
                (mid, (!last.is_empty()).then_some(last))
            } else {
                let pos = cells[1..]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .map(|s| (*s).to_owned())
                    .collect::<Vec<_>>();
                (pos, None)
            };
            items.push(json!({
                "topic": topic,
                "positions": positions,
                "assessment": assessment,
            }));
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let clean = item.trim();
            if !clean.is_empty() {
                items.push(json!({
                    "topic": clean,
                    "positions": [],
                }));
            }
        }
    }
    (!items.is_empty()).then_some(items)
}

struct ModeratorSections {
    consensus: Option<Vec<String>>,
    divergences: Option<Vec<Value>>,
    openQuestions: Option<Vec<String>>,
}

/// 解析主持收束正文中的三大结构化章节，供前端 `moderatorStructured` 与历史回放共用。
fn parseModeratorSections(content: &str) -> ModeratorSections {
    #[derive(Clone, Copy)]
    enum Sec {
        None,
        Consensus,
        Divergences,
        Questions,
    }
    let mut cur = Sec::None;
    let mut consensusLines: Vec<&str> = Vec::new();
    let mut divergenceLines: Vec<&str> = Vec::new();
    let mut questionLines: Vec<&str> = Vec::new();

    for line in content.lines() {
        let t = line.trim();
        if t.starts_with('#') {
            let heading = t.trim_start_matches('#').trim();
            if heading.contains("核心共识") || heading.eq_ignore_ascii_case("consensus") {
                cur = Sec::Consensus;
                continue;
            }
            if heading.contains("关键分歧")
                || heading.contains("分歧对照")
                || heading.eq_ignore_ascii_case("divergences")
            {
                cur = Sec::Divergences;
                continue;
            }
            if heading.contains("待查证")
                || heading.contains("待验证")
                || heading.eq_ignore_ascii_case("open questions")
            {
                cur = Sec::Questions;
                continue;
            }
            cur = Sec::None;
            continue;
        }
        match cur {
            Sec::Consensus => consensusLines.push(line),
            Sec::Divergences => divergenceLines.push(line),
            Sec::Questions => questionLines.push(line),
            Sec::None => {}
        }
    }

    let collectBullets = |lines: Vec<&str>| -> Option<Vec<String>> {
        let out: Vec<String> = lines
            .into_iter()
            .map(stripListMarker)
            .filter(|s| !s.is_empty())
            .collect();
        (!out.is_empty()).then_some(out)
    };

    ModeratorSections {
        consensus: collectBullets(consensusLines),
        divergences: parseDivergenceLines(&divergenceLines),
        openQuestions: collectBullets(questionLines),
    }
}

fn summarizeVote(votes: &[PeerVoteItem]) -> (Option<&'static str>, Option<String>, Option<String>) {
    if votes.is_empty() {
        return (None, None, None);
    }
    let primary = votes.iter().max_by_key(|v| match v.stance {
        VoteStance::Oppose => 3,
        VoteStance::Reserve => 2,
        VoteStance::Approve => 1,
    });
    let voteStr = primary.map(|v| match v.stance {
        VoteStance::Approve => "approve",
        VoteStance::Reserve => "reserve",
        VoteStance::Oppose => "reject",
    });
    let targets: Vec<&str> = votes
        .iter()
        .map(|v| v.targetAlias.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    let targetLabel = (!targets.is_empty()).then(|| targets.join("、"));
    let reasons: Vec<String> = votes
        .iter()
        .filter(|v| !v.reason.trim().is_empty())
        .map(|v| format!("{}：{}", v.targetAlias, v.reason.trim()))
        .collect();
    let reason = (!reasons.is_empty()).then(|| reasons.join("；"));
    (voteStr, targetLabel, reason)
}

fn parseSeatsConfig(raw: Option<&Value>) -> Result<Vec<RoundtableSeatConfig>, Fail> {
    let arr = raw
        .and_then(Value::as_array)
        .ok_or_else(|| invalidField("seats"))?;
    let presets = roundtablePresets();
    let mut seats = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object().ok_or_else(|| invalidField("seats"))?;
        let seatId = obj
            .get("seatId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalidField("seats.seatId"))?
            .to_owned();
        let roleName = obj
            .get("roleName")
            .or_else(|| obj.get("label"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&seatId)
            .to_owned();
        let modelId = obj
            .get("modelId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalidField("seats.modelId"))?
            .to_owned();
        let customProviderId = obj
            .get("customProviderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let thinkingLevel = parseThinkingLevelOpt(obj.get("thinkingLevel"))?;
        let matchedPreset = presets
            .iter()
            .flat_map(|p| p.slots.iter())
            .find(|slot| slot.slotId == seatId || slot.label == roleName);
        let role = obj
            .get("role")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| matchedPreset.map(|s| s.role.clone()))
            .unwrap_or_else(|| roleName.clone());
        let systemPersona = obj
            .get("systemPersona")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| matchedPreset.map(|s| s.systemPersona.clone()));
        seats.push(RoundtableSeatConfig {
            seatId,
            label: roleName,
            role,
            modelId,
            customProviderId,
            thinkingLevel,
            systemPersona,
        });
    }
    Ok(seats)
}

fn phaseToStage(phase: &str) -> &'static str {
    match phase {
        "critique" => "review",
        "revise" => "revise",
        "synthesis" => "synthesis",
        _ => "blind",
    }
}

fn isSeatStagePhase(phase: &str) -> bool {
    matches!(phase, "blind" | "revise" | "critique")
}

fn parseOpeningMode(raw: Option<&Value>) -> Result<RoundtableOpeningMode, Fail> {
    match raw {
        None | Some(Value::Null) => Ok(RoundtableOpeningMode::Parallel),
        Some(Value::String(s)) => match s.trim() {
            "" | "parallel" => Ok(RoundtableOpeningMode::Parallel),
            "sequential" => Ok(RoundtableOpeningMode::Sequential),
            _ => Err(invalidField("openingMode")),
        },
        Some(_) => Err(invalidField("openingMode")),
    }
}

fn parseBoolOpt(raw: Option<&Value>, default: bool, field: &'static str) -> Result<bool, Fail> {
    match raw {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(v)) => Ok(*v),
        Some(_) => Err(invalidField(field)),
    }
}

fn parseMaxIterations(raw: Option<&Value>) -> Result<u8, Fail> {
    match raw {
        None | Some(Value::Null) => Ok(1),
        Some(Value::Number(n)) => {
            let Some(v) = n.as_u64() else {
                return Err(invalidField("maxIterations"));
            };
            if !(1..=u64::from(maxRoundtableIterations)).contains(&v) {
                return Err(invalidField("maxIterations"));
            }
            Ok(v as u8)
        }
        Some(_) => Err(invalidField("maxIterations")),
    }
}

fn parseWorkflowInstructions(raw: Option<&Value>) -> Result<Option<String>, Fail> {
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.chars().count() > maxWorkflowInstructionsChars {
                Err(invalidField("workflowInstructions"))
            } else {
                Ok(Some(trimmed.to_owned()))
            }
        }
        Some(_) => Err(invalidField("workflowInstructions")),
    }
}

fn parseModeratorConfig(
    raw: Option<&Value>,
    enableSynthesis: bool,
) -> Result<ModeratorConfig, Fail> {
    let Some(val) = raw else {
        return if enableSynthesis {
            Err(invalidField("moderator"))
        } else {
            Ok(ModeratorConfig::default())
        };
    };
    if val.is_null() {
        return if enableSynthesis {
            Err(invalidField("moderator"))
        } else {
            Ok(ModeratorConfig::default())
        };
    }
    let obj = val.as_object().ok_or_else(|| invalidField("moderator"))?;
    let modelId = obj
        .get("modelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_owned();
    if enableSynthesis && modelId.is_empty() {
        return Err(invalidField("moderator.modelId"));
    }
    let customProviderId = obj
        .get("customProviderId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let thinkingLevel = parseThinkingLevelOpt(obj.get("thinkingLevel"))?;
    Ok(ModeratorConfig {
        modelId,
        customProviderId,
        thinkingLevel,
    })
}

fn seatsToUiJson(
    sessionSeats: &[RoundtableSeatConfig],
    proposals: &[SeatOutputRecord],
    critiques: &[SeatOutputRecord],
) -> Vec<Value> {
    sessionSeats
        .iter()
        .map(|s| {
            let blind = proposals.iter().find(|b| b.seatId == s.seatId);
            let critique = critiques.iter().find(|c| c.seatId == s.seatId);
            let (voteStr, targets, reason) = critique
                .map(|c| summarizeVote(&c.votes))
                .unwrap_or((None, None, None));
            let votes = critique.map(|c| c.votes.as_slice()).unwrap_or(&[]);
            json!({
                "seatId": s.seatId,
                "roleName": s.label,
                "modelId": s.modelId,
                "thinkingLevel": s.thinkingLevel.unwrap_or(RunOptionsThinkingLevel::Off),
                "status": if blind.is_some() { "done" } else { "error" },
                "thinking": blind.and_then(|b| b.thinking.clone()).unwrap_or_default(),
                "thinkingCollapsed": true,
                "content": blind.map(|b| b.content.clone()).unwrap_or_default(),
                "reviewTargetLabel": targets,
                "reviewThinking": critique.and_then(|c| c.thinking.clone()),
                "reviewContent": critique.map(|c| c.content.clone()),
                "vote": voteStr,
                "voteReason": reason,
                "votes": votes,
            })
        })
        .collect()
}

pub(super) fn roundRecordToMessage(
    record: &RoundtableRoundRecord,
    sessionSeats: &[RoundtableSeatConfig],
    attachedQuotes: &[Value],
) -> Value {
    let finalSeats = seatsToUiJson(sessionSeats, &record.blindOutputs, &record.critiqueOutputs);
    let iterationsJson: Vec<Value> = if record.iterations.is_empty() {
        vec![json!({
            "iteration": 1u8,
            "consensusReached": record.converged,
            "seats": finalSeats.clone(),
        })]
    } else {
        record
            .iterations
            .iter()
            .map(|it| {
                json!({
                    "iteration": it.iteration,
                    "consensusReached": it.consensusReached,
                    "seats": seatsToUiJson(sessionSeats, &it.proposals, &it.critiques),
                })
            })
            .collect()
    };
    let completedIterations = if record.iterations.is_empty() {
        record.completedIterations.max(1)
    } else {
        record
            .completedIterations
            .max(record.iterations.len() as u8)
    };
    let steers: Vec<Value> = record
        .steerings
        .iter()
        .map(|st| {
            let targetName = st.targetSeatId.as_deref().and_then(|id| {
                sessionSeats
                    .iter()
                    .find(|s| s.seatId == id)
                    .map(|s| s.label.clone())
            });
            json!({
                "id": st.id,
                "content": st.content,
                "targetSeatId": st.targetSeatId,
                "targetSeatName": targetName,
                "createdAt": st.createdAt,
            })
        })
        .collect();
    let followUps: Vec<Value> = record
        .followUps
        .iter()
        .map(|fu| {
            json!({
                "id": fu.entryId,
                "prompt": fu.userPrompt,
                "targetSeatId": fu.seatId,
                "targetSeatName": fu.label,
                "modelId": fu.modelId,
                "thinkingLevel": fu.thinkingLevel.unwrap_or(RunOptionsThinkingLevel::Off),
                "status": if fu.error.is_some() { "error" } else { "done" },
                "error": fu.error,
                "thinking": fu.thinking.clone().unwrap_or_default(),
                "thinkingCollapsed": true,
                "content": fu.content,
                "createdAt": fu.createdAt,
            })
        })
        .collect();
    let synthesisText = record.synthesis.as_deref().unwrap_or("");
    let sec = if record.enableSynthesis && !synthesisText.is_empty() {
        parseModeratorSections(synthesisText)
    } else {
        ModeratorSections {
            consensus: None,
            divergences: None,
            openQuestions: None,
        }
    };
    let moderatorStatus = if record.enableSynthesis {
        "done"
    } else {
        "skipped"
    };
    json!({
        "id": format!("rt-{}", record.roundId),
        "entryId": record.synthesisEntryId,
        "role": "roundtable",
        "content": synthesisText,
        "quotes": (!attachedQuotes.is_empty()).then_some(attachedQuotes),
        "roundtable": {
            "roundId": record.roundId,
            "entryId": record.synthesisEntryId,
            "status": "done",
            "openingMode": record.openingMode,
            "enablePeerReview": record.enablePeerReview,
            "enableSynthesis": record.enableSynthesis,
            "maxIterations": record.maxIterations.max(1),
            "stopOnConsensus": record.stopOnConsensus,
            "workflowInstructions": record.workflowInstructions,
            "completedIterations": completedIterations,
            "converged": record.converged,
            "iterations": iterationsJson,
            "seats": finalSeats,
            "moderator": {
                "modelId": record.moderator.modelId,
                "thinkingLevel": record.moderator.thinkingLevel.unwrap_or(RunOptionsThinkingLevel::Off),
                "status": moderatorStatus,
                "thinking": record.synthesisThinking.clone().unwrap_or_default(),
                "thinkingCollapsed": true,
                "content": synthesisText,
                "consensus": sec.consensus,
                "divergences": sec.divergences,
                "openQuestions": sec.openQuestions,
            },
            "steers": steers,
            "followUps": followUps,
        },
        "createdAt": record.completedAt,
    })
}

/// 圆桌席位只读查阅工作区所需的审查与工具环境（盲答、互评与 `@席位` 续答共用）。
fn roundtableLookupEnv(
    control: &Control,
    caller: &Caller,
    authority: &crate::model::ModelAuthority,
    dir: &std::path::Path,
    lease: &Option<String>,
    sessionId: &str,
    prompt: &str,
) -> RoundtableLookupEnv {
    let isLocal = isDesktopLocalOwner(caller);
    let relayIdentity = relayIdentityFor(caller);
    let isOwner = isLocal || relayIdentity.is_some();
    RoundtableLookupEnv {
        authority: authority.clone(),
        workspace: dir.to_path_buf(),
        lease: lease.clone(),
        sessionId: sessionId.to_owned(),
        isLocal,
        relayIdentity,
        ownerWords: if isOwner {
            vec![prompt.to_owned()]
        } else {
            Vec::new()
        },
        roots: control.reviewRoots(),
        settings: control.settings().clone(),
        policy: control.botPolicy().ok(),
        scienceState: control.scienceState(),
        memory: control.memory.clone(),
    }
}

fn roundRequest(
    input: &Map<String, Value>,
    caller: &Caller,
    sessionId: &str,
    prompt: &str,
) -> Result<(RoundtableRunRequest, Vec<Value>, Vec<Value>), Fail> {
    let seats = parseSeatsConfig(input.get("seats"))?;
    let openingMode = parseOpeningMode(input.get("openingMode"))?;
    let enablePeerReview = parseBoolOpt(input.get("enablePeerReview"), true, "enablePeerReview")?;
    let enableSynthesis = parseBoolOpt(input.get("enableSynthesis"), true, "enableSynthesis")?;
    let maxIterations = parseMaxIterations(input.get("maxIterations"))?;
    let stopOnConsensus = parseBoolOpt(input.get("stopOnConsensus"), true, "stopOnConsensus")?;
    let workflowInstructions = parseWorkflowInstructions(input.get("workflowInstructions"))?;
    let moderator = parseModeratorConfig(input.get("moderator"), enableSynthesis)?;
    let (pinnedUi, pinnedCore) = parsePinnedRefs(input.get("pinnedRefs"));
    let attachedQuotes = parseAttachedQuotes(input.get("quotes"));

    validateRoundtableConfig(
        &seats,
        &moderator,
        enableSynthesis,
        maxIterations,
        workflowInstructions.as_deref(),
    )
    .map_err(mapScienceError)?;

    let isLocal = isDesktopLocalOwner(caller);
    if !isLocal
        && ((enableSynthesis
            && (moderator.modelId.starts_with("custom:") || moderator.customProviderId.is_some()))
            || seats
                .iter()
                .any(|s| s.modelId.starts_with("custom:") || s.customProviderId.is_some()))
    {
        return Err(TurnError::forbidden("接力或配对连接不可使用本机离线自定义供应商").into());
    }
    Ok((
        RoundtableRunRequest {
            sessionId: Some(sessionId.to_owned()),
            prompt: prompt.to_owned(),
            seats,
            moderator,
            openingMode,
            enablePeerReview,
            enableSynthesis,
            maxIterations,
            stopOnConsensus,
            workflowInstructions,
            pinnedReferences: pinnedCore,
        },
        pinnedUi,
        attachedQuotes,
    ))
}

async fn roundMemory(
    host: Arc<crate::desktop::DesktopHost>,
    dir: PathBuf,
    lease: Option<String>,
) -> String {
    tokio::task::spawn_blocking(move || {
        match super::chat::prepareScienceWorkspaceMemorySync(&host, &dir, lease.as_deref()) {
            Ok(prepared) => prepared.map(|(_, _, block)| block).unwrap_or_default(),
            Err(reason) => super::chat::scienceMemoryUnavailableNotice(&reason),
        }
    })
    .await
    .unwrap_or_default()
}

/// 成功用协调器的最终记录，取消或失败时只保存转发器实际收集到的部分。
fn roundOutcome(
    result: ScienceResult<RoundtableRoundRecord>,
    partial: Option<PartialTurnTrack>,
    seats: &[RoundtableSeatConfig],
    quotes: &[Value],
    maxIterations: u8,
    cancel: &CancellationToken,
) -> (Option<Value>, Value) {
    match result {
        Ok(record) => {
            let message = roundRecordToMessage(&record, seats, quotes);
            let done = json!({
                "type":"done",
                "cancelled":false,
                "entryId":record.synthesisEntryId,
                "completedIterations":record.completedIterations,
                "maxIterations":record.maxIterations,
                "converged":record.converged,
            });
            (Some(message), done)
        }
        Err(err) if err.code == "CANCELLED" || cancel.is_cancelled() => {
            let (completedIterations, converged) = partial
                .as_ref()
                .map(|p| (p.completedIterations, p.converged))
                .unwrap_or_default();
            let message = partial.map(|p| p.toFailedMessage("cancelled", None, quotes));
            let done = json!({
                "type":"done","cancelled":true,"completedIterations":completedIterations,
                "maxIterations":maxIterations,"converged":converged,
            });
            (message, done)
        }
        Err(err) => {
            let message = partial.map(|p| p.toFailedMessage("error", Some(&err.message), quotes));
            (
                message,
                json!({"type":"error","message":err.message,"code":err.code}),
            )
        }
    }
}

pub(super) async fn start(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let prompt = trimmed(input, "prompt", 1, 128_000)?.to_owned();
    let (mut request, pinnedUi, quotes) = roundRequest(input, caller, &sessionId, &prompt)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let lease = requireAuthorizedWriteLease(&dir, lease)?;
    let authority = requireModelAuthority(control)?;
    let lookup = roundtableLookupEnv(
        control, caller, authority, &dir, &lease, &sessionId, &prompt,
    );
    let isOwner = lookup.isLocal || lookup.relayIdentity.is_some();
    let memoryHost = control.desktopHost.clone();
    let session = SessionTurn::load(
        dir,
        sessionId,
        lease.clone(),
        prompt,
        pinnedUi,
        quotes,
        "roundtable",
    )
    .await?;
    let client = Arc::new(RoundtableChatClient::new(lookup));
    let coordinator =
        RoundtableCoordinator::new(&session.dir, lease.clone(), client).map_err(mapScienceError)?;
    let (eventTx, eventRx) = mpsc::unbounded_channel();
    let handle = coordinator
        .prepareActiveHandle(
            &request.seats,
            &request.moderator,
            request.enableSynthesis,
            eventTx,
        )
        .map_err(mapScienceError)?;
    let cancel = CancellationToken::new();
    let runs = control.scienceRuns.clone();
    let runUuid = runs.registerRoundtable(
        &session.dir,
        &session.sessionId,
        handle.clone(),
        cancel.clone(),
    );
    let registration =
        session.registration(runs.clone(), runUuid, ScienceRunRegistry::clearRoundtable);
    let (tx, rx) = mpsc::unbounded_channel();
    let taskCancel = cancel.clone();

    tokio::spawn(async move {
        let userCreatedAt = nowIsoUtc();
        sendNdjsonEvent(
            &tx,
            &json!({"type":"session","sessionId":session.sessionId}),
        );
        let maxIterations = request.maxIterations;
        let seats: Arc<[RoundtableSeatConfig]> = request.seats.clone().into();
        let track = PartialTurnTrack::new(&request, seats.clone());
        let forward = tokio::spawn(track.forward(
            eventRx,
            tx.clone(),
            runs,
            session.dir.clone(),
            session.sessionId.clone(),
            runUuid,
        ));

        if isOwner {
            let block = roundMemory(memoryHost, session.dir.clone(), lease).await;
            if !block.is_empty() {
                request.prompt = format!("{block}\n\n{}", session.prompt);
            }
        }
        let outcome = coordinator.runRound(request, &handle, &taskCancel).await;
        // 运行表与当前任务各持一个事件发送端，先释放再等待转发器读完尾部。
        drop(registration);
        drop(handle);
        let partial = forward.await.ok();
        let (reply, terminal) = roundOutcome(
            outcome,
            partial,
            &seats,
            &session.quotes,
            maxIterations,
            &taskCancel,
        );
        if let Some(reply) = reply {
            session.save(userCreatedAt, reply).await;
        }
        sendNdjsonEvent(&tx, &terminal);
    });

    Ok(Out::Raw(ndjsonResponse(rx, cancel)))
}

pub(super) async fn steer(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let roundId = input
        .get("roundId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let content = trimmed(input, "content", 1, 16_000)?;
    let targetSeatId = input
        .get("targetSeatId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let targetSeatName = input
        .get("targetSeatName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let handle = control
        .scienceRuns
        .getRoundtableHandle(&dir, &sessionId, roundId)
        .map_err(|msg| TurnError::new(StatusCode::CONFLICT, msg))?;

    let rawInput = if content.starts_with('@') {
        content.to_owned()
    } else if let Some(target) = targetSeatId.or(targetSeatName) {
        format!("@{target} {content}")
    } else {
        content.to_owned()
    };

    let receipt = handle
        .steerWithReceipt(&rawInput)
        .map_err(mapScienceError)?;
    Ok(json!({
        "accepted": true,
        "id": receipt.id,
    }))
}

pub(super) async fn followUp(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let roundId = trimmed(input, "roundId", 1, 96)?.to_owned();
    let targetSeatId = trimmed(input, "targetSeatId", 1, 96)?.to_owned();
    let targetSeatName = input
        .get("targetSeatName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&targetSeatId)
        .to_owned();
    let prompt = trimmed(input, "prompt", 1, 128_000)?.to_owned();
    let (_, pinnedCore) = parsePinnedRefs(input.get("pinnedRefs"));
    let attachedQuotes = parseAttachedQuotes(input.get("quotes"));

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let authority = requireModelAuthority(control)?.clone();

    let chatClient = Arc::new(RoundtableChatClient::new(roundtableLookupEnv(
        control,
        caller,
        &authority,
        &dir,
        &leaseOwned,
        &sessionId,
        &prompt,
    )));
    let coordinator = RoundtableCoordinator::new(&dir, leaseOwned.clone(), chatClient)
        .map_err(mapScienceError)?;

    let cancel = CancellationToken::new();
    let (tx, rx) = mpsc::unbounded_channel();
    let (eventTx, mut eventRx) = mpsc::unbounded_channel();
    let taskCancel = cancel.clone();

    tokio::spawn(async move {
        let followUpId = format!("fu-{}", Uuid::new_v4());
        let txEvents = tx.clone();
        let seatForEvents = targetSeatId.clone();
        let fuIdEvents = followUpId.clone();
        let forwardTask = tokio::spawn(async move {
            while let Some(ev) = eventRx.recv().await {
                if let RoundtableEvent::SeatDelta { kind, delta, .. } = ev {
                    if kind == "thinking" {
                        sendNdjsonEvent(
                            &txEvents,
                            &json!({
                                "type": "followUpThinking",
                                "followUpId": fuIdEvents,
                                "seatId": seatForEvents,
                                "delta": delta,
                            }),
                        );
                    } else {
                        sendNdjsonEvent(
                            &txEvents,
                            &json!({
                                "type": "followUpText",
                                "followUpId": fuIdEvents,
                                "seatId": seatForEvents,
                                "delta": delta,
                            }),
                        );
                    }
                }
            }
        });

        let res = coordinator
            .followUpSeatInRound(
                &sessionId,
                Some(&roundId),
                &targetSeatId,
                &prompt,
                &pinnedCore,
                Some(eventTx),
                &taskCancel,
            )
            .await;
        let _ = forwardTask.await;

        match res {
            Ok(record) => {
                // 席位查阅过程只进思考链，界面上流式拼出的正文以最终回答为准。
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "followUpThinking",
                        "followUpId": followUpId,
                        "seatId": record.seatId,
                        "content": record.thinking.clone().unwrap_or_default(),
                    }),
                );
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "followUpText",
                        "followUpId": followUpId,
                        "seatId": record.seatId,
                        "content": record.content,
                    }),
                );
                let entryId = record.entryId.clone();
                let fuJson = json!({
                    "id": record.entryId,
                    "prompt": record.userPrompt,
                    "quotes": (!attachedQuotes.is_empty()).then_some(&attachedQuotes),
                    "targetSeatId": record.seatId,
                    "targetSeatName": if record.label.is_empty() { targetSeatName } else { record.label },
                    "modelId": record.modelId,
                    "thinkingLevel": record.thinkingLevel.unwrap_or(RunOptionsThinkingLevel::Off),
                    "status": "done",
                    "thinking": record.thinking.unwrap_or_default(),
                    "thinkingCollapsed": true,
                    "content": record.content,
                    "createdAt": record.createdAt,
                });
                let _ = tokio::task::spawn_blocking(move || {
                    let mut stored =
                        loadOrCreateStoredSession(&dir, &sessionId, "圆桌研讨", "roundtable")?;
                    for msg in stored.messages.iter_mut().rev() {
                        if let Some(rt) = msg.get_mut("roundtable").and_then(Value::as_object_mut)
                            && rt.get("roundId").and_then(Value::as_str) == Some(&roundId)
                        {
                            let list = rt
                                .entry("followUps")
                                .or_insert_with(|| json!([]))
                                .as_array_mut();
                            if let Some(arr) = list {
                                arr.push(fuJson);
                            }
                            break;
                        }
                    }
                    saveStoredSession(&dir, leaseOwned.as_deref(), &mut stored)
                })
                .await;
                sendNdjsonEvent(
                    &tx,
                    &json!({ "type": "done", "cancelled": false, "entryId": entryId }),
                );
            }
            Err(err) if err.code == "CANCELLED" || taskCancel.is_cancelled() => {
                sendNdjsonEvent(&tx, &json!({ "type": "done", "cancelled": true }));
            }
            Err(err) => {
                sendNdjsonEvent(
                    &tx,
                    &json!({ "type": "error", "message": err.message, "code": err.code }),
                );
            }
        }
    });

    Ok(Out::Raw(ndjsonResponse(rx, cancel)))
}

pub(super) async fn stop(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let roundId = input
        .get("roundId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let stopped = control
        .scienceRuns
        .cancelRoundtable(&dir, &sessionId, roundId);
    Ok(json!({ "stopped": stopped }))
}

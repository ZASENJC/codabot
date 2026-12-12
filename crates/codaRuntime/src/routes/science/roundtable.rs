//! Science 异构多模型圆桌流式编排、中途插话（Steering）、定向席位追问与中止路由。
//! 盲答、互评与 `@席位` 续答经 `RoundtableChatClient` 让席位只读查阅当前论文工作区（见 `roundtableLookup.rs`）。
//! 严格对齐 `packages/science/src/api.ts` 中 `RoundtableStreamEvent` 与 `ScienceChatMessage.roundtable` 结构。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    deriveSessionTitle, isDesktopLocalOwner, mapScienceError, ndjsonResponse, parseAttachedQuotes,
    parsePinnedRefs, parseThinkingLevelOpt, relayIdentityFor, requireAuthorizedWriteLease,
    requireDirectoryField, requireModelAuthority, resolveAuthorizedDir,
    roundtableLookup::{RoundtableChatClient, RoundtableLookupEnv},
    sendNdjsonEvent,
    sessions::{loadOrCreateStoredSession, saveStoredSession, validateSessionId},
};
use crate::{
    routes::{Caller, Control, Fail, Out, invalidField, trimmed, unavailable},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_contracts::RunOptionsThinkingLevel;
use coda_science::{
    roundtable::{
        ModeratorConfig, PeerVoteItem, RoundtableCoordinator, RoundtableEvent,
        RoundtableOpeningMode, RoundtableRoundRecord, RoundtableRunRequest, RoundtableSeatConfig,
        SeatOutputRecord, VoteStance, maxRoundtableIterations, maxWorkflowInstructionsChars,
        roundtablePresets, validateRoundtableConfig,
    },
    workspace::nowIsoUtc,
};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::PathBuf, sync::Arc};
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

struct PartialSeatTrack {
    seatId: String,
    roleName: String,
    modelId: String,
    thinkingLevel: RunOptionsThinkingLevel,
    status: String,
    thinking: String,
    content: String,
    error: Option<String>,
    reviewTargetLabel: Option<String>,
    reviewThinking: Option<String>,
    reviewContent: Option<String>,
    vote: Option<String>,
    voteReason: Option<String>,
    votes: Vec<PeerVoteItem>,
}

struct PartialIterationTrack {
    iteration: u8,
    consensusReached: bool,
    seats: Vec<PartialSeatTrack>,
}

impl PartialIterationTrack {
    fn new(iteration: u8, seats: &[RoundtableSeatConfig]) -> Self {
        Self {
            iteration,
            consensusReached: false,
            seats: seats
                .iter()
                .map(|s| PartialSeatTrack {
                    seatId: s.seatId.clone(),
                    roleName: s.label.clone(),
                    modelId: s.modelId.clone(),
                    thinkingLevel: s.thinkingLevel.unwrap_or(RunOptionsThinkingLevel::Off),
                    status: "pending".to_owned(),
                    thinking: String::new(),
                    content: String::new(),
                    error: None,
                    reviewTargetLabel: None,
                    reviewThinking: None,
                    reviewContent: None,
                    vote: None,
                    voteReason: None,
                    votes: Vec::new(),
                })
                .collect(),
        }
    }

    fn seatsToJson(&self, finalStatus: &str) -> Vec<Value> {
        self.seats
            .iter()
            .map(|s| {
                let st = if matches!(s.status.as_str(), "pending" | "thinking" | "streaming") {
                    finalStatus
                } else {
                    s.status.as_str()
                };
                json!({
                    "seatId": s.seatId,
                    "roleName": s.roleName,
                    "modelId": s.modelId,
                    "thinkingLevel": s.thinkingLevel,
                    "status": st,
                    "thinking": s.thinking,
                    "thinkingCollapsed": true,
                    "content": s.content,
                    "error": s.error,
                    "reviewTargetLabel": s.reviewTargetLabel,
                    "reviewThinking": s.reviewThinking,
                    "reviewContent": s.reviewContent,
                    "vote": s.vote,
                    "voteReason": s.voteReason,
                    "votes": s.votes,
                })
            })
            .collect()
    }
}

struct PartialTurnTrack {
    roundId: String,
    entryId: Option<String>,
    stage: String,
    openingMode: RoundtableOpeningMode,
    enablePeerReview: bool,
    enableSynthesis: bool,
    maxIterations: u8,
    stopOnConsensus: bool,
    workflowInstructions: Option<String>,
    completedIterations: u8,
    converged: bool,
    seatTemplates: Vec<RoundtableSeatConfig>,
    iterations: Vec<PartialIterationTrack>,
    modModelId: String,
    modThinkingLevel: RunOptionsThinkingLevel,
    modThinking: String,
    modContent: String,
    steers: Vec<Value>,
}

impl PartialTurnTrack {
    #[allow(clippy::too_many_arguments)]
    fn new(
        seats: &[RoundtableSeatConfig],
        moderator: &ModeratorConfig,
        openingMode: RoundtableOpeningMode,
        enablePeerReview: bool,
        enableSynthesis: bool,
        maxIterations: u8,
        stopOnConsensus: bool,
        workflowInstructions: Option<String>,
    ) -> Self {
        Self {
            roundId: format!("round-{}", Uuid::new_v4()),
            entryId: None,
            stage: "blind".to_owned(),
            openingMode,
            enablePeerReview,
            enableSynthesis,
            maxIterations,
            stopOnConsensus,
            workflowInstructions,
            completedIterations: 0,
            converged: false,
            seatTemplates: seats.to_vec(),
            iterations: vec![PartialIterationTrack::new(1, seats)],
            modModelId: moderator.modelId.clone(),
            modThinkingLevel: moderator.thinkingLevel.unwrap_or(RunOptionsThinkingLevel::Off),
            modThinking: String::new(),
            modContent: String::new(),
            steers: Vec::new(),
        }
    }

    fn ensureIterationMut(&mut self, iteration: u8) -> &mut PartialIterationTrack {
        let iterNum = iteration.max(1);
        if let Some(pos) = self.iterations.iter().position(|it| it.iteration == iterNum) {
            return &mut self.iterations[pos];
        }
        self.iterations
            .push(PartialIterationTrack::new(iterNum, &self.seatTemplates));
        let last = self.iterations.len() - 1;
        &mut self.iterations[last]
    }

    fn toFailedMessage(
        &self,
        finalStatus: &str,
        errMessage: Option<&str>,
        attachedQuotes: &[Value],
    ) -> Value {
        let iterationsJson: Vec<Value> = self
            .iterations
            .iter()
            .map(|it| {
                json!({
                    "iteration": it.iteration,
                    "consensusReached": it.consensusReached,
                    "seats": it.seatsToJson(finalStatus),
                })
            })
            .collect();
        let finalSeats = self
            .iterations
            .last()
            .map(|it| it.seatsToJson(finalStatus))
            .unwrap_or_default();
        let sec = if self.enableSynthesis && !self.modContent.is_empty() {
            parseModeratorSections(&self.modContent)
        } else {
            ModeratorSections {
                consensus: None,
                divergences: None,
                openQuestions: None,
            }
        };
        let modStatus = if self.enableSynthesis {
            finalStatus
        } else {
            "skipped"
        };
        let modError = if self.enableSynthesis {
            errMessage
        } else {
            None
        };
        json!({
            "id": format!("rt-{}", self.roundId),
            "entryId": self.entryId,
            "role": "roundtable",
            "content": self.modContent,
            "quotes": (!attachedQuotes.is_empty()).then_some(attachedQuotes),
            "roundtable": {
                "roundId": self.roundId,
                "entryId": self.entryId,
                "status": finalStatus,
                "openingMode": self.openingMode,
                "enablePeerReview": self.enablePeerReview,
                "enableSynthesis": self.enableSynthesis,
                "maxIterations": self.maxIterations,
                "stopOnConsensus": self.stopOnConsensus,
                "workflowInstructions": self.workflowInstructions,
                "completedIterations": self.completedIterations,
                "converged": self.converged,
                "iterations": iterationsJson,
                "seats": finalSeats,
                "moderator": {
                    "modelId": self.modModelId,
                    "thinkingLevel": self.modThinkingLevel,
                    "status": modStatus,
                    "thinking": self.modThinking,
                    "thinkingCollapsed": true,
                    "content": self.modContent,
                    "consensus": sec.consensus,
                    "divergences": sec.divergences,
                    "openQuestions": sec.openQuestions,
                    "error": modError,
                },
                "steers": self.steers,
                "followUps": [],
                "error": errMessage,
            },
            "createdAt": nowIsoUtc(),
        })
    }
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
        dataRoot: control.data.clone(),
        botsRoot: control.bots.clone(),
        bundleTools: control.bundleTools().map(std::path::Path::to_path_buf),
        protectedRoots: control.protectedRoots().to_vec(),
        settings: control.settings().clone(),
        policy: control.botPolicy().ok(),
        scienceState: control.scienceState(),
        memory: control.memory.clone(),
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

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let authority = requireModelAuthority(control)?.clone();
    let relayId = relayIdentityFor(caller);
    let isOwner = isLocal || relayId.is_some();
    let hostForSciMem = control.desktopHost.clone();
    let lookupEnv =
        roundtableLookupEnv(control, caller, &authority, &dir, &leaseOwned, &sessionId, &prompt);

    let existingStored = tokio::task::spawn_blocking({
        let dir = dir.clone();
        let sessionId = sessionId.clone();
        let promptTitle: String = prompt.chars().take(48).collect();
        move || loadOrCreateStoredSession(&dir, &sessionId, &promptTitle, "roundtable")
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(mapScienceError)?;

    let chatClient = Arc::new(RoundtableChatClient::new(lookupEnv));
    let coordinator = RoundtableCoordinator::new(&dir, leaseOwned.clone(), chatClient)
        .map_err(mapScienceError)?;
    let (eventTx, mut eventRx) = mpsc::unbounded_channel();
    let activeHandle = coordinator
        .prepareActiveHandle(&seats, &moderator, enableSynthesis, eventTx)
        .map_err(mapScienceError)?;

    let cancel = CancellationToken::new();
    let runUuid = control.scienceRuns.registerRoundtable(
        &dir,
        &sessionId,
        activeHandle.clone(),
        cancel.clone(),
    );
    let (tx, rx) = mpsc::unbounded_channel();
    let runs = control.scienceRuns.clone();
    let taskCancel = cancel.clone();

    tokio::spawn(async move {
        struct RoundtableCleanup {
            runs: Arc<crate::science::ScienceRunRegistry>,
            dir: PathBuf,
            sessionId: String,
            runUuid: Uuid,
        }
        impl Drop for RoundtableCleanup {
            fn drop(&mut self) {
                self.runs
                    .clearRoundtable(&self.dir, &self.sessionId, self.runUuid);
            }
        }
        let _cleanup = RoundtableCleanup {
            runs: runs.clone(),
            dir: dir.clone(),
            sessionId: sessionId.clone(),
            runUuid,
        };

        let userCreatedAt = nowIsoUtc();
        sendNdjsonEvent(&tx, &json!({ "type": "session", "sessionId": sessionId }));

        let seatNames: HashMap<String, String> = seats
            .iter()
            .map(|s| (s.seatId.clone(), s.label.clone()))
            .collect();
        let runSeats = seats.clone();
        let runMod = moderator.clone();
        let trackWorkflowInstructions = workflowInstructions.clone();

        let txEvents = tx.clone();
        let runsEvents = runs.clone();
        let dirEvents = dir.clone();
        let sessEvents = sessionId.clone();
        let forwardTask = tokio::spawn(async move {
            let mut partial = PartialTurnTrack::new(
                &runSeats,
                &runMod,
                openingMode,
                enablePeerReview,
                enableSynthesis,
                maxIterations,
                stopOnConsensus,
                trackWorkflowInstructions,
            );
            let mut seatStreamStarted: HashMap<(u8, String, String), bool> = HashMap::new();

            while let Some(ev) = eventRx.recv().await {
                match ev {
                    RoundtableEvent::RoundStarted {
                        roundId,
                        openingMode,
                        enablePeerReview,
                        enableSynthesis,
                        maxIterations,
                        stopOnConsensus,
                        ..
                    } => {
                        partial.roundId = roundId.clone();
                        runsEvents.setRoundtableId(&dirEvents, &sessEvents, runUuid, &roundId);
                        sendNdjsonEvent(
                            &txEvents,
                            &json!({
                                "type": "roundStarted",
                                "roundId": roundId,
                                "openingMode": openingMode,
                                "enablePeerReview": enablePeerReview,
                                "enableSynthesis": enableSynthesis,
                                "maxIterations": maxIterations,
                                "stopOnConsensus": stopOnConsensus,
                            }),
                        );
                    }
                    RoundtableEvent::PhaseChanged {
                        phase,
                        iteration,
                        maxIterations,
                    } => {
                        let stage = phaseToStage(&phase);
                        partial.stage = stage.to_owned();
                        partial.maxIterations = maxIterations;
                        if stage != "synthesis" {
                            let _ = partial.ensureIterationMut(iteration);
                        }
                        sendNdjsonEvent(
                            &txEvents,
                            &json!({
                                "type": "stageChanged",
                                "stage": stage,
                                "iteration": iteration,
                                "maxIterations": maxIterations,
                            }),
                        );
                    }
                    RoundtableEvent::SeatStarted {
                        phase,
                        iteration,
                        seatId,
                        ..
                    } => {
                        if seatId != "moderator" && isSeatStagePhase(&phase) {
                            let stage = phaseToStage(&phase);
                            if let Some(s) = partial
                                .ensureIterationMut(iteration)
                                .seats
                                .iter_mut()
                                .find(|s| s.seatId == seatId)
                            {
                                s.status = "thinking".to_owned();
                            }
                            sendNdjsonEvent(
                                &txEvents,
                                &json!({
                                    "type": "seatStatus",
                                    "seatId": seatId,
                                    "status": "thinking",
                                    "stage": stage,
                                    "iteration": iteration,
                                }),
                            );
                        }
                    }
                    RoundtableEvent::SeatDelta {
                        phase,
                        iteration,
                        seatId,
                        kind,
                        delta,
                    } => {
                        if seatId == "moderator" || phase == "synthesis" {
                            if kind == "thinking" {
                                partial.modThinking.push_str(&delta);
                                sendNdjsonEvent(
                                    &txEvents,
                                    &json!({ "type": "moderatorThinking", "delta": delta }),
                                );
                            } else {
                                partial.modContent.push_str(&delta);
                                sendNdjsonEvent(
                                    &txEvents,
                                    &json!({ "type": "moderatorText", "delta": delta }),
                                );
                            }
                        } else if isSeatStagePhase(&phase) {
                            let stage = phaseToStage(&phase);
                            if kind == "thinking" {
                                if let Some(s) = partial
                                    .ensureIterationMut(iteration)
                                    .seats
                                    .iter_mut()
                                    .find(|s| s.seatId == seatId)
                                {
                                    if stage == "review" {
                                        s.reviewThinking
                                            .get_or_insert_with(String::new)
                                            .push_str(&delta);
                                    } else {
                                        s.status = "thinking".to_owned();
                                        s.thinking.push_str(&delta);
                                    }
                                }
                                sendNdjsonEvent(
                                    &txEvents,
                                    &json!({
                                        "type": "seatThinking",
                                        "seatId": seatId,
                                        "delta": delta,
                                        "stage": stage,
                                        "iteration": iteration,
                                    }),
                                );
                            } else {
                                let key = (iteration, stage.to_owned(), seatId.clone());
                                if !seatStreamStarted.contains_key(&key)
                                    && matches!(stage, "blind" | "revise")
                                {
                                    seatStreamStarted.insert(key, true);
                                    sendNdjsonEvent(
                                        &txEvents,
                                        &json!({
                                            "type": "seatStatus",
                                            "seatId": seatId,
                                            "status": "streaming",
                                            "stage": stage,
                                            "iteration": iteration,
                                        }),
                                    );
                                }
                                if let Some(s) = partial
                                    .ensureIterationMut(iteration)
                                    .seats
                                    .iter_mut()
                                    .find(|s| s.seatId == seatId)
                                {
                                    if stage == "review" {
                                        s.reviewContent
                                            .get_or_insert_with(String::new)
                                            .push_str(&delta);
                                    } else {
                                        s.status = "streaming".to_owned();
                                        s.content.push_str(&delta);
                                    }
                                }
                                sendNdjsonEvent(
                                    &txEvents,
                                    &json!({
                                        "type": "seatText",
                                        "seatId": seatId,
                                        "delta": delta,
                                        "stage": stage,
                                        "iteration": iteration,
                                    }),
                                );
                            }
                        }
                    }
                    RoundtableEvent::SeatCompleted {
                        phase,
                        iteration,
                        seatId,
                        content,
                        thinking,
                        votes,
                        ..
                    } => {
                        if isSeatStagePhase(&phase) {
                            let stage = phaseToStage(&phase);
                            let (voteStr, targets, reason) = if stage == "review" {
                                summarizeVote(&votes)
                            } else {
                                (None, None, None)
                            };
                            if let Some(s) = partial
                                .ensureIterationMut(iteration)
                                .seats
                                .iter_mut()
                                .find(|s| s.seatId == seatId)
                            {
                                s.status = "done".to_owned();
                                if stage == "review" {
                                    s.reviewThinking = thinking.clone();
                                    s.reviewContent = Some(content.clone());
                                    s.reviewTargetLabel = targets.clone();
                                    s.vote = voteStr.map(str::to_owned);
                                    s.voteReason = reason.clone();
                                    s.votes = votes.clone();
                                } else {
                                    s.thinking = thinking.clone().unwrap_or_default();
                                    s.content = content.clone();
                                }
                            }
                            if let Some(t) = thinking.as_deref().filter(|s| !s.is_empty()) {
                                sendNdjsonEvent(
                                    &txEvents,
                                    &json!({
                                        "type": "seatThinking",
                                        "seatId": seatId,
                                        "content": t,
                                        "stage": stage,
                                        "iteration": iteration,
                                        "done": true,
                                    }),
                                );
                            }
                            sendNdjsonEvent(
                                &txEvents,
                                &json!({
                                    "type": "seatText",
                                    "seatId": seatId,
                                    "content": content,
                                    "stage": stage,
                                    "iteration": iteration,
                                    "targetLabel": targets,
                                    "done": true,
                                }),
                            );
                            if let Some(v) = voteStr {
                                sendNdjsonEvent(
                                    &txEvents,
                                    &json!({
                                        "type": "seatVote",
                                        "seatId": seatId,
                                        "vote": v,
                                        "reason": reason,
                                        "iteration": iteration,
                                        "votes": votes,
                                    }),
                                );
                            }
                            sendNdjsonEvent(
                                &txEvents,
                                &json!({
                                    "type": "seatStatus",
                                    "seatId": seatId,
                                    "status": "done",
                                    "stage": stage,
                                    "iteration": iteration,
                                }),
                            );
                        }
                    }
                    RoundtableEvent::SeatFailed {
                        phase,
                        iteration,
                        seatId,
                        message,
                    } => {
                        if seatId != "moderator" {
                            let stage = phaseToStage(&phase);
                            if let Some(s) = partial
                                .ensureIterationMut(iteration)
                                .seats
                                .iter_mut()
                                .find(|s| s.seatId == seatId)
                            {
                                s.status = "error".to_owned();
                                s.error = Some(message.clone());
                            }
                            sendNdjsonEvent(
                                &txEvents,
                                &json!({
                                    "type": "seatStatus",
                                    "seatId": seatId,
                                    "status": "error",
                                    "stage": stage,
                                    "iteration": iteration,
                                    "error": message,
                                }),
                            );
                        }
                    }
                    RoundtableEvent::IterationCompleted {
                        iteration,
                        maxIterations,
                        consensusReached,
                        willContinue,
                    } => {
                        partial.completedIterations = iteration;
                        partial.maxIterations = maxIterations;
                        partial.ensureIterationMut(iteration).consensusReached = consensusReached;
                        if consensusReached && (partial.stopOnConsensus || !willContinue) {
                            partial.converged = true;
                        }
                        sendNdjsonEvent(
                            &txEvents,
                            &json!({
                                "type": "iterationCompleted",
                                "iteration": iteration,
                                "maxIterations": maxIterations,
                                "consensusReached": consensusReached,
                                "willContinue": willContinue,
                            }),
                        );
                    }
                    RoundtableEvent::SteeringInjected {
                        id,
                        targetSeatId,
                        content,
                        createdAt,
                    } => {
                        let targetName = targetSeatId
                            .as_deref()
                            .and_then(|sid| seatNames.get(sid).cloned());
                        let steerJson = json!({
                            "type": "steerAccepted",
                            "id": id,
                            "content": content,
                            "targetSeatId": targetSeatId,
                            "targetSeatName": targetName,
                            "createdAt": createdAt,
                        });
                        partial.steers.push(json!({
                            "id": id,
                            "content": content,
                            "targetSeatId": targetSeatId,
                            "targetSeatName": targetName,
                            "createdAt": createdAt,
                        }));
                        sendNdjsonEvent(&txEvents, &steerJson);
                    }
                    RoundtableEvent::SynthesisCompleted {
                        entryId,
                        content,
                        thinking,
                    } => {
                        partial.entryId = Some(entryId);
                        partial.modThinking = thinking.clone().unwrap_or_default();
                        partial.modContent = content.clone();
                        if let Some(t) = thinking.as_deref().filter(|s| !s.is_empty()) {
                            sendNdjsonEvent(
                                &txEvents,
                                &json!({ "type": "moderatorThinking", "content": t, "done": true }),
                            );
                        }
                        sendNdjsonEvent(
                            &txEvents,
                            &json!({ "type": "moderatorText", "content": content, "done": true }),
                        );
                        let sec = parseModeratorSections(&content);
                        sendNdjsonEvent(
                            &txEvents,
                            &json!({
                                "type": "moderatorStructured",
                                "consensus": sec.consensus,
                                "divergences": sec.divergences,
                                "openQuestions": sec.openQuestions,
                            }),
                        );
                    }
                    RoundtableEvent::Heartbeat { .. }
                    | RoundtableEvent::FollowUpCompleted { .. }
                    | RoundtableEvent::RoundFinished { .. }
                    | RoundtableEvent::RoundFailed { .. } => {}
                }
            }
            partial
        });

        let memBlock = if isOwner {
            let dirForMem = dir.clone();
            let hostClone = hostForSciMem.clone();
            let leaseForMem = leaseOwned.clone();
            tokio::task::spawn_blocking(move || {
                match super::chat::prepareScienceWorkspaceMemorySync(
                    &hostClone,
                    &dirForMem,
                    leaseForMem.as_deref(),
                ) {
                    Ok(prepared) => prepared.map(|(_, _, b)| b).unwrap_or_default(),
                    Err(reason) => super::chat::scienceMemoryUnavailableNotice(&reason),
                }
            })
            .await
            .unwrap_or_default()
        } else {
            String::new()
        };
        let promptForRoundtable = if memBlock.is_empty() {
            prompt.clone()
        } else {
            format!("{memBlock}\n\n{prompt}")
        };

        let req = RoundtableRunRequest {
            sessionId: Some(sessionId.clone()),
            prompt: promptForRoundtable,
            seats: seats.clone(),
            moderator,
            openingMode,
            enablePeerReview,
            enableSynthesis,
            maxIterations,
            stopOnConsensus,
            workflowInstructions,
            pinnedReferences: pinnedCore,
        };
        let runOutcome = coordinator.runRound(req, &activeHandle, &taskCancel).await;
        runs.clearRoundtable(&dir, &sessionId, runUuid);
        drop(activeHandle);
        let partial = forwardTask.await.ok();

        let mut stored = existingStored;
        if stored.messages.is_empty()
            && matches!(
                stored.session.title.as_str(),
                "新科研研讨" | "新圆桌研讨" | "科研研讨"
            )
        {
            stored.session.title = deriveSessionTitle(&prompt, &attachedQuotes);
        }
        stored.messages.push(json!({
            "id": format!("u-{}", Uuid::new_v4()),
            "role": "user",
            "content": prompt,
            "pinnedRefs": (!pinnedUi.is_empty()).then_some(pinnedUi),
            "quotes": (!attachedQuotes.is_empty()).then_some(&attachedQuotes),
            "createdAt": userCreatedAt,
        }));

        match runOutcome {
            Ok(record) => {
                let entryId = record.synthesisEntryId.clone();
                let completedIterations = record.completedIterations;
                let maxIter = record.maxIterations;
                let converged = record.converged;
                stored
                    .messages
                    .push(roundRecordToMessage(&record, &seats, &attachedQuotes));
                if !super::sessions::persistStream(&tx, move || {
                    saveStoredSession(&dir, leaseOwned.as_deref(), &mut stored)
                })
                .await
                {
                    return;
                }
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "done",
                        "cancelled": false,
                        "entryId": entryId,
                        "completedIterations": completedIterations,
                        "maxIterations": maxIter,
                        "converged": converged,
                    }),
                );
            }
            Err(err) if err.code == "CANCELLED" || taskCancel.is_cancelled() => {
                let (completedIterations, converged) = partial
                    .as_ref()
                    .map(|p| (p.completedIterations, p.converged))
                    .unwrap_or((0, false));
                if let Some(p) = partial {
                    stored
                        .messages
                        .push(p.toFailedMessage("cancelled", None, &attachedQuotes));
                    if !super::sessions::persistStream(&tx, move || {
                        saveStoredSession(&dir, leaseOwned.as_deref(), &mut stored)
                    })
                    .await
                    {
                        return;
                    }
                }
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "done",
                        "cancelled": true,
                        "completedIterations": completedIterations,
                        "maxIterations": maxIterations,
                        "converged": converged,
                    }),
                );
            }
            Err(err) => {
                if let Some(p) = partial {
                    stored
                        .messages
                        .push(p.toFailedMessage("error", Some(&err.message), &attachedQuotes));
                    if !super::sessions::persistStream(&tx, move || {
                        saveStoredSession(&dir, leaseOwned.as_deref(), &mut stored)
                    })
                    .await
                    {
                        return;
                    }
                }
                sendNdjsonEvent(
                    &tx,
                    &json!({ "type": "error", "message": err.message, "code": err.code }),
                );
            }
        }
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

    let receipt = handle.steerWithReceipt(&rawInput).map_err(mapScienceError)?;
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
                if !super::sessions::persistStream(&tx, move || {
                    let mut stored = loadOrCreateStoredSession(&dir, &sessionId, "圆桌研讨", "roundtable")?;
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
                .await
                {
                    return;
                }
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

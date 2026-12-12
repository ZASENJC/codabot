//! 一次圆桌的流式投影。事件顺序和终态前保留的部分记录在同一路径更新。
use super::*;
use crate::science::ScienceRunRegistry;
use bytes::Bytes;
use std::collections::HashSet;

struct PartialSeatTrack {
    status: &'static str,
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
    fn new(iteration: u8, count: usize) -> Self {
        Self {
            iteration,
            consensusReached: false,
            seats: (0..count)
                .map(|_| PartialSeatTrack {
                    status: "pending",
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

    fn seatsToJson(&self, templates: &[RoundtableSeatConfig], finalStatus: &str) -> Vec<Value> {
        self.seats
            .iter()
            .zip(templates)
            .map(|(s, template)| {
                let st = if matches!(s.status, "pending" | "thinking" | "streaming") {
                    finalStatus
                } else {
                    s.status
                };
                json!({
                    "seatId": template.seatId,
                    "roleName": template.label,
                    "modelId": template.modelId,
                    "thinkingLevel": template.thinkingLevel.unwrap_or(RunOptionsThinkingLevel::Off),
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

pub(super) struct PartialTurnTrack {
    roundId: String,
    entryId: Option<String>,
    streaming: HashSet<(u8, &'static str, String)>,
    openingMode: RoundtableOpeningMode,
    enablePeerReview: bool,
    enableSynthesis: bool,
    maxIterations: u8,
    stopOnConsensus: bool,
    workflowInstructions: Option<String>,
    pub(super) completedIterations: u8,
    pub(super) converged: bool,
    seatTemplates: Arc<[RoundtableSeatConfig]>,
    iterations: Vec<PartialIterationTrack>,
    modModelId: String,
    modThinkingLevel: RunOptionsThinkingLevel,
    modThinking: String,
    modContent: String,
    steers: Vec<Value>,
}

impl PartialTurnTrack {
    pub(super) fn new(request: &RoundtableRunRequest, seats: Arc<[RoundtableSeatConfig]>) -> Self {
        Self {
            roundId: format!("round-{}", Uuid::new_v4()),
            entryId: None,
            streaming: HashSet::new(),
            openingMode: request.openingMode,
            enablePeerReview: request.enablePeerReview,
            enableSynthesis: request.enableSynthesis,
            maxIterations: request.maxIterations,
            stopOnConsensus: request.stopOnConsensus,
            workflowInstructions: request.workflowInstructions.clone(),
            completedIterations: 0,
            converged: false,
            iterations: vec![PartialIterationTrack::new(1, seats.len())],
            seatTemplates: seats,
            modModelId: request.moderator.modelId.clone(),
            modThinkingLevel: request
                .moderator
                .thinkingLevel
                .unwrap_or(RunOptionsThinkingLevel::Off),
            modThinking: String::new(),
            modContent: String::new(),
            steers: Vec::new(),
        }
    }

    fn ensureIterationMut(&mut self, iteration: u8) -> &mut PartialIterationTrack {
        let iterNum = iteration.max(1);
        if let Some(pos) = self
            .iterations
            .iter()
            .position(|it| it.iteration == iterNum)
        {
            return &mut self.iterations[pos];
        }
        self.iterations.push(PartialIterationTrack::new(
            iterNum,
            self.seatTemplates.len(),
        ));
        let last = self.iterations.len() - 1;
        &mut self.iterations[last]
    }

    pub(super) fn toFailedMessage(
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
                    "seats": it.seatsToJson(&self.seatTemplates, finalStatus),
                })
            })
            .collect();
        let finalSeats = self
            .iterations
            .last()
            .map(|it| it.seatsToJson(&self.seatTemplates, finalStatus))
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

impl PartialTurnTrack {
    fn seat(&mut self, iteration: u8, seatId: &str) -> Option<&mut PartialSeatTrack> {
        let index = self.seatTemplates.iter().position(|s| s.seatId == seatId);
        let current = self.ensureIterationMut(iteration);
        current.seats.get_mut(index?)
    }

    pub(super) async fn forward(
        mut self,
        mut events: mpsc::UnboundedReceiver<RoundtableEvent>,
        tx: mpsc::UnboundedSender<Bytes>,
        runs: Arc<ScienceRunRegistry>,
        dir: PathBuf,
        sessionId: String,
        runUuid: Uuid,
    ) -> Self {
        while let Some(event) = events.recv().await {
            match event {
                RoundtableEvent::RoundStarted {
                    roundId,
                    openingMode,
                    enablePeerReview,
                    enableSynthesis,
                    maxIterations,
                    stopOnConsensus,
                    ..
                } => {
                    runs.setRoundtableId(&dir, &sessionId, runUuid, &roundId);
                    self.roundId = roundId;
                    sendNdjsonEvent(
                        &tx,
                        &json!({
                            "type":"roundStarted","roundId":self.roundId,"openingMode":openingMode,
                            "enablePeerReview":enablePeerReview,"enableSynthesis":enableSynthesis,
                            "maxIterations":maxIterations,"stopOnConsensus":stopOnConsensus,
                        }),
                    );
                }
                RoundtableEvent::PhaseChanged {
                    phase,
                    iteration,
                    maxIterations,
                } => {
                    let stage = phaseToStage(&phase);
                    self.maxIterations = maxIterations;
                    if stage != "synthesis" {
                        self.ensureIterationMut(iteration);
                    }
                    sendNdjsonEvent(
                        &tx,
                        &json!({"type":"stageChanged","stage":stage,"iteration":iteration,"maxIterations":maxIterations}),
                    );
                }
                RoundtableEvent::SeatStarted {
                    phase,
                    iteration,
                    seatId,
                    ..
                } => {
                    if seatId != "moderator" && isSeatStagePhase(&phase) {
                        if let Some(seat) = self.seat(iteration, &seatId) {
                            seat.status = "thinking";
                        }
                        seatStatus(&tx, iteration, &seatId, phaseToStage(&phase), "thinking");
                    }
                }
                RoundtableEvent::SeatDelta {
                    phase,
                    iteration,
                    seatId,
                    kind,
                    delta,
                } => self.delta(&tx, iteration, &seatId, &phase, &kind, &delta),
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
                        self.completeSeat(
                            &tx,
                            iteration,
                            &seatId,
                            phaseToStage(&phase),
                            SeatResponse {
                                content,
                                thinking,
                                votes,
                            },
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
                        if let Some(seat) = self.seat(iteration, &seatId) {
                            seat.status = "error";
                            seat.error = Some(message.clone());
                        }
                        sendNdjsonEvent(
                            &tx,
                            &json!({
                                "type":"seatStatus","seatId":seatId,"status":"error",
                                "stage":phaseToStage(&phase),"iteration":iteration,"error":message,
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
                    self.completedIterations = iteration;
                    self.maxIterations = maxIterations;
                    self.ensureIterationMut(iteration).consensusReached = consensusReached;
                    if consensusReached && (self.stopOnConsensus || !willContinue) {
                        self.converged = true;
                    }
                    sendNdjsonEvent(
                        &tx,
                        &json!({
                            "type":"iterationCompleted","iteration":iteration,"maxIterations":maxIterations,
                            "consensusReached":consensusReached,"willContinue":willContinue,
                        }),
                    );
                }
                RoundtableEvent::SteeringInjected {
                    id,
                    targetSeatId,
                    content,
                    createdAt,
                } => {
                    let targetName = targetSeatId.as_deref().and_then(|id| {
                        self.seatTemplates
                            .iter()
                            .find(|s| s.seatId == id)
                            .map(|s| s.label.as_str())
                    });
                    let mut steer = json!({
                        "type":"steerAccepted","id":id,"content":content,"targetSeatId":targetSeatId,
                        "targetSeatName":targetName,"createdAt":createdAt,
                    });
                    sendNdjsonEvent(&tx, &steer);
                    if let Some(item) = steer.as_object_mut() {
                        item.shift_remove("type");
                    }
                    self.steers.push(steer);
                }
                RoundtableEvent::SynthesisCompleted {
                    entryId,
                    content,
                    thinking,
                } => self.synthesis(&tx, entryId, content, thinking),
                RoundtableEvent::Heartbeat { .. }
                | RoundtableEvent::FollowUpCompleted { .. }
                | RoundtableEvent::RoundFinished { .. }
                | RoundtableEvent::RoundFailed { .. } => {}
            }
        }
        self
    }

    fn delta(
        &mut self,
        tx: &mpsc::UnboundedSender<Bytes>,
        iteration: u8,
        seatId: &str,
        phase: &str,
        kind: &str,
        delta: &str,
    ) {
        let thinking = kind == "thinking";
        if seatId == "moderator" || phase == "synthesis" {
            let name = if thinking {
                self.modThinking.push_str(delta);
                "moderatorThinking"
            } else {
                self.modContent.push_str(delta);
                "moderatorText"
            };
            sendNdjsonEvent(tx, &json!({"type":name,"delta":delta}));
            return;
        }
        if !isSeatStagePhase(phase) {
            return;
        }
        let stage = phaseToStage(phase);
        let review = stage == "review";
        if let Some(seat) = self.seat(iteration, seatId) {
            let target = match (review, thinking) {
                (true, true) => seat.reviewThinking.get_or_insert_with(String::new),
                (true, false) => seat.reviewContent.get_or_insert_with(String::new),
                (false, true) => {
                    seat.status = "thinking";
                    &mut seat.thinking
                }
                (false, false) => {
                    seat.status = "streaming";
                    &mut seat.content
                }
            };
            target.push_str(delta);
        }
        if !thinking && !review && self.streaming.insert((iteration, stage, seatId.to_owned())) {
            seatStatus(tx, iteration, seatId, stage, "streaming");
        }
        let name = if thinking { "seatThinking" } else { "seatText" };
        sendNdjsonEvent(
            tx,
            &json!({"type":name,"seatId":seatId,"delta":delta,"stage":stage,"iteration":iteration}),
        );
    }

    fn completeSeat(
        &mut self,
        tx: &mpsc::UnboundedSender<Bytes>,
        iteration: u8,
        seatId: &str,
        stage: &str,
        response: SeatResponse,
    ) {
        let SeatResponse {
            content,
            thinking,
            votes,
        } = response;
        let (vote, targets, reason) = if stage == "review" {
            summarizeVote(&votes)
        } else {
            (None, None, None)
        };
        if let Some(text) = thinking.as_deref().filter(|text| !text.is_empty()) {
            sendNdjsonEvent(
                tx,
                &json!({"type":"seatThinking","seatId":seatId,"content":text,"stage":stage,"iteration":iteration,"done":true}),
            );
        }
        sendNdjsonEvent(
            tx,
            &json!({"type":"seatText","seatId":seatId,"content":content,"stage":stage,"iteration":iteration,"targetLabel":targets,"done":true}),
        );
        if let Some(stance) = vote {
            sendNdjsonEvent(
                tx,
                &json!({"type":"seatVote","seatId":seatId,"vote":stance,"reason":reason,"iteration":iteration,"votes":votes}),
            );
        }
        seatStatus(tx, iteration, seatId, stage, "done");
        if let Some(seat) = self.seat(iteration, seatId) {
            seat.status = "done";
            if stage == "review" {
                seat.reviewThinking = thinking;
                seat.reviewContent = Some(content);
                seat.reviewTargetLabel = targets;
                seat.vote = vote.map(str::to_owned);
                seat.voteReason = reason;
                seat.votes = votes;
            } else {
                seat.thinking = thinking.unwrap_or_default();
                seat.content = content;
            }
        }
    }

    fn synthesis(
        &mut self,
        tx: &mpsc::UnboundedSender<Bytes>,
        entryId: String,
        content: String,
        thinking: Option<String>,
    ) {
        self.entryId = Some(entryId);
        self.modThinking = thinking.unwrap_or_default();
        self.modContent = content;
        if !self.modThinking.is_empty() {
            sendNdjsonEvent(
                tx,
                &json!({"type":"moderatorThinking","content":self.modThinking,"done":true}),
            );
        }
        sendNdjsonEvent(
            tx,
            &json!({"type":"moderatorText","content":self.modContent,"done":true}),
        );
        let sections = parseModeratorSections(&self.modContent);
        sendNdjsonEvent(
            tx,
            &json!({
                "type":"moderatorStructured",
                "consensus":sections.consensus,
                "divergences":sections.divergences,
                "openQuestions":sections.openQuestions,
            }),
        );
    }
}

struct SeatResponse {
    content: String,
    thinking: Option<String>,
    votes: Vec<PeerVoteItem>,
}

fn seatStatus(
    tx: &mpsc::UnboundedSender<Bytes>,
    iteration: u8,
    seatId: &str,
    stage: &str,
    status: &str,
) {
    sendNdjsonEvent(
        tx,
        &json!({"type":"seatStatus","seatId":seatId,"status":status,"stage":stage,"iteration":iteration}),
    );
}

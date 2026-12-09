use crate::{
    bibtex::syncReferencesBib,
    error::{ScienceError, ScienceResult},
    ocr::BoxFuture,
    paperIndex::{
        readPaperMarkdownSegment, readWorkspaceMarkdownFile, syncWorkspaceIndex,
    },
    prompts::{
        roundtableBlindSystemPrompt, roundtableCritiqueSystemPrompt,
        roundtableSynthesisSystemPrompt,
    },
    workspace::{
        ensureWorkspaceDirs, maxJsonReadBytes, nowIsoUtc, readWorkspaceText,
        requireValidProjectManifest, resolveExistingDirectory, sanitizeSlug, validateRelativeSegments,
        validateSlug, writeWorkspaceText,
    },
};
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::storage::WriteMode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const heartbeatInterval: Duration = Duration::from_secs(5);
const maxPinnedReferenceChars: usize = 36_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub enum ChatStreamDelta {
    Text(String),
    Thinking(String),
}

pub type ChatStreamCallback = Arc<dyn Fn(ChatStreamDelta) + Send + Sync>;

pub struct ChatRequest<'a> {
    pub modelId: &'a str,
    pub customProviderId: Option<&'a str>,
    pub thinkingLevel: Option<RunOptionsThinkingLevel>,
    pub systemPrompt: &'a str,
    pub messages: &'a [ChatMessage],
    pub onDelta: ChatStreamCallback,
    pub cancel: &'a CancellationToken,
    /// 允许宿主在本次请求里让模型只读查阅当前论文工作区（见 `tools::scienceWorkspaceLookupDescriptors`）；
    /// 圆桌盲答、互评与 `@席位` 续答开启，主持收束与 OCR 校对不开启。
    pub workspaceLookup: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatResponse {
    pub text: String,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub inputTokens: Option<u64>,
    #[serde(default)]
    pub outputTokens: Option<u64>,
}

pub trait ScienceChatClient: Send + Sync {
    fn complete<'a>(&'a self, request: ChatRequest<'a>) -> BoxFuture<'a, ScienceResult<ChatResponse>>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundtableSeatConfig {
    pub seatId: String,
    pub label: String,
    pub role: String,
    pub modelId: String,
    #[serde(default)]
    pub customProviderId: Option<String>,
    #[serde(default)]
    pub thinkingLevel: Option<RunOptionsThinkingLevel>,
    #[serde(default)]
    pub systemPersona: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeratorConfig {
    pub modelId: String,
    #[serde(default)]
    pub customProviderId: Option<String>,
    #[serde(default)]
    pub thinkingLevel: Option<RunOptionsThinkingLevel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundtablePresetSlot {
    pub slotId: String,
    pub label: String,
    pub role: String,
    pub recommendedThinkingLevel: RunOptionsThinkingLevel,
    pub systemPersona: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundtablePresetInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enablePeerReview: bool,
    pub slots: Vec<RoundtablePresetSlot>,
}

pub fn roundtablePresets() -> Vec<RoundtablePresetInfo> {
    vec![
        RoundtablePresetInfo {
            id: "socialCritique".to_owned(),
            name: "社科思辨组".to_owned(),
            description: "理论建构、反方挑刺与政策外推风险平衡，适合社会学、经济学、法政与管理学深度论证。".to_owned(),
            enablePeerReview: true,
            slots: vec![
                RoundtablePresetSlot {
                    slotId: "deep-theory".to_owned(),
                    label: "理论建构席".to_owned(),
                    role: "深度思辨与风险预判：聚焦核心机制、理论张力与外部性界定".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::High,
                    systemPersona: "从经典社会科学理论与核心因果机制切入，给出严谨的命题推演与边界条件。".to_owned(),
                },
                RoundtablePresetSlot {
                    slotId: "devil-advocate".to_owned(),
                    label: "反方挑刺席".to_owned(),
                    role: "方法论与反方挑刺：审查概念偷换、样本选择偏差与反例".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::High,
                    systemPersona: "站在苛刻匿名审稿人立场，重点挑战潜在内生性、逆向因果与替代性解释。".to_owned(),
                },
                RoundtablePresetSlot {
                    slotId: "synthesis-clerk".to_owned(),
                    label: "文献校准席".to_owned(),
                    role: "轻量整理与格式归一：核对文献实证支撑、统计口径与可操作化指标".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::Medium,
                    systemPersona: "将各方论点对齐至可验证的数据指标、政策公报与具体参考文献页面。".to_owned(),
                },
            ],
        },
        RoundtablePresetInfo {
            id: "methodDevilAdvocate".to_owned(),
            name: "方法论挑刺组".to_owned(),
            description: "面向实证研究设计与审稿回复，严查识别策略、稳健性检验与实验设计漏洞。".to_owned(),
            enablePeerReview: true,
            slots: vec![
                RoundtablePresetSlot {
                    slotId: "identification".to_owned(),
                    label: "识别策略席".to_owned(),
                    role: "深度思辨与风险预判：评估工具变量、DID、RDD 或实验识别假设".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::High,
                    systemPersona: "逐条检查识别前提（如平行趋势、排他性约束、SUTVA）及潜在违背情景。".to_owned(),
                },
                RoundtablePresetSlot {
                    slotId: "robustness".to_owned(),
                    label: "反例构造席".to_owned(),
                    role: "方法论与反方挑刺：构造最强的反例、伪回归场景与测量误差挑战".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::High,
                    systemPersona: "主动构造可使当前结论失效的反例或遗漏混杂路径，并给出检验方案。".to_owned(),
                },
            ],
        },
        RoundtablePresetInfo {
            id: "quantEmpirical".to_owned(),
            name: "定量实证组".to_owned(),
            description: "侧重计量/生统/计算科学建模推演、公式推导核对与数据清洗口径把关。".to_owned(),
            enablePeerReview: true,
            slots: vec![
                RoundtablePresetSlot {
                    slotId: "modeler".to_owned(),
                    label: "建模推导席".to_owned(),
                    role: "深度思辨与风险预判：数学形式化、估计量性质与收敛假设".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::High,
                    systemPersona: "以严谨数学与统计表述写出目标函数、估计量偏差项及渐近性质。".to_owned(),
                },
                RoundtablePresetSlot {
                    slotId: "data-auditor".to_owned(),
                    label: "口径审查席".to_owned(),
                    role: "方法论与反方挑刺：审查数据泄露、极端值处理、多重检验与样本损耗".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::Medium,
                    systemPersona: "严查训练集/测试集泄露、自由度膨胀、异方差/聚类标准误误用。".to_owned(),
                },
                RoundtablePresetSlot {
                    slotId: "repro-editor".to_owned(),
                    label: "复现整理席".to_owned(),
                    role: "轻量整理与格式归一：输出可落地的检验清单、变量定义表与绘图建议".to_owned(),
                    recommendedThinkingLevel: RunOptionsThinkingLevel::Low,
                    systemPersona: "汇总模型与统计检验清单，梳理所需图表与稳健性表结构。".to_owned(),
                },
            ],
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedReference {
    #[serde(default)]
    pub paperSlug: Option<String>,
    #[serde(default)]
    pub relPath: Option<String>,
    #[serde(default)]
    pub startPage: Option<u32>,
    #[serde(default)]
    pub endPage: Option<u32>,
    #[serde(default)]
    pub startLine: Option<u32>,
    #[serde(default)]
    pub endLine: Option<u32>,
    #[serde(default)]
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundtableRunRequest {
    #[serde(default)]
    pub sessionId: Option<String>,
    pub prompt: String,
    pub seats: Vec<RoundtableSeatConfig>,
    pub moderator: ModeratorConfig,
    #[serde(default = "defaultPeerReview")]
    pub enablePeerReview: bool,
    #[serde(default)]
    pub pinnedReferences: Vec<PinnedReference>,
}

fn defaultPeerReview() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VoteStance {
    Approve,
    Reserve,
    Oppose,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerVoteItem {
    pub targetAlias: String,
    pub targetSeatId: Option<String>,
    pub stance: VoteStance,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatOutputRecord {
    pub entryId: String,
    pub seatId: String,
    pub label: String,
    pub modelId: String,
    pub customProviderId: Option<String>,
    pub alias: String,
    pub content: String,
    #[serde(default)]
    pub thinking: Option<String>,
    #[serde(default)]
    pub votes: Vec<PeerVoteItem>,
    pub createdAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteeringRecord {
    pub id: String,
    pub targetSeatId: Option<String>,
    pub rawInput: String,
    pub content: String,
    pub appliedPhase: String,
    pub createdAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowUpRecord {
    pub entryId: String,
    pub seatId: String,
    pub label: String,
    pub modelId: String,
    pub customProviderId: Option<String>,
    #[serde(default)]
    pub thinkingLevel: Option<RunOptionsThinkingLevel>,
    pub userPrompt: String,
    pub content: String,
    #[serde(default)]
    pub thinking: Option<String>,
    pub createdAt: String,
    /// 圆桌运行中补答或收束后续答没答完的原因（此时 `content` 为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundtableRoundRecord {
    pub roundId: String,
    pub prompt: String,
    pub seats: Vec<RoundtableSeatConfig>,
    pub moderator: ModeratorConfig,
    pub enablePeerReview: bool,
    pub pinnedReferences: Vec<PinnedReference>,
    pub blindOutputs: Vec<SeatOutputRecord>,
    pub critiqueOutputs: Vec<SeatOutputRecord>,
    pub supplements: Vec<FollowUpRecord>,
    pub synthesisEntryId: String,
    pub synthesis: String,
    #[serde(default)]
    pub synthesisThinking: Option<String>,
    #[serde(default)]
    pub steerings: Vec<SteeringRecord>,
    #[serde(default)]
    pub followUps: Vec<FollowUpRecord>,
    pub createdAt: String,
    pub completedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundtableSession {
    pub sessionId: String,
    pub workspace: String,
    #[serde(default)]
    pub rounds: Vec<RoundtableRoundRecord>,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RoundtableEvent {
    RoundStarted {
        sessionId: String,
        roundId: String,
        seats: Vec<RoundtableSeatConfig>,
    },
    PhaseChanged {
        phase: String,
    },
    SeatStarted {
        phase: String,
        seatId: String,
        label: String,
        alias: Option<String>,
    },
    SeatDelta {
        phase: String,
        seatId: String,
        kind: String,
        delta: String,
    },
    SeatCompleted {
        phase: String,
        seatId: String,
        entryId: String,
        content: String,
        thinking: Option<String>,
        votes: Vec<PeerVoteItem>,
    },
    SeatFailed {
        phase: String,
        seatId: String,
        message: String,
    },
    SteeringInjected {
        id: String,
        targetSeatId: Option<String>,
        content: String,
        createdAt: String,
    },
    Heartbeat {
        phase: String,
        elapsedSecs: u64,
    },
    SynthesisCompleted {
        entryId: String,
        content: String,
        thinking: Option<String>,
    },
    FollowUpCompleted {
        entryId: String,
        seatId: String,
        label: String,
        content: String,
        thinking: Option<String>,
    },
    RoundFinished {
        sessionId: String,
        roundId: String,
    },
    RoundFailed {
        message: String,
    },
}

#[derive(Debug, Clone)]
struct QueuedSteering {
    id: String,
    targetSeatId: Option<String>,
    rawInput: String,
    content: String,
    consumedBySeats: HashSet<String>,
    consumedByModerator: bool,
    needsTargetedReply: bool,
    createdAt: String,
}

#[derive(Debug, Default)]
struct ActiveSteeringState {
    items: Vec<QueuedSteering>,
}

#[derive(Clone)]
pub struct ActiveRoundtableHandle {
    seats: Vec<RoundtableSeatConfig>,
    state: Arc<Mutex<ActiveSteeringState>>,
    eventTx: mpsc::UnboundedSender<RoundtableEvent>,
}

#[derive(Debug, Clone)]
pub struct SteeringReceipt {
    pub id: String,
    pub targetSeatId: Option<String>,
    pub content: String,
    pub createdAt: String,
}

impl ActiveRoundtableHandle {
    pub fn steer(&self, rawInput: &str) -> ScienceResult<Option<String>> {
        self.steerWithReceipt(rawInput).map(|r| r.targetSeatId)
    }

    pub fn steerWithReceipt(&self, rawInput: &str) -> ScienceResult<SteeringReceipt> {
        let (targetSeatId, content) = parseSteeringInput(rawInput, &self.seats)?;
        let id = Uuid::new_v4().to_string();
        let createdAt = nowIsoUtc();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| ScienceError::internal("插话状态锁不可用"))?;
        guard.items.push(QueuedSteering {
            id: id.clone(),
            targetSeatId: targetSeatId.clone(),
            rawInput: rawInput.to_owned(),
            content: content.clone(),
            consumedBySeats: HashSet::new(),
            consumedByModerator: false,
            needsTargetedReply: targetSeatId.is_some(),
            createdAt: createdAt.clone(),
        });
        let _ = self.eventTx.send(RoundtableEvent::SteeringInjected {
            id: id.clone(),
            targetSeatId: targetSeatId.clone(),
            content: content.clone(),
            createdAt: createdAt.clone(),
        });
        Ok(SteeringReceipt {
            id,
            targetSeatId,
            content,
            createdAt,
        })
    }

    fn drainForSeat(&self, seatId: &str) -> Vec<String> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        let mut msgs = Vec::new();
        for item in &mut guard.items {
            let matchesSeat = match item.targetSeatId.as_deref() {
                None => true,
                Some(t) => t == seatId,
            };
            if matchesSeat && item.consumedBySeats.insert(seatId.to_owned()) {
                item.needsTargetedReply = false;
                msgs.push(item.content.clone());
            }
        }
        msgs
    }

    fn takePendingTargetedReplies(&self) -> Vec<(String, String)> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in &mut guard.items {
            if item.needsTargetedReply
                && let Some(target) = item.targetSeatId.clone()
            {
                item.needsTargetedReply = false;
                item.consumedBySeats.insert(target.clone());
                out.push((target, item.content.clone()));
            }
        }
        out
    }

    fn drainForModerator(&self) -> Vec<String> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        let mut msgs = Vec::new();
        for item in &mut guard.items {
            if !item.consumedByModerator {
                item.consumedByModerator = true;
                let prefix = match &item.targetSeatId {
                    Some(sid) => format!("（定向 @{sid}）"),
                    None => "（全局插话）".to_owned(),
                };
                msgs.push(format!("{prefix}{}", item.content));
            }
        }
        msgs
    }

    fn snapshotSteerings(&self, appliedPhase: &str) -> Vec<SteeringRecord> {
        let Ok(guard) = self.state.lock() else {
            return Vec::new();
        };
        guard
            .items
            .iter()
            .map(|item| SteeringRecord {
                id: item.id.clone(),
                targetSeatId: item.targetSeatId.clone(),
                rawInput: item.rawInput.clone(),
                content: item.content.clone(),
                appliedPhase: appliedPhase.to_owned(),
                createdAt: item.createdAt.clone(),
            })
            .collect()
    }
}

pub fn validateRoundtableConfig(
    seats: &[RoundtableSeatConfig],
    moderator: &ModeratorConfig,
) -> ScienceResult<()> {
    if !(2..=4).contains(&seats.len()) {
        return Err(ScienceError::bad("异构圆桌研讨必须配置 2 至 4 个研讨席位"));
    }
    if moderator.modelId.trim().is_empty() {
        return Err(ScienceError::bad("主持收束席位必须指定模型"));
    }
    let mut seenIds = HashSet::new();
    let mut seenModels: HashSet<(String, String)> = HashSet::new();
    for seat in seats {
        if seat.seatId.trim().is_empty() || seat.label.trim().is_empty() {
            return Err(ScienceError::bad("每个研讨席位必须包含非空的 seatId 与 label"));
        }
        if seat.modelId.trim().is_empty() {
            return Err(ScienceError::bad(format!(
                "席位「{}」缺少模型标识",
                seat.label
            )));
        }
        if !seenIds.insert(seat.seatId.trim().to_owned()) {
            return Err(ScienceError::bad(format!("席位 ID 重复：{}", seat.seatId)));
        }
        let key = (
            seat.modelId.trim().to_owned(),
            seat.customProviderId
                .as_deref()
                .map(str::trim)
                .unwrap_or("")
                .to_owned(),
        );
        if !seenModels.insert(key) {
            return Err(ScienceError::bad(
                "异构圆桌要求各研讨席位使用互不相同的模型与供应商组合",
            ));
        }
    }
    Ok(())
}

/// 解析用户插话前缀 `@<席位名或seatId>`，返回 `(targetSeatId, 清洗后指令正文)`。
pub fn parseSteeringInput(
    rawInput: &str,
    seats: &[RoundtableSeatConfig],
) -> ScienceResult<(Option<String>, String)> {
    let trimmed = rawInput.trim();
    if trimmed.is_empty() {
        return Err(ScienceError::bad("插话内容不能为空"));
    }
    if let Some(afterAt) = trimmed.strip_prefix('@') {
        let mut matchedSeat: Option<&RoundtableSeatConfig> = None;
        let mut matchedLen = 0usize;

        for seat in seats {
            for candidate in [seat.seatId.as_str(), seat.label.as_str()] {
                if let Some(rest) = stripPrefixIgnoreCase(afterAt, candidate) {
                    let boundaryOk = rest.is_empty()
                        || rest.starts_with(char::is_whitespace)
                        || rest.starts_with(':')
                        || rest.starts_with('：');
                    if boundaryOk && candidate.len() > matchedLen {
                        matchedSeat = Some(seat);
                        matchedLen = candidate.len();
                    }
                }
            }
        }
        if let Some(seat) = matchedSeat {
            let remainder = afterAt[matchedLen..]
                .trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：')
                .trim()
                .to_owned();
            if remainder.is_empty() {
                return Err(ScienceError::bad(format!("请提供给 @{} 的具体追问或指示", seat.label)));
            }
            return Ok((Some(seat.seatId.clone()), remainder));
        }
        return Err(ScienceError::bad("未找到与 @ 前缀匹配的圆桌席位"));
    }
    Ok((None, trimmed.to_owned()))
}

fn stripPrefixIgnoreCase<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let textPrefixLen = prefix.len();
    if text.len() < textPrefixLen || !text.is_char_boundary(textPrefixLen) {
        return None;
    }
    let slice = &text[..textPrefixLen];
    slice.eq_ignore_ascii_case(prefix).then_some(&text[textPrefixLen..])
}

pub fn buildPinnedContext(workspace: &Path, refs: &[PinnedReference]) -> String {
    if refs.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    let mut used = 0usize;
    for r in refs {
        if used >= maxPinnedReferenceChars {
            break;
        }
        if let Some(snippet) = r.snippet.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let header = r
                .paperSlug
                .as_deref()
                .or(r.relPath.as_deref())
                .unwrap_or("pinned");
            let block = format!("#### 参考片段：{header}\n\n{snippet}");
            used += block.chars().count();
            parts.push(block);
            continue;
        }
        if let Some(slug) = r.paperSlug.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(text) = readPaperMarkdownSegment(workspace, slug, r.startPage, r.endPage, 8000) {
                let block = format!("#### 固定文献 `{slug}`\n\n{text}");
                used += block.chars().count();
                parts.push(block);
            }
            continue;
        }
        if let Some(rel) = r.relPath.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && validateRelativeSegments(rel).is_ok()
            && let Ok(text) =
                readWorkspaceMarkdownFile(workspace, rel, r.startLine, r.endLine, 8000)
        {
            let block = format!("#### 固定工作区文档 `{rel}`\n\n{text}");
            used += block.chars().count();
            parts.push(block);
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("### 已固定的工作区参考上下文\n\n{}", parts.join("\n\n---\n\n"))
    }
}

fn spawnHeartbeat(
    phase: String,
    eventTx: mpsc::UnboundedSender<RoundtableEvent>,
    stop: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let start = Instant::now();
        let mut ticker = tokio::time::interval(heartbeatInterval);
        ticker.tick().await;
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                _ = ticker.tick() => {
                    let _ = eventTx.send(RoundtableEvent::Heartbeat {
                        phase: phase.clone(),
                        elapsedSecs: start.elapsed().as_secs(),
                    });
                }
            }
        }
    })
}

pub struct RoundtableCoordinator {
    workspace: std::path::PathBuf,
    clientId: Option<String>,
    chatClient: Arc<dyn ScienceChatClient>,
}

impl RoundtableCoordinator {
    pub fn new(
        workspace: impl AsRef<Path>,
        clientId: Option<String>,
        chatClient: Arc<dyn ScienceChatClient>,
    ) -> ScienceResult<Self> {
        let root = resolveExistingDirectory(workspace.as_ref())?;
        let _ = requireValidProjectManifest(&root)?;
        Ok(Self {
            workspace: root,
            clientId,
            chatClient,
        })
    }

    pub fn prepareActiveHandle(
        &self,
        seats: &[RoundtableSeatConfig],
        moderator: &ModeratorConfig,
        eventTx: mpsc::UnboundedSender<RoundtableEvent>,
    ) -> ScienceResult<ActiveRoundtableHandle> {
        validateRoundtableConfig(seats, moderator)?;
        Ok(ActiveRoundtableHandle {
            seats: seats.to_vec(),
            state: Arc::new(Mutex::new(ActiveSteeringState::default())),
            eventTx,
        })
    }

    pub async fn runRound(
        &self,
        request: RoundtableRunRequest,
        handle: &ActiveRoundtableHandle,
        cancel: &CancellationToken,
    ) -> ScienceResult<RoundtableRoundRecord> {
        validateRoundtableConfig(&request.seats, &request.moderator)?;
        let promptTrimmed = request.prompt.trim();
        if promptTrimmed.is_empty() {
            return Err(ScienceError::bad("圆桌研讨问题不能为空"));
        }

        let sessionId = request
            .sessionId
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let roundId = Uuid::new_v4().to_string();
        let createdAt = nowIsoUtc();

        let _ = handle.eventTx.send(RoundtableEvent::RoundStarted {
            sessionId: sessionId.clone(),
            roundId: roundId.clone(),
            seats: request.seats.clone(),
        });

        let pinnedContext = buildPinnedContext(&self.workspace, &request.pinnedReferences);
        let aliases: Vec<String> = (0..request.seats.len())
            .map(|i| format!("方案 {}", (b'A' + i as u8) as char))
            .collect();

        // ---------------- 阶段一：并发独立盲答 ----------------
        let _ = handle.eventTx.send(RoundtableEvent::PhaseChanged {
            phase: "blind".to_owned(),
        });
        let blindHeartbeatStop = cancel.child_token();
        let blindHeartbeat = spawnHeartbeat(
            "blind".to_owned(),
            handle.eventTx.clone(),
            blindHeartbeatStop.clone(),
        );

        let blindFuts = request.seats.iter().enumerate().map(|(idx, seat)| {
            let alias = aliases[idx].clone();
            let seatId = seat.seatId.clone();
            let label = seat.label.clone();
            let sysPrompt = roundtableBlindSystemPrompt(
                &seat.label,
                seat.systemPersona.as_deref().unwrap_or(&seat.role),
            );
            let steerMsgs = handle.drainForSeat(&seat.seatId);
            let userContent = composeBlindUserMessage(promptTrimmed, &pinnedContext, &steerMsgs);
            let eventTx = handle.eventTx.clone();
            let chat = Arc::clone(&self.chatClient);
            let cancelRef = cancel;
            async move {
                let _ = eventTx.send(RoundtableEvent::SeatStarted {
                    phase: "blind".to_owned(),
                    seatId: seatId.clone(),
                    label: label.clone(),
                    alias: Some(alias.clone()),
                });
                let cb = makeStreamCallback(eventTx.clone(), "blind".to_owned(), seatId.clone());
                let msgs = [ChatMessage {
                    role: "user".to_owned(),
                    content: userContent,
                }];
                let res = chat
                    .complete(ChatRequest {
                        modelId: &seat.modelId,
                        customProviderId: seat.customProviderId.as_deref(),
                        thinkingLevel: seat.thinkingLevel,
                        systemPrompt: &sysPrompt,
                        messages: &msgs,
                        onDelta: cb,
                        cancel: cancelRef,
                        workspaceLookup: true,
                    })
                    .await;
                match res {
                    Ok(reply) => {
                        let entryId = Uuid::new_v4().to_string();
                        let _ = eventTx.send(RoundtableEvent::SeatCompleted {
                            phase: "blind".to_owned(),
                            seatId: seatId.clone(),
                            entryId: entryId.clone(),
                            content: reply.text.clone(),
                            thinking: reply.thinking.clone(),
                            votes: Vec::new(),
                        });
                        Ok(SeatOutputRecord {
                            entryId,
                            seatId,
                            label,
                            modelId: seat.modelId.clone(),
                            customProviderId: seat.customProviderId.clone(),
                            alias,
                            content: reply.text,
                            thinking: reply.thinking,
                            votes: Vec::new(),
                            createdAt: nowIsoUtc(),
                        })
                    }
                    Err(err) => {
                        let _ = eventTx.send(RoundtableEvent::SeatFailed {
                            phase: "blind".to_owned(),
                            seatId: seatId.clone(),
                            message: err.message.clone(),
                        });
                        Err(err)
                    }
                }
            }
        });

        let blindOutcomes = futures_util::future::join_all(blindFuts).await;
        blindHeartbeatStop.cancel();
        let _ = blindHeartbeat.await;

        if cancel.is_cancelled() {
            return Err(ScienceError::cancelled());
        }

        let mut blindOutputs = Vec::new();
        let mut firstBlindErr: Option<ScienceError> = None;
        for res in blindOutcomes {
            match res {
                Ok(record) => blindOutputs.push(record),
                Err(err) => {
                    if firstBlindErr.is_none() {
                        firstBlindErr = Some(err);
                    }
                }
            }
        }
        if blindOutputs.is_empty() {
            return Err(firstBlindErr.unwrap_or_else(|| {
                ScienceError::badGateway("所有圆桌席位在阶段一均执行失败")
            }));
        }

        // ---------------- 阶段二：匿名交叉评议与表决 ----------------
        let mut critiqueOutputs = Vec::new();
        if request.enablePeerReview && blindOutputs.len() >= 2 {
            if cancel.is_cancelled() {
                return Err(ScienceError::cancelled());
            }
            let _ = handle.eventTx.send(RoundtableEvent::PhaseChanged {
                phase: "critique".to_owned(),
            });
            let critiqueHeartbeatStop = cancel.child_token();
            let critiqueHeartbeat = spawnHeartbeat(
                "critique".to_owned(),
                handle.eventTx.clone(),
                critiqueHeartbeatStop.clone(),
            );

            let aliasToSeatId: HashMap<String, String> = blindOutputs
                .iter()
                .map(|b| (b.alias.clone(), b.seatId.clone()))
                .collect();

            let critiqueFuts = request.seats.iter().filter_map(|seat| {
                let ownBlind = blindOutputs.iter().find(|b| b.seatId == seat.seatId)?;
                let ownAlias = ownBlind.alias.clone();
                let seatId = seat.seatId.clone();
                let label = seat.label.clone();
                let sysPrompt = roundtableCritiqueSystemPrompt(&seat.label);
                let steerMsgs = handle.drainForSeat(&seat.seatId);
                let userContent = composeCritiqueUserMessage(
                    promptTrimmed,
                    &pinnedContext,
                    &blindOutputs,
                    &ownAlias,
                    &steerMsgs,
                );
                let eventTx = handle.eventTx.clone();
                let chat = Arc::clone(&self.chatClient);
                let aliasMap = &aliasToSeatId;
                let cancelRef = cancel;
                Some(async move {
                    let _ = eventTx.send(RoundtableEvent::SeatStarted {
                        phase: "critique".to_owned(),
                        seatId: seatId.clone(),
                        label: label.clone(),
                        alias: Some(ownAlias.clone()),
                    });
                    let cb =
                        makeStreamCallback(eventTx.clone(), "critique".to_owned(), seatId.clone());
                    let msgs = [ChatMessage {
                        role: "user".to_owned(),
                        content: userContent,
                    }];
                    let res = chat
                        .complete(ChatRequest {
                            modelId: &seat.modelId,
                            customProviderId: seat.customProviderId.as_deref(),
                            thinkingLevel: seat.thinkingLevel,
                            systemPrompt: &sysPrompt,
                            messages: &msgs,
                            onDelta: cb,
                            cancel: cancelRef,
                            workspaceLookup: true,
                        })
                        .await;
                    match res {
                        Ok(reply) => {
                            let entryId = Uuid::new_v4().to_string();
                            let votes = parsePeerVotes(&reply.text, aliasMap);
                            let _ = eventTx.send(RoundtableEvent::SeatCompleted {
                                phase: "critique".to_owned(),
                                seatId: seatId.clone(),
                                entryId: entryId.clone(),
                                content: reply.text.clone(),
                                thinking: reply.thinking.clone(),
                                votes: votes.clone(),
                            });
                            Ok(SeatOutputRecord {
                                entryId,
                                seatId,
                                label,
                                modelId: seat.modelId.clone(),
                                customProviderId: seat.customProviderId.clone(),
                                alias: ownAlias,
                                content: reply.text,
                                thinking: reply.thinking,
                                votes,
                                createdAt: nowIsoUtc(),
                            })
                        }
                        Err(err) => {
                            let _ = eventTx.send(RoundtableEvent::SeatFailed {
                                phase: "critique".to_owned(),
                                seatId: seatId.clone(),
                                message: err.message.clone(),
                            });
                            Err(err)
                        }
                    }
                })
            });

            let critiqueOutcomes = futures_util::future::join_all(critiqueFuts).await;
            critiqueHeartbeatStop.cancel();
            let _ = critiqueHeartbeat.await;
            if cancel.is_cancelled() {
                return Err(ScienceError::cancelled());
            }
            critiqueOutputs.extend(critiqueOutcomes.into_iter().flatten());
        }

        // 若运行中有未消费的定向 `@席位` 插话，先让目标席位定向补答再进主持收束
        let mut supplements = Vec::new();
        let pendingTargeted = handle.takePendingTargetedReplies();
        for (targetSeatId, steerContent) in pendingTargeted {
            if let Some(seat) = request.seats.iter().find(|s| s.seatId == targetSeatId) {
                let sup = self
                    .runTargetedTurn(
                        "supplement",
                        seat,
                        promptTrimmed,
                        &pinnedContext,
                        &blindOutputs,
                        &critiqueOutputs,
                        None,
                        &steerContent,
                        &handle.eventTx,
                        cancel,
                    )
                    .await;
                supplements.push(keepUnfinishedFollowUp(sup, seat, &steerContent, cancel)?);
            }
        }

        // ---------------- 阶段三：主持结构化收束 ----------------
        if cancel.is_cancelled() {
            return Err(ScienceError::cancelled());
        }
        let _ = handle.eventTx.send(RoundtableEvent::PhaseChanged {
            phase: "synthesis".to_owned(),
        });
        let synthHeartbeatStop = cancel.child_token();
        let synthHeartbeat = spawnHeartbeat(
            "synthesis".to_owned(),
            handle.eventTx.clone(),
            synthHeartbeatStop.clone(),
        );
        let modSteers = handle.drainForModerator();
        let synthPrompt = composeSynthesisUserMessage(
            promptTrimmed,
            &pinnedContext,
            &blindOutputs,
            &critiqueOutputs,
            &supplements,
            &modSteers,
        );
        let _ = handle.eventTx.send(RoundtableEvent::SeatStarted {
            phase: "synthesis".to_owned(),
            seatId: "moderator".to_owned(),
            label: "主持收束席位".to_owned(),
            alias: None,
        });
        let synthCb = makeStreamCallback(
            handle.eventTx.clone(),
            "synthesis".to_owned(),
            "moderator".to_owned(),
        );
        let synthRes = self
            .chatClient
            .complete(ChatRequest {
                modelId: &request.moderator.modelId,
                customProviderId: request.moderator.customProviderId.as_deref(),
                thinkingLevel: request.moderator.thinkingLevel,
                systemPrompt: roundtableSynthesisSystemPrompt(),
                messages: &[ChatMessage {
                    role: "user".to_owned(),
                    content: synthPrompt,
                }],
                onDelta: synthCb,
                cancel,
                workspaceLookup: false,
            })
            .await;
        synthHeartbeatStop.cancel();
        let _ = synthHeartbeat.await;
        let synthReply = synthRes?;
        let synthesisEntryId = Uuid::new_v4().to_string();
        let _ = handle.eventTx.send(RoundtableEvent::SynthesisCompleted {
            entryId: synthesisEntryId.clone(),
            content: synthReply.text.clone(),
            thinking: synthReply.thinking.clone(),
        });

        let mut postFollowUps = Vec::new();
        for (targetSeatId, steerContent) in handle.takePendingTargetedReplies() {
            if let Some(seat) = request.seats.iter().find(|s| s.seatId == targetSeatId) {
                let fu = self
                    .runTargetedTurn(
                        "followUp",
                        seat,
                        promptTrimmed,
                        &pinnedContext,
                        &blindOutputs,
                        &critiqueOutputs,
                        Some(&synthReply.text),
                        &steerContent,
                        &handle.eventTx,
                        cancel,
                    )
                    .await;
                postFollowUps.push(keepUnfinishedFollowUp(fu, seat, &steerContent, cancel)?);
            }
        }

        let completedAt = nowIsoUtc();
        let record = RoundtableRoundRecord {
            roundId: roundId.clone(),
            prompt: promptTrimmed.to_owned(),
            seats: request.seats,
            moderator: request.moderator,
            enablePeerReview: request.enablePeerReview,
            pinnedReferences: request.pinnedReferences,
            blindOutputs,
            critiqueOutputs,
            supplements,
            synthesisEntryId,
            synthesis: synthReply.text,
            synthesisThinking: synthReply.thinking,
            steerings: handle.snapshotSteerings("round"),
            followUps: postFollowUps,
            createdAt,
            completedAt: completedAt.clone(),
        };

        self.appendRoundToSession(&sessionId, record.clone())?;
        let _ = handle.eventTx.send(RoundtableEvent::RoundFinished {
            sessionId,
            roundId,
        });
        Ok(record)
    }

    /// 轮次收束后的定向 `@席位` 续答：仅单独唤醒目标席位，不重跑其余无关席位。
    pub async fn followUpSeat(
        &self,
        sessionId: &str,
        rawInput: &str,
        eventTx: Option<mpsc::UnboundedSender<RoundtableEvent>>,
        cancel: &CancellationToken,
    ) -> ScienceResult<FollowUpRecord> {
        let session = loadRoundtableSession(&self.workspace, sessionId)?;
        let lastRound = session
            .rounds
            .last()
            .ok_or_else(|| ScienceError::notFound("该圆桌会话还没有可追问的轮次记录"))?;
        let (targetSeatOpt, question) = parseSteeringInput(rawInput, &lastRound.seats)?;
        let targetSeatId = targetSeatOpt.ok_or_else(|| {
            ScienceError::bad("收束后定向续答请使用 `@席位名 问题` 指定单个席位，避免重跑全部席位")
        })?;
        self.followUpSeatInRound(
            sessionId,
            Some(&lastRound.roundId),
            &targetSeatId,
            &question,
            &[],
            eventTx,
            cancel,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn followUpSeatInRound(
        &self,
        sessionId: &str,
        roundId: Option<&str>,
        targetSeatId: &str,
        question: &str,
        extraPinnedRefs: &[PinnedReference],
        eventTx: Option<mpsc::UnboundedSender<RoundtableEvent>>,
        cancel: &CancellationToken,
    ) -> ScienceResult<FollowUpRecord> {
        let questionTrimmed = question.trim();
        if questionTrimmed.is_empty() {
            return Err(ScienceError::bad("定向追问内容不能为空"));
        }
        let mut session = loadRoundtableSession(&self.workspace, sessionId)?;
        let targetRound = match roundId.map(str::trim).filter(|s| !s.is_empty()) {
            Some(rid) => session
                .rounds
                .iter_mut()
                .find(|r| r.roundId == rid)
                .ok_or_else(|| ScienceError::notFound("目标圆桌轮次不存在"))?,
            None => session
                .rounds
                .last_mut()
                .ok_or_else(|| ScienceError::notFound("该圆桌会话还没有可追问的轮次记录"))?,
        };
        let seat = targetRound
            .seats
            .iter()
            .find(|s| s.seatId == targetSeatId || s.label.eq_ignore_ascii_case(targetSeatId))
            .cloned()
            .ok_or_else(|| ScienceError::notFound("目标席位不存在"))?;

        let tx = eventTx.unwrap_or_else(|| mpsc::unbounded_channel().0);
        let mergedRefs: Vec<PinnedReference> = if extraPinnedRefs.is_empty() {
            targetRound.pinnedReferences.clone()
        } else {
            let mut v = targetRound.pinnedReferences.clone();
            v.extend_from_slice(extraPinnedRefs);
            v
        };
        let pinnedContext = buildPinnedContext(&self.workspace, &mergedRefs);
        let followUp = self
            .runTargetedTurn(
                "followUp",
                &seat,
                &targetRound.prompt,
                &pinnedContext,
                &targetRound.blindOutputs,
                &targetRound.critiqueOutputs,
                Some(&targetRound.synthesis),
                questionTrimmed,
                &tx,
                cancel,
            )
            .await?;

        let _ = tx.send(RoundtableEvent::FollowUpCompleted {
            entryId: followUp.entryId.clone(),
            seatId: followUp.seatId.clone(),
            label: followUp.label.clone(),
            content: followUp.content.clone(),
            thinking: followUp.thinking.clone(),
        });

        targetRound.followUps.push(followUp.clone());
        session.updatedAt = nowIsoUtc();
        saveRoundtableSession(&self.workspace, self.clientId.as_deref(), &session)?;
        Ok(followUp)
    }

    #[allow(clippy::too_many_arguments)]
    async fn runTargetedTurn(
        &self,
        phase: &str,
        seat: &RoundtableSeatConfig,
        topicPrompt: &str,
        pinnedContext: &str,
        blindOutputs: &[SeatOutputRecord],
        critiqueOutputs: &[SeatOutputRecord],
        synthesis: Option<&str>,
        userQuestion: &str,
        eventTx: &mpsc::UnboundedSender<RoundtableEvent>,
        cancel: &CancellationToken,
    ) -> ScienceResult<FollowUpRecord> {
        let _ = eventTx.send(RoundtableEvent::SeatStarted {
            phase: phase.to_owned(),
            seatId: seat.seatId.clone(),
            label: seat.label.clone(),
            alias: None,
        });
        let hbStop = cancel.child_token();
        let hb = spawnHeartbeat(phase.to_owned(), eventTx.clone(), hbStop.clone());

        let ownBlind = blindOutputs
            .iter()
            .find(|b| b.seatId == seat.seatId)
            .map(|b| b.content.as_str())
            .unwrap_or("");
        let ownCritique = critiqueOutputs
            .iter()
            .find(|c| c.seatId == seat.seatId)
            .map(|c| c.content.as_str())
            .unwrap_or("");

        let mut contextParts = vec![format!("### 原研究议题\n\n{topicPrompt}")];
        if !pinnedContext.is_empty() {
            contextParts.push(pinnedContext.to_owned());
        }
        if !ownBlind.is_empty() {
            contextParts.push(format!("### 你在阶段一的盲答观点\n\n{ownBlind}"));
        }
        if !ownCritique.is_empty() {
            contextParts.push(format!("### 你在阶段二的评议\n\n{ownCritique}"));
        }
        if let Some(synth) = synthesis.filter(|s| !s.trim().is_empty()) {
            contextParts.push(format!("### 本轮主持收束摘要\n\n{synth}"));
        }
        contextParts.push(format!("### 用户定向追问（@{0}）\n\n{userQuestion}", seat.label));

        let sysPrompt = format!(
            "你是科研圆桌的「{}」（{}）。用户当前仅向你单独追问，请直接针对追问进行深化论证或纠偏，保持学术严谨与引文溯源。",
            seat.label, seat.role
        );
        let cb = makeStreamCallback(eventTx.clone(), phase.to_owned(), seat.seatId.clone());
        let res = self
            .chatClient
            .complete(ChatRequest {
                modelId: &seat.modelId,
                customProviderId: seat.customProviderId.as_deref(),
                thinkingLevel: seat.thinkingLevel,
                systemPrompt: &sysPrompt,
                messages: &[ChatMessage {
                    role: "user".to_owned(),
                    content: contextParts.join("\n\n"),
                }],
                onDelta: cb,
                cancel,
                workspaceLookup: true,
            })
            .await;
        hbStop.cancel();
        let _ = hb.await;
        let reply = res?;
        let entryId = Uuid::new_v4().to_string();
        let _ = eventTx.send(RoundtableEvent::SeatCompleted {
            phase: phase.to_owned(),
            seatId: seat.seatId.clone(),
            entryId: entryId.clone(),
            content: reply.text.clone(),
            thinking: reply.thinking.clone(),
            votes: Vec::new(),
        });

        Ok(FollowUpRecord {
            entryId,
            seatId: seat.seatId.clone(),
            label: seat.label.clone(),
            modelId: seat.modelId.clone(),
            customProviderId: seat.customProviderId.clone(),
            thinkingLevel: seat.thinkingLevel,
            userPrompt: userQuestion.to_owned(),
            content: reply.text,
            thinking: reply.thinking,
            createdAt: nowIsoUtc(),
            error: None,
        })
    }

    fn appendRoundToSession(
        &self,
        sessionId: &str,
        record: RoundtableRoundRecord,
    ) -> ScienceResult<()> {
        let now = nowIsoUtc();
        let mut session = match loadRoundtableSession(&self.workspace, sessionId) {
            Ok(s) => s,
            Err(err) if err.code == "NOT_FOUND" => RoundtableSession {
                sessionId: sessionId.to_owned(),
                workspace: self.workspace.to_string_lossy().into_owned(),
                rounds: Vec::new(),
                createdAt: now.clone(),
                updatedAt: now.clone(),
            },
            Err(err) => return Err(err),
        };
        session.rounds.push(record);
        session.updatedAt = now;
        saveRoundtableSession(&self.workspace, self.clientId.as_deref(), &session)
    }
}

fn makeStreamCallback(
    tx: mpsc::UnboundedSender<RoundtableEvent>,
    phase: String,
    seatId: String,
) -> ChatStreamCallback {
    Arc::new(move |delta| match delta {
        ChatStreamDelta::Text(text) => {
            let _ = tx.send(RoundtableEvent::SeatDelta {
                phase: phase.clone(),
                seatId: seatId.clone(),
                kind: "text".to_owned(),
                delta: text,
            });
        }
        ChatStreamDelta::Thinking(thinking) => {
            let _ = tx.send(RoundtableEvent::SeatDelta {
                phase: phase.clone(),
                seatId: seatId.clone(),
                kind: "thinking".to_owned(),
                delta: thinking,
            });
        }
    })
}

/// 圆桌运行中的 `@席位` 补答与收束后续答没答完时（取消除外）留一条说明，不拖垮已完成的盲答、互评与收束。
fn keepUnfinishedFollowUp(
    result: ScienceResult<FollowUpRecord>,
    seat: &RoundtableSeatConfig,
    question: &str,
    cancel: &CancellationToken,
) -> ScienceResult<FollowUpRecord> {
    match result {
        Err(err) if err.code != "CANCELLED" && !cancel.is_cancelled() => Ok(FollowUpRecord {
            entryId: Uuid::new_v4().to_string(),
            seatId: seat.seatId.clone(),
            label: seat.label.clone(),
            modelId: seat.modelId.clone(),
            customProviderId: seat.customProviderId.clone(),
            thinkingLevel: seat.thinkingLevel,
            userPrompt: question.to_owned(),
            content: String::new(),
            thinking: None,
            createdAt: nowIsoUtc(),
            error: Some(format!("这次没有答完：{}", err.message)),
        }),
        other => other,
    }
}

fn composeBlindUserMessage(prompt: &str, pinnedContext: &str, steers: &[String]) -> String {
    let mut parts = Vec::new();
    if !pinnedContext.is_empty() {
        parts.push(pinnedContext.to_owned());
    }
    parts.push(format!("### 研讨问题\n\n{prompt}"));
    if !steers.is_empty() {
        parts.push(format!("### 用户中途补充要求\n\n- {}", steers.join("\n- ")));
    }
    parts.join("\n\n")
}

fn composeCritiqueUserMessage(
    prompt: &str,
    pinnedContext: &str,
    blindOutputs: &[SeatOutputRecord],
    ownAlias: &str,
    steers: &[String],
) -> String {
    let mut parts = vec![format!("### 原研讨问题\n\n{prompt}")];
    if !pinnedContext.is_empty() {
        parts.push(pinnedContext.to_owned());
    }
    let mut proposals = Vec::new();
    for out in blindOutputs {
        let tag = if out.alias == ownAlias {
            format!("{}（你的盲答）", out.alias)
        } else {
            out.alias.clone()
        };
        proposals.push(format!("#### {tag}\n\n{}", out.content));
    }
    parts.push(format!("### 阶段一匿名方案列表\n\n{}", proposals.join("\n\n---\n\n")));
    if !steers.is_empty() {
        parts.push(format!("### 用户补充指令\n\n- {}", steers.join("\n- ")));
    }
    parts.join("\n\n")
}

fn composeSynthesisUserMessage(
    prompt: &str,
    pinnedContext: &str,
    blindOutputs: &[SeatOutputRecord],
    critiqueOutputs: &[SeatOutputRecord],
    supplements: &[FollowUpRecord],
    modSteers: &[String],
) -> String {
    let mut parts = vec![format!("### 研讨问题\n\n{prompt}")];
    if !pinnedContext.is_empty() {
        parts.push(pinnedContext.to_owned());
    }
    let blindBlock: Vec<String> = blindOutputs
        .iter()
        .map(|b| {
            format!(
                "#### {} · {}（模型 `{}`）\n\n{}",
                b.alias, b.label, b.modelId, b.content
            )
        })
        .collect();
    parts.push(format!("### 阶段一各席位盲答\n\n{}", blindBlock.join("\n\n---\n\n")));

    if !critiqueOutputs.is_empty() {
        let critiqueBlock: Vec<String> = critiqueOutputs
            .iter()
            .map(|c| format!("#### {}（{}）评议\n\n{}", c.label, c.alias, c.content))
            .collect();
        parts.push(format!(
            "### 阶段二交叉评议与表决\n\n{}",
            critiqueBlock.join("\n\n---\n\n")
        ));
    }
    if !supplements.is_empty() {
        let supBlock: Vec<String> = supplements
            .iter()
            .map(|s| {
                let body = if s.error.is_some() { "（该席位这次没有答完补答）" } else { s.content.as_str() };
                format!("#### 定向补答 · {}（@{}）\n\n追问：{}\n\n{body}", s.label, s.seatId, s.userPrompt)
            })
            .collect();
        parts.push(format!("### 中途定向补答\n\n{}", supBlock.join("\n\n---\n\n")));
    }
    if !modSteers.is_empty() {
        parts.push(format!("### 用户插话记录\n\n- {}", modSteers.join("\n- ")));
    }
    parts.join("\n\n")
}

fn parsePeerVotes(text: &str, aliasToSeatId: &HashMap<String, String>) -> Vec<PeerVoteItem> {
    let jsonBlock = extractLastJsonBlock(text);
    if let Some(rawJson) = jsonBlock
        && let Ok(val) = serde_json::from_str::<Value>(&rawJson)
        && let Some(arr) = val.get("reviews").and_then(Value::as_array)
    {
        let mut out = Vec::new();
        for item in arr {
            let targetAlias = item
                .get("target")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_owned();
            if targetAlias.is_empty() {
                continue;
            }
            let stance = match item
                .get("stance")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref()
            {
                Some("approve" | "赞成") => VoteStance::Approve,
                Some("oppose" | "反对") => VoteStance::Oppose,
                _ => VoteStance::Reserve,
            };
            let reason = item
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_owned();
            let targetSeatId = aliasToSeatId.get(&targetAlias).cloned();
            out.push(PeerVoteItem {
                targetAlias,
                targetSeatId,
                stance,
                reason,
            });
        }
        return out;
    }
    Vec::new()
}

fn extractLastJsonBlock(text: &str) -> Option<String> {
    let marker = "```json";
    let startIdx = text.rfind(marker)?;
    let afterStart = &text[startIdx + marker.len()..];
    let endIdx = afterStart.find("```")?;
    Some(afterStart[..endIdx].trim().to_owned())
}

pub fn loadRoundtableSession(workspace: &Path, sessionId: &str) -> ScienceResult<RoundtableSession> {
    validateSlug(sessionId, "sessionId")?;
    let rel = format!(".coda/sessions/rt-{sessionId}.json");
    let raw = readWorkspaceText(workspace, &rel, maxJsonReadBytes)?;
    Ok(serde_json::from_str(&raw)?)
}

pub fn saveRoundtableSession(
    workspace: &Path,
    clientId: Option<&str>,
    session: &RoundtableSession,
) -> ScienceResult<()> {
    validateSlug(&session.sessionId, "sessionId")?;
    ensureWorkspaceDirs(workspace, clientId, &[".coda/sessions"])?;
    let rel = format!(".coda/sessions/rt-{}.json", session.sessionId);
    writeWorkspaceText(
        workspace,
        clientId,
        &rel,
        &serde_json::to_string_pretty(session)?,
        WriteMode::Atomic,
        None,
    )
}

pub fn listRoundtableSessions(workspace: &Path) -> ScienceResult<Vec<RoundtableSession>> {
    let root = resolveExistingDirectory(workspace)?;
    let sessDir = root.join(".coda").join("sessions");
    if !sessDir.exists() {
        return Ok(Vec::new());
    }
    let mut sessions = Vec::new();
    for entry in fs::read_dir(&sessDir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(nameStr) = name.to_str() else {
            continue;
        };
        if let Some(stem) = nameStr.strip_prefix("rt-").and_then(|s| s.strip_suffix(".json"))
            && let Ok(sess) = loadRoundtableSession(&root, stem)
        {
            sessions.push(sess);
        }
    }
    sessions.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
    Ok(sessions)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveKnowledgeCardRequest {
    pub title: String,
    #[serde(default)]
    pub cardSlug: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub sourceSessionId: Option<String>,
    #[serde(default)]
    pub sourceEntryId: Option<String>,
    #[serde(default)]
    pub citedPapers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveKnowledgeCardResult {
    pub cardSlug: String,
    pub relPath: String,
    pub totalChunksIndexed: usize,
}

pub fn saveKnowledgeCard(
    workspace: &Path,
    clientId: Option<&str>,
    request: SaveKnowledgeCardRequest,
) -> ScienceResult<SaveKnowledgeCardResult> {
    let root = resolveExistingDirectory(workspace)?;
    let _ = requireValidProjectManifest(&root)?;
    let title = request.title.trim();
    if title.is_empty() {
        return Err(ScienceError::bad("知识卡标题不能为空"));
    }

    let mut bodyText = request.content.unwrap_or_default().trim().to_owned();
    let mut roundtableSeats: Vec<String> = Vec::new();
    let mut voteSummary: Vec<String> = Vec::new();
    let mut citedPapers = request.citedPapers.clone();

    if let Some(sessId) = request.sourceSessionId.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Ok(session) = loadRoundtableSession(&root, sessId)
    {
        for round in &session.rounds {
            for r in &round.pinnedReferences {
                if let Some(slug) = r.paperSlug.as_ref()
                    && !citedPapers.contains(slug)
                {
                    citedPapers.push(slug.clone());
                }
            }
            let targetEntry = request.sourceEntryId.as_deref();
            let matchedRound = targetEntry.is_none()
                || targetEntry == Some(round.synthesisEntryId.as_str())
                || round.blindOutputs.iter().any(|b| Some(b.entryId.as_str()) == targetEntry)
                || round.critiqueOutputs.iter().any(|c| Some(c.entryId.as_str()) == targetEntry)
                || round.supplements.iter().any(|s| Some(s.entryId.as_str()) == targetEntry)
                || round.followUps.iter().any(|f| Some(f.entryId.as_str()) == targetEntry);
            if !matchedRound {
                continue;
            }
            for s in &round.seats {
                roundtableSeats.push(format!("{}:{}", s.label, s.modelId));
            }
            for c in &round.critiqueOutputs {
                for v in &c.votes {
                    voteSummary.push(format!(
                        "{} -> {}: {:?} ({})",
                        c.label, v.targetAlias, v.stance, v.reason
                    ));
                }
            }
            if bodyText.is_empty() {
                if let Some(eid) = targetEntry {
                    if eid == round.synthesisEntryId {
                        bodyText = round.synthesis.clone();
                    } else if let Some(b) = round.blindOutputs.iter().find(|x| x.entryId == eid) {
                        bodyText = b.content.clone();
                    } else if let Some(c) = round.critiqueOutputs.iter().find(|x| x.entryId == eid) {
                        bodyText = c.content.clone();
                    } else if let Some(s) = round.supplements.iter().find(|x| x.entryId == eid) {
                        bodyText = s.content.clone();
                    } else if let Some(f) = round.followUps.iter().find(|x| x.entryId == eid) {
                        bodyText = f.content.clone();
                    }
                } else {
                    bodyText = round.synthesis.clone();
                }
            }
            break;
        }
    }

    if bodyText.is_empty() {
        return Err(ScienceError::bad("知识卡正文内容不能为空"));
    }

    let rawSlug = request
        .cardSlug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches(".md"))
        .map(|s| sanitizeSlug(s, "card", 72))
        .unwrap_or_else(|| sanitizeSlug(title, "card", 72));
    validateSlug(&rawSlug, "cardSlug")?;

    let now = nowIsoUtc();
    let frontmatter = json!({
        "title": title,
        "createdAt": now,
        "sourceSessionId": request.sourceSessionId,
        "sourceEntryId": request.sourceEntryId,
        "roundtableSeats": roundtableSeats,
        "voteSummary": voteSummary,
        "citedPapers": citedPapers,
    });
    let yamlStr = serde_yaml_ng::to_string(&frontmatter)?;
    let yamlBody = yamlStr.trim_start_matches("---\n").trim_end();
    let markdown = format!("---\n{yamlBody}\n---\n\n# {title}\n\n{bodyText}\n");

    let relPath = format!("knowledge/{rawSlug}.md");
    ensureWorkspaceDirs(&root, clientId, &["knowledge"])?;
    writeWorkspaceText(&root, clientId, &relPath, &markdown, WriteMode::Atomic, None)?;

    let _ = syncReferencesBib(&root, clientId)?;
    let idxStats = syncWorkspaceIndex(&root)?;

    Ok(SaveKnowledgeCardResult {
        cardSlug: rawSlug,
        relPath,
        totalChunksIndexed: idxStats.totalChunks,
    })
}

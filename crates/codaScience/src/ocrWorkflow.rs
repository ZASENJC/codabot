//! 可自由编排的 OCR 审校与三审三校一致表决工作流引擎：
//! Stage 1（可选）：macOS 系统级 Vision + PDFKit 快速离线识别，或通过 `coda-docs` PDF 文本层/多模态视觉提取与已有底本；
//! Stage 2（基础流程，可选）：多模态模型对照原图/底本对中文错漏与遣词造句标红/标黄（未配置模型时明确提醒）；
//! Stage 3（可选）：三大模型三审三校（独立提案 → 匿名交叉表决 → 一致表决版本合入）。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    error::{ScienceError, ScienceResult},
    ocr::{ScienceVisionClient, VisionPageRequest},
    paperIndex::syncWorkspaceIndex,
    roundtable::{ChatMessage, ChatRequest, ScienceChatClient},
    systemOcr::{normalizeOcrLanguage, runSystemOcrPdf},
    workspace::{
        ensureWorkspaceDirs, isSymlinkMeta, maxWorkspaceReadBytes, nowIsoUtc, readPaperMeta,
        readWorkspaceBytes, readWorkspaceText, requireValidProjectManifest,
        resolveExistingDirectory, resolveSafeWorkspacePath, validateSlug, writePaperMeta,
        writeWorkspaceBytes, writeWorkspaceText,
    },
};
use base64::{Engine, engine::general_purpose::STANDARD as base64Standard};
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::storage::WriteMode;
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
#[cfg(target_os = "linux")]
use std::io;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const maxWorkflowPages: u32 = 40;
const maxProofreadChunkChars: usize = 4200;
const maxReviewBaseChars: usize = 24_000;
const workflowDirRel: &str = ".coda/science/ocrWorkflows";
#[cfg(target_os = "linux")]
const workflowRasterBatchPages: u32 = 8;
#[cfg(target_os = "linux")]
const workflowRasterDpi: f32 = 180.0;
#[cfg(target_os = "linux")]
const emptyPdfTextLayerPlaceholder: &str =
    "_(本页无内嵌可选中文本，建议触发多模态视觉 OCR 转写)_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkflowSourceKind {
    Paper,
    Markdown,
    Pdf,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationSeverity {
    Red,
    Yellow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationStatus {
    Pending,
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ConsensusRule {
    #[default]
    Majority,
    Unanimous,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWorkflowPage {
    pub page: u32,
    pub text: String,
    pub confidence: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imageRelPath: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofreadAnnotation {
    pub id: String,
    pub page: u32,
    pub severity: AnnotationSeverity,
    pub category: String,
    pub quote: String,
    pub suggestion: String,
    pub reason: String,
    pub status: AnnotationStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreePassSeatConfig {
    pub seatId: String,
    pub role: String,
    pub modelId: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub customProviderId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinkingLevel: Option<RunOptionsThinkingLevel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreePassVote {
    pub seatId: String,
    pub role: String,
    pub modelId: String,
    pub approve: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreePassProposal {
    pub id: String,
    pub proposedBySeatId: String,
    pub proposedByRole: String,
    pub severity: AnnotationSeverity,
    pub quote: String,
    pub proposed: String,
    pub reason: String,
    pub votes: Vec<ThreePassVote>,
    pub approveCount: usize,
    pub rejectCount: usize,
    /// `unanimous` (3/3) | `majority` (2/3) | `contested` (<=1/3)
    pub verdict: String,
    pub applied: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreePassResult {
    pub consensusRule: ConsensusRule,
    pub seats: Vec<ThreePassSeatConfig>,
    pub baseTextUsed: String,
    pub proposals: Vec<ThreePassProposal>,
    pub consensusText: String,
    pub totalProposals: usize,
    pub unanimousCount: usize,
    pub majorityCount: usize,
    pub contestedCount: usize,
    pub appliedCount: usize,
    pub completedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWorkflowWarning {
    pub stage: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWorkflowRecord {
    pub workflowId: String,
    pub title: String,
    pub sourceKind: WorkflowSourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paperSlug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relativePath: Option<String>,
    pub language: String,
    pub baseText: String,
    pub pages: Vec<OcrWorkflowPage>,
    pub systemOcrStatus: String,
    pub proofreadStatus: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proofreadModelId: Option<String>,
    pub annotations: Vec<ProofreadAnnotation>,
    pub proofreadText: String,
    pub threePassStatus: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threePass: Option<ThreePassResult>,
    #[serde(default)]
    pub warnings: Vec<OcrWorkflowWarning>,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWorkflowSummary {
    pub workflowId: String,
    pub title: String,
    pub sourceKind: WorkflowSourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paperSlug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relativePath: Option<String>,
    pub pageCount: usize,
    pub redCount: usize,
    pub yellowCount: usize,
    pub threePassAppliedCount: usize,
    pub systemOcrStatus: String,
    pub proofreadStatus: String,
    pub threePassStatus: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone)]
pub struct OcrWorkflowRunRequest {
    pub workflowId: Option<String>,
    pub title: Option<String>,
    pub sourceKind: WorkflowSourceKind,
    pub paperSlug: Option<String>,
    pub relativePath: Option<String>,
    pub localPdfPath: Option<PathBuf>,
    pub baseText: Option<String>,
    pub startPage: Option<u32>,
    pub endPage: Option<u32>,
    pub language: Option<String>,
    pub runSystemOcr: bool,
    pub writePaperFulltext: bool,
    pub runMultimodalProofread: bool,
    pub visionModelId: Option<String>,
    pub visionCustomProviderId: Option<String>,
    pub runThreePassReview: bool,
    pub threePassSeats: Vec<ThreePassSeatConfig>,
    pub consensusRule: ConsensusRule,
    pub useProofreadBase: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum OcrWorkflowEvent {
    Stage {
        workflowId: String,
        stage: String,
        status: String,
        message: String,
    },
    Warning {
        workflowId: String,
        stage: String,
        code: String,
        message: String,
    },
    SystemOcrDone {
        workflowId: String,
        pageCount: usize,
        charCount: usize,
    },
    ProofreadProgress {
        workflowId: String,
        completed: usize,
        total: usize,
        foundSoFar: usize,
    },
    ThreePassPhase {
        workflowId: String,
        phase: String,
        message: String,
    },
    Done {
        workflow: Box<OcrWorkflowRecord>,
    },
}

pub type WorkflowEventCallback = Arc<dyn Fn(OcrWorkflowEvent) + Send + Sync>;

pub struct OcrWorkflowServices<'a> {
    pub systemOcrBin: Option<&'a Path>,
    pub vision: Option<&'a dyn ScienceVisionClient>,
    pub chat: Option<&'a dyn ScienceChatClient>,
}

fn validateWorkflowId(id: &str) -> ScienceResult<()> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 80
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(ScienceError::bad("工作流标识格式无效"));
    }
    Ok(())
}

fn workflowJsonRel(workflowId: &str) -> String {
    format!("{workflowDirRel}/{workflowId}.json")
}

fn saveWorkflowRecord(
    root: &Path,
    clientId: Option<&str>,
    record: &OcrWorkflowRecord,
) -> ScienceResult<()> {
    ensureWorkspaceDirs(root, clientId, &[workflowDirRel])?;
    let body = serde_json::to_string_pretty(record)
        .map_err(|err| ScienceError::internal(format!("序列化 OCR 工作流记录失败：{err}")))?;
    writeWorkspaceText(
        root,
        clientId,
        &workflowJsonRel(&record.workflowId),
        &body,
        WriteMode::Atomic,
        None,
    )
}

pub fn loadOcrWorkflow(directory: &Path, workflowId: &str) -> ScienceResult<OcrWorkflowRecord> {
    validateWorkflowId(workflowId)?;
    let root = resolveExistingDirectory(directory)?;
    requireValidProjectManifest(&root)?;
    let raw = readWorkspaceText(&root, &workflowJsonRel(workflowId), maxWorkspaceReadBytes)?;
    serde_json::from_str(&raw)
        .map_err(|err| ScienceError::internal(format!("解析 OCR 工作流记录失败：{err}")))
}

pub fn listOcrWorkflows(directory: &Path) -> ScienceResult<Vec<OcrWorkflowSummary>> {
    let root = resolveExistingDirectory(directory)?;
    requireValidProjectManifest(&root)?;
    let dirPath = resolveSafeWorkspacePath(&root, workflowDirRel, true)?;
    let Ok(entries) = fs::read_dir(&dirPath) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if isSymlinkMeta(&meta) || !meta.is_file() {
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(rec) = serde_json::from_str::<OcrWorkflowRecord>(&raw) else {
            continue;
        };
        let redCount = rec
            .annotations
            .iter()
            .filter(|a| a.severity == AnnotationSeverity::Red)
            .count();
        let yellowCount = rec
            .annotations
            .iter()
            .filter(|a| a.severity == AnnotationSeverity::Yellow)
            .count();
        let threePassAppliedCount = rec.threePass.as_ref().map(|t| t.appliedCount).unwrap_or(0);
        out.push(OcrWorkflowSummary {
            workflowId: rec.workflowId,
            title: rec.title,
            sourceKind: rec.sourceKind,
            paperSlug: rec.paperSlug,
            relativePath: rec.relativePath,
            pageCount: rec.pages.len(),
            redCount,
            yellowCount,
            threePassAppliedCount,
            systemOcrStatus: rec.systemOcrStatus,
            proofreadStatus: rec.proofreadStatus,
            threePassStatus: rec.threePassStatus,
            updatedAt: rec.updatedAt,
        });
    }
    out.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
    Ok(out)
}

fn emit(cb: &Option<WorkflowEventCallback>, event: OcrWorkflowEvent) {
    if let Some(f) = cb {
        f(event);
    }
}

fn extractJsonValue(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Some(v);
    }
    // 尝试剥离 ```json ... ``` 代码块
    if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        let bodyStart = after.find('\n').map(|i| i + 1).unwrap_or(0);
        let rest = &after[bodyStart..];
        if let Some(end) = rest.rfind("```")
            && let Ok(v) = serde_json::from_str::<Value>(rest[..end].trim())
        {
            return Some(v);
        }
    }
    // 回退截取最外层 { ... } 或 [ ... ]
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(s), Some(e)) = (trimmed.find(open), trimmed.rfind(close))
            && s < e
            && let Ok(v) = serde_json::from_str::<Value>(&trimmed[s..=e])
        {
            return Some(v);
        }
    }
    None
}

fn splitTextChunks(text: &str, maxChars: usize) -> Vec<String> {
    if text.chars().count() <= maxChars {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut curLen = 0usize;
    for para in text.split("\n\n") {
        let pLen = para.chars().count();
        if curLen > 0 && curLen + pLen + 2 > maxChars {
            chunks.push(std::mem::take(&mut cur));
            curLen = 0;
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
            curLen += 2;
        }
        cur.push_str(para);
        curLen += pLen;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

fn proofreadSystemPrompt(ocrDraft: &str, hasImage: bool) -> String {
    let imageRule = if hasImage {
        "你将同时收到页面原图与系统级快速 OCR 识别底本。请对照原图逐行核查，并重点检查中文遣词造句与错别字。"
    } else {
        "你将收到一段中文/学术文本底本，请重点检查中文错别字、语法错误、标点问题以及遣词造句不合理之处。"
    };
    format!(
        "你是专业中文出版校对与学术编辑。{imageRule}\n\
请严格只输出一个合法 JSON 对象（不要输出任何 Markdown 解释文字），格式如下：\n\
{{\n\
  \"annotations\": [\n\
    {{\n\
      \"severity\": \"red\" 或 \"yellow\",\n\
      \"category\": \"ocrError\" | \"typo\" | \"grammar\" | \"wording\" | \"punctuation\",\n\
      \"quote\": \"必须从底本原文中逐字摘取的连续片段（4~48字，保证能在原文精确匹配）\",\n\
      \"suggestion\": \"修改后的文本\",\n\
      \"reason\": \"简明扼要的校对理由（<=40字）\"\n\
    }}\n\
  ]\n\
}}\n\
标色规则：\n\
- \"red\"（标红）：明显错别字、OCR 误识/漏字/多字、数字或专名与原图不符、严重语病。\n\
- \"yellow\"（标黄）：中文遣词造句生硬、搭配不当、句式冗长、标点欠规范、翻译腔或表达可优化之处。\n\
若本页/本段无明显问题，输出 {{\"annotations\":[]}}。单页最多列出 15 条最有价值的批注。\n\n\
<ocr_draft>\n{ocrDraft}\n</ocr_draft>"
    )
}

fn parseAnnotationsFromJson(
    raw: &str,
    page: u32,
    haystack: &str,
    nextIndex: &mut usize,
) -> Vec<ProofreadAnnotation> {
    let Some(val) = extractJsonValue(raw) else {
        return Vec::new();
    };
    let items = val
        .get("annotations")
        .and_then(Value::as_array)
        .or_else(|| val.as_array());
    let Some(arr) = items else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let quote = obj
            .get("quote")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let suggestion = obj
            .get("suggestion")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let reason = obj
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if quote.is_empty() || quote == suggestion {
            continue;
        }
        if !haystack.contains(quote) {
            continue;
        }
        let severity = match obj
            .get("severity")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("yellow")
        {
            "red" => AnnotationSeverity::Red,
            _ => AnnotationSeverity::Yellow,
        };
        let category = obj
            .get("category")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(if severity == AnnotationSeverity::Red {
                "typo"
            } else {
                "wording"
            })
            .to_owned();
        *nextIndex += 1;
        out.push(ProofreadAnnotation {
            id: format!("ann-{:03}", *nextIndex),
            page,
            severity,
            category,
            quote: quote.to_owned(),
            suggestion: suggestion.to_owned(),
            reason: if reason.is_empty() {
                "建议修订该处表达".to_owned()
            } else {
                reason.to_owned()
            },
            status: AnnotationStatus::Pending,
        });
    }
    out
}

pub fn applyReplacementsDeterministically(
    baseText: &str,
    edits: &[(String, String)],
) -> (String, Vec<bool>) {
    let mut appliedFlags = vec![false; edits.len()];
    let mut spans: Vec<(usize, usize, usize)> = Vec::new();
    for (idx, (quote, replacement)) in edits.iter().enumerate() {
        if quote.is_empty() || quote == replacement {
            continue;
        }
        if let Some(start) = baseText.find(quote.as_str()) {
            let end = start + quote.len();
            spans.push((start, end, idx));
        }
    }
    spans.sort_by_key(|(s, e, _)| (*s, *e));
    let mut chosen: Vec<(usize, usize, usize)> = Vec::new();
    let mut lastEnd = 0usize;
    for (s, e, idx) in spans {
        if s >= lastEnd {
            chosen.push((s, e, idx));
            appliedFlags[idx] = true;
            lastEnd = e;
        }
    }
    if chosen.is_empty() {
        return (baseText.to_owned(), appliedFlags);
    }
    let mut out = String::with_capacity(baseText.len() + 64);
    let mut cursor = 0usize;
    for (s, e, idx) in chosen {
        out.push_str(&baseText[cursor..s]);
        out.push_str(&edits[idx].1);
        cursor = e;
    }
    out.push_str(&baseText[cursor..]);
    (out, appliedFlags)
}

pub fn recomputeProofreadText(baseText: &str, annotations: &[ProofreadAnnotation]) -> String {
    let edits: Vec<(String, String)> = annotations
        .iter()
        .filter(|a| a.status == AnnotationStatus::Accepted)
        .map(|a| (a.quote.clone(), a.suggestion.clone()))
        .collect();
    applyReplacementsDeterministically(baseText, &edits).0
}

pub fn recomputeConsensusText(baseText: &str, proposals: &mut [ThreePassProposal]) -> (String, usize) {
    let activeIndices: Vec<usize> = proposals
        .iter()
        .enumerate()
        .filter(|(_, p)| p.applied)
        .map(|(i, _)| i)
        .collect();
    let edits: Vec<(String, String)> = activeIndices
        .iter()
        .map(|&i| (proposals[i].quote.clone(), proposals[i].proposed.clone()))
        .collect();
    let (resultText, appliedFlags) = applyReplacementsDeterministically(baseText, &edits);
    let mut appliedCount = 0usize;
    for (pos, &origIdx) in activeIndices.iter().enumerate() {
        let ok = appliedFlags[pos];
        proposals[origIdx].applied = ok;
        if ok {
            appliedCount += 1;
        }
    }
    (resultText, appliedCount)
}

async fn runChatCompletion(
    chat: &dyn ScienceChatClient,
    seat: &ThreePassSeatConfig,
    systemPrompt: &str,
    userPrompt: &str,
    cancel: &CancellationToken,
) -> ScienceResult<String> {
    let messages = vec![ChatMessage {
        role: "user".to_owned(),
        content: userPrompt.to_owned(),
    }];
    let req = ChatRequest {
        modelId: &seat.modelId,
        customProviderId: seat.customProviderId.as_deref(),
        thinkingLevel: seat.thinkingLevel,
        systemPrompt,
        messages: &messages,
        onDelta: Arc::new(|_| {}),
        cancel,
        workspaceLookup: false,
    };
    let resp = chat.complete(req).await?;
    Ok(resp.text)
}

#[derive(Debug, Clone)]
struct RawProposal {
    seatId: String,
    role: String,
    severity: AnnotationSeverity,
    quote: String,
    proposed: String,
    reason: String,
}

fn parseProposalsFromJson(raw: &str, seat: &ThreePassSeatConfig, baseText: &str) -> Vec<RawProposal> {
    let Some(val) = extractJsonValue(raw) else {
        return Vec::new();
    };
    let items = val
        .get("proposals")
        .and_then(Value::as_array)
        .or_else(|| val.as_array());
    let Some(arr) = items else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let quote = obj
            .get("quote")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let proposed = obj
            .get("proposed")
            .or_else(|| obj.get("suggestion"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let reason = obj
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if quote.is_empty() || quote == proposed || !baseText.contains(quote) {
            continue;
        }
        let severity = match obj
            .get("severity")
            .and_then(Value::as_str)
            .unwrap_or("yellow")
        {
            "red" => AnnotationSeverity::Red,
            _ => AnnotationSeverity::Yellow,
        };
        out.push(RawProposal {
            seatId: seat.seatId.clone(),
            role: seat.role.clone(),
            severity,
            quote: quote.to_owned(),
            proposed: proposed.to_owned(),
            reason: if reason.is_empty() {
                "三审建议修订".to_owned()
            } else {
                reason.to_owned()
            },
        });
    }
    out
}

fn parseVotesFromJson(raw: &str) -> HashMap<String, (bool, String)> {
    let mut map = HashMap::new();
    let Some(val) = extractJsonValue(raw) else {
        return map;
    };
    let items = val
        .get("votes")
        .and_then(Value::as_array)
        .or_else(|| val.as_array());
    let Some(arr) = items else {
        return map;
    };
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let id = obj
            .get("proposalId")
            .or_else(|| obj.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if id.is_empty() {
            continue;
        }
        let approve = match obj.get("stance").and_then(Value::as_str) {
            Some("approve") | Some("agree") | Some("yes") => true,
            Some("reject") | Some("disagree") | Some("no") => false,
            _ => obj.get("approve").and_then(Value::as_bool).unwrap_or(false),
        };
        let reason = obj
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        map.insert(id.to_owned(), (approve, reason));
    }
    map
}

#[cfg(target_os = "linux")]
struct PdfExtractCtx<'a, 's> {
    root: &'a Path,
    clientId: Option<&'a str>,
    req: &'a OcrWorkflowRunRequest,
    services: &'a OcrWorkflowServices<'s>,
    onEvent: &'a Option<WorkflowEventCallback>,
    cancel: &'a CancellationToken,
}

#[cfg(target_os = "linux")]
fn parsePageMarkerLine(line: &str) -> Option<u32> {
    let inner = line.trim().strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    let rest = inner
        .strip_prefix("page:")
        .or_else(|| inner.strip_prefix("PAGE:"))
        .or_else(|| inner.strip_prefix("Page:"))?
        .trim();
    rest.parse::<u32>().ok().filter(|&n| n >= 1)
}

#[cfg(target_os = "linux")]
fn cleanExtractedPageBody(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed == emptyPdfTextLayerPlaceholder {
        String::new()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(target_os = "linux")]
fn parseTextLayerPages(raw: &str) -> Vec<(u32, String)> {
    let mut pages: Vec<(u32, String)> = Vec::new();
    let mut currentPage: Option<u32> = None;
    let mut buf = String::new();

    for line in raw.lines() {
        if let Some(pageNum) = parsePageMarkerLine(line) {
            if let Some(prev) = currentPage.replace(pageNum) {
                pages.push((prev, cleanExtractedPageBody(&buf)));
            }
            buf.clear();
            continue;
        }
        if !buf.is_empty() {
            buf.push('\n');
        }
        buf.push_str(line);
    }
    if let Some(lastPage) = currentPage {
        pages.push((lastPage, cleanExtractedPageBody(&buf)));
    } else {
        let body = cleanExtractedPageBody(raw);
        if !body.is_empty() {
            pages.push((1, body));
        }
    }
    pages
}

#[cfg(target_os = "linux")]
fn readWorkflowPdfBytes(
    root: &Path,
    req: &OcrWorkflowRunRequest,
    record: &mut OcrWorkflowRecord,
) -> ScienceResult<(Vec<u8>, Option<String>)> {
    if let Some(pdfPath) = req.localPdfPath.as_deref() {
        if !pdfPath.is_absolute() {
            return Err(ScienceError::bad("本地 PDF 路径必须是绝对路径"));
        }
        let meta = fs::symlink_metadata(pdfPath).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => ScienceError::notFound("指定的本地 PDF 文件不存在"),
            _ => ScienceError::from(err),
        })?;
        if isSymlinkMeta(&meta) || !meta.is_file() {
            return Err(ScienceError::forbidden("本地 PDF 不能是符号链接"));
        }
        if meta.len() > crate::ocr::maxPdfFileBytes as u64 {
            return Err(ScienceError::tooLarge("本地 PDF 超过 150 MiB 上限"));
        }
        let bytes = fs::read(pdfPath)?;
        let titleHint = pdfPath
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_owned);
        return Ok((bytes, titleHint));
    }
    if let Some(rel) = req
        .relativePath
        .as_deref()
        .or(record.relativePath.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    {
        let bytes = readWorkspaceBytes(root, &rel, crate::ocr::maxPdfFileBytes)?;
        record.relativePath = Some(rel.clone());
        let titleHint = Path::new(&rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_owned);
        return Ok((bytes, titleHint));
    }
    Err(ScienceError::bad("缺少 PDF 文件路径"))
}

fn maybeWritePaperFulltext(
    root: &Path,
    clientId: Option<&str>,
    writeFulltext: bool,
    record: &OcrWorkflowRecord,
    ocrMode: &str,
) -> ScienceResult<()> {
    if writeFulltext
        && let Some(slug) = record.paperSlug.as_deref()
        && let Ok(mut meta) = readPaperMeta(root, slug)
    {
        let fulltextMd = format!("# {}\n\n{}\n", meta.title, record.baseText.trim());
        let rel = format!("literature/{slug}/fulltext.md");
        writeWorkspaceText(root, clientId, &rel, &fulltextMd, WriteMode::Atomic, None)?;
        meta.ocrMode = ocrMode.to_owned();
        meta.status = "ready".to_owned();
        meta.updatedAt = nowIsoUtc();
        let _ = writePaperMeta(root, clientId, &meta);
        let _ = syncWorkspaceIndex(root);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn extractPdfBaseWithoutSystemOcr(
    ctx: &PdfExtractCtx<'_, '_>,
    pdfBytes: &[u8],
    record: &mut OcrWorkflowRecord,
) -> ScienceResult<()> {
    let workflowId = record.workflowId.clone();
    emit(
        ctx.onEvent,
        OcrWorkflowEvent::Stage {
            workflowId: workflowId.clone(),
            stage: "systemOcr".to_owned(),
            status: "running".to_owned(),
            message: "正在通过本地 PDF 解析引擎提取文本层底本…".to_owned(),
        },
    );

    let inspection = coda_docs::extract::inspectPdf(pdfBytes.to_vec(), Some(ctx.cancel)).await?;
    if ctx.cancel.is_cancelled() {
        return Err(ScienceError::cancelled());
    }

    let totalPages = inspection.pageCount.max(1);
    let start = ctx.req.startPage.unwrap_or(1).max(1).min(totalPages);
    let end = ctx
        .req
        .endPage
        .map(|e| e.max(start).min(start + maxWorkflowPages - 1))
        .unwrap_or(start + maxWorkflowPages - 1)
        .min(totalPages);
    let selectedPageCount = (end - start + 1) as usize;

    let parsedPages = match coda_docs::extract::extractPdfTextLayer(
        pdfBytes.to_vec(),
        None,
        Some(ctx.cancel),
    )
    .await
    {
        Ok(raw) => parseTextLayerPages(&raw),
        Err(err) if err.code == "CANCELLED" || err.code == "TOO_LARGE" => {
            return Err(err.into());
        }
        Err(_) => Vec::new(),
    };
    if ctx.cancel.is_cancelled() {
        return Err(ScienceError::cancelled());
    }

    let selectedPages: Vec<(u32, String)> = if parsedPages.len() == 1
        && parsedPages[0].0 == 1
        && totalPages > 1
        && !parsedPages[0].1.is_empty()
    {
        parsedPages
    } else {
        parsedPages
            .into_iter()
            .filter(|(p, _)| *p >= start && *p <= end)
            .collect()
    };

    let readableChars: usize = selectedPages
        .iter()
        .map(|(_, text)| text.chars().filter(|c| !c.is_whitespace()).count())
        .sum();
    let nonEmptyPages = selectedPages
        .iter()
        .filter(|(_, text)| text.chars().filter(|c| !c.is_whitespace()).count() >= 10)
        .count();
    let selectedPagesNeedingOcr = inspection
        .pagesNeedingOcr
        .iter()
        .filter(|&&p| p >= start && p <= end)
        .count();
    let hasAlmostNoText = readableChars < 5 || (inspection.isScanned && readableChars < 20);
    let isMostlyScanned = hasAlmostNoText
        || (selectedPagesNeedingOcr * 2 >= selectedPageCount
            && nonEmptyPages * 2 < selectedPageCount);

    let visionModelId = ctx
        .req
        .visionModelId
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if isMostlyScanned {
        if let (Some(modelId), Some(vision)) = (visionModelId, ctx.services.vision) {
            emit(
                ctx.onEvent,
                OcrWorkflowEvent::Stage {
                    workflowId: workflowId.clone(),
                    stage: "systemOcr".to_owned(),
                    status: "running".to_owned(),
                    message: format!(
                        "检测到该 PDF 为扫描件（无可用文本层），正在调用多模态视觉模型（{modelId}）逐页识别底本（第 {start}–{end} 页）…"
                    ),
                },
            );

            let pagesDirRel = format!("{workflowDirRel}/{workflowId}/pages");
            ensureWorkspaceDirs(ctx.root, ctx.clientId, &[&pagesDirRel])?;

            let mut wfPages = Vec::with_capacity(selectedPageCount);
            let mut combined = String::new();
            let mut batchStart = start;
            while batchStart <= end {
                if ctx.cancel.is_cancelled() {
                    return Err(ScienceError::cancelled());
                }
                let batchEnd = (batchStart + workflowRasterBatchPages - 1).min(end);
                let rendered = coda_docs::extract::rasterizePdfPages(
                    pdfBytes.to_vec(),
                    coda_docs::extract::PdfRasterizeOptions {
                        startPage: batchStart,
                        endPage: batchEnd,
                        dpi: workflowRasterDpi,
                        maxEdgePx: crate::ocr::maxRasterEdgePx,
                        password: String::new(),
                    },
                    Some(ctx.cancel),
                )
                .await?;
                if rendered.is_empty() {
                    return Err(ScienceError::internal("PDF 页面栅格化未生成有效图像"));
                }
                for pageImg in rendered {
                    if ctx.cancel.is_cancelled() {
                        return Err(ScienceError::cancelled());
                    }
                    let fileName = format!("page-{:04}.png", pageImg.page);
                    let targetRel = format!("{pagesDirRel}/{fileName}");
                    let relImg = writeWorkspaceBytes(
                        ctx.root,
                        ctx.clientId,
                        &targetRel,
                        &pageImg.pngBytes,
                        WriteMode::Atomic,
                        None,
                    )
                    .ok()
                    .map(|_| targetRel);

                    let b64 = base64Standard.encode(&pageImg.pngBytes);
                    let out = vision
                        .transcribePage(VisionPageRequest {
                            modelId,
                            customProviderId: ctx.req.visionCustomProviderId.as_deref(),
                            pageNumber: pageImg.page,
                            totalPages,
                            pngBase64: &b64,
                            systemPrompt: crate::prompts::visionOcrSystemPrompt(),
                            paperTitle: Some(&record.title),
                            cancel: ctx.cancel,
                        })
                        .await?;
                    let pageText = out.markdown.trim().to_owned();
                    if !combined.is_empty() {
                        combined.push_str("\n\n");
                    }
                    combined.push_str(&format!("<!-- page: {} -->\n\n{}", pageImg.page, pageText));
                    wfPages.push(OcrWorkflowPage {
                        page: pageImg.page,
                        text: pageText,
                        confidence: 1.0,
                        imageRelPath: relImg,
                    });
                }
                batchStart = batchEnd.saturating_add(1);
            }

            record.baseText = combined;
            record.pages = wfPages;
            record.systemOcrStatus = "visionOcr".to_owned();
            record.proofreadText = record.baseText.clone();
            record.updatedAt = nowIsoUtc();
            maybeWritePaperFulltext(
                ctx.root,
                ctx.clientId,
                ctx.req.writePaperFulltext,
                record,
                "vision",
            )?;
            saveWorkflowRecord(ctx.root, ctx.clientId, record)?;
            emit(
                ctx.onEvent,
                OcrWorkflowEvent::SystemOcrDone {
                    workflowId,
                    pageCount: record.pages.len(),
                    charCount: record.baseText.chars().count(),
                },
            );
            return Ok(());
        }

        if hasAlmostNoText {
            let msg = if cfg!(target_os = "macos") {
                "该 PDF 为扫描件且未提取到可读文本层，请启用系统级快速 OCR 或配置多模态视觉模型后重试"
            } else if visionModelId.is_some() && ctx.services.vision.is_none() {
                "该 PDF 为扫描件且未提取到可读文本层，当前宿主未配置可用的多模态模型服务，请先完成模型服务配置后重试"
            } else {
                "该 PDF 为扫描件且未提取到可读文本层；当前系统不支持离线系统级 OCR，请在「设置 → 设备与工具 → OCR」或工作流编排栏配置多模态视觉模型后重试"
            };
            return Err(ScienceError::conflict("SCANNED_PDF_REQUIRES_VISION_OCR", msg));
        }

        let warnMsg = "该 PDF 部分页面为扫描件且未配置多模态视觉模型，仅提取到已有内嵌文本层；如需完整识别扫描页，请配置多模态视觉模型后重试。".to_owned();
        record.warnings.push(OcrWorkflowWarning {
            stage: "systemOcr".to_owned(),
            code: "PDF_PARTIAL_TEXT_LAYER".to_owned(),
            message: warnMsg.clone(),
        });
        emit(
            ctx.onEvent,
            OcrWorkflowEvent::Warning {
                workflowId: workflowId.clone(),
                stage: "systemOcr".to_owned(),
                code: "PDF_PARTIAL_TEXT_LAYER".to_owned(),
                message: warnMsg,
            },
        );
    }

    let mut wfPages = Vec::with_capacity(selectedPages.len());
    let mut combined = String::new();
    for (pageNum, pageText) in selectedPages {
        let trimmed = pageText.trim();
        if !combined.is_empty() {
            combined.push_str("\n\n");
        }
        combined.push_str(&format!("<!-- page: {pageNum} -->\n\n{trimmed}"));
        wfPages.push(OcrWorkflowPage {
            page: pageNum,
            text: trimmed.to_owned(),
            confidence: 1.0,
            imageRelPath: None,
        });
    }

    record.baseText = combined;
    record.pages = wfPages;
    record.systemOcrStatus = "textLayer".to_owned();
    record.proofreadText = record.baseText.clone();
    record.updatedAt = nowIsoUtc();
    maybeWritePaperFulltext(
        ctx.root,
        ctx.clientId,
        ctx.req.writePaperFulltext,
        record,
        "textLayer",
    )?;
    saveWorkflowRecord(ctx.root, ctx.clientId, record)?;
    emit(
        ctx.onEvent,
        OcrWorkflowEvent::SystemOcrDone {
            workflowId,
            pageCount: record.pages.len(),
            charCount: record.baseText.chars().count(),
        },
    );
    Ok(())
}

pub async fn runOcrWorkflow(
    directory: &Path,
    clientId: Option<&str>,
    req: OcrWorkflowRunRequest,
    services: OcrWorkflowServices<'_>,
    onEvent: Option<WorkflowEventCallback>,
    cancel: &CancellationToken,
) -> ScienceResult<OcrWorkflowRecord> {
    let root = resolveExistingDirectory(directory)?;
    requireValidProjectManifest(&root)?;

    let now = nowIsoUtc();
    let existing = match req.workflowId.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => {
            validateWorkflowId(id)?;
            loadOcrWorkflow(&root, id).ok()
        }
        None => None,
    };

    let workflowId = existing
        .as_ref()
        .map(|e| e.workflowId.clone())
        .or_else(|| {
            req.workflowId
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| format!("ocrwf-{}", Uuid::new_v4().simple()));
    validateWorkflowId(&workflowId)?;

    let language = normalizeOcrLanguage(req.language.as_deref());
    let mut record = existing.unwrap_or_else(|| OcrWorkflowRecord {
        workflowId: workflowId.clone(),
        title: req
            .title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "OCR 审校工作流".to_owned()),
        sourceKind: req.sourceKind,
        paperSlug: req.paperSlug.clone(),
        relativePath: req.relativePath.clone(),
        language: language.clone(),
        baseText: String::new(),
        pages: Vec::new(),
        systemOcrStatus: "skipped".to_owned(),
        proofreadStatus: "pending".to_owned(),
        proofreadModelId: None,
        annotations: Vec::new(),
        proofreadText: String::new(),
        threePassStatus: "pending".to_owned(),
        threePass: None,
        warnings: Vec::new(),
        createdAt: now.clone(),
        updatedAt: now.clone(),
    });
    if let Some(t) = req.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        record.title = t.to_owned();
    }
    record.language = language.clone();
    record.warnings.clear();

    // 1. 准备底本（Stage 1：系统级快速 OCR，或读取已有底本 / Linux 下通过 coda-docs 提取 PDF 文本层）
    if req.runSystemOcr {
        let stageMessage = if cfg!(target_os = "linux") {
            "正在调用系统级离线 OCR 进行快速识别…"
        } else {
            "正在调用 macOS 系统级实况文本 (Vision) 进行快速离线识别…"
        };
        emit(
            &onEvent,
            OcrWorkflowEvent::Stage {
                workflowId: workflowId.clone(),
                stage: "systemOcr".to_owned(),
                status: "running".to_owned(),
                message: stageMessage.to_owned(),
            },
        );
        let tempDir = TempDir::new()?;
        let renderDir = tempDir.path().join("pages");
        fs::create_dir_all(&renderDir)?;

        let pdfPathForOcr: PathBuf = match req.sourceKind {
            WorkflowSourceKind::Paper => {
                let slug = req
                    .paperSlug
                    .as_deref()
                    .or(record.paperSlug.as_deref())
                    .map(str::to_owned)
                    .ok_or_else(|| ScienceError::bad("缺少 paperSlug"))?;
                validateSlug(&slug, "paperSlug")?;
                record.paperSlug = Some(slug.clone());
                let meta = readPaperMeta(&root, &slug)?;
                if record.title == "OCR 审校工作流" {
                    record.title = format!("{} · 审校", meta.title);
                }
                let relPdf = format!("literature/{slug}/source.pdf");
                let bytes = readWorkspaceBytes(&root, &relPdf, crate::ocr::maxPdfFileBytes)?;
                let tempPdf = tempDir.path().join("source.pdf");
                fs::write(&tempPdf, &bytes)?;
                tempPdf
            }
            WorkflowSourceKind::Pdf => {
                #[cfg(target_os = "linux")]
                if let Some(localPath) = req.localPdfPath.clone() {
                    localPath
                } else {
                    let (bytes, titleHint) = readWorkflowPdfBytes(&root, &req, &mut record)?;
                    if record.title == "OCR 审校工作流"
                        && let Some(stem) =
                            titleHint.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    {
                        record.title = format!("{stem} · 审校");
                    }
                    let tempPdf = tempDir.path().join("source.pdf");
                    fs::write(&tempPdf, &bytes)?;
                    tempPdf
                }
                #[cfg(not(target_os = "linux"))]
                {
                    req.localPdfPath
                        .clone()
                        .ok_or_else(|| ScienceError::bad("缺少本地 PDF 路径"))?
                }
            }
            WorkflowSourceKind::Markdown | WorkflowSourceKind::Text => {
                return Err(ScienceError::bad("纯文本或 Markdown 底本无需执行 PDF 系统 OCR"));
            }
        };

        let start = req.startPage.unwrap_or(1).max(1);
        let end = req
            .endPage
            .map(|e| e.max(start).min(start + maxWorkflowPages - 1))
            .unwrap_or(start + maxWorkflowPages - 1);

        let ocrRes = runSystemOcrPdf(
            services.systemOcrBin,
            &pdfPathForOcr,
            Some(start),
            Some(end),
            Some(&language),
            Some(&renderDir),
            cancel,
        )
        .await?;

        let pagesDirRel = format!("{workflowDirRel}/{workflowId}/pages");
        ensureWorkspaceDirs(&root, clientId, &[&pagesDirRel])?;

        let mut wfPages = Vec::with_capacity(ocrRes.pages.len());
        let mut combined = String::new();
        for p in ocrRes.pages {
            let mut relImg: Option<String> = None;
            if let Some(fileName) = p.imageFile.as_deref() {
                let diskPath = renderDir.join(fileName);
                if let Ok(imgBytes) = fs::read(&diskPath) {
                    let targetRel = format!("{pagesDirRel}/{fileName}");
                    if writeWorkspaceBytes(
                        &root,
                        clientId,
                        &targetRel,
                        &imgBytes,
                        WriteMode::Atomic,
                        None,
                    )
                    .is_ok()
                    {
                        relImg = Some(targetRel);
                    }
                }
            }
            if !combined.is_empty() {
                combined.push_str("\n\n");
            }
            combined.push_str(&format!("<!-- page: {} -->\n\n{}", p.page, p.text.trim()));
            wfPages.push(OcrWorkflowPage {
                page: p.page,
                text: p.text,
                confidence: p.confidence,
                imageRelPath: relImg,
            });
        }

        record.baseText = combined;
        record.pages = wfPages;
        record.systemOcrStatus = "completed".to_owned();
        record.proofreadText = record.baseText.clone();
        record.updatedAt = nowIsoUtc();

        maybeWritePaperFulltext(&root, clientId, req.writePaperFulltext, &record, "system")?;

        saveWorkflowRecord(&root, clientId, &record)?;
        emit(
            &onEvent,
            OcrWorkflowEvent::SystemOcrDone {
                workflowId: workflowId.clone(),
                pageCount: record.pages.len(),
                charCount: record.baseText.chars().count(),
            },
        );
    } else if record.baseText.trim().is_empty() {
        // 跳过系统 OCR：加载已有底本（Linux 下 PDF 及缺少 fulltext.md 但存在源 PDF 的论文走 coda-docs 文本层/多模态视觉提取）
        #[allow(unused_mut)]
        let mut extractedViaPdf = false;
        match req.sourceKind {
            WorkflowSourceKind::Text => {
                let text = req
                    .baseText
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| ScienceError::bad("请提供已有底本正文"))?;
                record.baseText = text.to_owned();
            }
            WorkflowSourceKind::Markdown => {
                let rel = req
                    .relativePath
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| ScienceError::bad("缺少工作区文稿或知识卡片路径"))?;
                let content = if let Ok(canon) = crate::manuscript::canonicalRelativePath(rel) {
                    crate::manuscript::readEditableManuscriptTextAsync(&root, &canon, cancel)
                        .await?
                        .0
                } else {
                    readWorkspaceText(&root, rel, maxWorkspaceReadBytes)?
                };
                record.relativePath = Some(rel.to_owned());
                record.baseText = content;
            }
            WorkflowSourceKind::Paper => {
                let slug = req
                    .paperSlug
                    .as_deref()
                    .or(record.paperSlug.as_deref())
                    .map(str::to_owned)
                    .ok_or_else(|| ScienceError::bad("缺少 paperSlug"))?;
                validateSlug(&slug, "paperSlug")?;
                record.paperSlug = Some(slug.clone());
                let rel = format!("literature/{slug}/fulltext.md");
                #[cfg(target_os = "linux")]
                if let Ok(content) = readWorkspaceText(&root, &rel, maxWorkspaceReadBytes)
                    && !content.trim().is_empty()
                {
                    record.baseText = content;
                } else {
                    let pdfRel = format!("literature/{slug}/source.pdf");
                    match readWorkspaceBytes(&root, &pdfRel, crate::ocr::maxPdfFileBytes) {
                        Ok(pdfBytes) => {
                            if record.title == "OCR 审校工作流"
                                && let Ok(meta) = readPaperMeta(&root, &slug)
                            {
                                record.title = format!("{} · 审校", meta.title);
                            }
                            let ctx = PdfExtractCtx {
                                root: &root,
                                clientId,
                                req: &req,
                                services: &services,
                                onEvent: &onEvent,
                                cancel,
                            };
                            extractPdfBaseWithoutSystemOcr(&ctx, &pdfBytes, &mut record).await?;
                            extractedViaPdf = true;
                        }
                        Err(_) => {
                            return Err(ScienceError::conflict(
                                "MISSING_BASE_TEXT",
                                "该文献尚未生成全文底本且未附带源 PDF，请先导入 PDF 或在文献库中生成全文底本",
                            ));
                        }
                    }
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let content = readWorkspaceText(&root, &rel, maxWorkspaceReadBytes).map_err(
                        |_| {
                            ScienceError::conflict(
                                "MISSING_BASE_TEXT",
                                "该文献尚未生成全文底本，请先勾选「系统级快速 OCR」生成底本",
                            )
                        },
                    )?;
                    record.baseText = content;
                }
            }
            WorkflowSourceKind::Pdf => {
                #[cfg(target_os = "linux")]
                {
                    let (pdfBytes, titleHint) = readWorkflowPdfBytes(&root, &req, &mut record)?;
                    if record.title == "OCR 审校工作流"
                        && let Some(stem) =
                            titleHint.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    {
                        record.title = format!("{stem} · 审校");
                    }
                    let ctx = PdfExtractCtx {
                        root: &root,
                        clientId,
                        req: &req,
                        services: &services,
                        onEvent: &onEvent,
                        cancel,
                    };
                    extractPdfBaseWithoutSystemOcr(&ctx, &pdfBytes, &mut record).await?;
                    extractedViaPdf = true;
                }
                #[cfg(not(target_os = "linux"))]
                {
                    return Err(ScienceError::bad("PDF 来源需启用系统级快速 OCR 以提取底本"));
                }
            }
        }
        if !extractedViaPdf {
            record.systemOcrStatus = "reusedBase".to_owned();
            record.proofreadText = record.baseText.clone();
            record.updatedAt = nowIsoUtc();
            saveWorkflowRecord(&root, clientId, &record)?;
        }
    }

    if cancel.is_cancelled() {
        return Err(ScienceError::cancelled());
    }

    // 2. Stage 2（基础流程：可选多模态模型对中文遣词造句标黄标红）
    if req.runMultimodalProofread {
        let visionModelId = req
            .visionModelId
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(modelId) = visionModelId {
            emit(
                &onEvent,
                OcrWorkflowEvent::Stage {
                    workflowId: workflowId.clone(),
                    stage: "proofread".to_owned(),
                    status: "running".to_owned(),
                    message: format!("正在调用多模态模型（{modelId}）对中文遣词造句与错漏进行标红标黄审校…"),
                },
            );
            let mut nextIdx = 0usize;
            let mut allAnnotations: Vec<ProofreadAnnotation> = Vec::new();
            let hasPageImages = !record.pages.is_empty()
                && record.pages.iter().any(|p| p.imageRelPath.is_some())
                && services.vision.is_some();

            if hasPageImages {
                let vision = services.vision.expect("checked above");
                let total = record.pages.len();
                for (i, page) in record.pages.iter().enumerate() {
                    if cancel.is_cancelled() {
                        return Err(ScienceError::cancelled());
                    }
                    if page.text.trim().is_empty() {
                        continue;
                    }
                    let Some(imgRel) = page.imageRelPath.as_deref() else {
                        continue;
                    };
                    let Ok(imgBytes) = readWorkspaceBytes(&root, imgRel, 25 * 1024 * 1024) else {
                        continue;
                    };
                    let b64 = base64Standard.encode(&imgBytes);
                    let sysPrompt = proofreadSystemPrompt(&page.text, true);
                    let out = vision
                        .transcribePage(VisionPageRequest {
                            modelId,
                            customProviderId: req.visionCustomProviderId.as_deref(),
                            pageNumber: page.page,
                            totalPages: total as u32,
                            pngBase64: &b64,
                            systemPrompt: &sysPrompt,
                            paperTitle: Some(&record.title),
                            cancel,
                        })
                        .await?;
                    let mut parsed =
                        parseAnnotationsFromJson(&out.markdown, page.page, &record.baseText, &mut nextIdx);
                    allAnnotations.append(&mut parsed);
                    emit(
                        &onEvent,
                        OcrWorkflowEvent::ProofreadProgress {
                            workflowId: workflowId.clone(),
                            completed: i + 1,
                            total,
                            foundSoFar: allAnnotations.len(),
                        },
                    );
                }
            } else {
                let chat = services.chat.ok_or_else(|| {
                    ScienceError::unavailable("当前宿主未配置模型服务")
                })?;
                let chunks = splitTextChunks(&record.baseText, maxProofreadChunkChars);
                let total = chunks.len();
                let seat = ThreePassSeatConfig {
                    seatId: "proofread".to_owned(),
                    role: "多模态审校".to_owned(),
                    modelId: modelId.to_owned(),
                    customProviderId: req.visionCustomProviderId.clone(),
                    thinkingLevel: None,
                };
                for (i, chunk) in chunks.iter().enumerate() {
                    if cancel.is_cancelled() {
                        return Err(ScienceError::cancelled());
                    }
                    let sysPrompt = proofreadSystemPrompt(chunk, false);
                    let reply = runChatCompletion(
                        chat,
                        &seat,
                        &sysPrompt,
                        "请严格按要求返回 JSON 标红标黄审校结果。",
                        cancel,
                    )
                    .await?;
                    let mut parsed = parseAnnotationsFromJson(
                        &reply,
                        (i + 1) as u32,
                        &record.baseText,
                        &mut nextIdx,
                    );
                    allAnnotations.append(&mut parsed);
                    emit(
                        &onEvent,
                        OcrWorkflowEvent::ProofreadProgress {
                            workflowId: workflowId.clone(),
                            completed: i + 1,
                            total,
                            foundSoFar: allAnnotations.len(),
                        },
                    );
                }
            }

            record.annotations = allAnnotations;
            record.proofreadModelId = Some(modelId.to_owned());
            record.proofreadStatus = "completed".to_owned();
            record.proofreadText = recomputeProofreadText(&record.baseText, &record.annotations);
            record.updatedAt = nowIsoUtc();
            saveWorkflowRecord(&root, clientId, &record)?;
        } else {
            #[cfg(target_os = "linux")]
            let msg = {
                let baseDesc = if record.systemOcrStatus == "completed" {
                    "系统级快速识别底本"
                } else {
                    "当前底本"
                };
                format!(
                    "尚未配置多模态审校模型，已保留{baseDesc}；请在「设置 → 设备与工具 → OCR」或下方工作流编排栏选择支持视觉的模型后运行中文标黄标红审校。"
                )
            };
            #[cfg(not(target_os = "linux"))]
            let msg = "尚未配置多模态审校模型，已保留系统级快速识别底本；请在「设置 → 设备与工具 → OCR」或下方工作流编排栏选择支持视觉的模型后运行中文标黄标红审校。".to_owned();
            record.proofreadStatus = "skippedNoModel".to_owned();
            record.warnings.push(OcrWorkflowWarning {
                stage: "proofread".to_owned(),
                code: "VISION_MODEL_NOT_CONFIGURED".to_owned(),
                message: msg.clone(),
            });
            record.updatedAt = nowIsoUtc();
            saveWorkflowRecord(&root, clientId, &record)?;
            emit(
                &onEvent,
                OcrWorkflowEvent::Warning {
                    workflowId: workflowId.clone(),
                    stage: "proofread".to_owned(),
                    code: "VISION_MODEL_NOT_CONFIGURED".to_owned(),
                    message: msg,
                },
            );
        }
    }

    if cancel.is_cancelled() {
        return Err(ScienceError::cancelled());
    }

    // 3. Stage 3（可选：三大模型三审三校一致表决）
    if req.runThreePassReview {
        let validSeats: Vec<ThreePassSeatConfig> = req
            .threePassSeats
            .iter()
            .filter(|s| !s.modelId.trim().is_empty())
            .cloned()
            .collect();
        if validSeats.len() != 3 {
            let msg = "三审三校需要配置 3 个大模型席位（初审 / 复审 / 终审），请补全 3 个模型后再启动表决。".to_owned();
            record.threePassStatus = "skippedIncompleteSeats".to_owned();
            record.warnings.push(OcrWorkflowWarning {
                stage: "threePass".to_owned(),
                code: "THREE_PASS_MODELS_INCOMPLETE".to_owned(),
                message: msg.clone(),
            });
            record.updatedAt = nowIsoUtc();
            saveWorkflowRecord(&root, clientId, &record)?;
            emit(
                &onEvent,
                OcrWorkflowEvent::Warning {
                    workflowId: workflowId.clone(),
                    stage: "threePass".to_owned(),
                    code: "THREE_PASS_MODELS_INCOMPLETE".to_owned(),
                    message: msg,
                },
            );
        } else {
            let chat = services.chat.ok_or_else(|| {
                ScienceError::unavailable("当前宿主未配置模型服务")
            })?;
            emit(
                &onEvent,
                OcrWorkflowEvent::Stage {
                    workflowId: workflowId.clone(),
                    stage: "threePass".to_owned(),
                    status: "running".to_owned(),
                    message: "正在启动三大模型三审三校（独立审校 → 匿名交叉表决 → 一致定稿）…".to_owned(),
                },
            );

            let reviewBaseFull = if req.useProofreadBase && !record.proofreadText.trim().is_empty() {
                record.proofreadText.clone()
            } else {
                record.baseText.clone()
            };
            let reviewBase: String = reviewBaseFull.chars().take(maxReviewBaseChars).collect();
            let hintLines: String = record
                .annotations
                .iter()
                .take(25)
                .map(|a| {
                    format!(
                        "- [{}] 原文「{}」→ 建议「{}」（{}）",
                        if a.severity == AnnotationSeverity::Red {
                            "标红"
                        } else {
                            "标黄"
                        },
                        a.quote,
                        a.suggestion,
                        a.reason
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");

            // Pass 1：三个模型并发独立提出修订提案
            emit(
                &onEvent,
                OcrWorkflowEvent::ThreePassPhase {
                    workflowId: workflowId.clone(),
                    phase: "pass1".to_owned(),
                    message: "第一轮（三审独立审校）：3 位大模型审校员正在独立审阅底本…".to_owned(),
                },
            );
            let mut pass1Futs = FuturesUnordered::new();
            for seat in &validSeats {
                let seatClone = seat.clone();
                let sys = format!(
                    "你担任出版级三审三校中的「{}」。请独立审阅以下底本，找出需要修订的错漏、标点、语病及中文遣词造句问题。\n\
严格只输出一个 JSON 对象：\n\
{{\"proposals\":[{{\"quote\":\"原文精确连续片段\",\"proposed\":\"建议改为\",\"severity\":\"red\"|\"yellow\",\"reason\":\"理由(<=40字)\"}}]}}\n\
要求：quote 必须在底本中精确出现，最多提出 12 条最关键修订。",
                    seatClone.role
                );
                let user = if hintLines.is_empty() {
                    format!("底本正文：\n\n{reviewBase}")
                } else {
                    format!("前置多模态初审疑点（仅供参考，请独立判断）：\n{hintLines}\n\n底本正文：\n\n{reviewBase}")
                };
                pass1Futs.push(async move {
                    let reply = runChatCompletion(chat, &seatClone, &sys, &user, cancel).await?;
                    Ok::<(ThreePassSeatConfig, String), ScienceError>((seatClone, reply))
                });
            }

            let mut rawProposals: Vec<RawProposal> = Vec::new();
            while let Some(res) = pass1Futs.next().await {
                let (seat, reply) = res?;
                rawProposals.extend(parseProposalsFromJson(&reply, &seat, &reviewBase));
            }

            // 去重合并提案（同一 quote + proposed 保留第一条）
            let mut deduped: Vec<RawProposal> = Vec::new();
            for p in rawProposals {
                if !deduped
                    .iter()
                    .any(|x| x.quote == p.quote && x.proposed == p.proposed)
                {
                    deduped.push(p);
                }
            }
            if deduped.len() > 24 {
                deduped.truncate(24);
            }

            // Pass 2：三校匿名交叉表决
            let mut finalProposals: Vec<ThreePassProposal> = Vec::with_capacity(deduped.len());
            if !deduped.is_empty() {
                emit(
                    &onEvent,
                    OcrWorkflowEvent::ThreePassPhase {
                        workflowId: workflowId.clone(),
                        phase: "pass2".to_owned(),
                        message: format!(
                            "第二轮（三校匿名交叉表决）：3 位大模型正在对 {} 条候选修订逐条投票…",
                            deduped.len()
                        ),
                    },
                );
                let anonList = deduped
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        json!({
                            "proposalId": format!("P{}", i + 1),
                            "severity": p.severity,
                            "quote": p.quote,
                            "proposed": p.proposed,
                            "reason": p.reason,
                        })
                    })
                    .collect::<Vec<_>>();
                let anonJson = serde_json::to_string_pretty(&anonList).unwrap_or_default();

                type SeatVoteMap = HashMap<String, (bool, String)>;
                let mut pass2Futs = FuturesUnordered::new();
                for seat in &validSeats {
                    let seatClone = seat.clone();
                    let sys = format!(
                        "你担任出版级三审三校的匿名复核评委（角色：{}）。请对照底本逐条审阅以下匿名修订提案，判断每条修改是否准确、忠实原意且改善中文表达。\n\
严格只输出一个 JSON 对象：\n\
{{\"votes\":[{{\"proposalId\":\"P1\",\"stance\":\"approve\"|\"reject\",\"reason\":\"简短理由(<=30字)\"}}]}}\n\
每条 proposalId 都必须给出明确表决。",
                        seatClone.role
                    );
                    let user = format!("候选修订清单：\n{anonJson}\n\n底本正文：\n\n{reviewBase}");
                    pass2Futs.push(async move {
                        let reply = runChatCompletion(chat, &seatClone, &sys, &user, cancel).await?;
                        Ok::<(ThreePassSeatConfig, SeatVoteMap), ScienceError>((
                            seatClone,
                            parseVotesFromJson(&reply),
                        ))
                    });
                }

                let mut allSeatVotes: Vec<(ThreePassSeatConfig, SeatVoteMap)> = Vec::new();
                while let Some(res) = pass2Futs.next().await {
                    allSeatVotes.push(res?);
                }

                // Pass 3：统计票数并生成一致表决版本
                emit(
                    &onEvent,
                    OcrWorkflowEvent::ThreePassPhase {
                        workflowId: workflowId.clone(),
                        phase: "pass3".to_owned(),
                        message: "第三轮（定稿合议）：正在按一致表决规则合入定稿版本…".to_owned(),
                    },
                );
                for (i, p) in deduped.into_iter().enumerate() {
                    let pid = format!("P{}", i + 1);
                    let mut votes = Vec::with_capacity(validSeats.len());
                    let mut approveCount = 0usize;
                    let mut rejectCount = 0usize;
                    for (seat, vmap) in &allSeatVotes {
                        let (approve, reason) = vmap
                            .get(&pid)
                            .cloned()
                            .unwrap_or((false, "未表态，保守弃权".to_owned()));
                        if approve {
                            approveCount += 1;
                        } else {
                            rejectCount += 1;
                        }
                        votes.push(ThreePassVote {
                            seatId: seat.seatId.clone(),
                            role: seat.role.clone(),
                            modelId: seat.modelId.clone(),
                            approve,
                            reason,
                        });
                    }
                    let verdict = if approveCount == 3 {
                        "unanimous"
                    } else if approveCount >= 2 {
                        "majority"
                    } else {
                        "contested"
                    };
                    let autoApply = match req.consensusRule {
                        ConsensusRule::Unanimous => approveCount == 3,
                        ConsensusRule::Majority => approveCount >= 2,
                    };
                    finalProposals.push(ThreePassProposal {
                        id: pid,
                        proposedBySeatId: p.seatId,
                        proposedByRole: p.role,
                        severity: p.severity,
                        quote: p.quote,
                        proposed: p.proposed,
                        reason: p.reason,
                        votes,
                        approveCount,
                        rejectCount,
                        verdict: verdict.to_owned(),
                        applied: autoApply,
                    });
                }
            }

            let unanimousCount = finalProposals
                .iter()
                .filter(|p| p.verdict == "unanimous")
                .count();
            let majorityCount = finalProposals
                .iter()
                .filter(|p| p.verdict == "majority")
                .count();
            let contestedCount = finalProposals
                .iter()
                .filter(|p| p.verdict == "contested")
                .count();
            let (consensusText, appliedCount) =
                recomputeConsensusText(&reviewBaseFull, &mut finalProposals);

            record.threePass = Some(ThreePassResult {
                consensusRule: req.consensusRule,
                seats: validSeats,
                baseTextUsed: reviewBaseFull,
                totalProposals: finalProposals.len(),
                proposals: finalProposals,
                consensusText,
                unanimousCount,
                majorityCount,
                contestedCount,
                appliedCount,
                completedAt: nowIsoUtc(),
            });
            record.threePassStatus = "completed".to_owned();
            record.updatedAt = nowIsoUtc();
            saveWorkflowRecord(&root, clientId, &record)?;
        }
    }

    emit(
        &onEvent,
        OcrWorkflowEvent::Done {
            workflow: Box::new(record.clone()),
        },
    );
    Ok(record)
}

#[derive(Debug, Clone)]
pub enum OcrWorkflowApplyAction {
    SetAnnotationStatus {
        annotationId: String,
        status: AnnotationStatus,
    },
    AcceptAllProofread {
        redOnly: bool,
    },
    SetProposalApplied {
        proposalId: String,
        applied: bool,
    },
    Export {
        version: String,
        target: String,
        slug: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrWorkflowApplyResult {
    pub workflow: OcrWorkflowRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exportedPath: Option<String>,
}

pub fn applyOcrWorkflowAction(
    directory: &Path,
    clientId: Option<&str>,
    workflowId: &str,
    action: OcrWorkflowApplyAction,
) -> ScienceResult<OcrWorkflowApplyResult> {
    let root = resolveExistingDirectory(directory)?;
    requireValidProjectManifest(&root)?;
    let mut record = loadOcrWorkflow(&root, workflowId)?;
    let mut exportedPath: Option<String> = None;

    match action {
        OcrWorkflowApplyAction::SetAnnotationStatus {
            annotationId,
            status,
        } => {
            let item = record
                .annotations
                .iter_mut()
                .find(|a| a.id == annotationId)
                .ok_or_else(|| ScienceError::notFound("未找到对应审校批注"))?;
            item.status = status;
            record.proofreadText = recomputeProofreadText(&record.baseText, &record.annotations);
        }
        OcrWorkflowApplyAction::AcceptAllProofread { redOnly } => {
            for item in &mut record.annotations {
                if !redOnly || item.severity == AnnotationSeverity::Red {
                    item.status = AnnotationStatus::Accepted;
                }
            }
            record.proofreadText = recomputeProofreadText(&record.baseText, &record.annotations);
        }
        OcrWorkflowApplyAction::SetProposalApplied {
            proposalId,
            applied,
        } => {
            let tp = record
                .threePass
                .as_mut()
                .ok_or_else(|| ScienceError::notFound("当前工作流尚未执行三审三校"))?;
            let item = tp
                .proposals
                .iter_mut()
                .find(|p| p.id == proposalId)
                .ok_or_else(|| ScienceError::notFound("未找到对应三审提案"))?;
            item.applied = applied;
            let (text, count) = recomputeConsensusText(&tp.baseTextUsed, &mut tp.proposals);
            tp.consensusText = text;
            tp.appliedCount = count;
        }
        OcrWorkflowApplyAction::Export {
            version,
            target,
            slug,
        } => {
            let content = match version.as_str() {
                "base" => record.baseText.clone(),
                "proofread" => {
                    if record.proofreadText.trim().is_empty() {
                        record.baseText.clone()
                    } else {
                        record.proofreadText.clone()
                    }
                }
                "consensus" => record
                    .threePass
                    .as_ref()
                    .map(|t| t.consensusText.clone())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| ScienceError::conflict("NO_CONSENSUS", "尚未生成三审三校一致表决版本"))?,
                _ => return Err(ScienceError::bad("不支持的导出版本（仅支持 base / proofread / consensus）")),
            };

            let relPath = match target.as_str() {
                "paper" => {
                    let pSlug = record
                        .paperSlug
                        .as_deref()
                        .ok_or_else(|| ScienceError::bad("当前工作流未关联论文，请导出为文稿或知识卡片"))?;
                    validateSlug(pSlug, "paperSlug")?;
                    format!("literature/{pSlug}/fulltext.md")
                }
                "knowledge" | "manuscript" => {
                    let rawSlug = slug
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("ocr-reviewed");
                    let cleanSlug: String = rawSlug
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                                c
                            } else {
                                '-'
                            }
                        })
                        .collect::<String>()
                        .trim_matches('-')
                        .to_owned();
                    let finalSlug = if cleanSlug.is_empty() {
                        format!("ocr-{}", &record.workflowId[record.workflowId.len().saturating_sub(6)..])
                    } else {
                        cleanSlug
                    };
                    validateSlug(&finalSlug, "slug")?;
                    ensureWorkspaceDirs(&root, clientId, &[target.as_str()])?;
                    format!("{target}/{finalSlug}.md")
                }
                _ => return Err(ScienceError::bad("导出目标仅支持 manuscript / knowledge / paper")),
            };

            let docBody = if target == "paper" {
                content
            } else {
                format!(
                    "---\ntitle: \"{}\"\nocrWorkflowId: \"{}\"\nocrVersion: \"{}\"\nupdatedAt: \"{}\"\n---\n\n{}\n",
                    record.title.replace('"', "\\\""),
                    record.workflowId,
                    version,
                    nowIsoUtc(),
                    content.trim()
                )
            };
            writeWorkspaceText(&root, clientId, &relPath, &docBody, WriteMode::Atomic, None)?;
            let _ = syncWorkspaceIndex(&root);
            exportedPath = Some(relPath);
        }
    }

    record.updatedAt = nowIsoUtc();
    saveWorkflowRecord(&root, clientId, &record)?;
    Ok(OcrWorkflowApplyResult {
        workflow: record,
        exportedPath,
    })
}

//! 旁路记忆提取单批执行管线：只读切片构建、租约预检、受限模型推理、锁外向量探测与游标推进。

use super::{
    CursorWrite, SidecarExtractor, SidecarJob, conciseError, sidecarMaxOutputTokens,
    sidecarTimeoutSecs,
};
use crate::{
    history::HistoryDirectory,
    memory::{
        ExtractionCursor, ExtractionMode, ExtractionOutcome, MemoryContext, MemoryEmbedder,
        MemoryError, MemoryExtraction, MemoryStore, SkipReason, jsLength, jsTrim, secret, slice,
        vector,
    },
    policy::{BotPolicy, MemoryCandidate, PolicyInput, PolicyOutput},
};
use coda_kernel::{
    KernelError,
    embedded::{
        Block, CancellationToken, Content, Message, ModelRequest, ModelSettings, ModelTransport,
        RequestPurpose,
    },
};
use coda_plugin_host::Cancellation;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

const probeEmbedTimeoutSecs: u64 = 6;

pub(super) enum BatchOutcome {
    Silent,
    Success,
    Issue(String),
}

enum SliceReadError {
    NotFound,
    Other(String),
}

impl SliceReadError {
    fn fromKernel(error: KernelError) -> Self {
        if error.0 == "ENOENT" {
            Self::NotFound
        } else {
            Self::Other(error.0.to_owned())
        }
    }
}

struct ExtractInput {
    extId: String,
    combined: String,
    snapshot: MemoryExtraction,
    endLeaf: String,
}

/// 模型推理与向量探测的产物，交给超时之外的落盘步骤。
struct ExtractedBatch {
    snapshot: MemoryExtraction,
    opsValue: Value,
    probeData: Option<(String, Vec<Option<Vec<f32>>>)>,
    embedder: Option<Arc<dyn MemoryEmbedder>>,
    endLeaf: String,
}

impl SidecarExtractor {
    pub(super) async fn runBatch(
        self: &Arc<Self>,
        job: SidecarJob,
        batchEpoch: u64,
    ) -> BatchOutcome {
        // 重查当前配置：记忆关闭或已清空提取模型时静默结束，不碰游标。
        let config = match job.store.currentConfig() {
            Ok(cfg) => cfg,
            Err(_) => return BatchOutcome::Silent,
        };
        let Some(extId) = config.extractorModel.filter(|_| config.enabled) else {
            return BatchOutcome::Silent;
        };
        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }

        // 多端与离线模型边界（§4.4.4）：跳过且不推游标。
        if extId.starts_with("custom:") && !job.model.isLocalOwner() {
            return BatchOutcome::Issue("接力会话不能使用本机自定义提取模型，已跳过".to_owned());
        }
        if !extId.starts_with("custom:") && job.model.isCustom() {
            return BatchOutcome::Issue("离线模型会话不做旁路提取，已跳过".to_owned());
        }

        // 先读游标与会话文件，确认文件存在后再决定是否持久化首次启用锚点，防止已删会话游标复活。
        let cursor = match readCursor(&job).await {
            Ok(value) => value,
            Err(outcome) => return outcome,
        };
        let effectiveCursor = cursor.clone().or_else(|| job.firstPrevLeaf.clone());

        // 只读读取会话文件并构建切片（锚定本批已结束回合的 endLeaf，避免吞入并发进行中的新回合）。
        let sliceOutcome = match readBatchSlice(&job, effectiveCursor).await {
            Ok(outcome) => outcome,
            Err(outcome) => return outcome,
        };

        let (anchor, sliceText, endLeaf) = match sliceOutcome {
            None => return BatchOutcome::Silent,
            Some(slice::SliceOutcome::CursorReset { currentLeaf }) => {
                return self.advanceCursorOnly(&job, batchEpoch, currentLeaf).await;
            }
            Some(slice::SliceOutcome::NoOp { endLeaf }) => {
                return self.advanceCursorOnly(&job, batchEpoch, endLeaf).await;
            }
            Some(slice::SliceOutcome::Ready {
                anchor,
                slice,
                endLeaf,
            }) => (anchor, slice, endLeaf),
        };

        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }

        let combined = if anchor.is_empty() {
            sliceText.clone()
        } else {
            format!("前文锚点（仅供参考，勿重复提取）：\n{anchor}\n\n待提取对话切片：\n{sliceText}")
        };

        // 预检工作区写租约（已失效则提前短路免耗模型 Token；落盘阶段仍保留锁内二次校验）并准备候选快照。
        let snapshot = match prepareSidecarSnapshot(&job, sliceText).await {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return BatchOutcome::Silent,
            Err(outcome) => return outcome,
        };

        // 首次启用且文件存在、租约有效、进入模型提取前，锚定 prevLeaf 防失败重试时回扫历史。
        if cursor.is_none()
            && let Some(ref prev) = job.firstPrevLeaf
        {
            match self
                .writeCursorGuarded(
                    job.store.clone(),
                    job.sessionKey.clone(),
                    job.scopeKey.clone(),
                    prev.clone(),
                    batchEpoch,
                )
                .await
            {
                CursorWrite::Updated => (),
                CursorWrite::Ignored => return BatchOutcome::Silent,
                CursorWrite::Failed(msg) => {
                    return BatchOutcome::Issue(format!("旁路初始化游标失败：{msg}"));
                }
            }
        }

        let cancel = CancellationToken::new();
        let input = ExtractInput {
            extId,
            combined,
            snapshot,
            endLeaf,
        };
        // 超时只覆盖可取消的模型推理与向量探测；落盘在超时之外完成，避免写入已提交却按超时处理。
        let future = self.extractOperations(&job, batchEpoch, input, &cancel);
        let extracted =
            match tokio::time::timeout(Duration::from_secs(sidecarTimeoutSecs), future).await {
                Ok(Ok(extracted)) => extracted,
                Ok(Err(outcome)) => return outcome,
                Err(_) => {
                    cancel.cancel();
                    return BatchOutcome::Issue(format!("旁路提取超时（{sidecarTimeoutSecs} 秒）"));
                }
            };
        self.applyExtracted(&job, batchEpoch, extracted).await
    }

    async fn advanceCursorOnly(
        self: &Arc<Self>,
        job: &SidecarJob,
        batchEpoch: u64,
        leaf: String,
    ) -> BatchOutcome {
        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return BatchOutcome::Silent;
        }
        match self
            .writeCursorGuarded(
                job.store.clone(),
                job.sessionKey.clone(),
                job.scopeKey.clone(),
                leaf,
                batchEpoch,
            )
            .await
        {
            CursorWrite::Updated | CursorWrite::Ignored => BatchOutcome::Silent,
            CursorWrite::Failed(msg) => BatchOutcome::Issue(format!("旁路推进游标失败：{msg}")),
        }
    }

    async fn extractOperations(
        self: &Arc<Self>,
        job: &SidecarJob,
        batchEpoch: u64,
        input: ExtractInput,
        cancel: &CancellationToken,
    ) -> Result<ExtractedBatch, BatchOutcome> {
        let activeModel = match job.model.rebind(&input.extId, cancel).await {
            Ok(model) => Arc::new(model),
            Err(err) => {
                return Err(BatchOutcome::Issue(format!(
                    "旁路绑定提取模型失败：{}",
                    conciseError(&err.to_string())
                )));
            }
        };

        let policy = match startPolicy().await {
            Ok(policy) => policy,
            Err(outcome) => return Err(outcome),
        };

        let existing: Vec<MemoryCandidate> = match input
            .snapshot
            .candidates()
            .iter()
            .cloned()
            .map(serde_json::from_value)
            .collect()
        {
            Ok(list) => list,
            Err(err) => {
                return Err(BatchOutcome::Issue(format!(
                    "旁路构造候选列表失败：{}",
                    conciseError(&err.to_string())
                )));
            }
        };

        let prompt = match callPolicy(
            &policy,
            PolicyInput::BuildMemoryExtraction {
                summary: input.combined,
                scopes: input.snapshot.scopeMeanings(),
                existing,
                restricted: true,
                slice: true,
            },
            "旁路构造提示词失败",
        )
        .await
        {
            Ok(PolicyOutput::BuildMemoryExtraction(pair)) => pair,
            Ok(_) => return Err(BatchOutcome::Issue("旁路策略未返回提取提示词".to_owned())),
            Err(outcome) => return Err(outcome),
        };

        // 向量调用始终锚定原会话句柄，避免提取模型切到 custom: 时丢失原账号快照。
        let embedder = match job.model.embedding(&job.store).await {
            Ok(emb) => emb,
            Err(err) if err.status == 503 => return Err(BatchOutcome::Silent),
            Err(_) => None,
        };

        let maxTokens = activeModel
            .description()
            .maxOutputTokens
            .min(sidecarMaxOutputTokens);
        let request = ModelRequest {
            purpose: RequestPurpose::Generation,
            session_id: Uuid::new_v4().to_string(),
            run_id: Some(Uuid::new_v4().to_string()),
            model: activeModel.selectedModel(),
            settings: ModelSettings {
                thinking_level: None,
                context_window: None,
                max_output_tokens: Some(maxTokens),
            },
            system_prompt: prompt.systemPrompt,
            messages: vec![Message::User {
                content: vec![Content::Text {
                    text: prompt.prompt,
                }],
            }],
            tools: vec![],
        };

        if let Err(err) = activeModel.preflight(&request) {
            return Err(BatchOutcome::Issue(format!(
                "旁路模型预检失败：{}",
                conciseError(&err.to_string())
            )));
        }

        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return Err(BatchOutcome::Silent);
        }

        let reply = match activeModel
            .complete(&request, &|_| Ok(()), cancel.clone())
            .await
        {
            Ok(reply) => reply,
            Err(err) => {
                return Err(BatchOutcome::Issue(format!(
                    "旁路提取模型调用失败：{}",
                    conciseError(&err.to_string())
                )));
            }
        };

        let rawText = extractReplyText(reply.blocks);
        let stripped = match callPolicy(
            &policy,
            PolicyInput::StripThinkingChain { text: rawText },
            "旁路清理回复失败",
        )
        .await
        {
            Ok(PolicyOutput::StripThinkingChain(text)) => text,
            Ok(_) => return Err(BatchOutcome::Issue("旁路策略未返回正文".to_owned())),
            Err(outcome) => return Err(outcome),
        };

        if !hasValidExtractionJson(&stripped) {
            return Err(BatchOutcome::Issue(
                "旁路提取模型返回格式无效（非 JSON）".to_owned(),
            ));
        }

        let ops = match callPolicy(
            &policy,
            PolicyInput::ParseMemoryExtraction { text: stripped },
            "旁路解析操作失败",
        )
        .await
        {
            Ok(PolicyOutput::ParseMemoryExtraction(ops)) => ops,
            Ok(_) => return Err(BatchOutcome::Issue("旁路策略未返回操作列表".to_owned())),
            Err(outcome) => return Err(outcome),
        };
        drop(policy);

        let opsValue = match serde_json::to_value(&ops) {
            Ok(value) => value,
            Err(err) => {
                return Err(BatchOutcome::Issue(format!(
                    "旁路序列化操作失败：{}",
                    conciseError(&err.to_string())
                )));
            }
        };

        if !self.isEpochCurrent(&job.sessionKey, batchEpoch) {
            return Err(BatchOutcome::Silent);
        }

        // 锁外计算非密钥 add 条目的新颖度探测向量（失败时优雅降级为 None，不阻断本批）。
        let probeData =
            computeAddProbeVectors(&job.store, &job.context, embedder.as_deref(), &opsValue).await;

        Ok(ExtractedBatch {
            snapshot: input.snapshot,
            opsValue,
            probeData,
            embedder,
            endLeaf: input.endLeaf,
        })
    }

    /// 落盘（`spawn_blocking` 不可取消，故不计入提取超时）：记忆写入与游标推进在同一 `memory.db`
    /// 事务内提交，`Applied` 即游标已推进，不会出现记忆已写而游标未动、下批重复提取同一切片。
    /// 提交前在状态锁内核对会话 epoch，会话已失效时整批回滚并返回 `Skipped`，此时 epoch 不再当前，按静默结束。
    async fn applyExtracted(
        self: &Arc<Self>,
        job: &SidecarJob,
        batchEpoch: u64,
        batch: ExtractedBatch,
    ) -> BatchOutcome {
        let outcome = match tokio::task::spawn_blocking({
            let store = job.store.clone();
            let extractor = self.clone();
            let sessionKey = job.sessionKey.clone();
            let scopeKey = job.scopeKey.clone();
            move || {
                let addVectors = batch
                    .probeData
                    .as_ref()
                    .map(|(model, vecs)| (model.as_str(), vecs.as_slice()));
                let allow = || extractor.isEpochCurrent(&sessionKey, batchEpoch);
                let cursor = ExtractionCursor {
                    sessionKey: &sessionKey,
                    scopeKey: &scopeKey,
                    leafId: &batch.endLeaf,
                    allow: &allow,
                };
                store.applyExtractionWithVectors(
                    batch.snapshot,
                    &batch.opsValue,
                    batch.embedder,
                    addVectors,
                    Some(cursor),
                )
            }
        })
        .await
        {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(err)) if err.status == 503 => return BatchOutcome::Silent,
            Ok(Err(err)) => {
                return BatchOutcome::Issue(format!(
                    "旁路写入记忆失败：{}",
                    conciseError(&err.message)
                ));
            }
            Err(err) => {
                return BatchOutcome::Issue(format!(
                    "旁路写入记忆失败：{}",
                    conciseError(&err.to_string())
                ));
            }
        };

        match outcome {
            ExtractionOutcome::Applied(_) => BatchOutcome::Success,
            ExtractionOutcome::Skipped(reason) => {
                if self.isEpochCurrent(&job.sessionKey, batchEpoch) {
                    BatchOutcome::Issue(format!("旁路提取已跳过：{}", reason.label()))
                } else {
                    BatchOutcome::Silent
                }
            }
        }
    }
}

async fn readCursor(job: &SidecarJob) -> Result<Option<String>, BatchOutcome> {
    let store = job.store.clone();
    let sessionKey = job.sessionKey.clone();
    match tokio::task::spawn_blocking(move || store.getExtractionCursor(&sessionKey)).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) if err.status == 503 => Err(BatchOutcome::Silent),
        Ok(Err(err)) => Err(BatchOutcome::Issue(format!(
            "旁路读取游标失败：{}",
            conciseError(&err.message)
        ))),
        Err(err) => Err(BatchOutcome::Issue(format!(
            "旁路读取游标失败：{}",
            conciseError(&err.to_string())
        ))),
    }
}

async fn readBatchSlice(
    job: &SidecarJob,
    effectiveCursor: Option<String>,
) -> Result<Option<slice::SliceOutcome>, BatchOutcome> {
    let workspace = job.workspace.clone();
    let relDir = job.sessionRelDir.clone();
    let fileName = job.sessionFileName.clone();
    let leaseClient = job.leaseClient.clone();
    let targetLeaf = job.endLeaf.clone();
    match tokio::task::spawn_blocking(move || -> Result<Option<slice::SliceOutcome>, SliceReadError> {
        let wsStr = workspace
            .to_str()
            .ok_or_else(|| SliceReadError::Other("无效工作区路径".to_owned()))?;
        let dir = HistoryDirectory::open(wsStr, &relDir, &leaseClient)
            .map_err(SliceReadError::fromKernel)?;
        let view = dir.read(&fileName).map_err(SliceReadError::fromKernel)?;
        let branch = match targetLeaf.as_deref() {
            Some(leaf) => match view.work.branch(Some(leaf)) {
                Ok(rows) => rows,
                Err(_) => view
                    .work
                    .branch(view.work.lastLeaf())
                    .map_err(SliceReadError::fromKernel)?,
            },
            None => view
                .work
                .branch(view.work.lastLeaf())
                .map_err(SliceReadError::fromKernel)?,
        };
        Ok(slice::buildSidecarSlice(&branch, effectiveCursor.as_deref()))
    })
    .await
    {
        Ok(Ok(outcome)) => Ok(outcome),
        Ok(Err(SliceReadError::NotFound)) => Err(BatchOutcome::Silent),
        Ok(Err(SliceReadError::Other(msg))) => Err(BatchOutcome::Issue(format!(
            "旁路读取会话失败：{}",
            conciseError(&msg)
        ))),
        Err(err) => Err(BatchOutcome::Issue(format!(
            "旁路读取会话失败：{}",
            conciseError(&err.to_string())
        ))),
    }
}

async fn prepareSidecarSnapshot(
    job: &SidecarJob,
    query: String,
) -> Result<Option<MemoryExtraction>, BatchOutcome> {
    let store = job.store.clone();
    let context = job.context.clone();
    match tokio::task::spawn_blocking(
        move || -> Result<Option<MemoryExtraction>, Result<SkipReason, MemoryError>> {
            if let Some(ref target) = context.archiveTarget
                && target.requiresWorkspaceLease()
                && target.assertWriteLease().is_err()
            {
                return Err(Ok(SkipReason::LeaseLost));
            }
            store
                .prepareExtraction(&context, &query, ExtractionMode::Sidecar)
                .map_err(Err)
        },
    )
    .await
    {
        Ok(Ok(snapshot)) => Ok(snapshot),
        Ok(Err(Ok(reason))) => Err(BatchOutcome::Issue(format!(
            "旁路提取已跳过：{}",
            reason.label()
        ))),
        Ok(Err(Err(err))) if err.status == 503 => Err(BatchOutcome::Silent),
        Ok(Err(Err(err))) => Err(BatchOutcome::Issue(format!(
            "旁路准备候选失败：{}",
            conciseError(&err.message)
        ))),
        Err(err) => Err(BatchOutcome::Issue(format!(
            "旁路准备候选失败：{}",
            conciseError(&err.to_string())
        ))),
    }
}

async fn startPolicy() -> Result<Arc<BotPolicy>, BatchOutcome> {
    match tokio::task::spawn_blocking(BotPolicy::start).await {
        Ok(Ok(policy)) => Ok(Arc::new(policy)),
        Ok(Err(err)) => Err(BatchOutcome::Issue(format!(
            "旁路启动策略引擎失败：{}",
            conciseError(&err.to_string())
        ))),
        Err(err) => Err(BatchOutcome::Issue(format!(
            "旁路启动策略引擎失败：{}",
            conciseError(&err.to_string())
        ))),
    }
}

async fn callPolicy(
    policy: &Arc<BotPolicy>,
    input: PolicyInput,
    errPrefix: &str,
) -> Result<PolicyOutput, BatchOutcome> {
    let policy = policy.clone();
    match tokio::task::spawn_blocking(move || policy.callBot(input, Cancellation::new())).await {
        Ok(Ok(output)) => Ok(output),
        Ok(Err(err)) => Err(BatchOutcome::Issue(format!(
            "{errPrefix}：{}",
            conciseError(&err.to_string())
        ))),
        Err(err) => Err(BatchOutcome::Issue(format!(
            "{errPrefix}：{}",
            conciseError(&err.to_string())
        ))),
    }
}

fn extractReplyText(blocks: Vec<Block>) -> String {
    blocks
        .into_iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn hasValidExtractionJson(text: &str) -> bool {
    let Some(start) = text.find('{') else {
        return false;
    };
    let Some(end) = text.rfind('}') else {
        return false;
    };
    if end < start {
        return false;
    }
    serde_json::from_str::<Value>(&text[start..=end])
        .ok()
        .is_some_and(|val| val.is_object() && val.get("operations").is_some_and(Value::is_array))
}

async fn computeAddProbeVectors(
    store: &MemoryStore,
    context: &MemoryContext,
    embedder: Option<&dyn MemoryEmbedder>,
    opsValue: &Value,
) -> Option<(String, Vec<Option<Vec<f32>>>)> {
    let emb = embedder?;
    let embModel = store.embeddingModel().ok()??;
    let arr = opsValue.as_array()?;
    let limit = arr.len().min(5);

    let mut probeIndices: Vec<usize> = Vec::new();
    let mut probeTexts: Vec<String> = Vec::new();
    for (idx, op) in arr.iter().take(limit).enumerate() {
        if op["op"].as_str() != Some("add") {
            continue;
        }
        let scope = op["scope"]
            .as_str()
            .filter(|s| jsLength(s) <= 20)
            .map(jsTrim)
            .filter(|s| !s.is_empty());
        if !context.write.iter().any(|(s, _)| Some(s.name()) == scope) {
            continue;
        }
        let Some(rawContent) = op["content"].as_str() else {
            continue;
        };
        if jsLength(rawContent) > 500 {
            continue;
        }
        let trimmed = jsTrim(rawContent);
        if trimmed.is_empty() {
            continue;
        }
        // 严禁把疑似密钥送往向量接口（content 与 why 均须检查）。
        if secret::isSecretLike(rawContent)
            || op["why"].as_str().is_some_and(secret::isSecretLike)
        {
            continue;
        }
        probeIndices.push(idx);
        probeTexts.push(trimmed.to_owned());
    }

    if probeTexts.is_empty() {
        return None;
    }

    let vectors = vector::embed(
        emb,
        &embModel,
        &probeTexts,
        Duration::from_secs(probeEmbedTimeoutSecs),
    )
    .await
    .ok()?;
    if vectors.len() != probeIndices.len() {
        return None;
    }

    let mut aligned: Vec<Option<Vec<f32>>> = vec![None; limit];
    for (slotIdx, vec) in probeIndices.into_iter().zip(vectors) {
        aligned[slotIdx] = Some(vec);
    }
    Some((embModel, aligned))
}

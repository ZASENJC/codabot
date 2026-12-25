use super::{
    HistoryView, LiveSystem, RequestBoundary, RequestHost,
    estimate::{RequestLimits, assistantUsage, historyTokens, messageTokens, timestamp},
};
use anyhow::{Result, ensure};
use coda_kernel::{
    KernelError,
    embedded::{BoxFuture, CancellationToken},
    transport::{minimumModelOutput, toolOutputReserve},
};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};

// 与宿主 codaExtension 的 compactionSystemPrompt 和 checkpointFormat 相同。
const summaryInstructions: &str = "You are the context compaction engine of Coda. Read the conversation between the user and Coda and output only the structured checkpoint the instructions describe. Do not continue the conversation and do not answer questions in it.\n\nOutput EXACTLY the Markdown structure below, keeping every section in order. Use terse bullets, not prose paragraphs. Write \"(none)\" for an empty section; never drop a section. Keep names, quotes and creative content in the language the user used.\n\n## Primary Request and Intent\n## Constraints and Preferences\n## Progress\n### Done\n### In Progress\n### Blocked\n## Key Decisions\n## Files and Artifacts\n## Next Steps\n## Critical Context\n\nPreserve exact file paths, node and canvas names, model IDs, function names and error messages.";

pub(super) fn instructions() -> String {
    summaryInstructions.to_owned()
}

#[derive(Clone, Copy)]
pub struct CompactionPolicy {
    pub threshold: u64,
    pub keepRecentTokens: u64,
}

pub fn compactionPolicy(window: u64) -> CompactionPolicy {
    let threshold = window / 4 * 3 + window % 4 * 3 / 4;
    CompactionPolicy {
        threshold,
        keepRecentTokens: 20_000.min(threshold / 4),
    }
}

pub fn exceedsCompactionThreshold(tokens: u64, window: u64) -> bool {
    let size = usize::try_from(window).unwrap_or(usize::MAX);
    tokens > window - toolOutputReserve(size, size, 0).unwrap_or_default() as u64
}

pub fn shouldCompactEarly(branch: &[Value], threshold: u64) -> bool {
    if threshold == 0 {
        return false;
    }
    let mut recent = [None, None];
    let mut tokens = 0u64;
    // 实测用量之后又收起或替换的行，按当时占用扣回，不再为已移出上下文的内容压缩。
    let hasEdits = branch.iter().any(|r| r["type"] == "context_edit");
    let mut sizes = HashMap::new();
    let mut unmeasured = Vec::new();
    for row in branch {
        if hasEdits
            && row["type"] == "message"
            && let Some(id) = row["id"].as_str()
        {
            sizes.insert(id, (messageTokens(&row["message"]), false));
            unmeasured.push(id);
        }
        if row["type"] == "context_edit"
            && let Some((size, measured)) =
                row["targetId"].as_str().and_then(|id| sizes.get_mut(id))
        {
            let next = messageTokens(&row["replacement"]);
            if *measured {
                tokens = tokens.saturating_sub(size.saturating_sub(next));
            }
            *size = next;
            continue;
        }
        if row["type"] == "compaction" {
            recent = [
                recent[1],
                Some((row["tokensBefore"].as_u64().unwrap_or(0), None)),
            ];
            tokens = 0;
            // 摘要已取代此前的行，之后再编辑它们不影响用量。
            sizes.clear();
            unmeasured.clear();
        } else if let Some(used) = assistantUsage(row) {
            tokens = used;
            for id in unmeasured.drain(..) {
                if let Some((_, measured)) = sizes.get_mut(id) {
                    *measured = true;
                }
            }
            if let Some((_, after)) = &mut recent[1] {
                after.get_or_insert(used);
            }
        }
    }
    tokens > threshold && !recent.into_iter().all(|record| matches!(record, Some((before, Some(after))) if after as f64 > before as f64 * 0.9))
}

pub fn needsPromptCompaction(view: HistoryView<'_>, live: LiveSystem<'_>, window: u64) -> bool {
    let window = usize::try_from(window).unwrap_or(usize::MAX);
    needsCompaction(
        view,
        live,
        RequestLimits {
            window,
            maxOutput: window,
            minimum: 0,
        },
    )
}

fn needsCompaction(view: HistoryView<'_>, live: LiveSystem<'_>, limits: RequestLimits) -> bool {
    let Some(last) = view
        .messages
        .iter()
        .rev()
        .find(|r| r.message["role"] == "assistant")
    else {
        return false;
    };
    let boundary = view.branch.iter().rev().find(|r| r["type"] == "compaction");
    boundary.is_none_or(|row| {
        timestamp(row)
            .zip(last.message["timestamp"].as_i64())
            .is_some_and(|(t, last)| last > t)
    }) && historyTokens(view, Some(live), Some(limits), 0).needsCompaction
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompactReason {
    Manual,
    Threshold,
    Overflow,
}

/// 主动 75% 的请求在旧宿主里调用 session.compact()，事件原因沿用 Manual。
pub enum CompactEvent<'a> {
    Start(CompactReason),
    Saved(CompactReason, &'a str),
    Failed(CompactReason, &'a anyhow::Error),
    Cancelled(CompactReason),
}

pub(super) fn running(cancel: &CancellationToken) -> Result<()> {
    ensure!(!cancel.is_cancelled(), KernelError("ABORTED"));
    Ok(())
}

/// 仅在会话最终快照、CAS 与释放均已确认后返回。外层 Err 保留确认失败，即使同时收到取消。
pub enum KernelOutcome<T> {
    Settled(Result<T>),
}

/// A/B/G 装配已有的内核、会话锁与公开流。两个操作均等待最终快照，摘要返回 CAS 提交的条目 ID。
/// 传入的 boundary 是本次内核操作唯一使用的 transport；工具和插话由原内核处理。
pub trait PromptHost: RequestHost {
    fn run<'a>(
        &'a self,
        boundary: Arc<RequestBoundary>,
        text: &'a str,
    ) -> BoxFuture<'a, Result<KernelOutcome<()>>>;
    fn compact<'a>(
        &'a self,
        boundary: Arc<RequestBoundary>,
        instructions: &'static str,
        tokensBefore: u64,
    ) -> BoxFuture<'a, Result<KernelOutcome<String>>>;
}

pub struct PromptContext<H: PromptHost> {
    host: Arc<H>,
    model: Arc<crate::model::BoundModel>,
    cancel: CancellationToken,
    enabled: bool,
    limits: RequestLimits,
}

impl<H: PromptHost + 'static> PromptContext<H> {
    /// 每个用户轮次只接收一次 open 得到的授权，摘要与溢出重试沿用同一对象。
    pub fn new(
        host: Arc<H>,
        model: Arc<crate::model::BoundModel>,
        cancel: CancellationToken,
        enabled: bool,
    ) -> Self {
        let limits = RequestLimits {
            window: model.description().contextWindow,
            maxOutput: model.description().maxOutputTokens,
            minimum: minimumModelOutput(
                model.description().protocol,
                &model.description().modelId,
                None,
            ),
        };
        Self {
            host,
            model,
            cancel,
            enabled,
            limits,
        }
    }

    /// 会话可调低窗口；生成的 RunOptions 使用相同的有效值。
    pub fn withContextWindow(mut self, window: std::num::NonZeroUsize) -> Self {
        self.limits.window = self.model.description().contextWindow.min(window.get());
        self
    }

    pub(crate) fn withOutput(
        mut self,
        output: std::num::NonZeroUsize,
        level: Option<&str>,
    ) -> Self {
        self.limits.maxOutput = self.model.description().maxOutputTokens.min(output.get());
        self.limits.minimum = minimumModelOutput(
            self.model.description().protocol,
            &self.model.description().modelId,
            level,
        );
        self
    }

    fn boundary(&self) -> Arc<RequestBoundary> {
        Arc::new(RequestBoundary::new(
            self.host.clone(),
            self.model.clone(),
            self.cancel.clone(),
            self.enabled,
            self.limits,
        ))
    }

    async fn compactPhase(&self, reason: CompactReason) -> Result<()> {
        running(&self.cancel)?;
        ensure!(self.enabled, KernelError("COMPACTION_DISABLED"));
        self.host.compactEvent(CompactEvent::Start(reason));
        let result = async {
            self.model.revalidate(&self.cancel).await?;
            let snapshot = self.host.refresh(&self.cancel).await?;
            super::projection::checkUserImageHistory(&snapshot.history.branch)?;
            let tokens = historyTokens(
                snapshot.history.view(),
                Some(snapshot.live()),
                Some(self.limits),
                0,
            )
            .tokens;
            let op = self.boundary();
            op.seedCompaction(&snapshot.history.branch);
            let KernelOutcome::Settled(result) = self
                .host
                .compact(op.clone(), summaryInstructions, tokens)
                .await?;
            running(&self.cancel)?;
            // 回调捕获的授权、投影或取消错误必须原样结束，不作阈值软失败。
            if let Some(error) = op.takeFailure() {
                return Err(error);
            }
            let result = op.takeSummaryFailure().map_or(result, Err);
            let id = match result {
                Ok(id) => id,
                Err(error) if reason == CompactReason::Threshold && summaryModelFailure(&error) => {
                    self.host.compactEvent(CompactEvent::Failed(reason, &error));
                    return Ok(());
                }
                Err(error) if reason == CompactReason::Overflow => {
                    return Err(error.context(
                        "上下文超限后未能完成压缩，请减少本次输入、新建对话或选择更大窗口的模型。",
                    ));
                }
                Err(error) => return Err(error),
            };
            let after = self.host.refresh(&self.cancel).await?;
            let row = after
                .history
                .branch
                .iter()
                .find(|r| r["id"] == id && r["type"] == "compaction");
            let summary = row
                .and_then(|r| r["summary"].as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or(KernelError("MISSING_COMPACTION_ENTRY"))?;
            running(&self.cancel)?;
            self.host.compactEvent(CompactEvent::Saved(reason, summary));
            Ok(())
        }
        .await;
        if let Err(err) = &result {
            self.host.compactEvent(
                if reason != CompactReason::Manual
                    && matches!(
                        err.downcast_ref::<KernelError>(),
                        Some(KernelError("ABORTED" | "CANCELLED"))
                    )
                {
                    CompactEvent::Cancelled(reason)
                } else {
                    CompactEvent::Failed(reason, err)
                },
            );
        }
        result
    }

    pub async fn manualCompact(&self) -> Result<()> {
        self.compactPhase(CompactReason::Manual).await
    }

    pub async fn prompt(&self, text: &str, hasImages: bool) -> Result<()> {
        running(&self.cancel)?;
        if self.enabled {
            let state = self.host.refresh(&self.cancel).await?;
            let window = self.limits.window as u64;
            let session = state
                .history
                .branch
                .first()
                .and_then(|r| r["id"].as_str())
                .unwrap_or_default()
                .to_owned();
            let resting = summaryResting(&session);
            let early = !resting
                && shouldCompactEarly(&state.history.branch, compactionPolicy(window).threshold);
            let state = if early {
                match self.manualCompact().await {
                    Ok(()) => {}
                    // 提前压缩只是预防。摘要没做成时照常发送，真正超限再由溢出重试处理。
                    Err(error) if summaryModelFailure(&error) => {
                        running(&self.cancel)?;
                        restSummary(session);
                    }
                    Err(error) => return Err(error),
                }
                self.host.refresh(&self.cancel).await?
            } else {
                state
            };
            if !early && !resting && needsCompaction(state.history.view(), state.live(), self.limits) {
                self.compactPhase(CompactReason::Threshold).await?;
            }
        }
        ensure!(
            !hasImages || self.model.description().vision,
            KernelError("MODEL_VISION_UNSUPPORTED")
        );
        let first = self.boundary();
        let result = self.runOnce(&first, text).await;
        if self.enabled
            && first.initialOverflow()
            && result
                .as_ref()
                .err()
                .and_then(|e| e.downcast_ref::<KernelError>())
                == Some(&KernelError("MODEL_CONTEXT_LIMIT"))
        {
            self.compactPhase(CompactReason::Overflow).await?;
            return self.runOnce(&self.boundary(), text).await;
        }
        result
    }

    async fn runOnce(&self, op: &Arc<RequestBoundary>, text: &str) -> Result<()> {
        self.model.revalidate(&self.cancel).await?;
        running(&self.cancel)?;
        let state = self.host.refresh(&self.cancel).await?;
        super::projection::checkUserImageHistory(&state.history.branch)?;
        running(&self.cancel)?;
        let KernelOutcome::Settled(result) = self.host.run(op.clone(), text).await?;
        running(&self.cancel)?;
        if let Some(e) = op.takeFailure() {
            return Err(e);
        }
        result
    }
}

/// 摘要失败后的一段时间内不再提前压缩，避免每条消息都从头付费重试。真正超限时仍会压缩。
const summaryRest: std::time::Duration = std::time::Duration::from_secs(600);
static failedSummaries: std::sync::Mutex<Vec<(String, std::time::Instant)>> =
    std::sync::Mutex::new(Vec::new());

fn summaryResting(session: &str) -> bool {
    let mut failed = failedSummaries.lock().unwrap_or_else(|e| e.into_inner());
    failed.retain(|(_, at)| at.elapsed() < summaryRest);
    failed.iter().any(|(id, _)| id == session)
}

fn restSummary(session: String) {
    let mut failed = failedSummaries.lock().unwrap_or_else(|e| e.into_inner());
    failed.push((session, std::time::Instant::now()));
}

fn summaryModelFailure(error: &anyhow::Error) -> bool {
    error.is::<super::request::SummaryFailure>()
        || error.downcast_ref::<KernelError>().is_some_and(|e| {
            (e.0.starts_with("MODEL_") && e.0 != "MODEL_GRANT_CHANGED")
                || matches!(
                    e.0,
                    "EMBEDDED_ENGINE" | "EMPTY_SESSION" | "INCOMPLETE_TOOL_TURN"
                )
        })
}

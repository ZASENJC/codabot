//! 持久化会话目标（Session Goal）状态、续跑决策与 `updateGoal` 宿主工具。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod runner;
pub mod state;

pub use runner::*;
pub use state::*;

use crate::{
    approval::ApprovedCall,
    driver::{ApprovedExecutor, DriverHistory, UpdateSink, toolResult},
};
use anyhow::{Result, bail};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};
use tokio::sync::{Mutex as AsyncMutex, mpsc};

pub fn updateGoalDescriptor() -> Value {
    json!({
        "name": updateGoalToolName,
        "label": "更新会话目标",
        "description": "Report the terminal outcome of the current session goal. Call with action=\"complete\" when every completion criterion is verified, or action=\"blocked\" if a persistent blocker prevents further progress.",
        "executionMode": "sequential",
        "parameters": {
            "type": "object",
            "properties": {
                "goalId": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 64
                },
                "action": {
                    "type": "string",
                    "enum": ["complete", "blocked"]
                },
                "summary": {
                    "type": "string",
                    "minLength": 4,
                    "maxLength": 2000,
                    "description": "complete: concrete deliverables and how they were verified. blocked: the persistent condition that prevents progress and what the owner needs to do."
                }
            },
            "required": ["goalId", "action", "summary"],
            "additionalProperties": false
        }
    })
}

pub struct ActiveGoalRound {
    state: Arc<Mutex<GoalRecord>>,
    tx: mpsc::Sender<Value>,
    history: OnceLock<DriverHistory>,
    isRoundZero: bool,
    startBranchLen: OnceLock<usize>,
    writeLock: AsyncMutex<()>,
}

impl ActiveGoalRound {
    pub fn new(state: Arc<Mutex<GoalRecord>>, tx: mpsc::Sender<Value>) -> Arc<Self> {
        let isRoundZero = state.lock().segmentRounds == 0;
        Arc::new(Self {
            state,
            tx,
            history: OnceLock::new(),
            isRoundZero,
            startBranchLen: OnceLock::new(),
            writeLock: AsyncMutex::new(()),
        })
    }

    pub fn newWithRound(
        state: Arc<Mutex<GoalRecord>>,
        tx: mpsc::Sender<Value>,
        isRoundZero: bool,
        startBranchLen: usize,
    ) -> Arc<Self> {
        let branchSlot = OnceLock::new();
        let _ = branchSlot.set(startBranchLen);
        Arc::new(Self {
            state,
            tx,
            history: OnceLock::new(),
            isRoundZero,
            startBranchLen: branchSlot,
            writeLock: AsyncMutex::new(()),
        })
    }

    pub fn attachHistory(&self, history: DriverHistory) {
        if self.startBranchLen.get().is_none()
            && let Ok((view, leaf)) = history.view()
            && let Ok(branch) = view.branch(leaf.as_deref())
        {
            let _ = self.startBranchLen.set(branch.len());
        }
        let _ = self.history.set(history);
    }

    pub fn snapshot(&self) -> GoalRecord {
        self.state.lock().clone()
    }

    pub fn isRoundZero(&self) -> bool {
        self.isRoundZero
    }

    pub fn startBranchLen(&self) -> Option<usize> {
        self.startBranchLen.get().copied()
    }
}

pub struct UpdateGoalExecutor {
    round: Arc<ActiveGoalRound>,
}

impl UpdateGoalExecutor {
    pub fn new(round: Arc<ActiveGoalRound>) -> Self {
        Self { round }
    }

    async fn executeInner(&self, params: &Value, cancel: &CancellationToken) -> Result<Value> {
        let Some(obj) = params.as_object() else {
            bail!("参数必须是对象");
        };
        for (key, value) in obj {
            if !matches!(key.as_str(), "goalId" | "action" | "summary") {
                bail!("不支持的参数：{key}");
            }
            if value.is_null() {
                bail!("参数 {key} 不能为 null");
            }
        }
        let Some(rawGoalId) = obj.get("goalId").and_then(Value::as_str) else {
            bail!("缺少有效的 goalId 参数");
        };
        let goalId = state::trimText(rawGoalId);
        if goalId.is_empty()
            || state::utf16Len(rawGoalId) > state::maxGoalIdChars
            || state::utf16Len(goalId) > state::maxGoalIdChars
        {
            bail!("goalId 必须非空且不超过 {} 个字符", state::maxGoalIdChars);
        }
        let Some(action) = obj.get("action").and_then(Value::as_str) else {
            bail!("action 必须是 \"complete\" 或 \"blocked\"");
        };
        let (targetStatus, eventKind) = match action {
            "complete" => (GoalStatus::Completed, GoalEventKind::Completed),
            "blocked" => (GoalStatus::Blocked, GoalEventKind::Blocked),
            _ => bail!("action 必须是 \"complete\" 或 \"blocked\""),
        };
        let Some(rawSummary) = obj.get("summary").and_then(Value::as_str) else {
            bail!("缺少有效的 summary 参数");
        };
        let summary = state::trimText(rawSummary);
        let summaryLen = state::utf16Len(summary);
        if !(minSummaryChars..=maxSummaryChars).contains(&summaryLen) {
            bail!(
                "summary 去空白后长度须在 {minSummaryChars} 到 {maxSummaryChars} 个字符之间"
            );
        }

        let Some(history) = self.round.history.get().cloned() else {
            bail!("当前会话历史尚未就绪，无法更新目标");
        };

        let _guard = self.round.writeLock.lock().await;
        if cancel.is_cancelled() {
            bail!("工具调用已取消");
        }

        let mut base = self.round.state.lock().clone();
        if base.status.isTerminal() {
            bail!("当前会话目标已终结，不能重复更新");
        }
        if base.goalId != goalId {
            bail!("goalId 与当前活动会话目标不匹配");
        }

        if !self.round.isRoundZero
            && let Some(startIndex) = self.round.startBranchLen.get().copied()
        {
            let hView = history.clone();
            let addedRequests = tokio::task::spawn_blocking(move || -> u32 {
                let Ok((view, leaf)) = hView.view() else {
                    return 0;
                };
                let Ok(branch) = view.branch(leaf.as_deref()) else {
                    return 0;
                };
                branch
                    .get(startIndex..)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|row| {
                        row["type"].as_str() == Some("message")
                            && row["message"]["role"].as_str() == Some("assistant")
                    })
                    .count()
                    .try_into()
                    .unwrap_or(u32::MAX)
            })
            .await
            .unwrap_or(0);
            base.segmentRequests = base.segmentRequests.saturating_add(addedRequests);
        }

        let next = base
            .finish(targetStatus, summary.to_owned(), nowIso())
            .map_err(|err| anyhow::anyhow!(err.to_string()))?;
        let row = encodeGoalRow(eventKind, GoalActor::Model, &next);

        let hAppend = history.clone();
        tokio::task::spawn_blocking(move || hAppend.append(row))
            .await
            .map_err(|err| anyhow::anyhow!("写入目标状态失败：{err}"))??;

        *self.round.state.lock() = next.clone();

        let snapshot = projectGoal(&next, false);
        let _ = self
            .round
            .tx
            .send(goalEventFrame(eventKind, &snapshot))
            .await;

        let details = json!({
            "goalId": next.goalId,
            "revision": next.revision,
            "status": next.status,
            "summary": next.summary,
        });
        Ok(json!({
            "content": [{ "type": "text", "text": details.to_string() }],
            "details": details,
        }))
    }
}

#[async_trait]
impl ApprovedExecutor for UpdateGoalExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        if cancel.is_cancelled() {
            bail!("工具调用已取消");
        }
        let outcome = match self.executeInner(approved.params(), &cancel).await {
            Ok(value) => value,
            Err(err) => {
                if cancel.is_cancelled() || approved.checkActive().is_err() {
                    return Err(err);
                }
                json!({
                    "content": [{ "type": "text", "text": err.to_string() }],
                    "isError": true,
                })
            }
        };
        Ok(approved.finish(toolResult(outcome)?, false))
    }
}

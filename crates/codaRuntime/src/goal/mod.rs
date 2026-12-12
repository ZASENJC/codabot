//! 持久化会话目标（Session Goal）状态、续跑决策与 `updateGoal` 宿主工具。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod runner;
pub use crate::goalState as state;

pub use runner::*;
pub use state::*;

use crate::{
    approval::ApprovedCall,
    driver::{ApprovedExecutor, DriverHistory, UpdateSink, toolResult},
    turnError::TurnError,
};
use anyhow::{Result, bail};
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    num::NonZeroU16,
    sync::{Arc, OnceLock},
};
use tokio::sync::Mutex as AsyncMutex;

pub(crate) fn goalRunningError(message: &str) -> TurnError {
    TurnError {
        status: StatusCode::CONFLICT,
        message: message.into(),
        code: Some("GOAL_RUNNING".into()),
    }
}

pub(crate) fn goalConflictError(message: &str) -> TurnError {
    TurnError {
        status: StatusCode::CONFLICT,
        message: message.into(),
        code: Some("GOAL_CONFLICT".into()),
    }
}

pub(crate) fn goalErrorToTurn(err: GoalError) -> TurnError {
    match err {
        GoalError::BadInput(msg) => TurnError::bad(&msg),
        GoalError::AlreadyExists => TurnError {
            status: StatusCode::CONFLICT,
            message: "当前会话已有未终结的目标".into(),
            code: Some("GOAL_ALREADY_EXISTS".into()),
        },
        GoalError::Conflict(msg) => goalConflictError(&msg),
        GoalError::NotFound => goalConflictError(&err.to_string()),
    }
}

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
    segmentLimit: u32,
    history: OnceLock<DriverHistory>,
    writeLock: AsyncMutex<()>,
}

impl ActiveGoalRound {
    pub fn new(state: Arc<Mutex<GoalRecord>>, maxRequests: NonZeroU16) -> Arc<Self> {
        let segmentLimit = {
            let goal = state.lock();
            goal.segmentRequests
                .saturating_add(u32::from(maxRequests.get()))
                .min(goal.maxGoalRequests)
        };
        Arc::new(Self {
            state,
            segmentLimit,
            history: OnceLock::new(),
            writeLock: AsyncMutex::new(()),
        })
    }

    pub(crate) fn remaining(&self) -> Result<NonZeroU16> {
        let remaining = self
            .segmentLimit
            .saturating_sub(self.state.lock().segmentRequests);
        NonZeroU16::new(remaining.try_into()?)
            .ok_or_else(|| coda_kernel::KernelError("REQUEST_LIMIT").into())
    }

    pub(crate) async fn reserveGeneration(&self) -> Result<()> {
        let _guard = self.writeLock.lock().await;
        self.remaining()?;
        let mut next = {
            let mut goal = self.state.lock();
            if !goal.status.isTerminal() {
                goal.segmentRequests += 1;
                return Ok(());
            }
            goal.clone()
        };
        // updateGoal 已落盘，收尾仍可能生成。先把同一终态的最新用量写入本轮日志。
        next.segmentRequests += 1;
        next.revision = next.revision.saturating_add(1);
        next.updatedAt = nowIso();
        self.persist(&next, GoalActor::Host).await
    }

    async fn persist(&self, next: &GoalRecord, actor: GoalActor) -> Result<()> {
        let Some(history) = self.history.get().cloned() else {
            bail!("当前会话历史尚未就绪，无法更新目标");
        };
        let Some(event) = next.status.terminalEvent() else {
            bail!("目标尚未终结");
        };
        let row = encodeGoalRow(event, actor, next);
        tokio::task::spawn_blocking(move || history.append(row))
            .await
            .map_err(|err| anyhow::anyhow!("写入目标状态失败：{err}"))??;
        *self.state.lock() = next.clone();
        Ok(())
    }

    pub fn attachHistory(&self, history: DriverHistory) {
        let _ = self.history.set(history);
    }

    pub fn snapshot(&self) -> GoalRecord {
        self.state.lock().clone()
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
        let targetStatus = match action {
            "complete" => GoalStatus::Completed,
            "blocked" => GoalStatus::Blocked,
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

        let _guard = self.round.writeLock.lock().await;
        if cancel.is_cancelled() {
            bail!("工具调用已取消");
        }

        let base = self.round.state.lock().clone();
        if base.status.isTerminal() {
            bail!("当前会话目标已终结，不能重复更新");
        }
        if base.goalId != goalId {
            bail!("goalId 与当前活动会话目标不匹配");
        }

        let next = base
            .finish(targetStatus, summary.to_owned(), nowIso())
            .map_err(|err| anyhow::anyhow!(err.to_string()))?;
        self.round.persist(&next, GoalActor::Model).await?;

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
    fn effect(&self, _: &str) -> crate::driver::ToolEffect {
        crate::driver::ToolEffect::Session
    }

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

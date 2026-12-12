//! 会话目标的持久化格式、分支还原和状态转换，供历史、事件和目标执行器共用。
#![allow(non_snake_case, non_upper_case_globals)]
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use uuid::Uuid;

pub const goalSchemaVersion: u32 = 1;
pub const defaultMaxGoalRounds: u32 = 8;
pub const minMaxGoalRounds: u32 = 1;
pub const maxMaxGoalRounds: u32 = 30;
pub const defaultMaxGoalRequests: u32 = 128;
pub const maxRequestsPerRound: u16 = 64;
pub const noProgressRoundLimit: u32 = 3;
pub const minObjectiveChars: usize = 4;
pub const maxObjectiveChars: usize = 2000;
pub const minSummaryChars: usize = 4;
pub const maxSummaryChars: usize = 2000;
pub const goalCustomType: &str = "codaSessionGoal";
pub const goalRoundCustomType: &str = "codaGoalRound";
pub const updateGoalToolName: &str = "updateGoal";

pub(crate) const maxGoalIdChars: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalStatus {
    Active,
    Paused,
    Completed,
    Blocked,
    Cancelled,
}

impl GoalStatus {
    pub fn isTerminal(self) -> bool {
        self.terminalEvent().is_some()
    }

    pub(crate) fn terminalEvent(self) -> Option<GoalEventKind> {
        match self {
            Self::Completed => Some(GoalEventKind::Completed),
            Self::Blocked => Some(GoalEventKind::Blocked),
            Self::Cancelled => Some(GoalEventKind::Cancelled),
            Self::Active | Self::Paused => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalEventKind {
    Created,
    Resumed,
    RoundStarted,
    Paused,
    Completed,
    Blocked,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalActor {
    Owner,
    Model,
    Host,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason {
    MaxRoundsReached,
    RequestBudgetReached,
    NoProgress,
    TurnError,
    OwnerDenied,
    UserStopped,
    PageDetached,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalRecord {
    pub goalId: String,
    pub revision: u64,
    pub status: GoalStatus,
    pub objective: String,
    pub maxGoalRounds: u32,
    pub maxGoalRequests: u32,
    pub segmentRounds: u32,
    pub segmentRequests: u32,
    pub totalRounds: u32,
    pub createdAt: String,
    pub updatedAt: String,
    pub pauseReason: Option<PauseReason>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGoalSnapshot {
    pub goalId: String,
    pub revision: u64,
    pub status: GoalStatus,
    pub objective: String,
    pub maxGoalRounds: u32,
    pub maxGoalRequests: u32,
    pub segmentRounds: u32,
    pub segmentRequests: u32,
    pub totalRounds: u32,
    pub createdAt: String,
    pub updatedAt: String,
    pub pauseReason: Option<PauseReason>,
    pub summary: Option<String>,
    pub running: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalRowData {
    pub schemaVersion: u32,
    pub event: GoalEventKind,
    pub actor: GoalActor,
    pub goal: GoalRecord,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalRoundMeta {
    pub goalId: String,
    pub roundIndex: u32,
    pub maxGoalRounds: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalRoundRowData {
    pub messageId: String,
    pub goalId: String,
    pub roundIndex: u32,
    pub maxGoalRounds: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum GoalTurnInput {
    Start {
        #[serde(default, rename = "maxGoalRounds")]
        maxGoalRounds: Option<u32>,
    },
    Resume {
        #[serde(rename = "goalId")]
        goalId: String,
        revision: u64,
        #[serde(default, rename = "maxGoalRounds")]
        maxGoalRounds: Option<u32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GoalError {
    BadInput(String),
    AlreadyExists,
    Conflict(String),
    NotFound,
}

impl fmt::Display for GoalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadInput(msg) => f.write_str(msg),
            Self::AlreadyExists => f.write_str("当前会话已有进行中或未终结的目标"),
            Self::Conflict(msg) => f.write_str(msg),
            Self::NotFound => f.write_str("当前会话没有目标"),
        }
    }
}

impl std::error::Error for GoalError {}

pub(crate) fn trimText(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{0085}'))
}

pub(crate) fn utf16Len(value: &str) -> usize {
    value.encode_utf16().count()
}

fn validateMaxGoalRounds(value: Option<u32>) -> Result<u32, GoalError> {
    let rounds = value.unwrap_or(defaultMaxGoalRounds);
    if !(minMaxGoalRounds..=maxMaxGoalRounds).contains(&rounds) {
        return Err(GoalError::BadInput(format!(
            "续跑轮数上限必须为 {minMaxGoalRounds} 到 {maxMaxGoalRounds} 之间的整数"
        )));
    }
    Ok(rounds)
}

fn parseOptionalMaxGoalRounds(obj: &serde_json::Map<String, Value>) -> Result<Option<u32>, String> {
    let Some(raw) = obj.get("maxGoalRounds") else {
        return Ok(None);
    };
    let Some(num) = raw.as_u64() else {
        return Err(format!(
            "maxGoalRounds 必须是 {minMaxGoalRounds} 到 {maxMaxGoalRounds} 之间的正整数"
        ));
    };
    let rounds = u32::try_from(num).map_err(|_| {
        format!("maxGoalRounds 必须是 {minMaxGoalRounds} 到 {maxMaxGoalRounds} 之间的正整数")
    })?;
    if !(minMaxGoalRounds..=maxMaxGoalRounds).contains(&rounds) {
        return Err(format!(
            "maxGoalRounds 必须是 {minMaxGoalRounds} 到 {maxMaxGoalRounds} 之间的正整数"
        ));
    }
    Ok(Some(rounds))
}

pub fn nowIso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn parseGoalTurnInput(value: &Value) -> Result<GoalTurnInput, String> {
    let Some(obj) = value.as_object() else {
        return Err("goal 必须是对象".into());
    };
    for (key, item) in obj {
        if item.is_null() {
            return Err(format!("goal.{key} 不能为 null"));
        }
    }
    let Some(action) = obj.get("action").and_then(Value::as_str) else {
        return Err("goal.action 必须是 \"start\" 或 \"resume\"".into());
    };
    match action {
        "start" => {
            for key in obj.keys() {
                if !matches!(key.as_str(), "action" | "maxGoalRounds") {
                    return Err(format!("goal 包含不支持的字段：{key}"));
                }
            }
            let maxGoalRounds = parseOptionalMaxGoalRounds(obj)?;
            Ok(GoalTurnInput::Start { maxGoalRounds })
        }
        "resume" => {
            for key in obj.keys() {
                if !matches!(
                    key.as_str(),
                    "action" | "goalId" | "revision" | "maxGoalRounds"
                ) {
                    return Err(format!("goal 包含不支持的字段：{key}"));
                }
            }
            let Some(rawGoalId) = obj.get("goalId").and_then(Value::as_str) else {
                return Err("goal.goalId 必须是非空字符串".into());
            };
            let trimmedGoalId = trimText(rawGoalId);
            if trimmedGoalId.is_empty()
                || utf16Len(rawGoalId) > maxGoalIdChars
                || utf16Len(trimmedGoalId) > maxGoalIdChars
            {
                return Err(format!("goal.goalId 必须非空且不超过 {maxGoalIdChars} 个字符"));
            }
            let Some(revision) = obj.get("revision").and_then(Value::as_u64) else {
                return Err("goal.revision 必须是大于等于 1 的整数".into());
            };
            if revision < 1 {
                return Err("goal.revision 必须是大于等于 1 的整数".into());
            }
            let maxGoalRounds = parseOptionalMaxGoalRounds(obj)?;
            Ok(GoalTurnInput::Resume {
                goalId: trimmedGoalId.to_owned(),
                revision,
                maxGoalRounds,
            })
        }
        _ => Err("goal.action 必须是 \"start\" 或 \"resume\"".into()),
    }
}

pub fn validateGoalStartInput(
    objective: &str,
    maxGoalRounds: Option<u32>,
) -> Result<(String, u32), GoalError> {
    let trimmed = trimText(objective);
    let len = utf16Len(trimmed);
    if !(minObjectiveChars..=maxObjectiveChars).contains(&len) {
        return Err(GoalError::BadInput(format!(
            "目标描述去空白后长度须在 {minObjectiveChars} 到 {maxObjectiveChars} 个字符之间"
        )));
    }
    let rounds = validateMaxGoalRounds(maxGoalRounds)?;
    Ok((trimmed.to_owned(), rounds))
}

impl GoalRecord {
    pub fn start(
        objective: &str,
        maxGoalRounds: Option<u32>,
        now: String,
    ) -> Result<Self, GoalError> {
        let (trimmed, maxGoalRounds) = validateGoalStartInput(objective, maxGoalRounds)?;
        Ok(Self {
            goalId: Uuid::new_v4().to_string(),
            revision: 1,
            status: GoalStatus::Active,
            objective: trimmed,
            maxGoalRounds,
            maxGoalRequests: defaultMaxGoalRequests,
            segmentRounds: 0,
            segmentRequests: 0,
            totalRounds: 0,
            createdAt: now.clone(),
            updatedAt: now,
            pauseReason: None,
            summary: None,
        })
    }

    pub fn resume(
        &self,
        goalId: &str,
        revision: u64,
        maxGoalRounds: Option<u32>,
        now: String,
    ) -> Result<Self, GoalError> {
        if self.goalId != goalId || self.revision != revision {
            return Err(GoalError::Conflict("目标状态已变更，请刷新后重试".into()));
        }
        if self.status.isTerminal() {
            return Err(GoalError::Conflict("目标已终结，无法继续".into()));
        }
        let nextMaxRounds = match maxGoalRounds {
            Some(rounds) => validateMaxGoalRounds(Some(rounds))?,
            None => {
                if (minMaxGoalRounds..=maxMaxGoalRounds).contains(&self.maxGoalRounds) {
                    self.maxGoalRounds
                } else {
                    defaultMaxGoalRounds
                }
            }
        };
        Ok(Self {
            goalId: self.goalId.clone(),
            revision: self.revision.saturating_add(1),
            status: GoalStatus::Active,
            objective: self.objective.clone(),
            maxGoalRounds: nextMaxRounds,
            maxGoalRequests: defaultMaxGoalRequests,
            segmentRounds: 0,
            segmentRequests: 0,
            totalRounds: self.totalRounds,
            createdAt: self.createdAt.clone(),
            updatedAt: now,
            pauseReason: None,
            summary: None,
        })
    }

    pub fn nextRound(&self, now: String) -> Self {
        Self {
            goalId: self.goalId.clone(),
            revision: self.revision.saturating_add(1),
            status: GoalStatus::Active,
            objective: self.objective.clone(),
            maxGoalRounds: self.maxGoalRounds,
            maxGoalRequests: self.maxGoalRequests,
            segmentRounds: self.segmentRounds.saturating_add(1),
            segmentRequests: self.segmentRequests,
            totalRounds: self.totalRounds.saturating_add(1),
            createdAt: self.createdAt.clone(),
            updatedAt: now,
            pauseReason: None,
            summary: None,
        }
    }

    pub fn pause(&self, reason: PauseReason, summary: Option<String>, now: String) -> Self {
        let cleanedSummary = summary.and_then(|raw| {
            let trimmed = trimText(&raw);
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
        Self {
            goalId: self.goalId.clone(),
            revision: self.revision.saturating_add(1),
            status: GoalStatus::Paused,
            objective: self.objective.clone(),
            maxGoalRounds: self.maxGoalRounds,
            maxGoalRequests: self.maxGoalRequests,
            segmentRounds: self.segmentRounds,
            segmentRequests: self.segmentRequests,
            totalRounds: self.totalRounds,
            createdAt: self.createdAt.clone(),
            updatedAt: now,
            pauseReason: Some(reason),
            summary: cleanedSummary,
        }
    }

    pub fn finish(
        &self,
        status: GoalStatus,
        summary: String,
        now: String,
    ) -> Result<Self, GoalError> {
        if self.status.isTerminal() {
            return Err(GoalError::Conflict("目标已终结，不能重复更新".into()));
        }
        if !matches!(status, GoalStatus::Completed | GoalStatus::Blocked) {
            return Err(GoalError::BadInput(
                "目标终态只允许为 completed 或 blocked".into(),
            ));
        }
        let trimmed = trimText(&summary);
        let len = utf16Len(trimmed);
        if !(minSummaryChars..=maxSummaryChars).contains(&len) {
            return Err(GoalError::BadInput(format!(
                "summary 去空白后长度须在 {minSummaryChars} 到 {maxSummaryChars} 个字符之间"
            )));
        }
        Ok(Self {
            goalId: self.goalId.clone(),
            revision: self.revision.saturating_add(1),
            status,
            objective: self.objective.clone(),
            maxGoalRounds: self.maxGoalRounds,
            maxGoalRequests: self.maxGoalRequests,
            segmentRounds: self.segmentRounds,
            segmentRequests: self.segmentRequests,
            totalRounds: self.totalRounds,
            createdAt: self.createdAt.clone(),
            updatedAt: now,
            pauseReason: None,
            summary: Some(trimmed.to_owned()),
        })
    }

    pub fn cancel(&self, goalId: &str, revision: u64, now: String) -> Result<Self, GoalError> {
        if self.goalId != goalId || self.revision != revision {
            return Err(GoalError::Conflict("目标状态已变更，请刷新后重试".into()));
        }
        if self.status.isTerminal() {
            return Err(GoalError::Conflict("目标已终结，无法终止".into()));
        }
        Ok(Self {
            goalId: self.goalId.clone(),
            revision: self.revision.saturating_add(1),
            status: GoalStatus::Cancelled,
            objective: self.objective.clone(),
            maxGoalRounds: self.maxGoalRounds,
            maxGoalRequests: self.maxGoalRequests,
            segmentRounds: self.segmentRounds,
            segmentRequests: self.segmentRequests,
            totalRounds: self.totalRounds,
            createdAt: self.createdAt.clone(),
            updatedAt: now,
            pauseReason: None,
            summary: None,
        })
    }
}

/// 统一校验并构造 `start` / `resume` 的目标状态迁移，供预检与执行阶段共用。
pub fn prepareGoalTransition(
    existing: Option<GoalRecord>,
    input: &GoalTurnInput,
    objective: &str,
    now: String,
) -> Result<(GoalEventKind, GoalRecord), GoalError> {
    match input {
        GoalTurnInput::Start { maxGoalRounds } => {
            if let Some(current) = existing
                && !current.status.isTerminal()
            {
                return Err(GoalError::AlreadyExists);
            }
            let created = GoalRecord::start(objective, *maxGoalRounds, now)?;
            Ok((GoalEventKind::Created, created))
        }
        GoalTurnInput::Resume {
            goalId,
            revision,
            maxGoalRounds,
        } => {
            let current = existing
                .ok_or_else(|| GoalError::Conflict("目标状态已变更，请刷新后重试".into()))?;
            let resumed = current.resume(goalId, *revision, *maxGoalRounds, now)?;
            Ok((GoalEventKind::Resumed, resumed))
        }
    }
}

pub fn encodeGoalRow(event: GoalEventKind, actor: GoalActor, goal: &GoalRecord) -> Value {
    let data = GoalRowData {
        schemaVersion: goalSchemaVersion,
        event,
        actor,
        goal: goal.clone(),
    };
    json!({
        "type": "custom",
        "customType": goalCustomType,
        "data": data,
    })
}

pub fn decodeGoalRow(row: &Value) -> Option<GoalRowData> {
    if row["type"].as_str() != Some("custom") || row["customType"].as_str() != Some(goalCustomType)
    {
        return None;
    }
    let data: GoalRowData = serde_json::from_value(row.get("data")?.clone()).ok()?;
    if data.schemaVersion != goalSchemaVersion {
        return None;
    }
    let goal = &data.goal;
    let idTrimmed = trimText(&goal.goalId);
    if idTrimmed.is_empty() || utf16Len(&goal.goalId) > maxGoalIdChars {
        return None;
    }
    if goal.revision < 1 {
        return None;
    }
    let objLen = utf16Len(trimText(&goal.objective));
    if !(minObjectiveChars..=maxObjectiveChars).contains(&objLen) {
        return None;
    }
    if !(minMaxGoalRounds..=maxMaxGoalRounds).contains(&goal.maxGoalRounds)
        || goal.maxGoalRequests < 1
    {
        return None;
    }
    if trimText(&goal.createdAt).is_empty() || trimText(&goal.updatedAt).is_empty() {
        return None;
    }
    Some(data)
}

pub fn encodeGoalRoundRow(messageId: &str, meta: &GoalRoundMeta) -> Value {
    let data = GoalRoundRowData {
        messageId: messageId.to_owned(),
        goalId: meta.goalId.clone(),
        roundIndex: meta.roundIndex,
        maxGoalRounds: meta.maxGoalRounds,
    };
    json!({
        "type": "custom",
        "customType": goalRoundCustomType,
        "data": data,
    })
}

pub fn decodeGoalRoundRow(row: &Value) -> Option<GoalRoundRowData> {
    if row["type"].as_str() != Some("custom")
        || row["customType"].as_str() != Some(goalRoundCustomType)
    {
        return None;
    }
    let data: GoalRoundRowData = serde_json::from_value(row.get("data")?.clone()).ok()?;
    if data.messageId.is_empty()
        || trimText(&data.goalId).is_empty()
        || utf16Len(&data.goalId) > maxGoalIdChars
        || data.roundIndex < 1
        || data.maxGoalRounds < 1
    {
        return None;
    }
    Some(data)
}

/// 沿当前分支倒序找到最后一条合法 `codaSessionGoal` 行；
/// 再按 G-D5 全文件终态规则扫描 `allRows`，同 `goalId` 任一分支出现终态即以终态为准
///（多条终态取最高 `revision` 优先，同 `revision` 取后出现者）。
pub fn reduceGoal(branch: &[&Value], allRows: &[Value]) -> Option<GoalRecord> {
    let latest = branch.iter().rev().find_map(|row| decodeGoalRow(row))?.goal;
    let mut terminal = latest.status.isTerminal().then(|| latest.clone());
    for row in allRows {
        let Some(decoded) = decodeGoalRow(row) else {
            continue;
        };
        if decoded.goal.goalId != latest.goalId || !decoded.goal.status.isTerminal() {
            continue;
        }
        match &terminal {
            Some(current) if decoded.goal.revision < current.revision => {}
            _ => terminal = Some(decoded.goal),
        }
    }
    Some(terminal.unwrap_or(latest))
}

pub fn projectGoal(record: &GoalRecord, running: bool) -> SessionGoalSnapshot {
    projectGoalWithRecovery(record, running, false)
}

pub(crate) fn projectGoalWithRecovery(
    record: &GoalRecord,
    running: bool,
    pending: bool,
) -> SessionGoalSnapshot {
    let (status, pauseReason, activeRunning) = if (pending && !record.status.isTerminal())
        || (record.status == GoalStatus::Active && !running)
    {
        (GoalStatus::Paused, Some(PauseReason::Interrupted), false)
    } else {
        (
            record.status,
            record.pauseReason,
            running && record.status == GoalStatus::Active,
        )
    };
    SessionGoalSnapshot {
        goalId: record.goalId.clone(),
        revision: record.revision,
        status,
        objective: record.objective.clone(),
        maxGoalRounds: record.maxGoalRounds,
        maxGoalRequests: record.maxGoalRequests,
        segmentRounds: record.segmentRounds,
        segmentRequests: record.segmentRequests,
        totalRounds: record.totalRounds,
        createdAt: record.createdAt.clone(),
        updatedAt: record.updatedAt.clone(),
        pauseReason,
        summary: record.summary.clone(),
        running: activeRunning,
    }
}

pub fn goalEventFrame(event: GoalEventKind, snapshot: &SessionGoalSnapshot) -> Value {
    json!({
        "type": "goalEvent",
        "event": event,
        "goal": snapshot,
    })
}

pub fn runtimeContextSection(record: &GoalRecord) -> Option<String> {
    if record.status.isTerminal() {
        return None;
    }
    Some(format!(
        "[Session Goal]\ngoalId: {}\nobjective: {}\nThe owner set this goal for the session. It only advances in automatic continuation rounds started by the owner; progress and budget are given in each continuation message. In ordinary owner turns, answer the owner directly.",
        record.goalId, record.objective
    ))
}

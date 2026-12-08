use super::state::{
    GoalRecord, PauseReason, maxRequestsPerRound, noProgressRoundLimit, trimText,
    updateGoalToolName,
};
use crate::approval::redactSecrets;
use regex::Regex;
use serde_json::Value;
use std::{collections::HashSet, sync::LazyLock};

const maxPauseSummaryUtf16: usize = 500;

#[derive(Clone, Debug)]
pub struct RoundOutcome {
    pub requestsUsed: u32,
    pub hadNonReadOnlySuccess: bool,
    pub turnError: Option<String>,
    pub ownerDenied: bool,
    pub cancelled: bool,
    pub pageDetached: bool,
    pub isRoundZero: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoundDecision {
    Continue {
        roundIndex: u32,
        maxRequests: u16,
    },
    Terminal,
    Pause {
        reason: PauseReason,
        summary: Option<String>,
    },
}

pub struct GoalRunner {
    goal: GoalRecord,
    consecutiveNoProgress: u32,
    segmentTainted: bool,
    readOnlyTools: HashSet<String>,
}

impl GoalRunner {
    pub fn new(goal: GoalRecord, readOnlyTools: impl IntoIterator<Item = String>) -> Self {
        Self {
            goal,
            consecutiveNoProgress: 0,
            segmentTainted: false,
            readOnlyTools: readOnlyTools.into_iter().collect(),
        }
    }

    pub fn goal(&self) -> &GoalRecord {
        &self.goal
    }

    pub fn setGoal(&mut self, goal: GoalRecord) {
        self.goal = goal;
    }

    pub fn segmentTainted(&self) -> bool {
        self.segmentTainted
    }

    pub fn noteTainted(&mut self, tainted: bool) {
        if tainted {
            self.segmentTainted = true;
        }
    }

    pub fn readOnlyTools(&self) -> &HashSet<String> {
        &self.readOnlyTools
    }

    pub fn afterRound(&mut self, outcome: RoundOutcome) -> RoundDecision {
        if self.goal.status.isTerminal() {
            return RoundDecision::Terminal;
        }
        if !outcome.isRoundZero {
            self.goal.segmentRequests = self
                .goal
                .segmentRequests
                .saturating_add(outcome.requestsUsed);
        }
        if outcome.cancelled {
            let reason = if outcome.pageDetached {
                PauseReason::PageDetached
            } else {
                PauseReason::UserStopped
            };
            return RoundDecision::Pause {
                reason,
                summary: None,
            };
        }
        if let Some(msg) = outcome.turnError {
            let cleaned = sanitizePauseSummary(&msg);
            return RoundDecision::Pause {
                reason: PauseReason::TurnError,
                summary: (!cleaned.is_empty()).then_some(cleaned),
            };
        }
        if outcome.ownerDenied {
            return RoundDecision::Pause {
                reason: PauseReason::OwnerDenied,
                summary: None,
            };
        }
        if outcome.hadNonReadOnlySuccess {
            self.consecutiveNoProgress = 0;
        } else if !outcome.isRoundZero {
            self.consecutiveNoProgress = self.consecutiveNoProgress.saturating_add(1);
            if self.consecutiveNoProgress >= noProgressRoundLimit {
                return RoundDecision::Pause {
                    reason: PauseReason::NoProgress,
                    summary: None,
                };
            }
        }
        let remaining = self
            .goal
            .maxGoalRequests
            .saturating_sub(self.goal.segmentRequests);
        if remaining == 0 {
            return RoundDecision::Pause {
                reason: PauseReason::RequestBudgetReached,
                summary: None,
            };
        }
        if self.goal.segmentRounds >= self.goal.maxGoalRounds {
            return RoundDecision::Pause {
                reason: PauseReason::MaxRoundsReached,
                summary: None,
            };
        }
        let roundIndex = self.goal.segmentRounds.saturating_add(1);
        let maxRequests = remaining.min(u32::from(maxRequestsPerRound)) as u16;
        RoundDecision::Continue {
            roundIndex,
            maxRequests,
        }
    }
}

pub fn continuationPrompt(
    goalId: &str,
    roundIndex: u32,
    maxGoalRounds: u32,
    remainingRequests: u32,
) -> String {
    format!(
        "[Automatic goal continuation · round {roundIndex}/{maxGoalRounds} · {remainingRequests} model requests left in this segment]\nContinue the session goal {goalId}. Check the actual workspace and tool state and continue from where the previous round stopped; do not repeat finished work.\n- When every completion criterion is verified, call updateGoal(goalId, action=\"complete\", summary=...).\n- If a persistent blocker prevents any further progress, call updateGoal(goalId, action=\"blocked\", summary=...).\n- Do not ask whether to continue; ask the owner only when information or confirmation that only the owner can give is genuinely required."
    )
}

fn isAssistantMessageRow(row: &Value) -> bool {
    row["type"].as_str() == Some("message") && row["message"]["role"].as_str() == Some("assistant")
}

pub(crate) fn countAssistantMessagesSince(branch: &[&Value], startIndex: usize) -> u32 {
    branch
        .get(startIndex..)
        .unwrap_or(&[])
        .iter()
        .filter(|row| isAssistantMessageRow(row))
        .count()
        .try_into()
        .unwrap_or(u32::MAX)
}

pub fn summarizeRoundFromBranch(
    branch: &[&Value],
    startIndex: usize,
    readOnlyTools: &HashSet<String>,
) -> (u32, bool) {
    let slice = branch.get(startIndex..).unwrap_or(&[]);
    let mut requestsUsed: u32 = 0;
    let mut hadNonReadOnlySuccess = false;
    for row in slice {
        if row["type"].as_str() != Some("message") {
            continue;
        }
        let message = &row["message"];
        match message["role"].as_str() {
            Some("assistant") => {
                requestsUsed = requestsUsed.saturating_add(1);
            }
            Some("toolResult")
                if !hadNonReadOnlySuccess
                    && message["isError"].as_bool() != Some(true)
                    && let Some(name) = message["toolName"].as_str()
                    && !name.is_empty()
                    && name != updateGoalToolName
                    && !readOnlyTools.contains(name) =>
            {
                hadNonReadOnlySuccess = true;
            }
            _ => {}
        }
    }
    (requestsUsed, hadNonReadOnlySuccess)
}

pub fn sanitizePauseSummary(raw: &str) -> String {
    static authHeaderRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{6,}").unwrap());
    static urlAuthRe: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(https?://)([^/\s:@]+:[^/\s@]+)@").unwrap());
    static keyValueRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)\b((?:api[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|password|passwd|secret|authorization|cookie|token)\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s&,;}"']+)"#,
        )
        .unwrap()
    });
    static tokenPrefixRe: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\b(?:sk-[A-Za-z0-9_-]{8,}|pk-[A-Za-z0-9_-]{8,}|coda_[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{10,}|github_pat_[A-Za-z0-9_]{10,}|xox[baprs]-[A-Za-z0-9-]{8,}|AIza[0-9A-Za-z_-]{20,}|AKIA[0-9A-Z]{16}|eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,})\b",
        )
        .unwrap()
    });

    let base = match redactSecrets(&Value::String(raw.to_owned())) {
        Value::String(text) => text,
        other => other.to_string(),
    };
    let s1 = urlAuthRe.replace_all(&base, "${1}[REDACTED]@");
    let s2 = authHeaderRe.replace_all(&s1, "${1} [REDACTED]");
    let s3 = keyValueRe.replace_all(&s2, "${1}[REDACTED]");
    let s4 = tokenPrefixRe.replace_all(&s3, "[REDACTED]");

    let mut normalized = String::with_capacity(s4.len().min(maxPauseSummaryUtf16 * 3));
    let mut prevSpace = false;
    for ch in trimText(&s4).chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' {
            if !prevSpace {
                normalized.push(' ');
                prevSpace = true;
            }
        } else if ch.is_control() {
            continue;
        } else {
            normalized.push(ch);
            prevSpace = false;
        }
    }

    let mut out = String::new();
    let mut units = 0usize;
    for ch in trimText(&normalized).chars() {
        let need = ch.len_utf16();
        if units + need > maxPauseSummaryUtf16 {
            break;
        }
        out.push(ch);
        units += need;
    }
    trimText(&out).to_owned()
}

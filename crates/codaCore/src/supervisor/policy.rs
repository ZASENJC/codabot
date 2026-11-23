//! Pure state machine and policy logic for sidecar startup, heartbeat, and crash-restart backoff.
#![allow(non_snake_case, non_upper_case_globals)]
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupervisorState {
    Stopped,
    Starting,
    Running,
    Stopping,
    Restarting,
    Failed,
}

impl SupervisorState {
    /// Health checks only run while the generation is actively `Running`.
    pub fn isHealthCheckExempt(self) -> bool {
        !matches!(self, Self::Running)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartupPolicy {
    pub timeout: Duration,
}

impl Default for StartupPolicy {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthPolicy {
    pub interval: Duration,
    pub timeout: Duration,
    pub maxConsecutiveTimeouts: u32,
}

impl Default for HealthPolicy {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(15),
            timeout: Duration::from_secs(15),
            maxConsecutiveTimeouts: 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartPolicy {
    pub initialBackoff: Duration,
    pub maxBackoff: Duration,
    pub window: Duration,
    pub maxRestarts: usize,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            initialBackoff: Duration::from_secs(1),
            maxBackoff: Duration::from_secs(4),
            window: Duration::from_secs(120),
            maxRestarts: 3,
        }
    }
}

impl RestartPolicy {
    pub fn backoffForAttempt(&self, attemptIndex: usize) -> Duration {
        let shift = attemptIndex.min(16) as u32;
        let multiplier = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
        self.initialBackoff
            .saturating_mul(multiplier)
            .min(self.maxBackoff)
    }
}

#[derive(Debug)]
pub struct RestartTracker {
    policy: RestartPolicy,
    recentFailures: VecDeque<Instant>,
}

impl RestartTracker {
    pub fn new(policy: RestartPolicy) -> Self {
        Self {
            policy,
            recentFailures: VecDeque::new(),
        }
    }

    pub fn withDefaults() -> Self {
        Self::new(RestartPolicy::default())
    }

    /// Records a crash/unresponsive failure at `now`.
    /// Returns `Some(backoff)` if another restart is permitted within the sliding window,
    /// or `None` once the restart limit is exhausted.
    pub fn recordFailure(&mut self, now: Instant) -> Option<Duration> {
        let window = self.policy.window;
        while let Some(&oldest) = self.recentFailures.front() {
            if now.saturating_duration_since(oldest) > window {
                self.recentFailures.pop_front();
            } else {
                break;
            }
        }
        if self.recentFailures.len() >= self.policy.maxRestarts {
            return None;
        }
        let attemptIndex = self.recentFailures.len();
        self.recentFailures.push_back(now);
        Some(self.policy.backoffForAttempt(attemptIndex))
    }

    pub fn reset(&mut self) {
        self.recentFailures.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeartbeatOutcome {
    Ok,
    TimedOut { consecutive: u32 },
    Unresponsive,
}

#[derive(Debug)]
pub struct HeartbeatTracker {
    policy: HealthPolicy,
    nextId: u64,
    inFlight: Option<(u64, Instant)>,
    consecutiveTimeouts: u32,
}

impl HeartbeatTracker {
    pub fn new(policy: HealthPolicy) -> Self {
        Self {
            policy,
            nextId: 1,
            inFlight: None,
            consecutiveTimeouts: 0,
        }
    }

    pub fn withDefaults() -> Self {
        Self::new(HealthPolicy::default())
    }

    pub fn policy(&self) -> HealthPolicy {
        self.policy
    }

    pub fn issuePing(&mut self, now: Instant) -> u64 {
        let id = self.nextId;
        self.nextId = self.nextId.wrapping_add(1).max(1);
        self.inFlight = Some((id, now));
        id
    }

    pub fn recordPong(&mut self, id: u64) -> bool {
        if self.inFlight.is_some_and(|(expected, _)| expected == id) {
            self.inFlight = None;
            self.consecutiveTimeouts = 0;
            true
        } else {
            false
        }
    }

    pub fn hasInFlight(&self) -> bool {
        self.inFlight.is_some()
    }

    pub fn checkTimeout(&mut self, now: Instant) -> HeartbeatOutcome {
        let Some((_, sentAt)) = self.inFlight else {
            return HeartbeatOutcome::Ok;
        };
        if now.saturating_duration_since(sentAt) < self.policy.timeout {
            return HeartbeatOutcome::Ok;
        }
        self.inFlight = None;
        self.consecutiveTimeouts = self.consecutiveTimeouts.saturating_add(1);
        if self.consecutiveTimeouts >= self.policy.maxConsecutiveTimeouts {
            HeartbeatOutcome::Unresponsive
        } else {
            HeartbeatOutcome::TimedOut {
                consecutive: self.consecutiveTimeouts,
            }
        }
    }

    pub fn reset(&mut self) {
        self.inFlight = None;
        self.consecutiveTimeouts = 0;
    }
}

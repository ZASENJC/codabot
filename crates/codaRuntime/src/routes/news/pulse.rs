use super::{Control, Fail, Out};
use crate::{
    events::{self, StreamKind},
    routes::{Caller, guard},
};
use axum::body::Bytes;
use coda_news::{
    NewsPulseCounts, NewsPulseItem, NewsPulseSnapshot, NewsPulseSource, NewsPulseStatus,
    NewsPulseStreamEvent, NewsPulseTarget, nowMs,
};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::mpsc;
use uuid::Uuid;

const settledRetentionMs: i64 = 25_000;
const pulsePollInterval: Duration = Duration::from_secs(2);

#[derive(Default)]
struct SettledTracker {
    active: HashMap<String, NewsPulseItem>,
    settled: HashMap<String, (NewsPulseItem, i64)>,
}

impl SettledTracker {
    fn reconcile(&mut self, current: Vec<NewsPulseItem>, now: i64) -> Vec<NewsPulseItem> {
        let mut currentIds = HashSet::new();
        for item in &current {
            currentIds.insert(item.id.clone());
            self.settled.remove(&item.id);
            if item.status == NewsPulseStatus::Running {
                self.active.insert(item.id.clone(), item.clone());
            }
        }

        let disappeared: Vec<String> = self
            .active
            .keys()
            .filter(|id| !currentIds.contains(*id))
            .cloned()
            .collect();
        for id in disappeared {
            if let Some(mut settledItem) = self.active.remove(&id) {
                settledItem.status = NewsPulseStatus::Settled;
                settledItem.updatedAt = now;
                settledItem.settledOutcome = Some("done".to_owned());
                self.settled.insert(id, (settledItem, now));
            }
        }

        self.settled
            .retain(|_, (_, ts)| now.saturating_sub(*ts) < settledRetentionMs);

        let mut merged = current;
        for (settledItem, _) in self.settled.values() {
            if !merged.iter().any(|item| item.id == settledItem.id) {
                merged.push(settledItem.clone());
            }
        }
        merged
    }
}

static settledTracker: OnceLock<Mutex<SettledTracker>> = OnceLock::new();

fn projectDisplayName(dir: &str) -> Option<String> {
    Path::new(dir)
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn pulsePriority(status: NewsPulseStatus) -> u8 {
    match status {
        NewsPulseStatus::WaitingApproval => 0,
        NewsPulseStatus::Running => 1,
        NewsPulseStatus::Settled => 2,
    }
}

pub(super) async fn collectPulseSnapshot(control: &Arc<Control>) -> NewsPulseSnapshot {
    let now = nowMs();

    // 1. 同步收集内存快照（禁止跨越 `.await` 持锁）。
    let activeRuns = control.desktopHost.activeRunsSnapshot();
    let pendingQuestions = control.desktopHost.interactions().pendingQuestionsSnapshot();

    #[cfg(feature = "harness")]
    let acpSnaps: Vec<_> = control.kernels.started().map(|hub| hub.pulseSnapshot()).collect();
    #[cfg(feature = "harness")]
    let remoteHub = control.harnessRemote.get().cloned();

    let hasBotRuns = activeRuns.iter().any(|r| r.isBot)
        || pendingQuestions
            .iter()
            .any(|q| control.desktopHost.isBotHomeDir(&q.directory));

    let botNames: HashMap<String, String> = if hasBotRuns {
        let registry = control.botRegistry.clone();
        tokio::task::spawn_blocking(move || {
            registry
                .read()
                .ok()
                .map(|reg| {
                    reg.bots
                        .into_iter()
                        .map(|(file, meta)| {
                            let label = if meta.isDefault.unwrap_or(false) {
                                "Coda".to_owned()
                            } else {
                                meta.preset.unwrap_or_else(|| "Coda Bot".to_owned())
                            };
                            (file, label)
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .await
        .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let mut items = Vec::new();

    for run in activeRuns {
        let dirStr = run.workspace.to_string_lossy().into_owned();
        if run.isBot {
            let botName = botNames
                .get(&run.file)
                .cloned()
                .unwrap_or_else(|| "Coda Bot".to_owned());
            items.push(NewsPulseItem {
                id: format!("bot:{}:{}", dirStr, run.file),
                source: NewsPulseSource::Bot,
                status: NewsPulseStatus::Running,
                title: format!("{botName} 正在回复"),
                detail: None,
                projectName: Some(botName),
                directory: Some(dirStr.clone()),
                startedAt: Some(run.startedAtMs),
                updatedAt: now,
                settledOutcome: None,
                target: NewsPulseTarget {
                    route: "/coda".to_owned(),
                    directory: Some(dirStr),
                    sessionId: Some(run.file.clone()),
                    runId: None,
                    botId: Some(run.file),
                    terminalId: None,
                    hostId: None,
                    approvalId: None,
                    requestId: None,
                    vendor: None,
                },
            });
        } else {
            let projName = projectDisplayName(&dirStr);
            let title = projName
                .as_deref()
                .map(|n| format!("{n} · 执行中"))
                .unwrap_or_else(|| "工作区对话执行中".to_owned());
            items.push(NewsPulseItem {
                id: format!("codacli:{}:{}", dirStr, run.file),
                source: NewsPulseSource::Codacli,
                status: NewsPulseStatus::Running,
                title,
                detail: None,
                projectName: projName,
                directory: Some(dirStr.clone()),
                startedAt: Some(run.startedAtMs),
                updatedAt: now,
                settledOutcome: None,
                target: NewsPulseTarget {
                    route: "/harness".to_owned(),
                    directory: Some(dirStr),
                    sessionId: Some(run.file),
                    runId: None,
                    botId: None,
                    terminalId: None,
                    hostId: None,
                    approvalId: None,
                    requestId: None,
                    vendor: None,
                },
            });
        }
    }

    for q in pendingQuestions {
        let dirStr = q.directory.to_string_lossy().into_owned();
        let isBot = control.desktopHost.isBotHomeDir(&q.directory);
        let source = if isBot {
            NewsPulseSource::Bot
        } else {
            NewsPulseSource::Codacli
        };
        let route = if isBot { "/coda" } else { "/harness" };
        let projName = if isBot {
            botNames.get(&q.sessionId).cloned().or_else(|| Some("Coda Bot".to_owned()))
        } else {
            projectDisplayName(&dirStr)
        };
        let title = q
            .title
            .clone()
            .or(q.question.clone())
            .unwrap_or_else(|| {
                if q.isPermission {
                    "等待主人授权".to_owned()
                } else {
                    "等待主人回答".to_owned()
                }
            });
        items.push(NewsPulseItem {
            id: format!("interaction:{}", q.callId),
            source,
            status: NewsPulseStatus::WaitingApproval,
            title,
            detail: q.question,
            projectName: projName,
            directory: Some(dirStr.clone()),
            startedAt: None,
            updatedAt: now,
            settledOutcome: None,
            target: NewsPulseTarget {
                route: route.to_owned(),
                directory: Some(dirStr),
                sessionId: Some(q.sessionId),
                runId: Some(q.runId),
                botId: None,
                terminalId: None,
                hostId: None,
                approvalId: Some(q.callId),
                requestId: None,
                vendor: None,
            },
        });
    }

    #[cfg(feature = "harness")]
    for snap in acpSnaps {
        for s in snap.running {
            let projName = projectDisplayName(&s.directory);
            let title = if s.title.trim().is_empty() {
                projName
                    .as_deref()
                    .map(|n| format!("ACP · {n}"))
                    .unwrap_or_else(|| "ACP 会话执行中".to_owned())
            } else {
                s.title.clone()
            };
            items.push(NewsPulseItem {
                id: format!("acp:run:{}", s.sessionId),
                source: NewsPulseSource::Acp,
                status: NewsPulseStatus::Running,
                title,
                detail: None,
                projectName: projName,
                directory: (!s.directory.is_empty()).then_some(s.directory.clone()),
                startedAt: s.startedAtMs,
                updatedAt: now,
                settledOutcome: None,
                target: NewsPulseTarget {
                    route: "/harness".to_owned(),
                    directory: (!s.directory.is_empty()).then_some(s.directory),
                    sessionId: Some(s.sessionId),
                    runId: None,
                    botId: None,
                    terminalId: None,
                    hostId: None,
                    approvalId: None,
                    requestId: None,
                    vendor: Some(snap.vendor.to_owned()),
                },
            });
        }
        for p in snap.pending {
            let projName = projectDisplayName(&p.directory);
            let title = if p.title.trim().is_empty() {
                format!("ACP 待确认：{}", p.toolName)
            } else {
                p.title.clone()
            };
            items.push(NewsPulseItem {
                id: format!("acp:{}:{}", p.kind, p.requestId),
                source: NewsPulseSource::Acp,
                status: NewsPulseStatus::WaitingApproval,
                title,
                detail: (!p.toolName.is_empty()).then_some(p.toolName),
                projectName: projName,
                directory: (!p.directory.is_empty()).then_some(p.directory.clone()),
                startedAt: None,
                updatedAt: now,
                settledOutcome: None,
                target: NewsPulseTarget {
                    route: "/harness".to_owned(),
                    directory: (!p.directory.is_empty()).then_some(p.directory),
                    sessionId: Some(p.sessionId),
                    runId: None,
                    botId: None,
                    terminalId: None,
                    hostId: None,
                    approvalId: None,
                    requestId: Some(p.requestId),
                    vendor: Some(snap.vendor.to_owned()),
                },
            });
        }
    }

    #[cfg(feature = "harness")]
    if let Some(hub) = remoteHub {
        let approvals = hub.toolkitApprovals().list();
        for app in approvals {
            items.push(NewsPulseItem {
                id: format!("remote:approval:{}", app.approvalId),
                source: NewsPulseSource::Remote,
                status: NewsPulseStatus::WaitingApproval,
                title: app.title,
                detail: Some(app.question),
                projectName: Some(app.source),
                directory: None,
                startedAt: Some(i64::try_from(app.createdAt).unwrap_or(now)),
                updatedAt: now,
                settledOutcome: None,
                target: NewsPulseTarget {
                    route: "/harness".to_owned(),
                    directory: None,
                    sessionId: None,
                    runId: None,
                    botId: None,
                    terminalId: None,
                    hostId: None,
                    approvalId: Some(app.approvalId),
                    requestId: None,
                    vendor: None,
                },
            });
        }

        let terminalList = hub.listTerminals().await;
        if !terminalList.terminals.is_empty() {
            let aliases = hub.hostAliases().await;
            for term in terminalList.terminals {
                use coda_harness::remote::api::{AgentState, TerminalStatus};
                if term.status == TerminalStatus::Ended || term.agent.state == AgentState::Ended {
                    continue;
                }
                let hostAlias = aliases.get(&term.hostId).cloned();
                let status = match term.agent.state {
                    AgentState::AwaitingHuman => Some(NewsPulseStatus::WaitingApproval),
                    AgentState::Starting | AgentState::Working => Some(NewsPulseStatus::Running),
                    AgentState::Idle | AgentState::Unknown | AgentState::Ended => None,
                };
                if let Some(pulseStatus) = status {
                    let dir = term.workDir.clone().or(term.cwd.clone());
                    let title = if term.title.trim().is_empty() {
                        hostAlias
                            .clone()
                            .unwrap_or_else(|| "远程终端任务".to_owned())
                    } else {
                        term.title.clone()
                    };
                    items.push(NewsPulseItem {
                        id: format!("remote:term:{}", term.terminalId),
                        source: NewsPulseSource::Remote,
                        status: pulseStatus,
                        title,
                        detail: hostAlias.clone(),
                        projectName: hostAlias,
                        directory: dir.clone(),
                        startedAt: Some(i64::try_from(term.createdAt).unwrap_or(now)),
                        updatedAt: now,
                        settledOutcome: None,
                        target: NewsPulseTarget {
                            route: "/harness".to_owned(),
                            directory: dir,
                            sessionId: None,
                            runId: None,
                            botId: None,
                            terminalId: Some(term.terminalId),
                            hostId: Some(term.hostId),
                            approvalId: None,
                            requestId: None,
                            vendor: None,
                        },
                    });
                }
            }
        }
    }

    let tracker = settledTracker.get_or_init(|| Mutex::new(SettledTracker::default()));
    let mut reconciled = tracker.lock().reconcile(items, now);
    reconciled.sort_by(|a, b| {
        pulsePriority(a.status)
            .cmp(&pulsePriority(b.status))
            .then_with(|| b.updatedAt.cmp(&a.updatedAt))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut counts = NewsPulseCounts::default();
    for item in &reconciled {
        match item.status {
            NewsPulseStatus::WaitingApproval => {
                counts.waitingApproval = counts.waitingApproval.saturating_add(1);
            }
            NewsPulseStatus::Running => {
                counts.running = counts.running.saturating_add(1);
            }
            NewsPulseStatus::Settled => {
                counts.settled = counts.settled.saturating_add(1);
            }
        }
    }

    NewsPulseSnapshot {
        items: reconciled,
        counts,
        updatedAt: now,
    }
}

pub(super) async fn getPulse(control: &Arc<Control>, caller: &Caller) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let snapshot = collectPulseSnapshot(control).await;
    Ok(Out::Data(
        serde_json::to_value(snapshot).unwrap_or_default(),
    ))
}

fn pulseComparableKey(snapshot: &NewsPulseSnapshot) -> Vec<(String, u8, String)> {
    snapshot
        .items
        .iter()
        .map(|i| (i.id.clone(), pulsePriority(i.status), i.title.clone()))
        .collect()
}

pub(super) async fn streamPulse(control: &Arc<Control>, caller: &Caller) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "仅允许本机桌面客户端访问该接口。")?;
    let (tx, rx) = mpsc::channel::<Bytes>(32);
    let streamId = Uuid::new_v4().to_string();
    let controlClone = Arc::clone(control);

    let handle = tokio::spawn(async move {
        if let Ok(mut helloLine) = serde_json::to_vec(&NewsPulseStreamEvent::Hello { streamId }) {
            helloLine.push(b'\n');
            if tx.send(Bytes::from(helloLine)).await.is_err() {
                return;
            }
        }

        let initial = collectPulseSnapshot(&controlClone).await;
        let mut lastKey = pulseComparableKey(&initial);
        if let Ok(mut line) = serde_json::to_vec(&NewsPulseStreamEvent::PulseSnapshot {
            snapshot: initial,
        }) {
            line.push(b'\n');
            if tx.send(Bytes::from(line)).await.is_err() {
                return;
            }
        }

        let mut ticker = tokio::time::interval(pulsePollInterval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            if tx.is_closed() {
                break;
            }
            let snap = collectPulseSnapshot(&controlClone).await;
            let key = pulseComparableKey(&snap);
            if key != lastKey {
                lastKey = key;
                if let Ok(mut line) =
                    serde_json::to_vec(&NewsPulseStreamEvent::PulseSnapshot { snapshot: snap })
                {
                    line.push(b'\n');
                    if tx.send(Bytes::from(line)).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let response = events::pipe(StreamKind::Persistent, rx, move || {
        handle.abort();
    });
    Ok(Out::Raw(response))
}

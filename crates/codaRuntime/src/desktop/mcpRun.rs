//! 对外 `/mcp` 的 `runAgent` 与 `runTeam` 原生入口，复用同一套 `Execution`、`Delegation` 与原生团队运行器。
use super::{
    DesktopHost,
    children::Children,
    execution::{Execution, McpCanvasBinding},
};
use crate::{
    approval::{ApprovalHost, ApprovalOptions, ToolCall, TurnApproval},
    delegation::Delegation,
    dispatch::RequestContext,
    history::{History, Selection},
    policy::{BotPolicy, PermissionMode, TrustedReviewContext},
    profile::{Device, Entry as ProfileEntry, PageBridges, Platform, Profile, Workbench},
    registry::{
        control::{ConnectionSnapshot, PageControlCanvasCaller},
        teams::listEnabledTeams,
    },
    tools::RunTarget,
    turn::TurnSignals,
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, sync::Arc};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn mcpContext(leaseClient: Option<&str>) -> RequestContext {
    RequestContext::local(
        leaseClient.map(str::to_owned),
        Arc::new(super::Language),
    )
}

fn validSessionFile(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".jsonl") else {
        return false;
    };
    !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 对应 `apps/desktop/server/src/agent/runtime/delegation.ts::runAgentForReply` 的最终正文提取逻辑。
#[derive(Default)]
struct ReplyCollector {
    sessionFile: Option<String>,
    ordered: Vec<OrderedPart>,
    emittedStepPrefixes: HashSet<String>,
    emittedStatuses: HashSet<String>,
}

enum OrderedPart {
    Text { blockId: String, text: String },
    Tool { id: String },
}

impl ReplyCollector {
    fn feed(&mut self, event: &Value) {
        match event["type"].as_str() {
            Some("session") => {
                if let Some(f) = event["file"].as_str() {
                    self.sessionFile = Some(f.to_owned());
                }
            }
            Some("statusReply") => {
                if let Some(c) = event["content"].as_str() {
                    self.emittedStatuses.insert(c.trim().to_owned());
                }
                if let Some(p) = event["stepBlockPrefix"].as_str() {
                    self.emittedStepPrefixes.insert(p.to_owned());
                }
            }
            Some("text") => {
                let blockId = event["blockId"].as_str().unwrap_or_default().to_owned();
                let content = event["content"].as_str();
                let delta = event["delta"].as_str();
                if let Some(OrderedPart::Text { text, .. }) = self
                    .ordered
                    .iter_mut()
                    .find(|item| matches!(item, OrderedPart::Text { blockId: id, .. } if id == &blockId))
                {
                    if let Some(full) = content {
                        *text = full.to_owned();
                    } else if let Some(d) = delta {
                        text.push_str(d);
                    }
                } else {
                    let initial = content
                        .map(str::to_owned)
                        .or_else(|| delta.map(str::to_owned))
                        .unwrap_or_default();
                    self.ordered.push(OrderedPart::Text {
                        blockId,
                        text: initial,
                    });
                }
            }
            Some("tool") => {
                let id = event["blockId"].as_str().unwrap_or_default().to_owned();
                if !self
                    .ordered
                    .iter()
                    .any(|item| matches!(item, OrderedPart::Tool { id: existing } if existing == &id))
                {
                    self.ordered.push(OrderedPart::Tool { id });
                }
            }
            _ => {}
        }
    }

    fn finish(self, fallbackSessionFile: String) -> Value {
        let isEmittedStep = |blockId: &str| {
            self.emittedStepPrefixes
                .iter()
                .any(|prefix| blockId.starts_with(prefix))
        };
        let lastToolIdx = self
            .ordered
            .iter()
            .rposition(|item| matches!(item, OrderedPart::Tool { .. }));
        let start = lastToolIdx.map_or(0, |i| i + 1);
        let afterLastTool: Vec<String> = self.ordered[start..]
            .iter()
            .filter_map(|item| match item {
                OrderedPart::Text { text, .. } => {
                    let cleaned = stripThinking(text);
                    (!cleaned.is_empty()).then_some(cleaned)
                }
                OrderedPart::Tool { .. } => None,
            })
            .collect();
        let text = if !afterLastTool.is_empty() {
            afterLastTool.join("\n")
        } else {
            let mut chosen = String::new();
            for item in self.ordered.iter().rev() {
                if let OrderedPart::Text { blockId, text } = item
                    && !isEmittedStep(blockId)
                {
                    let cleaned = stripThinking(text);
                    if !cleaned.is_empty() && !self.emittedStatuses.contains(cleaned.as_str()) {
                        chosen = cleaned;
                        break;
                    }
                }
            }
            chosen
        };
        json!({
            "sessionFile": self.sessionFile.unwrap_or(fallbackSessionFile),
            "text": text
        })
    }
}

fn stripThinking(raw: &str) -> String {
    let mut out = raw.to_owned();
    while let Some(start) = out.find("<think>") {
        if let Some(endRel) = out[start..].find("</think>") {
            out.replace_range(start..start + endRel + "</think>".len(), "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out.trim().to_owned()
}

struct McpTeamApprovalHost {
    review: TrustedReviewContext,
}

#[async_trait]
impl ApprovalHost for McpTeamApprovalHost {
    fn activeRevision(&self, _target: &RunTarget, _name: &str) -> Option<u64> {
        Some(1)
    }
    async fn reviewContext(&self) -> Result<TrustedReviewContext> {
        Ok(self.review.clone())
    }
    fn hasMediaModels(&self) -> bool {
        false
    }
    async fn mediaModels(&self, _cancel: &CancellationToken) -> Result<Vec<Value>> {
        bail!("MCP 团队调度不经授权卡查询媒体模型")
    }
    async fn intentModel(
        &self,
        _system: String,
        _prompt: String,
        _cancel: &CancellationToken,
    ) -> Result<String> {
        bail!("MCP 团队调度不经意图模型复核")
    }
}

impl DesktopHost {
    fn buildMcpCanvas(
        &self,
        cwd: &Path,
        connection: Option<&ConnectionSnapshot>,
        expectedCanvasId: Option<&str>,
    ) -> Option<McpCanvasBinding> {
        let control = self.pageControl.as_ref()?;
        let conn = connection?;
        if self.workbench().ok()? == Workbench::Missing {
            return None;
        }
        let info = json!({
            "id": conn.state.canvasId.as_deref().unwrap_or("mcp"),
            "tools": conn.state.tools
        });
        let caller = Arc::new(PageControlCanvasCaller {
            control: control.clone(),
            connectionId: conn.id.clone(),
            instanceId: conn.instanceId,
            directory: cwd.to_string_lossy().into_owned(),
            canvasId: expectedCanvasId.map(str::to_owned),
        });
        Some(McpCanvasBinding {
            info,
            caller,
            pinned: (conn.id.clone(), conn.instanceId),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn runAgentFromMcp(
        &self,
        cwd: &Path,
        leaseClient: Option<&str>,
        connection: Option<&ConnectionSnapshot>,
        expectedCanvasId: Option<&str>,
        prompt: String,
        modelId: String,
        sessionFile: Option<String>,
        thinkingLevel: Option<String>,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        if let Some(file) = sessionFile.as_deref() {
            ensure!(validSessionFile(file), "sessionFile 参数无效");
        }
        let ctx = mcpContext(leaseClient);
        let dir = self
            .history(cwd, ".agent/sessions", &ctx)
            .map_err(|e| anyhow!(e.message))?;
        let file = sessionFile
            .clone()
            .unwrap_or_else(|| format!("{}.jsonl", Uuid::new_v4()));
        let history = if sessionFile.is_some() {
            dir.take(&file, Selection::Last)?
        } else {
            dir.create(&file, None, &[])?
        };
        let exec = Execution::new(self.clone(), cwd.to_path_buf(), file.clone());
        *exec.mcpCanvas.lock() = self.buildMcpCanvas(cwd, connection, expectedCanvasId);
        let (tx, mut rx) = mpsc::channel(256);
        exec.setSink(tx.clone());
        let signals = TurnSignals {
            cancelled: cancel.clone(),
            ..Default::default()
        };
        let mut collector = ReplyCollector::default();
        let future = exec.drive(
            &ctx,
            signals,
            history,
            &modelId,
            thinkingLevel.as_deref(),
            None,
            prompt,
            None,
            tx,
        );
        tokio::pin!(future);
        let outcome = loop {
            tokio::select! {
                biased;
                Some(event) = rx.recv() => collector.feed(&event),
                done = &mut future => break done,
            }
        };
        while let Ok(event) = rx.try_recv() {
            collector.feed(&event);
        }
        let (_history, result) = outcome?;
        result?;
        Ok(collector.finish(file))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn runTeamFromMcp(
        &self,
        cwd: &Path,
        leaseClient: Option<&str>,
        connection: Option<&ConnectionSnapshot>,
        expectedCanvasId: Option<&str>,
        hostTools: Vec<String>,
        args: Value,
        policy: Arc<BotPolicy>,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        let tasks = if let Some(arr) = args["tasks"].as_array() {
            ensure!(
                args.get("team").is_none() && args.get("task").is_none(),
                "请提供 team 与 task，或提供 tasks 数组"
            );
            arr.clone()
        } else {
            ensure!(
                args.get("team").is_some() && args.get("task").is_some(),
                "请提供 team 与 task，或提供 tasks 数组"
            );
            vec![args.clone()]
        };
        let teams = listEnabledTeams(&self.data);
        let remoteSet: HashSet<&str> = teams
            .iter()
            .filter(|t| t["kind"] == "remote")
            .filter_map(|t| t["name"].as_str())
            .collect();
        let needsLocalModel = tasks
            .iter()
            .any(|t| t["team"].as_str().is_none_or(|n| !remoteSet.contains(n)));
        let modelId = args["modelId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| self.fallbackMcpModel());
        let resolvedModelId = match modelId {
            Some(id) => id,
            None if needsLocalModel => bail!("请提供 modelId 指定本地团队使用的文本模型"),
            None => String::new(),
        };
        let thinking = args["thinkingLevel"].as_str().map(str::to_owned);

        let ctx = mcpContext(leaseClient);
        let dir = self
            .history(cwd, ".agent/sessions", &ctx)
            .map_err(|e| anyhow!(e.message))?;
        let history = History::newMemory(&cwd.to_string_lossy(), None)?;
        let file = history.id().to_owned();
        let exec = Execution::new(self.clone(), cwd.to_path_buf(), file.clone());
        let canvasBinding = self.buildMcpCanvas(cwd, connection, expectedCanvasId);
        let hasCanvas = canvasBinding.is_some();
        *exec.mcpCanvas.lock() = canvasBinding;

        let workbench = self.workbench()?;
        let science = self.science()?;
        let conf = self.settings()?;
        let memoryEnabled = crate::memory::parseSettingsConfig(&conf).enabled;
        let mut resources = self.resources(&ctx, cwd, &history, None, &policy, false)?;
        resources.profile = Profile::new(
            Platform::Desktop,
            ProfileEntry::Work {
                device: Device::Local,
                localClient: true,
                child: false,
                bridges: PageBridges {
                    canvas: hasCanvas,
                    question: false,
                    workbench: false,
                    harness: false,
                },
            },
            workbench,
            memoryEnabled,
        )
        .withScience(science);
        exec.setInherited(resources);
        let (tx, mut rx) = mpsc::channel(256);
        exec.setSink(tx);
        let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });

        let children = Arc::new(Children::new(
            exec.clone(),
            ctx,
            resolvedModelId.clone(),
            thinking.clone(),
        ));
        let delegation = Delegation::work(
            cwd.to_string_lossy().into_owned(),
            dir,
            file,
            json!({
                "modelId": resolvedModelId,
                "providerId": "newApi",
                "thinkingLevel": thinking
            }),
            hostTools,
            children,
        )
        .withTeams(teams);

        let home = std::env::home_dir().context("缺少用户主目录")?;
        let mut review = super::catalog::reviewContext(
            &self.data,
            &self.bots,
            self.bundleTools.as_deref(),
            &self.protectedRoots,
            &home,
            cwd,
        )?;
        review.mode = PermissionMode::Full;
        let target = RunTarget {
            sessionId: format!("mcp-team:{}", Uuid::new_v4()),
            runId: Uuid::new_v4().to_string(),
        };
        let approval = TurnApproval::new(ApprovalOptions {
            target,
            host: Arc::new(McpTeamApprovalHost { review }),
            policy,
            standing: None,
            question: None,
            ownerWords: vec![],
            profile: Profile::new(Platform::Desktop, ProfileEntry::Mcp, workbench, false),
            initialGuard: Default::default(),
        });
        let call = ToolCall {
            toolCallId: Uuid::new_v4().to_string(),
            name: "runTeam".into(),
            revision: 1,
            label: None,
            params: args,
        };
        approval
            .review(&call, cancel)
            .await
            .map_err(|e| anyhow!(e.to_string()))?;
        let approved = approval.take(&call).map_err(|e| anyhow!(e.to_string()))?;
        let out = delegation.execute(&approved, cancel.clone()).await;
        drop(exec);
        drain.abort();
        out
    }

    fn fallbackMcpModel(&self) -> Option<String> {
        let conf = self.settings().ok()?;
        let preferred = conf
            .pointer("/settings/agent/defaultModelId")
            .or_else(|| conf.pointer("/settings/defaultModelId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        preferred.map(str::to_owned)
    }

    /// 供原生 `/a2a/:name` 服务端启动一次内存团队运行实例（支持 `inputRequired` 续跑）。
    #[cfg_attr(not(feature = "work"), allow(dead_code))]
    pub(crate) async fn openA2aTeam(
        &self,
        name: &str,
        cwd: &Path,
        modelId: &str,
        thinkingLevel: Option<&str>,
    ) -> Result<crate::delegation::team::TeamRun> {
        let data = self.data.clone();
        let teamName = name.to_owned();
        let team = tokio::task::spawn_blocking(move || crate::registry::teams::openLocalTeam(&data, &teamName))
            .await??
            .context("团队不存在或已禁用")?;
        let ctx = mcpContext(None);
        let dir = self
            .history(cwd, ".agent/sessions", &ctx)
            .map_err(|e| anyhow!(e.message))?;
        let policy = Arc::new(BotPolicy::start()?);
        let history = History::newMemory(&cwd.to_string_lossy(), None)?;
        let file = format!("a2a-{}.jsonl", Uuid::new_v4());
        let exec = Execution::new(self.clone(), cwd.to_path_buf(), file.clone());

        let connSnapshot = self
            .pageControl
            .as_ref()
            .and_then(|pc| {
                pc.getConnection(None, Some(&cwd.to_string_lossy()))
                    .ok()
                    .flatten()
            });
        let canvasBinding = self.buildMcpCanvas(cwd, connSnapshot.as_ref(), None);
        let hasCanvas = canvasBinding.is_some();
        *exec.mcpCanvas.lock() = canvasBinding;

        let workbench = self.workbench()?;
        let science = self.science()?;
        let conf = self.settings()?;
        let memoryEnabled = crate::memory::parseSettingsConfig(&conf).enabled;
        let mut resources = self.resources(&ctx, cwd, &history, None, &policy, false)?;
        resources.profile = Profile::new(
            Platform::Desktop,
            ProfileEntry::Work {
                device: Device::Local,
                localClient: false,
                child: false,
                bridges: PageBridges {
                    canvas: hasCanvas,
                    question: false,
                    workbench: false,
                    harness: false,
                },
            },
            workbench,
            memoryEnabled,
        )
        .withScience(science);
        exec.setInherited(resources);
        let (tx, mut rx) = mpsc::channel(256);
        exec.setSink(tx);
        tokio::spawn(async move { while rx.recv().await.is_some() {} });

        let children = Arc::new(Children::new(
            exec,
            ctx,
            modelId.to_owned(),
            thinkingLevel.map(str::to_owned),
        ));
        let delegation = Delegation::work(
            cwd.to_string_lossy().into_owned(),
            dir,
            file,
            json!({
                "modelId": modelId,
                "providerId": "newApi",
                "thinkingLevel": thinkingLevel,
            }),
            Vec::new(),
            children,
        );
        crate::delegation::team::TeamRun::new(delegation, team)
    }
}

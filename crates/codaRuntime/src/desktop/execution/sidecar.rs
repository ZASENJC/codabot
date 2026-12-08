//! 桌面对话回合的旁路记忆提取接线（M4b）：判定适用回合、检测分支污点与向 `SidecarExtractor` 登记回合。

use super::*;

pub(super) struct SidecarPrepare<'a> {
    pub exec: &'a Execution,
    pub ctx: &'a RequestContext,
    pub profile: &'a crate::profile::Profile,
    pub req: Option<&'a TurnRequest>,
    pub isChildTurn: bool,
    pub emitter: &'a OutputHost,
    pub prevLeaf: Option<&'a str>,
}

pub(super) struct SidecarTurnPlan {
    store: Arc<crate::memory::MemoryStore>,
    context: crate::memory::MemoryContext,
    model: Arc<crate::model::BoundModel>,
    prevLeaf: Option<String>,
    sessionKey: String,
    scopeKey: String,
    sessionRelDir: String,
    sessionFileName: String,
    leaseClient: String,
}

impl SidecarTurnPlan {
    pub(super) fn prepare(input: SidecarPrepare<'_>) -> Option<Self> {
        let eligible = !input.exec.host.isMobile()
            && !input.isChildTurn
            && !crate::memory::isScienceWorkspaceDir(&input.exec.workspace)
            && input.profile.ownerContext()
            && input.profile.sender().owner
            && input.req.is_some_and(|r| r.background.is_none())
            && matches!(
                input.ctx.source,
                RequestSource::Local | RequestSource::Relay(_)
            )
            && !input.exec.file.starts_with("devices/")
            && !input.exec.file.starts_with("groups/");
        if !eligible {
            return None;
        }
        let (store, memCtx, boundModel) = input
            .emitter
            .extractionTuple()
            .filter(|(_, memCtx, _)| crate::memory::sidecar::isEligibleContext(memCtx))?;

        let prevLeaf = input.prevLeaf.map(str::to_owned);
        let sessionKey =
            crate::memory::normalizeSessionKey(&input.exec.workspace, &input.exec.file);
        let scopeKey = crate::memory::sidecar::primaryScopeKey(&memCtx);
        let (subDir, fileName) = input
            .exec
            .file
            .rsplit_once('/')
            .unwrap_or(("", &input.exec.file));
        let sessionRelDir = if subDir.is_empty() {
            ".agent/sessions".to_owned()
        } else {
            format!(".agent/sessions/{subDir}")
        };
        let leaseClient = input
            .exec
            .host
            .workspaceClient(&input.exec.workspace, input.ctx)
            .to_owned();

        Some(Self {
            store,
            context: memCtx,
            model: boundModel,
            prevLeaf,
            sessionKey,
            scopeKey,
            sessionRelDir,
            sessionFileName: fileName.to_owned(),
            leaseClient,
        })
    }

    pub(super) fn onTurnStarted(&self) {
        self.store.sidecar().notifyTurnStarted(&self.sessionKey);
    }

    /// `approvalTainted` 为本回合审批护栏的污点状态（含远程联调来信等初始护栏给定的污点），
    /// 与分支内工具结果扫描取或，二者任一成立即按污点回合推过游标。
    pub(super) fn finish(
        self,
        workspace: &Path,
        finished: &Result<History>,
        succeeded: bool,
        approvalTainted: bool,
    ) {
        if let Ok(finHistory) = finished {
            let endLeaf = finHistory.leaf().map(str::to_owned);
            let tainted =
                approvalTainted || turnBranchTainted(finHistory, self.prevLeaf.as_deref());
            if tainted || succeeded {
                self.store
                    .sidecar()
                    .registerTurn(crate::memory::SidecarTurnEnd {
                        store: self.store.clone(),
                        sessionKey: self.sessionKey,
                        scopeKey: self.scopeKey,
                        workspace: workspace.to_path_buf(),
                        sessionRelDir: self.sessionRelDir,
                        sessionFileName: self.sessionFileName,
                        leaseClient: self.leaseClient,
                        context: self.context,
                        model: self.model,
                        prevLeaf: self.prevLeaf,
                        endLeaf,
                        tainted,
                    });
            } else {
                self.store
                    .sidecar()
                    .resumeIdleTimerIfPending(&self.sessionKey);
            }
        } else {
            self.store
                .sidecar()
                .resumeIdleTimerIfPending(&self.sessionKey);
        }
    }
}

fn turnBranchTainted(history: &History, prevLeaf: Option<&str>) -> bool {
    let Ok(work) = history.work() else {
        return false;
    };
    let Ok(branch) = work.branch(history.leaf()) else {
        return false;
    };
    let startIdx = match prevLeaf {
        Some(prev) => match branch
            .iter()
            .rposition(|row| row["id"].as_str() == Some(prev))
        {
            Some(idx) => idx + 1,
            None => return false,
        },
        None => 0,
    };
    let mut callNames: HashMap<&str, &str> = HashMap::new();
    for &row in &branch[startIdx..] {
        if row["type"].as_str() == Some("message")
            && row["message"]["role"].as_str() == Some("assistant")
            && let Some(blocks) = row["message"]["content"].as_array()
        {
            for block in blocks {
                if block["type"].as_str() == Some("toolCall")
                    && let Some(callId) = block["id"]
                        .as_str()
                        .or_else(|| block["callId"].as_str())
                        .filter(|s| !s.is_empty())
                    && let Some(name) = block["name"].as_str().filter(|s| !s.is_empty())
                {
                    callNames.insert(callId, name);
                }
            }
        }
    }
    for &row in &branch[startIdx..] {
        if row["type"].as_str() != Some("message")
            || row["message"]["role"].as_str() != Some("toolResult")
        {
            continue;
        }
        let message = &row["message"];
        let callId = message["toolCallId"]
            .as_str()
            .or_else(|| message["callId"].as_str())
            .filter(|s| !s.is_empty());
        let Some(toolName) = message["toolName"]
            .as_str()
            .or_else(|| message["name"].as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| callId.and_then(|id| callNames.get(id).copied()))
        else {
            continue;
        };
        let details = message.get("details").cloned().unwrap_or(Value::Null);
        let isError = message["isError"].as_bool();
        let toolResult = coda_contracts::KernelToolResult {
            content: vec![],
            details: coda_contracts::KernelJson(details),
            is_error: isError,
        };
        if crate::approval::remoteTainted(toolName, &toolResult) {
            return true;
        }
    }
    false
}

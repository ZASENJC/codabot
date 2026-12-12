use super::*;
use crate::goal::{
    GoalTurnInput, goalErrorToTurn, goalRunningError, prepareGoalTransition,
    validateGoalStartInput,
};

fn isGroupBotFile(registry: &Value, file: &str) -> bool {
    registry["bots"].as_object().is_some_and(|bots| {
        bots.iter().any(|(name, meta)| {
            (name == file || name.eq_ignore_ascii_case(file)) && meta["members"].is_array()
        })
    })
}

/// 直接重新打开既存子会话时仍受原父链约束。只在同一已授权目录内读取文件名。
#[derive(Clone)]
pub(super) struct ParentRecovery {
    directory: HistoryDirectory,
    parent: String,
    applied: Arc<Mutex<crate::history::RecoveryGate>>,
}

impl ParentRecovery {
    pub(super) fn new(directory: &HistoryDirectory, parent: &str) -> Self {
        Self {
            directory: directory.clone(),
            parent: parent.to_owned(),
            applied: Default::default(),
        }
    }

    pub(super) fn check(&self) -> crate::history::Result<()> {
        let mut next = Some(self.parent.clone());
        let mut seen = HashSet::new();
        while let Some(path) = next {
            let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
            if !seen.insert(file.to_owned()) {
                return Err(KernelError("INVALID_SESSION_FILE"));
            }
            let (parent, gate) = self.directory.requireResolved(file)?;
            self.applied.lock().extend(gate);
            next = parent;
        }
        Ok(())
    }

    pub(super) fn checkReplay(&self, name: &str, params: &Value) -> crate::history::Result<()> {
        self.applied.lock().checkReplay(name, params)
    }
}

impl DesktopHost {
    /// 统一校验会话目标的来源、入口与顶层会话边界，供 `preflight`、`resolveHistory` 与 `runGoal` 共用。
    pub(super) fn ensureGoalEligible(
        &self,
        context: &RequestContext,
        workspace: &Path,
        file: &str,
        isBackground: bool,
        checkRelayBotName: bool,
    ) -> Result<(), TurnError> {
        if isBackground
            || matches!(context.source, RequestSource::Paired(_))
            || !context.localOwner
            || self.isMobile()
        {
            return Err(TurnError::forbidden(
                "会话目标仅支持桌面本机或同账号接力的顶层会话",
            ));
        }
        if file.is_empty() || file.contains('/') || file.contains('\\') {
            return Err(TurnError::forbidden("会话目标仅支持顶层会话"));
        }
        if self.isBotHome(workspace) {
            let registry = readJson(workspace, "bots.json").map_err(turnError)?;
            if isGroupBotFile(&registry, file) {
                return Err(TurnError::forbidden("群聊不支持会话目标"));
            }
            if checkRelayBotName && !matches!(context.source, RequestSource::Local) {
                self.botName(file, context).map_err(turnError)?;
            }
        }
        Ok(())
    }

    pub(super) fn preflightHistory(
        &self,
        request: &TurnRequest,
        workspace: &Path,
        file: &str,
    ) -> Result<(), TurnError> {
        let goal = request.input.goal.as_ref();
        if let Some(input) = goal {
            self.ensureGoalEligible(
                &request.context,
                workspace,
                file,
                request.background.is_some(),
                false,
            )?;
            if self.runs.get(workspace, file).is_some() {
                return Err(goalRunningError("对话正在进行中，请先停止当前回复"));
            }
            if let GoalTurnInput::Start { maxGoalRounds } = input {
                validateGoalStartInput(request.input.text(), *maxGoalRounds)
                    .map_err(|err| TurnError::bad(&err.to_string()))?;
            }
        } else if request.input.sessionFile.is_none()
            || request.input.append
            || file.contains('/')
            || self.runs.get(workspace, file).is_some()
        {
            // 正常插话可能碰到本轮仍在执行的工具。若转为新回合，持锁后还会复核。
            return Ok(());
        }
        let dir = HistoryDirectory::open(
            workspace
                .to_str()
                .ok_or_else(|| TurnError::bad("工作目录无效"))?,
            ".agent/sessions",
            self.workspaceClient(workspace, &request.context),
        )
        .map_err(turnError)?;
        let Some(input) = goal else {
            let parent = if let Some(entryId) = request.input.resendFrom.as_deref() {
                let work = dir.read(file).map_err(turnError)?.work;
                let leaf = work.lastLeaf();
                work.recoveryGate(leaf).map_err(turnError)?;
                work.resendAnchor(leaf, entryId).map_err(turnError)?;
                work.parentSession().map(str::to_owned)
            } else {
                match dir.requireResolved(file) {
                    Ok((parent, _)) => parent,
                    Err(KernelError("ENOENT")) => None,
                    Err(err) => return Err(turnError(err)),
                }
            };
            if let Some(parent) = parent {
                ParentRecovery::new(&dir, &parent).check().map_err(turnError)?;
            }
            return Ok(());
        };
        let currentGoal = match dir.read(file) {
            Ok(stored) => {
                if stored.work.parentSession().is_some() {
                    return Err(TurnError::forbidden("子会话不支持会话目标"));
                }
                let leaf = stored.work.lastLeaf();
                stored.work.recoveryGate(leaf).map_err(turnError)?;
                stored.work.sessionGoal(leaf).map_err(turnError)?
            }
            Err(KernelError("ENOENT")) => None,
            Err(err) => return Err(turnError(err)),
        };
        prepareGoalTransition(currentGoal, input, request.input.text(), String::new())
            .map_err(goalErrorToTurn)?;
        Ok(())
    }
}

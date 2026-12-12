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

    pub(super) fn preflightGoal(
        &self,
        request: &TurnRequest,
        workspace: &Path,
        file: &str,
        goalInput: &GoalTurnInput,
    ) -> Result<(), TurnError> {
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
        if let GoalTurnInput::Start { maxGoalRounds } = goalInput {
            validateGoalStartInput(request.input.text(), *maxGoalRounds)
                .map_err(|err| TurnError::bad(&err.to_string()))?;
        }
        let dir = HistoryDirectory::open(
            workspace
                .to_str()
                .ok_or_else(|| TurnError::bad("工作目录无效"))?,
            ".agent/sessions",
            self.workspaceClient(workspace, &request.context),
        )
        .map_err(turnError)?;
        let currentGoal = match dir.read(file) {
            Ok(stored) => {
                if stored.work.parentSession().is_some() {
                    return Err(TurnError::forbidden("子会话不支持会话目标"));
                }
                let branch = stored
                    .work
                    .branch(stored.work.lastLeaf())
                    .map_err(turnError)?;
                crate::goal::reduceGoal(&branch, stored.work.rows())
            }
            Err(KernelError("ENOENT")) => None,
            Err(err) => return Err(turnError(err)),
        };
        prepareGoalTransition(currentGoal, goalInput, request.input.text(), String::new())
            .map_err(goalErrorToTurn)?;
        Ok(())
    }
}

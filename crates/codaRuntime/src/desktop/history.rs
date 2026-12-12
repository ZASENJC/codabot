use super::*;
use crate::interactions::{PageChannel, PageKind};

#[async_trait]
impl ManagementHost for DesktopHost {
    fn interactions(&self) -> &Arc<Interactions> {
        &self.interactions
    }
    fn pageChannels(
        &self,
        context: &RequestContext,
        kind: PageKind,
    ) -> Vec<(PathBuf, Arc<PageChannel>)> {
        self.runs
            .lock()
            .values()
            .filter_map(DesktopHost::upgradeRun)
            .filter_map(|e| e.page(context, kind))
            .collect()
    }
    async fn resolveHistory(
        &self,
        context: &RequestContext,
        directory: &str,
        action: WorkAction,
        file: Option<&str>,
    ) -> Result<HistoryTarget, TurnError> {
        let workspace = self.resolveWorkspace(context, directory)?;
        let homeCanon = coda_core::path::canonicalizePath(&self.bots).ok();
        let isHome = homeCanon.as_ref().is_some_and(|h| {
            coda_core::path::isSameOrWithinPath(h, &workspace)
                && coda_core::path::isSameOrWithinPath(&workspace, h)
        });
        let paired = matches!(context.source, RequestSource::Paired(_));
        let mut subdir = ".agent/sessions";
        if paired
            && !isHome
            && homeCanon
                .as_ref()
                .is_some_and(|h| coda_core::path::isSameOrWithinPath(h, &workspace))
        {
            return Err(TurnError::forbidden("共享连接不能访问 Coda 内部目录"));
        }
        if matches!(action, WorkAction::GoalGet | WorkAction::GoalCancel) {
            let sessionFile = file.ok_or_else(|| TurnError::bad("缺少会话文件"))?;
            self.ensureGoalEligible(context, &workspace, sessionFile, false, true)?;
        }
        if isHome && !matches!(context.source, RequestSource::Local) {
            if matches!(action, WorkAction::Get) {
                let file = file.ok_or_else(|| TurnError::bad("缺少会话文件"))?;
                self.botName(file, context).map_err(turnError)?;
                if paired {
                    // 对齐旧 routes/agent/get.ts：配对设备首次查看未开聊 Bot 时先建立受限线程再读取。
                    let host = self.clone();
                    let home = workspace.clone();
                    let sessionFile = file.to_owned();
                    tokio::task::spawn_blocking(move || {
                        host.ensureRestrictedThreadSync(&home, &sessionFile)
                    })
                    .await
                    .map_err(turnError)??;
                    subdir = ".agent/sessions/devices";
                }
            } else if paired {
                return Err(TurnError::forbidden("共享连接不能修改 Coda 内部会话"));
            }
        }
        let dir = if matches!(
            action,
            WorkAction::Get
                | WorkAction::GoalGet
                | WorkAction::List
                | WorkAction::Answer
                | WorkAction::CanvasResult
                | WorkAction::Services
                | WorkAction::ServiceOutput
                | WorkAction::ServiceSessions
        ) {
            HistoryDirectory::open(
                workspace
                    .to_str()
                    .ok_or_else(|| TurnError::bad("无效工作区"))?,
                subdir,
                self.workspaceClient(&workspace, context),
            )
            .map_err(turnError)?
        } else {
            self.history(&workspace, subdir, context)?
        };
        Ok(HistoryTarget {
            workspace,
            directory: dir,
            file: file.map(str::to_owned),
        })
    }
    fn activeHistory(
        &self,
        target: &HistoryTarget,
        file: &str,
    ) -> Result<Option<ActiveHistory>, TurnError> {
        let rel = target.directory.threadName(file);
        let Some(exec) = self.active(&target.workspace, &rel) else {
            return Ok(None);
        };
        Ok(exec
            .activeSnapshot()
            .map_err(turnError)?
            .map(|(work, leaf, messages)| ActiveHistory {
                work,
                leaf,
                messages,
                goalRunning: exec.goalRunning(),
            }))
    }
    fn renameActive(
        &self,
        target: &HistoryTarget,
        file: &str,
        name: &str,
    ) -> Result<Option<String>, TurnError> {
        let rel = target.directory.threadName(file);
        let Some(writer) = self
            .active(&target.workspace, &rel)
            .and_then(|e| e.writer())
        else {
            return Ok(None);
        };
        writer
            .append(json!({"type":"session_info","name":name}))
            .map_err(turnError)?;
        Ok(Some(name.into()))
    }
    fn activeChildren(&self, target: &HistoryTarget) -> HashSet<String> {
        self.runs
            .lock()
            .iter()
            .filter(|((dir, _), e)| dir == &target.workspace && e.strong_count() > 0)
            .map(|((_, file), _)| file.clone())
            .collect()
    }
    fn beforeMutateGroupFile(&self, _target: &HistoryTarget, file: &str) -> Result<(), TurnError> {
        match self.existingGroupRooms() {
            Some(hub) => hub.releaseWriterForMutation(file),
            None => Ok(()),
        }
    }
    fn onSessionRenamed(&self, _target: &HistoryTarget, file: &str) {
        if let Some(hub) = self.existingGroupRooms() {
            hub.notifyRosterOrConfigChanged(file);
        }
    }
    fn onMessagesDeleted(&self, _target: &HistoryTarget, file: &str, deletedIds: &[String]) {
        if let Some(hub) = self.existingGroupRooms() {
            hub.onMessagesDeleted(file, deletedIds);
        }
    }
}

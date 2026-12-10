//! 工作台历史 HTTP 管理面。目录、配对设备映射和活动历史由唯一的回合宿主授权。
#![allow(non_snake_case)]

mod callbacks;
mod input;
pub mod single;
use crate::interactions::{Interactions, PageChannel, PageKind};
use crate::{
    dispatch::RequestContext,
    history::{
        DeleteTarget, ForkTarget, HistoryDirectory, Selection, WorkHistory,
        buildForkSnapshotFromRange, locateConversationForkRange,
    },
    turn::TurnError,
};
use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use coda_kernel::KernelError;
use serde_json::{Value, json};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkAction {
    List,
    Get,
    GoalGet,
    GoalCancel,
    Create,
    Rename,
    Archive,
    Message,
    Rewind,
    Fork,
    Answer,
    CanvasResult,
    WorkbenchResult,
    /// Harness 会话的后台服务：列表、查看输出、停止（仅本机主人页面）。
    Services,
    ServiceOutput,
    ServiceStop,
    /// 工程内挂着运行中后台服务的会话（Harness 左栏标记用，仅本机主人页面）。
    ServiceSessions,
}
impl WorkAction {
    pub(crate) fn lookup(method: &Method, path: &str) -> Option<Self> {
        #[cfg(feature = "bot")]
        if *method == Method::POST && path.eq_ignore_ascii_case("/api/bot/workbenchResult") {
            return Some(Self::WorkbenchResult);
        }
        if let Some(action) = [
            (Method::GET, "/api/agent/services", Self::Services),
            (
                Method::GET,
                "/api/agent/services/output",
                Self::ServiceOutput,
            ),
            (Method::POST, "/api/agent/services/stop", Self::ServiceStop),
            (
                Method::GET,
                "/api/agent/services/sessions",
                Self::ServiceSessions,
            ),
        ]
        .into_iter()
        .find(|(m, p, _)| m == method && p.eq_ignore_ascii_case(path))
        .map(|(_, _, a)| a)
        {
            return Some(action);
        }
        let (parent, action) = path.rsplit_once('/')?;
        if !parent.eq_ignore_ascii_case("/api/agent") {
            return None;
        }
        [
            (Method::POST, "answer", Self::Answer),
            (Method::POST, "canvasResult", Self::CanvasResult),
            (Method::GET, "list", Self::List),
            (Method::GET, "get", Self::Get),
            (Method::GET, "goal", Self::GoalGet),
            (Method::POST, "goal", Self::GoalCancel),
            (Method::POST, "create", Self::Create),
            (Method::PATCH, "rename", Self::Rename),
            (Method::PATCH, "archive", Self::Archive),
            (Method::DELETE, "message", Self::Message),
            (Method::POST, "rewind", Self::Rewind),
            (Method::POST, "fork", Self::Fork),
        ]
        .into_iter()
        .find(|(m, p, _)| m == method && p.eq_ignore_ascii_case(action))
        .map(|(_, _, a)| a)
    }
}

pub struct HistoryTarget {
    pub workspace: PathBuf,
    pub directory: HistoryDirectory,
    pub file: Option<String>,
}
pub struct ActiveHistory {
    pub work: WorkHistory,
    pub leaf: Option<String>,
    pub messages: Vec<Value>,
    /// 活动执行器是会话目标续跑循环；普通回合运行时目标不投影为运行中。
    pub goalRunning: bool,
}
#[async_trait]
pub trait ManagementHost: Send + Sync + 'static {
    fn interactions(&self) -> &Arc<Interactions>;
    fn pageChannels(
        &self,
        context: &RequestContext,
        kind: PageKind,
    ) -> Vec<(PathBuf, Arc<PageChannel>)>;
    /// 核对 workspace lease、共享根及 bot 登记，将已授权设备线程映射到独立的会话目录。
    async fn resolveHistory(
        &self,
        context: &RequestContext,
        directory: &str,
        action: WorkAction,
        file: Option<&str>,
    ) -> Result<HistoryTarget, TurnError>;
    /// 同一规范目录及物理会话，不能只按 basename 查询全局活动状态。
    fn activeHistory(
        &self,
        target: &HistoryTarget,
        file: &str,
    ) -> Result<Option<ActiveHistory>, TurnError>;
    fn renameActive(
        &self,
        target: &HistoryTarget,
        file: &str,
        name: &str,
    ) -> Result<Option<String>, TurnError>;
    fn activeChildren(&self, target: &HistoryTarget) -> HashSet<String>;
    /// 改写群聊会话文件前（改名、删消息、归档）的检查与写锁释放；群聊正在回复时返回 409。
    fn beforeMutateGroupFile(&self, _target: &HistoryTarget, _file: &str) -> Result<(), TurnError> {
        Ok(())
    }
    fn onSessionRenamed(&self, _target: &HistoryTarget, _file: &str) {}
    fn onMessagesDeleted(&self, _target: &HistoryTarget, _file: &str, _deletedIds: &[String]) {}
}

pub fn historyError(err: KernelError) -> TurnError {
    let (status, message) = match err.0 {
        "ENOENT" => (404, "会话不存在"),
        "UNKNOWN_LEAF" => (404, "所选会话分支不存在"),
        "INVALID_DELETE_TARGET" | "INVALID_REWIND_TARGET" | "INVALID_FORK_TARGET"
        | "INVALID_RESEND_TARGET" => (400, "消息不在当前对话中，请重新打开对话"),
        "EINVAL" | "INVALID_SESSION_DIRECTORY" | "INVALID_SESSION_FILE" | "ENOTDIR" => {
            (400, "会话文件无效")
        }
        "INVALID_SESSION_NAME" => (400, "会话名称无效"),
        "EACCES" => (403, "没有访问此会话的权限"),
        "HISTORY_READONLY" => (409, "历史记录只读，无法修改"),
        "leaseLost" | "leaseHeld" => (409, "工作区占用已变化，请重新打开工程"),
        "ESTALE" | "EBUSY" | "EEXIST" | "SESSION_BUSY" => {
            (409, "会话正在使用或已变化，请重新打开对话")
        }
        "EFBIG" => (413, "会话文件过大"),
        "TOO_MANY_LOCKS" => (429, "请求过于频繁"),
        _ => (500, "服务暂时不可用，请稍后再试"),
    };
    let mut error = TurnError::new(StatusCode::from_u16(status).unwrap(), message);
    if status != 500 {
        error.code = Some(err.0.into());
    }
    error
}

pub(crate) async fn handle(
    host: Arc<dyn ManagementHost>,
    action: WorkAction,
    context: &RequestContext,
    body: Value,
) -> Result<Value, TurnError> {
    if matches!(
        action,
        WorkAction::Answer | WorkAction::CanvasResult | WorkAction::WorkbenchResult
    ) {
        return callbacks::handle(host.as_ref(), action, context, &body).await;
    }
    if matches!(
        action,
        WorkAction::Services
            | WorkAction::ServiceOutput
            | WorkAction::ServiceStop
            | WorkAction::ServiceSessions
    ) && !(matches!(context.source, crate::dispatch::RequestSource::Local) && context.localOwner)
    {
        return Err(TurnError::forbidden(
            "后台服务只能在本机 Harness 页面查看或停止",
        ));
    }
    let request = input::Input::parse(action, &body)?;
    let target = host
        .resolveHistory(context, &request.directory, action, request.file.as_deref())
        .await?;
    tokio::task::spawn_blocking(move || execute(host.as_ref(), action, &target, request))
        .await
        .map_err(|_| {
            TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "服务暂时不可用，请稍后再试",
            )
        })?
}

fn execute(
    host: &dyn ManagementHost,
    action: WorkAction,
    target: &HistoryTarget,
    request: input::Input,
) -> Result<Value, TurnError> {
    if action == WorkAction::ServiceSessions {
        return Ok(json!({
            "sessions": crate::shell::services::runningSessions(&target.workspace),
        }));
    }
    let dir = &target.directory;
    if action == WorkAction::List {
        let mut failure = None;
        let items = dir.list(|file| match host.activeHistory(target, file) {
            Ok(active) => active.map(|v| v.work),
            Err(error) => {
                failure = Some(error);
                None
            }
        });
        if let Some(error) = failure {
            return Err(error);
        }
        return match items {
            Ok(items) => Ok(Value::Array(items)),
            Err(KernelError("ENOENT")) => Ok(json!([])),
            Err(e) => Err(historyError(e)),
        };
    }
    let children = host.activeChildren(target);
    if action == WorkAction::Create {
        let history = dir.createWork(None, None, None).map_err(historyError)?;
        let file = history
            .file()
            .ok_or_else(|| historyError(KernelError("EIO")))?;
        return detail(
            &history.work().map_err(historyError)?,
            file,
            history.leaf(),
            false,
            false,
            &children,
        );
    }
    let file = target
        .file
        .as_deref()
        .ok_or_else(|| TurnError::bad("会话文件无效"))?;
    match action {
        WorkAction::Get => {
            if let Some(active) = host.activeHistory(target, file)? {
                let leaf = request.leaf.as_deref().or(active.leaf.as_deref());
                let running = leaf == active.leaf.as_deref();
                let mut value = detail(
                    &active.work,
                    file,
                    leaf,
                    running,
                    active.goalRunning,
                    &children,
                )?;
                if running && let Some(messages) = value["messages"].as_array_mut() {
                    messages.extend(active.messages);
                }
                return Ok(value);
            }
            let stored = dir.read(file).map_err(historyError)?;
            detail(
                &stored.work,
                file,
                request.leaf.as_deref().or_else(|| stored.work.lastLeaf()),
                false,
                false,
                &children,
            )
        }
        WorkAction::GoalGet => {
            if let Some(active) = host.activeHistory(target, file)? {
                if active.work.parentSession().is_some() {
                    return Err(TurnError::forbidden("子会话不支持会话目标"));
                }
                let leaf = request.leaf.as_deref().or(active.leaf.as_deref());
                let running = active.goalRunning && leaf == active.leaf.as_deref();
                let goal = active
                    .work
                    .sessionGoal(leaf)
                    .map_err(historyError)?
                    .map(|record| crate::goal::projectGoal(&record, running));
                return Ok(json!({ "goal": goal }));
            }
            let stored = dir.read(file).map_err(historyError)?;
            if stored.work.parentSession().is_some() {
                return Err(TurnError::forbidden("子会话不支持会话目标"));
            }
            let leaf = request.leaf.as_deref().or_else(|| stored.work.lastLeaf());
            let goal = stored
                .work
                .sessionGoal(leaf)
                .map_err(historyError)?
                .map(|record| crate::goal::projectGoal(&record, false));
            Ok(json!({ "goal": goal }))
        }
        WorkAction::GoalCancel => {
            let goalId = request
                .goalId
                .as_deref()
                .ok_or_else(|| TurnError::bad("参数错误"))?;
            let revision = request
                .revision
                .ok_or_else(|| TurnError::bad("参数错误"))?;
            if request.goalAction.as_deref() != Some("cancel") {
                return Err(TurnError::bad("参数错误"));
            }
            let goalRunning = || crate::goal::goalRunningError("目标正在推进中，请先停止当前回复后再终止");
            if host.activeHistory(target, file)?.is_some() {
                return Err(goalRunning());
            }
            let mut history = dir.take(file, Selection::Last).map_err(|err| match err.0 {
                "EBUSY" | "SESSION_BUSY" => goalRunning(),
                _ => historyError(err),
            })?;
            let work = history.work().map_err(historyError)?;
            if work.parentSession().is_some() {
                return Err(TurnError::forbidden("子会话不支持会话目标"));
            }
            let Some(record) = work.sessionGoal(history.leaf()).map_err(historyError)? else {
                return Err(crate::goal::goalConflictError("目标状态已变更，请刷新后重试"));
            };
            let next = record
                .cancel(goalId, revision, crate::goal::nowIso())
                .map_err(crate::goal::goalErrorToTurn)?;
            history
                .appendHost(crate::goal::encodeGoalRow(
                    crate::goal::GoalEventKind::Cancelled,
                    crate::goal::GoalActor::Owner,
                    &next,
                ))
                .map_err(historyError)?;
            Ok(json!({ "goal": crate::goal::projectGoal(&next, false) }))
        }
        WorkAction::Rename => {
            let name = request
                .name
                .as_deref()
                .ok_or_else(|| TurnError::bad("会话名称无效"))?;
            if let Some(name) = host.renameActive(target, file, name)? {
                host.onSessionRenamed(target, file);
                return Ok(json!({"name":name}));
            }
            host.beforeMutateGroupFile(target, file)?;
            let mut history = dir.take(file, Selection::Last).map_err(historyError)?;
            history.rename(name).map_err(historyError)?;
            host.onSessionRenamed(target, file);
            Ok(json!({"name":history.work().map_err(historyError)?.summary(file)["name"]}))
        }
        WorkAction::Archive => {
            let archived = request
                .archived
                .ok_or_else(|| TurnError::bad("参数错误"))?;
            if host.activeHistory(target, file)?.is_some() {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "对话正在进行中，请等待结束后再归档",
                ));
            }
            host.beforeMutateGroupFile(target, file)?;
            let mut history = dir.take(file, Selection::Last).map_err(historyError)?;
            history.setArchived(archived).map_err(historyError)?;
            // 归档的会话不再出现在列表里，挂在它上面的后台服务一并停掉，不留看不见的进程。
            if archived {
                let owner = serviceOwner(target, file);
                std::thread::spawn(move || crate::shell::services::stopAll(&owner));
            }
            Ok(json!({
                "file": file,
                "archived": history.work().map_err(historyError)?.archived(),
            }))
        }
        WorkAction::Message => {
            let delete = match (&request.ids, &request.reply) {
                (Some(ids), None) => DeleteTarget::EntryIds(ids),
                (None, Some(reply)) => DeleteTarget::ReplyTo(reply),
                _ => return Err(TurnError::bad("请选择要删除的消息")),
            };
            host.beforeMutateGroupFile(target, file)?;
            let mut history = dir.take(file, Selection::Last).map_err(historyError)?;
            let beforeIds: std::collections::HashSet<String> = history
                .work()
                .map_err(historyError)?
                .rows()
                .iter()
                .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect();
            history.deleteMessages(delete).map_err(historyError)?;
            let workAfter = history.work().map_err(historyError)?;
            let afterIds: std::collections::HashSet<String> = workAfter
                .rows()
                .iter()
                .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_owned))
                .collect();
            let actualDeletedIds: Vec<String> = beforeIds.difference(&afterIds).cloned().collect();
            host.onMessagesDeleted(target, file, &actualDeletedIds);
            detail(
                &workAfter,
                file,
                history.leaf(),
                false,
                false,
                &children,
            )
        }
        WorkAction::Rewind => {
            let entryId = request
                .entryId
                .as_deref()
                .ok_or_else(|| TurnError::bad("请选择要回退的消息"))?;
            if host.activeHistory(target, file)?.is_some() {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "对话正在进行中，请先停止当前回复后再回退",
                ));
            }
            let mut history = dir.take(file, Selection::Last).map_err(historyError)?;
            if history.work().map_err(historyError)?.parentSession().is_some() {
                return Err(TurnError::forbidden("子会话不支持回退"));
            }
            history.rewindToBefore(entryId).map_err(historyError)?;
            detail(
                &history.work().map_err(historyError)?,
                file,
                history.leaf(),
                false,
                false,
                &children,
            )
        }
        WorkAction::Fork => {
            let forkTarget = match (request.entryId.as_deref(), request.reply.as_deref()) {
                (Some(entryId), None) => ForkTarget::EntryId(entryId),
                (None, Some(replyTo)) => ForkTarget::ReplyTo(replyTo),
                _ => return Err(TurnError::bad("请选择要创建分支的回复")),
            };
            if host.activeHistory(target, file)?.is_some() {
                return Err(TurnError::new(
                    StatusCode::CONFLICT,
                    "对话正在进行中，请等待结束后再创建分支",
                ));
            }
            let stored = dir.read(file).map_err(historyError)?;
            if stored.work.parentSession().is_some() {
                return Err(TurnError::forbidden("子会话不支持创建对话分支"));
            }
            let leaf = stored.work.lastLeaf();
            let branch = stored.work.branch(leaf).map_err(historyError)?;
            let range = locateConversationForkRange(&branch, forkTarget).map_err(historyError)?;
            let sourceDetail = stored.work.detail(file, leaf).map_err(historyError)?;
            let forkName = forkSessionName(sourceDetail["name"].as_str().unwrap_or_default());
            let initialRows = forkInitialRows(&branch, &range.entries, &forkName);
            let forked = dir
                .createForkedWork(&initialRows, |history| {
                    buildForkSnapshotFromRange(&range, |body| history.appendHostDeferred(body))?;
                    Ok(())
                })
                .map_err(historyError)?;
            let forkedFile = forked
                .file()
                .ok_or_else(|| historyError(KernelError("EIO")))?;
            detail(
                &forked.work().map_err(historyError)?,
                forkedFile,
                forked.leaf(),
                false,
                false,
                &children,
            )
        }
        WorkAction::Services => Ok(json!({
            "services": crate::shell::services::list(&serviceOwner(target, file)),
        })),
        WorkAction::ServiceOutput => {
            let id = request
                .id
                .as_deref()
                .ok_or_else(|| TurnError::bad("参数错误"))?;
            crate::shell::services::view(&serviceOwner(target, file), id)
                .ok_or_else(|| TurnError::new(StatusCode::NOT_FOUND, "后台服务不存在或已停止"))
        }
        WorkAction::ServiceStop => {
            let id = request
                .id
                .as_deref()
                .ok_or_else(|| TurnError::bad("参数错误"))?;
            crate::shell::services::stop(&serviceOwner(target, file), id)
                .ok_or_else(|| TurnError::new(StatusCode::NOT_FOUND, "后台服务不存在或已停止"))
        }
        _ => unreachable!(),
    }
}

fn forkSessionName(base: &str) -> String {
    let suffix = "（分支）";
    let trimmed = base.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'));
    let mut normalized = String::new();
    let mut inBreak = false;
    for ch in trimmed.chars() {
        if matches!(ch, '\r' | '\n') {
            if !inBreak {
                normalized.push(' ');
            }
            inBreak = true;
        } else {
            normalized.push(ch);
            inBreak = false;
        }
    }
    let source = if normalized.is_empty() {
        "新对话"
    } else {
        normalized.as_str()
    };
    let maxBase = 80usize.saturating_sub(suffix.encode_utf16().count());
    let mut prefix = String::new();
    let mut units = 0usize;
    for ch in source.chars() {
        let len = ch.len_utf16();
        if units + len > maxBase {
            break;
        }
        prefix.push(ch);
        units += len;
    }
    format!("{prefix}{suffix}")
}

fn forkInitialRows(branch: &[&Value], slice: &[&Value], name: &str) -> Vec<Value> {
    let validId = |s: &&str| !s.is_empty() && s.encode_utf16().count() <= 1024;
    let pickReasoning = |rows: &[&Value]| {
        rows.iter()
            .rev()
            .find(|r| r["type"] == "custom" && r["customType"] == "codaReasoning")
            .and_then(|r| r.get("data"))
            .filter(|v| v.is_object())
            .cloned()
    };
    let pickThinkingLevel = |rows: &[&Value]| {
        rows.iter()
            .rev()
            .find(|r| {
                (r["type"] == "custom" && r["customType"] == "codaReasoning")
                    || r["type"] == "thinking_level_change"
            })
            .and_then(|r| {
                if r["type"] == "custom" {
                    r["data"]["thinkingLevel"].as_str()
                } else {
                    r["thinkingLevel"].as_str()
                }
            })
            .map(str::trim)
            .filter(validId)
            .map(str::to_owned)
    };
    let pickModel = |rows: &[&Value]| -> Option<(String, String)> {
        if let Some(row) = rows.iter().rev().find(|r| r["type"] == "model_change")
            && let (Some(provider), Some(modelId)) = (
                row["provider"].as_str().filter(validId),
                row["modelId"].as_str().filter(validId),
            )
        {
            return Some((provider.to_owned(), modelId.to_owned()));
        }
        rows.iter()
            .rev()
            .find(|r| r["type"] == "message" && r["message"]["role"] == "assistant")
            .and_then(|r| {
                let provider = r["message"]["provider"].as_str().filter(validId)?;
                let modelId = r["message"]["model"].as_str().filter(validId)?;
                Some((provider.to_owned(), modelId.to_owned()))
            })
    };

    let reasoningData = pickReasoning(slice).or_else(|| pickReasoning(branch));
    let thinkingLevel = pickThinkingLevel(slice).or_else(|| pickThinkingLevel(branch));
    let model = pickModel(slice).or_else(|| pickModel(branch));

    let mut rows = Vec::new();
    if let Some(data) = reasoningData {
        rows.push(json!({
            "type": "custom",
            "customType": "codaReasoning",
            "data": data,
        }));
    } else {
        rows.push(json!({
            "type": "custom",
            "customType": "codaReasoning",
            "data": { "thinkingLevel": thinkingLevel },
        }));
    }
    rows.push(json!({ "type": "session_info", "name": name }));
    if let Some((provider, modelId)) = model {
        rows.push(json!({
            "type": "model_change",
            "provider": provider,
            "modelId": modelId,
        }));
    }
    if let Some(level) = thinkingLevel {
        rows.push(json!({
            "type": "thinking_level_change",
            "thinkingLevel": level,
        }));
    }
    rows
}

fn serviceOwner(target: &HistoryTarget, file: &str) -> crate::shell::services::Owner {
    crate::shell::services::Owner {
        workspace: target.workspace.clone(),
        file: file.to_owned(),
    }
}

fn detail(
    work: &WorkHistory,
    file: &str,
    leaf: Option<&str>,
    running: bool,
    goalRunning: bool,
    children: &HashSet<String>,
) -> Result<Value, TurnError> {
    let mut value = work
        .detailWithActivity(file, leaf, running, goalRunning, children)
        .map_err(historyError)?;
    let branch = work
        .branch(leaf)
        .map_err(historyError)?
        .into_iter()
        .cloned()
        .collect();
    let tokens = crate::context::contextTokens(crate::driver::snapshot(branch).view());
    let window = 262144;
    value["contextUsage"] = json!({"tokens":tokens,"contextWindow":window,"percent":tokens as f64*100.0/f64::from(window)});
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookupRecognizesRewindAndForkRoutes() {
        assert_eq!(
            WorkAction::lookup(&Method::POST, "/api/agent/rewind"),
            Some(WorkAction::Rewind)
        );
        assert_eq!(
            WorkAction::lookup(&Method::POST, "/api/agent/fork"),
            Some(WorkAction::Fork)
        );
        assert_eq!(WorkAction::lookup(&Method::GET, "/api/agent/rewind"), None);
        assert_eq!(WorkAction::lookup(&Method::GET, "/api/agent/fork"), None);
    }

    #[test]
    fn inputValidatesRewindAndForkPayloads() {
        let rewindOk = input::Input::parse(
            WorkAction::Rewind,
            &json!({
                "directory": "/tmp/ws",
                "sessionFile": "chat_1.jsonl",
                "entryId": "u1"
            }),
        )
        .expect("rewind payload");
        assert_eq!(rewindOk.entryId.as_deref(), Some("u1"));

        assert!(
            input::Input::parse(
                WorkAction::Rewind,
                &json!({ "directory": "/tmp/ws", "sessionFile": "chat_1.jsonl" }),
            )
            .is_err()
        );

        let forkByReply = input::Input::parse(
            WorkAction::Fork,
            &json!({
                "directory": "/tmp/ws",
                "sessionFile": "chat_1.jsonl",
                "replyTo": "u1"
            }),
        )
        .expect("fork by replyTo");
        assert_eq!(forkByReply.reply.as_deref(), Some("u1"));
        assert!(forkByReply.entryId.is_none());

        let forkByEntry = input::Input::parse(
            WorkAction::Fork,
            &json!({
                "directory": "/tmp/ws",
                "sessionFile": "chat_1.jsonl",
                "entryId": "a1"
            }),
        )
        .expect("fork by entryId");
        assert_eq!(forkByEntry.entryId.as_deref(), Some("a1"));
        assert!(forkByEntry.reply.is_none());

        assert!(
            input::Input::parse(
                WorkAction::Fork,
                &json!({
                    "directory": "/tmp/ws",
                    "sessionFile": "chat_1.jsonl",
                    "entryId": "a1",
                    "replyTo": "u1"
                }),
            )
            .is_err()
        );
        assert!(
            input::Input::parse(
                WorkAction::Fork,
                &json!({ "directory": "/tmp/ws", "sessionFile": "chat_1.jsonl" }),
            )
            .is_err()
        );
    }

    #[test]
    fn forkSessionNameTruncatesSafelyWithinUtf16Limit() {
        assert_eq!(forkSessionName("调试分支"), "调试分支（分支）");
        assert_eq!(forkSessionName("   "), "新对话（分支）");
        let longName = "测试".repeat(50);
        let formatted = forkSessionName(&longName);
        assert!(formatted.ends_with("（分支）"));
        assert!(formatted.encode_utf16().count() <= 80);
    }
}

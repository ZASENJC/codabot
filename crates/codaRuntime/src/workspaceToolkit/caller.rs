//! 协作空间工具的调用方（设计 workWorkspaceToolkitDesign §3）：执行器（`coda_work::executeWorkspaceTool`）只认
//! [`WorkspaceCaller`]。Coda 回合的授权卡走本回合页面提问通道；外部来源（本机 MCP 全局令牌、`coda_wst_` 授权会话、
//! ACP 注入）的授权卡走 Coda 桌面的协作空间外部授权收件箱，外部客户端自己的确认一律不算。
#![allow(non_snake_case, non_upper_case_globals)]

use super::grants::Grant;
use crate::approval::Asker;
use crate::workspaceCollab::{WorkspaceApprovalAsk, WorkspaceApprovals};
use async_trait::async_trait;
use coda_work::{
    WorkError, WorkResult, WorkspaceCallerBridge, WorkspaceLocalFile, WorkspaceOwnerCard, ownerCardAllow, ownerCardDeny,
};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

enum Channel {
    /// Coda 回合：本回合页面提问通道。
    Turn { asker: Option<Arc<dyn Asker>>, toolCallId: String },
    /// 外部来源：Coda 桌面外部授权收件箱。
    External { approvals: Arc<WorkspaceApprovals>, grant: Option<Arc<Grant>> },
}

pub(crate) struct WorkspaceCaller {
    label: String,
    actorId: String,
    channel: Channel,
    /// 本机文件读取范围；`None` 时拒绝读本机文件。
    localRoot: Option<PathBuf>,
}

impl WorkspaceCaller {
    /// 本机主人的 Coda 回合（Coda Bot / Work 浮窗 / Harness 回合）；本机文件范围为本回合工程目录。
    pub fn turn(asker: Option<Arc<dyn Asker>>, toolCallId: &str, localRoot: Option<PathBuf>) -> Self {
        Self {
            label: "Coda Bot".to_owned(),
            actorId: "codaBot".to_owned(),
            channel: Channel::Turn { asker, toolCallId: toolCallId.to_owned() },
            localRoot,
        }
    }

    /// 本机 MCP 全局令牌会话：授权卡进收件箱；没有授权目录，不能读本机文件（请改用 `coda_wst_` 授权）。
    pub fn globalMcp(approvals: Arc<WorkspaceApprovals>) -> Self {
        Self {
            label: "本机 MCP · 全局令牌".to_owned(),
            actorId: "localMcp".to_owned(),
            channel: Channel::External { approvals, grant: None },
            localRoot: None,
        }
    }

    /// `coda_wst_` 授权会话或 ACP 注入。
    pub fn granted(approvals: Arc<WorkspaceApprovals>, grant: Arc<Grant>) -> Self {
        Self {
            label: grant.sourceLabel(),
            actorId: format!("agent:{}", grant.grantId),
            localRoot: grant.localRoot.clone(),
            channel: Channel::External { approvals, grant: Some(grant) },
        }
    }
}

fn checkWithin(root: &Path, path: &str, maxBytes: usize) -> WorkResult<(PathBuf, String)> {
    let target = Path::new(path);
    if !target.is_absolute() {
        return Err(WorkError::bad("本机路径必须是绝对路径"));
    }
    let root = std::fs::canonicalize(root).map_err(|_| WorkError::forbidden("授权的本机目录已不存在"))?;
    let resolved = std::fs::canonicalize(target).map_err(|_| WorkError::bad(format!("本机路径不存在：{path}")))?;
    if !resolved.starts_with(&root) {
        return Err(WorkError::forbidden(format!("本机路径不在本次允许的目录内：{path}")));
    }
    let meta = std::fs::metadata(&resolved).map_err(|_| WorkError::bad(format!("无法读取本机文件：{path}")))?;
    if !meta.is_file() {
        return Err(WorkError::bad("只能读取普通文件"));
    }
    if meta.len() > maxBytes as u64 {
        return Err(WorkError::tooLarge(format!("文件超过 {} MiB 上限", maxBytes / 1024 / 1024)));
    }
    let fileName = resolved.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".to_owned());
    Ok((resolved, fileName))
}

#[async_trait]
impl WorkspaceCallerBridge for WorkspaceCaller {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn actorId(&self) -> String {
        self.actorId.clone()
    }

    fn isExternal(&self) -> bool {
        matches!(self.channel, Channel::External { .. })
    }

    fn workspaceAllowed(&self, workspaceId: &str) -> bool {
        match &self.channel {
            Channel::External { grant: Some(grant), .. } => grant.workspaceAllowed(workspaceId),
            _ => true,
        }
    }

    async fn confirmOwner(&self, card: WorkspaceOwnerCard, cancel: &CancellationToken) -> WorkResult<bool> {
        let options = vec![ownerCardAllow.to_owned(), ownerCardDeny.to_owned()];
        match &self.channel {
            Channel::External { approvals, grant } => {
                let revoked = grant.as_ref().map(|g| g.revoked.clone()).unwrap_or_default();
                let ask = WorkspaceApprovalAsk {
                    source: self.label.clone(),
                    toolName: card.toolName,
                    title: card.title,
                    question: card.question,
                    options,
                    toolArgs: card.toolArgs,
                };
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(WorkError::cancelled()),
                    _ = revoked.cancelled() => Err(WorkError::cancelled()),
                    choice = approvals.ask(ask) => Ok(choice? == ownerCardAllow),
                }
            }
            Channel::Turn { asker, toolCallId } => {
                let asker = asker
                    .as_ref()
                    .ok_or_else(|| WorkError::forbidden("当前对话没有可用的主人授权通道，该操作必须由主人在 Coda 桌面确认"))?;
                let request = json!({
                    "title": card.title,
                    "question": card.question,
                    "options": options,
                    "toolArgs": card.toolArgs,
                    "permission": true,
                });
                let answer = asker.ask(toolCallId, request, cancel).await.map_err(|msg| {
                    if cancel.is_cancelled() { WorkError::cancelled() } else { WorkError::badGateway(msg) }
                })?;
                if answer.get("skipped").and_then(serde_json::Value::as_bool) == Some(true) {
                    return Ok(false);
                }
                Ok(answer.get("answer").and_then(serde_json::Value::as_str) == Some(ownerCardAllow))
            }
        }
    }

    async fn readLocalFile(&self, path: &str, maxBytes: usize, cancel: &CancellationToken) -> WorkResult<WorkspaceLocalFile> {
        let root = self.localRoot.clone().ok_or_else(|| {
            WorkError::forbidden("当前来源没有允许的本机目录：Coda 回合请在工程目录内对话，外部 Agent 请使用设置了本机目录的协作空间授权")
        })?;
        let path = path.to_owned();
        let read = tokio::task::spawn_blocking(move || -> WorkResult<WorkspaceLocalFile> {
            let (resolved, fileName) = checkWithin(&root, &path, maxBytes)?;
            let bytes = std::fs::read(&resolved).map_err(|_| WorkError::bad(format!("无法读取本机文件：{path}")))?;
            if bytes.len() > maxBytes {
                return Err(WorkError::tooLarge("文件在读取过程中变大，超过上限"));
            }
            Ok(WorkspaceLocalFile { fileName, bytes })
        });
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(WorkError::cancelled()),
            res = read => res.map_err(|_| WorkError::internal("读取本机文件的任务异常结束"))?,
        }
    }

    fn noteUntrusted(&self, _toolName: &str) {
        if let Channel::External { grant: Some(grant), .. } = &self.channel {
            grant.markTainted();
        }
    }
}

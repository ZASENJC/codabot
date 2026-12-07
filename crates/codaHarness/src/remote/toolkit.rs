//! 外部授权收件箱（设计 harnessRemoteToolkitDesign §4、`T-D3`）：外部来源（ACP 会话、对外 MCP 授权）调用远程工具包时，
//! 需要主人授权的卡片只在 Coda 桌面的 Harness 页面弹出。卡片经远程事件流推送 `toolkit.approval`，
//! 主人在页面点选后经 `POST /api/harness/remote/toolkit/approvals/:approvalId` 作答；
//! 作答、调用取消或会话结束时推送 `toolkit.approvalResolved`。没有打开中的 Harness 事件流时直接拒绝，不挂起等待。
//! 外部客户端自己的确认（MCP elicitation、ACP 客户端自动批准）一律不经过这里，也不算主人授权。

use super::RemoteError;
use super::api::Event;
use super::stream::StreamRegistry;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::oneshot;

/// 同时待批的卡片上限：外部来源刷卡时直接拒绝，避免挤占主人的注意力。
const maxPending: usize = 20;
/// `toolArgs` 序列化后的展示上限（字节）；超出时只给截断后的文字。
const maxArgsBytes: usize = 16 * 1024;

/// 一张待批卡片（推送给页面的内容；不含任何凭据）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolkitApproval {
    pub approvalId: String,
    /// 来源，如「Antigravity 会话 · <目录名>」「外部 Agent · <授权名称>」。
    pub source: String,
    pub title: String,
    pub question: String,
    pub options: Vec<String>,
    /// 工具参数，供主人展开核对（超长时为截断后的文字）。
    pub toolArgs: Value,
    pub createdAt: u64,
}

/// 外部来源发起的一次授权询问。
pub struct ApprovalAsk {
    pub source: String,
    pub title: String,
    pub question: String,
    pub options: Vec<String>,
    pub toolArgs: Value,
}

struct Pending {
    approval: ToolkitApproval,
    reply: oneshot::Sender<String>,
}

pub struct ToolkitApprovals {
    streams: Arc<StreamRegistry>,
    pending: Mutex<HashMap<String, Pending>>,
}

/// 询问结束（作答、取消或调用方放弃）时撤下卡片。
struct Withdraw<'a> {
    owner: &'a ToolkitApprovals,
    approvalId: String,
    choice: Option<String>,
}

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        self.owner.pending.lock().remove(&self.approvalId);
        self.owner.streams.broadcast(Event::ToolkitApprovalResolved {
            approvalId: std::mem::take(&mut self.approvalId),
            choice: self.choice.take(),
        });
    }
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn boundedArgs(args: Value) -> Value {
    let text = serde_json::to_string(&args).unwrap_or_default();
    if text.len() <= maxArgsBytes {
        return args;
    }
    let mut end = maxArgsBytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Value::String(format!("{}…（参数过长，已截断显示）", &text[..end]))
}

impl ToolkitApprovals {
    pub(crate) fn new(streams: Arc<StreamRegistry>) -> Self {
        Self { streams, pending: Mutex::new(HashMap::new()) }
    }

    /// 是否有打开中的 Harness 页面能接住卡片。
    pub fn ownerPresent(&self) -> bool {
        self.streams.count() > 0
    }

    /// 弹卡并等待主人选择，返回所选项原文。没有页面时返回 `OWNER_UNAVAILABLE`；
    /// 丢弃返回的 future 即撤下卡片（调用取消、会话结束、授权吊销都走这条路）。
    pub async fn ask(&self, ask: ApprovalAsk) -> Result<String, RemoteError> {
        if !self.ownerPresent() {
            return Err(RemoteError::unavailable("OWNER_UNAVAILABLE", "需要主人授权，但 Coda 里没有打开中的 Harness 页面：请主人在 Coda 打开 Harness 后重试"));
        }
        let approvalId = uuid::Uuid::new_v4().simple().to_string();
        let approval = ToolkitApproval {
            approvalId: approvalId.clone(),
            source: ask.source,
            title: ask.title,
            question: ask.question,
            options: ask.options,
            toolArgs: boundedArgs(ask.toolArgs),
            createdAt: nowMs(),
        };
        let (reply, answer) = oneshot::channel();
        {
            let mut pending = self.pending.lock();
            if pending.len() >= maxPending {
                return Err(RemoteError::new(429, Some("TOO_MANY_APPROVALS"), "待主人处理的授权卡已过多，请稍后再试"));
            }
            pending.insert(approvalId.clone(), Pending { approval: approval.clone(), reply });
        }
        let mut withdraw = Withdraw { owner: self, approvalId, choice: None };
        self.streams.broadcast(Event::ToolkitApproval { approval });
        match answer.await {
            Ok(choice) => {
                withdraw.choice = Some(choice.clone());
                Ok(choice)
            }
            Err(_) => Err(RemoteError::unavailable("OWNER_UNAVAILABLE", "授权卡已撤下")),
        }
    }

    /// 页面作答：选项必须是卡片上列出的原文之一。
    pub fn answer(&self, approvalId: &str, choice: &str) -> Result<(), RemoteError> {
        let mut pending = self.pending.lock();
        let Some(item) = pending.get(approvalId) else {
            return Err(RemoteError::notFound("APPROVAL_NOT_FOUND", "授权卡已过期或已处理"));
        };
        if !item.approval.options.iter().any(|o| o == choice) {
            return Err(RemoteError::bad("无效的授权选项"));
        }
        let item = pending.remove(approvalId).expect("已核对存在");
        let _ = item.reply.send(choice.to_owned());
        Ok(())
    }

    /// 当前全部待批（按到达顺序）。
    pub fn list(&self) -> Vec<ToolkitApproval> {
        let mut items: Vec<ToolkitApproval> = self.pending.lock().values().map(|p| p.approval.clone()).collect();
        items.sort_by_key(|a| a.createdAt);
        items
    }

    /// 新开的事件流在 `hello` 后补发当前全部待批。
    pub(crate) fn replayTo(&self, streamId: &str) {
        for approval in self.list() {
            self.streams.sendTo(streamId, &Event::ToolkitApproval { approval });
        }
    }
}

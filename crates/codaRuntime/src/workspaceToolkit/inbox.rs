//! 协作空间外部授权收件箱（设计 workWorkspaceToolkitDesign §4）：外部来源（本机 MCP 全局令牌、`coda_wst_` 授权会话、
//! ACP 注入）调用强制授权卡工具时，卡片只在 Coda 桌面弹出。桌面页面经 `GET /api/workspace/toolkit/events` 订阅，
//! 主人点选后经 `POST /api/workspace/toolkit/approvals/answer` 作答；作答、调用取消或会话结束时推送撤卡事件。
//! 没有打开中的桌面订阅时直接拒绝（`OWNER_UNAVAILABLE`），不挂起等待；外部客户端自己的确认一律不算主人授权。
#![allow(non_snake_case, non_upper_case_globals)]

use coda_work::{WorkError, WorkResult};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{broadcast, oneshot};

/// 同时待批的卡片上限：外部来源刷卡时直接拒绝。
const maxPending: usize = 20;
/// `toolArgs` 序列化后的展示上限（字节）；超出时只给截断后的文字。
const maxArgsBytes: usize = 16 * 1024;
const eventCapacity: usize = 64;

/// 一张待批卡片（推送给桌面页面；不含任何凭据）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceApproval {
    pub approvalId: String,
    /// 来源，如「本机 MCP · 全局令牌」「外部 Agent · <授权名称>」「agy 会话 · <目录名>」。
    pub source: String,
    pub toolName: String,
    pub title: String,
    pub question: String,
    pub options: Vec<String>,
    pub toolArgs: Value,
    pub createdAt: u64,
}

pub struct WorkspaceApprovalAsk {
    pub source: String,
    pub toolName: String,
    pub title: String,
    pub question: String,
    pub options: Vec<String>,
    pub toolArgs: Value,
}

struct Pending {
    approval: WorkspaceApproval,
    reply: oneshot::Sender<String>,
}

pub struct WorkspaceApprovals {
    pending: Mutex<HashMap<String, Pending>>,
    events: broadcast::Sender<Value>,
    watchers: Arc<AtomicUsize>,
}

/// 一个桌面订阅；丢弃即离线（主人不在时外部询问直接拒绝）。
pub struct WatcherGuard(Arc<AtomicUsize>);

impl Drop for WatcherGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 询问结束（作答、取消或调用方放弃）时撤下卡片。
struct Withdraw<'a> {
    owner: &'a WorkspaceApprovals,
    approvalId: String,
}

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        self.owner.pending.lock().remove(&self.approvalId);
        let _ = self.owner.events.send(json!({ "type": "approvalResolved", "approvalId": self.approvalId }));
    }
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn clampArgs(args: Value) -> Value {
    match serde_json::to_string(&args) {
        Ok(text) if text.len() > maxArgsBytes => {
            let mut cut = maxArgsBytes;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            Value::String(format!("{}…（参数过长已截断）", &text[..cut]))
        }
        _ => args,
    }
}

impl Default for WorkspaceApprovals {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceApprovals {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(eventCapacity);
        Self { pending: Mutex::new(HashMap::new()), events, watchers: Arc::new(AtomicUsize::new(0)) }
    }

    /// 桌面页面订阅：返回在线守卫、事件接收端与当前全部待批（订阅后先补发）。
    pub fn subscribe(&self) -> (WatcherGuard, broadcast::Receiver<Value>, Vec<WorkspaceApproval>) {
        self.watchers.fetch_add(1, Ordering::AcqRel);
        let receiver = self.events.subscribe();
        (WatcherGuard(self.watchers.clone()), receiver, self.list())
    }

    pub fn ownerPresent(&self) -> bool {
        self.watchers.load(Ordering::Acquire) > 0
    }

    /// 等主人作答；返回所选选项。调用方 future 被丢弃时卡片随之撤下。
    pub async fn ask(&self, ask: WorkspaceApprovalAsk) -> WorkResult<String> {
        if !self.ownerPresent() {
            return Err(WorkError::conflict(
                "OWNER_UNAVAILABLE",
                "Coda 桌面没有打开，无法弹出主人授权卡；请在电脑上打开 Coda 后重试",
            ));
        }
        let approvalId = uuid::Uuid::new_v4().simple().to_string();
        let (tx, rx) = oneshot::channel();
        let approval = WorkspaceApproval {
            approvalId: approvalId.clone(),
            source: ask.source,
            toolName: ask.toolName,
            title: ask.title,
            question: ask.question,
            options: ask.options,
            toolArgs: clampArgs(ask.toolArgs),
            createdAt: nowMs(),
        };
        {
            let mut pending = self.pending.lock();
            if pending.len() >= maxPending {
                return Err(WorkError::new(429, "TOO_MANY_APPROVALS", "待主人处理的授权卡过多，请稍后再试"));
            }
            pending.insert(approvalId.clone(), Pending { approval: approval.clone(), reply: tx });
        }
        let _withdraw = Withdraw { owner: self, approvalId };
        let _ = self.events.send(json!({ "type": "approval", "approval": approval }));
        rx.await.map_err(|_| WorkError::cancelled())
    }

    /// 主人作答：选项须是卡片列出的之一。
    pub fn answer(&self, approvalId: &str, choice: &str) -> WorkResult<()> {
        let mut pending = self.pending.lock();
        let Some(item) = pending.get(approvalId) else {
            return Err(WorkError::notFound("授权卡不存在或已处理"));
        };
        if !item.approval.options.iter().any(|o| o == choice) {
            return Err(WorkError::bad("选项不在授权卡列出的范围内"));
        }
        if let Some(item) = pending.remove(approvalId) {
            let _ = item.reply.send(choice.to_owned());
        }
        Ok(())
    }

    pub fn list(&self) -> Vec<WorkspaceApproval> {
        let mut items: Vec<WorkspaceApproval> = self.pending.lock().values().map(|p| p.approval.clone()).collect();
        items.sort_by_key(|a| a.createdAt);
        items
    }
}

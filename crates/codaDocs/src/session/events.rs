//! 文档会话事件定义与多路复用广播总线（对应 `GET /api/docs/events` NDJSON 流）。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

const eventChannelCapacity: usize = 256;

/// 操作来源（区分人类交互与 Agent 工具调用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EventOrigin {
    Human,
    Agent,
}

/// 推送给前端的文档会话事件（序列化为单行 NDJSON）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DocEvent {
    Changed {
        sessionId: String,
        sessionVersion: u64,
        origin: EventOrigin,
        #[serde(skip_serializing_if = "Option::is_none")]
        toolCallId: Option<String>,
        affected: Vec<String>,
    },
    Saved {
        sessionId: String,
        revision: String,
    },
    ExternalChange {
        sessionId: String,
        sizeBytes: u64,
        mtime: u64,
    },
    Recalculated {
        sessionId: String,
        ranges: Vec<Value>,
    },
    WorkerLost {
        sessionId: String,
        reason: String,
    },
    WorkerRecovered {
        sessionId: String,
        reason: String,
    },
    Closed {
        sessionId: String,
        reason: String,
    },
}

impl DocEvent {
    pub fn sessionId(&self) -> &str {
        match self {
            Self::Changed { sessionId, .. }
            | Self::Saved { sessionId, .. }
            | Self::ExternalChange { sessionId, .. }
            | Self::Recalculated { sessionId, .. }
            | Self::WorkerLost { sessionId, .. }
            | Self::WorkerRecovered { sessionId, .. }
            | Self::Closed { sessionId, .. } => sessionId,
        }
    }
}

/// 单宿主共享的文档会话事件广播总线。
#[derive(Clone)]
pub struct DocEventBus {
    tx: broadcast::Sender<DocEvent>,
}

impl Default for DocEventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl DocEventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(eventChannelCapacity);
        Self { tx }
    }

    pub fn emit(&self, event: DocEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DocEvent> {
        self.tx.subscribe()
    }
}

//! 文档引擎统一错误类型：承载 HTTP 状态映射、机器错误码与面向用户的中文说明。

use serde::{Deserialize, Serialize};
use std::fmt;

/// 文档引擎错误；与白皮书 §2.5 及 `docs/codaDocsDesign.md` §4.1 保持一致。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocError {
    pub status: u16,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<serde_json::Value>>,
}

impl DocError {
    pub fn new(status: u16, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
            data: None,
        }
    }

    pub fn withData(mut self, data: serde_json::Value) -> Self {
        self.data = Some(Box::new(data));
        self
    }

    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, "BAD_REQUEST", message)
    }

    pub fn tooLarge(message: impl Into<String>) -> Self {
        Self::new(400, "TOO_LARGE", message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, "FORBIDDEN", message)
    }

    pub fn encrypted(message: impl Into<String>) -> Self {
        Self::new(403, "ENCRYPTED", message)
    }

    pub fn notFound(message: impl Into<String>) -> Self {
        Self::new(404, "NOT_FOUND", message)
    }

    pub fn conflict(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(409, code, message)
    }

    pub fn docFailed(name: &str, reason: impl fmt::Display) -> Self {
        Self::new(
            400,
            "DOC_EXTRACT_FAILED",
            format!("读取文档 {name} 失败：{reason}"),
        )
    }

    pub fn docFailedCoded(name: &str, code: &'static str, reason: impl fmt::Display) -> Self {
        Self::new(400, code, format!("读取文档 {name} 失败：{reason}"))
    }

    /// 宿主自身故障（子进程不可用、管道或信号量故障），对外统一 503 文案。
    pub fn unavailable() -> Self {
        Self::new(503, "SERVICE_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    }

    pub fn unavailableRetry(retryAfterMs: u64) -> Self {
        Self::unavailable().withData(serde_json::json!({ "retryAfterMs": retryAfterMs }))
    }

    pub fn cancelled() -> Self {
        Self::new(499, "CANCELLED", "操作已取消")
    }
}

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DocError {}

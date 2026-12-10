//! 错误映射框架：把授权、传输与上游错误统一成「状态码 + 稳定失败码 + 可直接给人看的中文消息」。
//! 消息只写固定文案，不带上游原文、路径与凭据（ACP 错误帧只带消息文字，设计 harnessDshDesign §5.9）。

use coda_core::{
    desktopAccount::DesktopAccountError, model::ModelError, offlineProviders::OfflineProviderError,
};
use coda_kernel::{KernelError, transport::proxyFailureStatus};

/// 流内错误里表示「输出达到上限被截断」的内部失败码：不当作错误，按 `max-tokens` 结束。
pub(super) const truncatedCode: &str = "MAX_TOKENS";

#[derive(Clone, Debug)]
pub(super) struct Failure {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub retryAfterMs: Option<u64>,
}

impl Failure {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), retryAfterMs: None }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, "INVALID_REQUEST", message)
    }
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(403, "MODEL_UNSUPPORTED", message)
    }
    pub fn busy() -> Self {
        Self { retryAfterMs: Some(1000), ..Self::new(429, "RATE_LIMIT", "同时进行的生成请求太多，请稍后再试") }
    }
    pub fn server(message: impl Into<String>) -> Self {
        Self::new(502, "SERVER", message)
    }

    /// 按 HTTP 状态归类（授权、代理与上游共用）。
    fn byStatus(status: u16) -> Self {
        match status {
            401 => Self::new(401, "AUTH", "尚未登录 Coda 账号，请在 Coda 里登录后重试"),
            402 => Self::new(402, "ACCOUNT_QUOTA", "Coda 账号额度不足，请到 Coda 账号页充值后重试"),
            403 | 404 | 409 => Self::unsupported("所选模型不可用，请重新选择"),
            408 | 504 => Self::new(504, "TIMEOUT", "模型响应超时，请稍后再试"),
            429 => Self { retryAfterMs: Some(2000), ..Self::new(429, "RATE_LIMIT", "模型请求过于频繁，请稍后再试") },
            400 | 413 | 422 => Self::invalid(format!("模型服务拒绝了这次请求（HTTP {status}）")),
            499 => Self::new(499, "ABORTED", "请求已取消"),
            500..=599 => Self::new(if status == 502 { 502 } else { 503 }, "SERVER", "模型服务暂时不可用，请稍后再试"),
            _ => Self::server(format!("模型服务返回了意外的状态（HTTP {status}）")),
        }
    }

    fn byKernel(code: &str) -> Option<Self> {
        Some(match code {
            "MODEL_GRANT_CHANGED" => Self::unsupported("登录账号或工程已变化，请重新选择模型"),
            "MODEL_OFFLINE" => Self::new(404, "MODEL_UNSUPPORTED", "模型已下线，请重选"),
            "ENDPOINT_NOT_SUPPORTED" => Self::invalid("该模型不支持当前协议"),
            "MODEL_GATEWAY_UNAVAILABLE" => Self::new(503, "SERVER", "Coda 模型网关暂时不可用，请稍后再试"),
            "MODEL_CONTEXT_LIMIT" => Self::new(400, "CONTEXT_WINDOW_EXCEEDED", "对话内容超出了所选模型的上下文上限"),
            "MODEL_VISION_UNSUPPORTED" | "MODEL_IMAGE_FORMAT" | "MODEL_IMAGE_ROLE" => {
                Self::new(400, "UNSUPPORTED_CONTENT", "所选模型不支持请求里的图片")
            }
            "MODEL_IMAGES_TOO_LARGE" => Self::new(400, "UNSUPPORTED_CONTENT", "请求里的图片总量过大"),
            "MODEL_THINKING_BUDGET" | "MODEL_RESPONSES_MIN_OUTPUT" => {
                Self::new(400, "INVALID_REQUEST", "输出预算过小，无法使用所选的思考强度")
            }
            "CANCELLED" => Self::byStatus(499),
            _ => return None,
        })
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        if let Some(failure) = error.downcast_ref::<Failure>() {
            return failure.clone();
        }
        if let Some(kernel) = error.downcast_ref::<KernelError>() {
            return Self::byKernel(kernel.0).unwrap_or_else(|| Self::server("模型调用失败"));
        }
        if let Some(model) = error.downcast_ref::<ModelError>() {
            return match model {
                ModelError::Denied => Self::unsupported("所选模型未开放、无权使用或不在当前目录的模型列表里，请重新选择"),
                ModelError::Conflict => Self::unsupported("工程绑定或登录账号与所选模型不一致，请重新选择"),
                ModelError::Invalid => Self::invalid("所选模型标识无效"),
                ModelError::Protocol => Self::server("上游模型返回了无法识别的协议"),
                other => Self::byStatus(other.status()),
            };
        }
        if let Some(account) = error.downcast_ref::<DesktopAccountError>() {
            return Self::byStatus(account.status());
        }
        if let Some(provider) = error.downcast_ref::<OfflineProviderError>() {
            return match provider.status() {
                503 => Self::new(503, "SERVER", "系统钥匙串暂时不可用，无法读取自定义供应商的密钥"),
                other => Self::byStatus(other),
            };
        }
        if let Some((status, _)) = proxyFailureStatus(&error) {
            return Self::byStatus(status.as_u16());
        }
        // ACT: 内核传输对「截断」「超时」「取消」只给中文文字、没有结构化类型，这里按固定文字识别；
        // codaKernel 改成结构化错误后，改为匹配类型。
        let text = error.to_string();
        if text.contains("输出被截断") {
            return Self::new(502, truncatedCode, "模型输出达到上限被截断");
        }
        if text.contains("流超时") {
            return Self::byStatus(504);
        }
        if text.contains("已取消") {
            return Self::byStatus(499);
        }
        if text.contains("拒绝生成") || text.contains("被过滤") {
            return Self::new(502, "CONTENT_REFUSED", "模型拒绝或过滤了这次输出");
        }
        if text.contains("JSON 无效") || text.contains("流顺序") || text.contains("流结束状态") || text.contains("没有返回内容") {
            return Self::new(502, "INVALID_RESPONSE", "上游模型返回了无法解析的响应");
        }
        Self::server("模型调用失败，请稍后再试")
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}

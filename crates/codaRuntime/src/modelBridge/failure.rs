//! 错误映射框架：把授权、传输与上游错误统一成「状态码 + 稳定失败码 + 可直接给人看的中文消息」。
//! 消息只写固定文案，不带上游原文、路径与凭据（ACP 错误帧只带消息文字，设计 harnessDshDesign §5.9）。

use coda_core::{
    desktopAccount::DesktopAccountError, model::ModelError, offlineProviders::OfflineProviderError,
};
use coda_kernel::{
    KernelError,
    transport::{TransportFailureKind, messageLimitCode, messageLimitHint, proxyFailureStatus, transportFailureKind},
};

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
            500..=599 => Self::new(if status == 502 { 502 } else { 503 }, "SERVER", format!("模型服务返回 HTTP {status}，请检查服务可用性或切换模型")),
            _ => Self::server(format!("模型服务返回了意外的状态（HTTP {status}）")),
        }
    }

    // 同一错误可能直接来自模型服务，也可能由本机代理转发。只使用已知的固定错误码。
    fn byService(status: u16, code: Option<&str>) -> Self {
        match code {
            Some("PROVIDER_VAULT_UNAVAILABLE") => Self::new(503, "SERVER", "系统钥匙串暂时不可用，无法读取自定义供应商的密钥"),
            Some("CREDENTIAL_NOT_FOUND" | "CREDENTIAL_INVALID") => Self::new(401, "AUTH", "模型凭据缺失或无效，请重新配置"),
            Some("PROVIDER_NOT_FOUND") => Self::unsupported("自定义供应商不可用，请检查是否已启用并重新选择模型"),
            Some("PROVIDER_URL_INVALID") => Self::invalid("自定义供应商地址无效，请检查接口地址"),
            Some("UPSTREAM_UNAVAILABLE") => Self::new(503, "SERVER", "无法连接模型服务，请检查网络和服务地址"),
            Some("MODEL_PROTOCOL") => Self::server("模型响应协议无法识别，请核对接口类型和流式支持"),
            _ => Self::byStatus(status),
        }
    }

    fn byKernel(code: &str) -> Option<Self> {
        if code == messageLimitCode {
            return Some(Self::invalid(messageLimitHint));
        }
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
            return Self::byKernel(kernel.0).unwrap_or_else(|| Self::server("内核无法处理当前请求，请核对模型能力或切换模型"));
        }
        if let Some(model) = error.downcast_ref::<ModelError>() {
            return match model {
                ModelError::Denied => Self::unsupported("所选模型未开放、无权使用或不在当前目录的模型列表里，请重新选择"),
                ModelError::Conflict => Self::unsupported("工程绑定或登录账号与所选模型不一致，请重新选择"),
                ModelError::Invalid => Self::invalid("所选模型标识无效"),
                other => Self::byService(other.status(), Some(other.code())),
            };
        }
        if let Some(account) = error.downcast_ref::<DesktopAccountError>() {
            return Self::byService(account.status(), Some(account.code()));
        }
        if let Some(provider) = error.downcast_ref::<OfflineProviderError>() {
            return Self::byService(provider.status(), Some(provider.code()));
        }
        if let Some((status, code)) = proxyFailureStatus(&error) {
            return Self::byService(status.as_u16(), code);
        }
        if let Some(kind) = transportFailureKind(&error) {
            return match kind {
                TransportFailureKind::OutputTruncated => Self::new(502, truncatedCode, "模型输出达到上限被截断"),
                TransportFailureKind::StreamTimeout | TransportFailureKind::StreamIdleTimeout => Self::byStatus(504),
                TransportFailureKind::ContentRefused => Self::new(502, "CONTENT_REFUSED", "模型拒绝或过滤了这次输出"),
                TransportFailureKind::InvalidStreamResponse => Self::new(502, "INVALID_RESPONSE", "模型流式响应不完整或无法解析，请核对接口类型与流式支持"),
            };
        }
        if error.is::<tokio::time::error::Elapsed>() {
            return Self::byStatus(504);
        }
        // 部分内核校验仍返回固定文字。只匹配已知值，不回显错误链或上游正文。
        match error.to_string().as_str() {
            "已取消" => Self::byStatus(499),
            "消息或工具数量无效" => Self::invalid("消息或工具数量超限，请减少启用的工具或新建对话"),
            "请求超过模型代理限制" | "消息内容过多" => Self::invalid("模型请求过大，请减少附件、历史消息或工具"),
            "不支持所选思考强度" => Self::invalid("模型不支持当前思考强度，请重新选择档位"),
            "模型未声明工具调用能力" => Self::unsupported("请切换到支持工具调用的文本模型"),
            "模型未返回 SSE" => Self::new(502, "INVALID_RESPONSE", "服务未返回 SSE 流，请核对接口地址、协议和流式支持"),
            _ => Self::server("无法完成模型请求，请核对模型配置、流式响应与工具调用支持，或切换模型"),
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}

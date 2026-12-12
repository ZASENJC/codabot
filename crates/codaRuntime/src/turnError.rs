//! 回合与执行器共享的错误类型及内核、存储、网关错误映射。
//! 保留业务码和上游状态，HTTP 响应与语言转换由入口层处理。
#![allow(non_snake_case)]
use axum::http::StatusCode;
use coda_core::storage::StorageError;
use coda_kernel::KernelError;

#[derive(Clone, Debug)]
pub struct TurnError {
    pub status: StatusCode,
    pub message: String,
    pub code: Option<String>,
}
impl std::fmt::Display for TurnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for TurnError {}
impl TurnError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
        }
    }
    pub(crate) fn bad(message: &str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    pub(crate) fn forbidden(message: &str) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }
    pub(crate) fn busy(message: &str) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }
    pub(crate) fn ended() -> Self {
        Self {
            code: Some("ENDED".into()),
            ..Self::busy("当前回复已结束，请重新发送")
        }
    }
    pub(crate) fn stopping() -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "服务正在停止")
    }
}

/// 保留内核发出的结构化错误代号、可选 HTTP 状态与原文，避免拼入字符串丢失机器可读的错误类型。
#[derive(Debug)]
pub struct KernelFailure {
    pub code: String,
    pub message: String,
    pub status: Option<u16>,
    pub noCharge: bool,
}
impl std::fmt::Display for KernelFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            f.write_str(&self.code)
        } else {
            f.write_str(&self.message)
        }
    }
}
impl std::error::Error for KernelFailure {}

/// 工具授权被拒或授权环节失败时内核结束本轮（与迁移前 Bun 路径一致：不把拒绝结果交回模型）。
/// 这是对主人的明确答复，不是服务故障：`code` 固定为内核代号，`message` 只带可给主人看的拒绝原因。
#[derive(Debug)]
pub struct ToolStopped {
    pub code: &'static str,
    pub message: String,
}
impl std::fmt::Display for ToolStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ToolStopped {}

pub(crate) fn turnError(error: impl Into<anyhow::Error>) -> TurnError {
    let error = error.into();
    if let Some(te) = error.downcast_ref::<TurnError>() {
        return te.clone();
    }
    if let Some(kind) = coda_kernel::transport::transportFailureKind(&error) {
        use coda_kernel::transport::TransportFailureKind;
        let (status, code, message) = match kind {
            TransportFailureKind::OutputTruncated => (
                StatusCode::BAD_GATEWAY,
                "MODEL_OUTPUT_TRUNCATED",
                "模型输出达到上限被截断，可发送「继续」让模型接着输出，或精简问题后重试",
            ),
            TransportFailureKind::StreamIdleTimeout => (
                StatusCode::GATEWAY_TIMEOUT,
                "MODEL_STREAM_TIMEOUT",
                "模型响应长时间无输出超时（超过 300 秒未收到新数据），请稍后重试或切换模型",
            ),
            TransportFailureKind::StreamTimeout => (
                StatusCode::GATEWAY_TIMEOUT,
                "MODEL_STREAM_TIMEOUT",
                "模型单次回复总时长超时（超过 60 分钟），请精简任务或切换模型重试",
            ),
            TransportFailureKind::ContentRefused => (
                StatusCode::BAD_GATEWAY,
                "MODEL_CONTENT_REFUSED",
                "模型拒绝或过滤了本次输出，请调整提示内容或切换模型重试",
            ),
            TransportFailureKind::InvalidStreamResponse => (
                StatusCode::BAD_GATEWAY,
                "MODEL_INVALID_RESPONSE",
                "模型返回了不完整或无法解析的响应，请稍后重试或切换模型",
            ),
        };
        return TurnError {
            status,
            message: message.into(),
            code: Some(code.into()),
        };
    }
    let proxy = coda_kernel::transport::proxyFailureStatus(&error);
    let kernelFailure = error.downcast_ref::<KernelFailure>();
    let code = error
        .downcast_ref::<KernelError>()
        .map(|e| e.0)
        .or_else(|| error.downcast_ref::<StorageError>().map(StorageError::code))
        .or_else(|| {
            error
                .downcast_ref::<ToolStopped>()
                .map(|e| e.code)
        })
        .or_else(|| kernelFailure.map(|e| e.code.as_str()));
    if let Some(recovery) = [
        "TOOL_RECOVERY_REQUIRED",
        "TOOL_RECOVERY_CONFLICT",
        "TOOL_ALREADY_APPLIED",
    ]
    .into_iter()
    .find(|value| Some(*value) == code)
    {
        return historyError(KernelError(recovery));
    }
    let status = match code {
        // 授权被拒是对主人的答复，原因随消息返回；授权环节失败则是本轮状态已变化。
        Some("TOOL_DENIED") => 403,
        Some("TOOL_REVIEW" | "REQUEST_LIMIT") => 409,
        Some("ENOENT" | "MODEL_OFFLINE") => 404,
        Some(
            "EEXIST"
            | "ESTALE"
            | "EBUSY"
            | "LEASE_HELD"
            | "LEASE_LOST"
            | "leaseHeld"
            | "leaseLost"
            | "HISTORY_READONLY"
            | "MODEL_GRANT_CHANGED"
            | "SESSION_BUSY"
            | "DUPLICATE_RUN"
            | "EMPTY_SESSION"
            | "INCOMPLETE_TOOL_TURN",
        ) => 409,
        Some("EACCES" | "EPERM") => 403,
        Some(
            "EINVAL"
            | "INVALID_RESEND_TARGET"
            | "INVALID_SESSION_FILE"
            | "INVALID_MEDIA_PATH"
            | "UNSUPPORTED_SYSTEM_HISTORY"
            | "ENDPOINT_NOT_SUPPORTED"
            | "MODEL_CONTEXT_LIMIT"
            | "MODEL_RESPONSES_MIN_OUTPUT"
            | "MODEL_THINKING_BUDGET"
            | "MODEL_VISION_UNSUPPORTED"
            | "MODEL_IMAGE_FORMAT"
            | "MODEL_IMAGE_ROLE",
        ) => 400,
        Some("EFBIG" | "MODEL_IMAGES_TOO_LARGE" | "SESSION_TOO_LARGE") => 413,
        Some("upstream_rate_limited" | "rate_limited" | "too_many_concurrent_requests") => 429,
        Some("ABORTED" | "CANCELLED") => 499,
        Some("ENOSPC") => 507,
        Some("EIO" | "SESSION_WRITE") => 500,
        Some("MODEL_STREAM_TIMEOUT") => 504,
        Some(
            "INVALID_TOOL_ARGUMENTS"
            | "UNDECLARED_TOOL"
            | "MODEL_COMPLETE"
            | "MODEL_OUTPUT_TRUNCATED"
            | "MODEL_CONTENT_REFUSED"
            | "MODEL_INVALID_RESPONSE"
            | "EMBEDDED_ENGINE"
            | "KERNEL_WORKER",
        ) => 502,
        _ => error
            .downcast_ref::<StorageError>()
            .map(StorageError::status)
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::model::ModelError>()
                    .map(|e| e.status())
            })
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::desktopAccount::DesktopAccountError>()
                    .map(|e| e.status())
            })
            .or_else(|| {
                error
                    .downcast_ref::<coda_core::offlineProviders::OfflineProviderError>()
                    .map(|e| e.status())
            })
            .or_else(|| kernelFailure.and_then(|e| e.status))
            .or_else(|| proxy.map(|(s, _)| s.as_u16()))
            .unwrap_or(503),
    };
    let kernelMessage = kernelFailure
        .map(|e| e.message.trim())
        .filter(|s| !s.is_empty());
    let proxyDetail = coda_kernel::transport::proxyFailureDetail(&error);
    let resolvedCode = code.or_else(|| proxyDetail.and_then(|d| d.code));
    let message = match resolvedCode {
        Some("REQUEST_LIMIT") => format!(
            "本轮已连续请求模型 {} 次仍未做完，先停在这里；发送「继续」可接着做",
            crate::goalState::maxRequestsPerRound
        ),
        Some("MODEL_COMPLETE") => "模型生成过程中断，请稍后重试或切换模型".into(),
        Some("MODEL_OUTPUT_TRUNCATED") => kernelMessage.map(str::to_owned).unwrap_or_else(|| {
            "模型输出达到上限被截断，可发送「继续」让模型接着输出，或精简问题后重试".into()
        }),
        Some("MODEL_STREAM_TIMEOUT") => kernelMessage.map(str::to_owned).unwrap_or_else(|| {
            "模型响应长时间无输出超时（超过 300 秒未收到新数据），请稍后重试或切换模型".into()
        }),
        Some("MODEL_CONTENT_REFUSED") => kernelMessage
            .map(str::to_owned)
            .unwrap_or_else(|| "模型拒绝或过滤了本次输出，请调整提示内容或切换模型重试".into()),
        Some("MODEL_INVALID_RESPONSE") => kernelMessage
            .map(str::to_owned)
            .unwrap_or_else(|| "模型返回了不完整或无法解析的响应，请稍后重试或切换模型".into()),
        Some("ENOSPC") => kernelMessage
            .filter(|s| *s != "ENOSPC")
            .map(str::to_owned)
            .unwrap_or_else(|| "磁盘空间不足，无法写入会话文件。".into()),
        Some("EIO" | "SESSION_WRITE") => kernelMessage
            .filter(|s| !matches!(*s, "EIO" | "SESSION_WRITE"))
            .map(str::to_owned)
            .unwrap_or_else(|| "写入会话文件失败，请检查磁盘状态后重试。".into()),
        Some("INVALID_MEDIA_PATH") => kernelMessage
            .filter(|s| *s != "INVALID_MEDIA_PATH")
            .map(str::to_owned)
            .unwrap_or_else(|| {
                "会话中的媒体引用路径无效或越出工作区，已拒绝读取。请保留原会话并新建对话。".into()
            }),
        Some("UNSUPPORTED_SYSTEM_HISTORY") => {
            "会话仅可读取（旧会话的系统提示分段或工具声明格式无法完整回放）。请新建会话继续。"
                .into()
        }
        Some("MODEL_CONTEXT_LIMIT") => {
            "当前对话已达到所选模型的上下文上限。请压缩对话、新建对话或选择更大窗口的模型".into()
        }
        Some("MODEL_RESPONSES_MIN_OUTPUT") => {
            "所选协议至少需要 16 个输出 token，请提高输出上限或压缩对话".into()
        }
        Some("MODEL_THINKING_BUDGET") => {
            "剩余输出预算不足以启用思考，请关闭思考、压缩对话或提高输出上限".into()
        }
        Some("MODEL_VISION_UNSUPPORTED") => {
            "所选模型未声明图像输入能力，请选择支持图片的模型或新建纯文字对话".into()
        }
        Some("MODEL_IMAGE_FORMAT") => {
            "该格式不能作为模型图片输入，请改用 PNG、JPEG、WebP 或 GIF".into()
        }
        Some("MODEL_IMAGES_TOO_LARGE") => "本轮图片超过请求大小上限，请减少图片或新建对话".into(),
        Some("MODEL_IMAGE_ROLE") => "仅支持用户消息或工具结果中的图片".into(),
        Some("INVALID_TOOL_ARGUMENTS" | "UNDECLARED_TOOL") => {
            "模型返回了无效的工具调用，请重试或切换模型".into()
        }
        Some("MODEL_OFFLINE") => "模型已下线，请重选".into(),
        Some("ENDPOINT_NOT_SUPPORTED") => "该模型不支持当前协议".into(),
        _ => {
            if let Some(msg) = kernelMessage
                .filter(|s| kernelFailure.is_some_and(|kf| kf.status.is_some()) || !s.is_ascii())
            {
                msg.to_owned()
            } else {
                let mapped = coda_core::desktopAccount::mapGatewayErrorMessage(
                    status,
                    resolvedCode,
                    proxyDetail.and_then(|d| d.message),
                    proxyDetail.and_then(|d| d.retryAfterSecs),
                );
                if proxyDetail.is_some() && status >= 500 {
                    match mapped {
                        Some(msg)
                            if msg != "服务暂时不可用，请稍后再试"
                                && msg != "模型上游暂时异常，请稍后再试" =>
                        {
                            if msg.contains(&format!("HTTP {status}")) {
                                msg
                            } else {
                                format!("{msg}（HTTP {status}），请稍后重试或切换模型")
                            }
                        }
                        _ => format!("模型服务暂时异常（HTTP {status}），请稍后重试或切换模型"),
                    }
                } else {
                    // 本地写盘与读取历史失败也可能是 503，只有带状态码的模型失败才提示更换模型。
                    let modelFailure = kernelFailure.is_some_and(|kf| kf.status.is_some());
                    mapped.unwrap_or_else(|| {
                        if status >= 500 && modelFailure {
                            format!("模型服务暂时异常（HTTP {status}），请稍后重试或切换模型")
                        } else if status >= 500 {
                            "服务暂时不可用，请稍后再试".into()
                        } else {
                            error.to_string()
                        }
                    })
                }
            }
        }
    };
    TurnError {
        status: StatusCode::from_u16(status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        message,
        code: resolvedCode.map(str::to_owned),
    }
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
        "TOOL_RECOVERY_REQUIRED" => (409, "上次工具执行结果待核实，请主人核实后再继续"),
        "TOOL_RECOVERY_CONFLICT" => (409, "核实记录已变化，请刷新会话后重试"),
        "TOOL_ALREADY_APPLIED" => (409, "该操作已核实生效，请从核实后的消息继续或新建会话"),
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

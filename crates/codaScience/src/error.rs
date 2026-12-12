use coda_core::{origin::ResolvePublicError, storage::StorageError};
use std::{fmt, io};

pub type ScienceResult<T> = Result<T, ScienceError>;

#[derive(Debug, Clone)]
pub struct ScienceError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl ScienceError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn bad(message: impl Into<String>) -> Self {
        Self::new(400, "INVALID_INPUT", message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, "FORBIDDEN", message)
    }

    pub fn notFound(message: impl Into<String>) -> Self {
        Self::new(404, "NOT_FOUND", message)
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(409, code, message)
    }

    pub fn tooLarge(message: impl Into<String>) -> Self {
        Self::new(413, "PAYLOAD_TOO_LARGE", message)
    }

    pub fn rateLimited(message: impl Into<String>) -> Self {
        Self::new(429, "RATE_LIMITED", message)
    }

    pub fn badGateway(message: impl Into<String>) -> Self {
        Self::new(502, "BAD_GATEWAY", message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(503, "SERVICE_UNAVAILABLE", message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(504, "TIMEOUT", message)
    }

    pub fn cancelled() -> Self {
        Self::new(499, "CANCELLED", "操作已取消")
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, "INTERNAL_ERROR", message)
    }
}

impl fmt::Display for ScienceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}:{}] {}", self.status, self.code, self.message)
    }
}

impl std::error::Error for ScienceError {}

impl From<StorageError> for ScienceError {
    fn from(err: StorageError) -> Self {
        if matches!(err, StorageError::NotFound)
            || matches!(&err, StorageError::Io(ioErr) if ioErr.kind() == io::ErrorKind::NotFound)
        {
            return Self::notFound("找不到目标文件或目录");
        }
        let message = match err {
            StorageError::Lost => "工程已被其他客户端占用，本次写入被拒绝".to_owned(),
            StorageError::Held => "工程正在被其他客户端编辑".to_owned(),
            StorageError::Busy => "目标文件正在读写队列中等待，请稍后重试".to_owned(),
            StorageError::Forbidden => "拒绝访问越界路径或符号链接".to_owned(),
            StorageError::NotFound => "找不到目标文件或目录".to_owned(),
            StorageError::AlreadyExists => "目标文件或目录已存在".to_owned(),
            StorageError::TooLarge => "文件大小超过安全上限".to_owned(),
            StorageError::Stale => "文件已被修改，校验和冲突".to_owned(),
            StorageError::Invalid => "路径或参数格式无效".to_owned(),
            StorageError::TooManyLocks => "并发读写锁数量达到上限".to_owned(),
            StorageError::Io(ref ioErr) => format!("文件存储失败：{ioErr}"),
        };
        Self::new(err.status(), err.code(), message)
    }
}

impl From<io::Error> for ScienceError {
    fn from(err: io::Error) -> Self {
        StorageError::from(err).into()
    }
}

impl From<rusqlite::Error> for ScienceError {
    fn from(err: rusqlite::Error) -> Self {
        Self::internal(format!("本地数据库错误：{err}"))
    }
}

impl From<serde_json::Error> for ScienceError {
    fn from(err: serde_json::Error) -> Self {
        Self::bad(format!("JSON 解析失败：{err}"))
    }
}

impl From<serde_yaml_ng::Error> for ScienceError {
    fn from(err: serde_yaml_ng::Error) -> Self {
        Self::bad(format!("YAML 格式解析失败：{err}"))
    }
}

impl From<ResolvePublicError> for ScienceError {
    fn from(err: ResolvePublicError) -> Self {
        match err {
            ResolvePublicError::Forbidden => Self::forbidden("目标地址不是合法的公网地址"),
            ResolvePublicError::Unavailable(msg) | ResolvePublicError::DohUnavailable(msg) => {
                Self::unavailable(msg)
            }
        }
    }
}

impl From<url::ParseError> for ScienceError {
    fn from(err: url::ParseError) -> Self {
        Self::bad(format!("URL 格式无效：{err}"))
    }
}

impl From<coda_docs::error::DocError> for ScienceError {
    fn from(err: coda_docs::error::DocError) -> Self {
        match err.code.as_str() {
            "TOO_LARGE" => Self::tooLarge(err.message),
            "CANCELLED" => Self::cancelled(),
            _ if err.status == 403 => Self::forbidden(err.message),
            _ if err.status == 503 => Self::unavailable(err.message),
            _ if err.status >= 500 => Self::internal(err.message),
            _ => Self::bad(err.message),
        }
    }
}

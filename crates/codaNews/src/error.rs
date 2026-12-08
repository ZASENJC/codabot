use coda_core::{origin::ResolvePublicError, storage::StorageError};
use std::{fmt, io};

pub type NewsResult<T> = Result<T, NewsError>;

#[derive(Debug, Clone)]
pub struct NewsError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

impl NewsError {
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

    pub fn invalidUrl(message: impl Into<String>) -> Self {
        Self::new(400, "INVALID_URL", message)
    }

    pub fn invalidQuery(message: impl Into<String>) -> Self {
        Self::new(400, "INVALID_QUERY", message)
    }

    pub fn feedInvalid(message: impl Into<String>) -> Self {
        Self::new(400, "FEED_INVALID", message)
    }

    pub fn opmlInvalid(message: impl Into<String>) -> Self {
        Self::new(400, "OPML_INVALID", message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(403, "FORBIDDEN", message)
    }

    pub fn ssrfBlocked(message: impl Into<String>) -> Self {
        Self::new(403, "SSRF_BLOCKED", message)
    }

    pub fn notFound(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(404, code, message)
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(409, code, message)
    }

    pub fn tooLarge(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(413, code, message)
    }

    pub fn rateLimited(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(429, code, message)
    }

    pub fn cancelled() -> Self {
        Self::new(499, "CANCELLED", "操作已取消")
    }

    pub fn badGateway(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(502, code, message)
    }

    pub fn unavailable(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(503, code, message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(504, "TIMEOUT", message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(500, "INTERNAL_ERROR", message)
    }
}

impl fmt::Display for NewsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}:{}] {}", self.status, self.code, self.message)
    }
}

impl std::error::Error for NewsError {}

impl From<StorageError> for NewsError {
    fn from(err: StorageError) -> Self {
        if matches!(err, StorageError::NotFound)
            || matches!(&err, StorageError::Io(ioErr) if ioErr.kind() == io::ErrorKind::NotFound)
        {
            return Self::notFound("NOT_FOUND", "找不到目标文件或目录");
        }
        let message = match err {
            StorageError::Lost => "目标路径已被其他客户端占用",
            StorageError::Held => "目标路径正在被其他客户端编辑",
            StorageError::Busy => "本地存储正在读写队列中等待，请稍后重试",
            StorageError::Forbidden => "拒绝访问越界路径或符号链接",
            StorageError::NotFound => "找不到目标文件或目录",
            StorageError::AlreadyExists => "目标文件或目录已存在",
            StorageError::TooLarge => "文件大小超过安全上限",
            StorageError::Stale => "文件已被修改，校验和冲突",
            StorageError::Invalid => "路径或参数格式无效",
            StorageError::TooManyLocks => "并发读写锁数量达到上限",
            StorageError::Io(ref ioErr) => return Self::unavailable("DB_UNAVAILABLE", format!("文件存储失败：{ioErr}")),
        };
        Self::new(err.status(), err.code(), message)
    }
}

impl From<io::Error> for NewsError {
    fn from(err: io::Error) -> Self {
        StorageError::from(err).into()
    }
}

impl From<rusqlite::Error> for NewsError {
    fn from(err: rusqlite::Error) -> Self {
        if let rusqlite::Error::SqliteFailure(inner, _) = &err
            && inner.code == rusqlite::ErrorCode::ConstraintViolation
        {
            return Self::conflict("SOURCE_EXISTS", "该订阅源地址已存在");
        }
        Self::unavailable("DB_UNAVAILABLE", format!("本地资讯数据库错误：{err}"))
    }
}

impl From<serde_json::Error> for NewsError {
    fn from(err: serde_json::Error) -> Self {
        Self::bad(format!("JSON 解析失败：{err}"))
    }
}

impl From<ResolvePublicError> for NewsError {
    fn from(err: ResolvePublicError) -> Self {
        match err {
            ResolvePublicError::Forbidden => Self::ssrfBlocked("目标地址不是合法的公网地址"),
            ResolvePublicError::Unavailable(msg) | ResolvePublicError::DohUnavailable(msg) => {
                Self::unavailable("UPSTREAM_UNAVAILABLE", msg)
            }
        }
    }
}

impl From<url::ParseError> for NewsError {
    fn from(err: url::ParseError) -> Self {
        Self::invalidUrl(format!("URL 格式无效：{err}"))
    }
}

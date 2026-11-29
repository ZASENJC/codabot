//! 各服务共用的失败构造与参数转换。状态码与代码沿用旧 `serviceRouter.ts`：
//! 参数无效 400、未开放 403、其余业务异常 500 `UPSTREAM_ERROR`，未接入 503。
use coda_contracts::{HostFailure, HostId, HostServiceInput};
use coda_core::storage::StorageError;
use serde_json::{Map, Value};

pub(super) fn failure(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

pub(super) fn forbidden(message: impl Into<String>) -> HostFailure {
    failure(403, "FORBIDDEN", message)
}

pub(super) fn badRequest(message: impl Into<String>) -> HostFailure {
    failure(400, "INVALID_INPUT", message)
}

pub(super) fn upstream(message: impl Into<String>) -> HostFailure {
    failure(500, "UPSTREAM_ERROR", message)
}

pub(super) fn unavailable(message: &str) -> HostFailure {
    failure(503, "SERVICE_UNAVAILABLE", message)
}

pub(super) fn storage(error: StorageError) -> HostFailure {
    let status = i64::from(error.status());
    let message = match error.code() {
        "ENOENT" => "文件不存在",
        "EEXIST" => "文件已存在",
        "EACCES" | "EPERM" => "没有权限访问该文件",
        "EBUSY" => "文件正在使用",
        _ => "宿主文件服务不可用",
    };
    failure(status, error.code(), message)
}

pub(super) fn arguments(input: HostServiceInput) -> Map<String, Value> {
    input
        .args
        .into_iter()
        .map(|(key, value)| (key, value.0))
        .collect()
}

/// 按状态码选默认错误码，与旧 `serviceBridge.ts` 的 `normalizeError` 一致。
pub(super) fn byStatus(status: i64, message: impl Into<String>) -> HostFailure {
    let code = match status {
        400 => "INVALID_INPUT",
        403 => "FORBIDDEN",
        404 => "NOT_FOUND",
        409 => "CONFLICT",
        429 => "BUSY",
        503 => "SERVICE_UNAVAILABLE",
        504 => "TIMEOUT",
        _ => "UPSTREAM_ERROR",
    };
    failure(status, code, message)
}

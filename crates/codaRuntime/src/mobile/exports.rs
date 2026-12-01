//! 手机端临时导出文件存储（`POST /api/mobile/exports`、`GET/DELETE /api/mobile/exports/:id`）。
//!
//! 1:1 对齐原 `apps/desktop/mobile/src/server.ts`：
//! - 100 MiB `application/octet-stream` 上限；
//! - 仅接受小写/标准 UUID v4 文件名，原子 `0o600` 写入 `<cacheDir>/codaExports/<id>`；
//! - 注册 30 分钟后自动清理，并在启动时清扫历史遗留临时导出文件。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{desktop::Language, dispatch::LocaleService};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tempfile::NamedTempFile;
use tokio_util::sync::CancellationToken;
use uuid::{Uuid, Version};

const maxExportBytes: usize = 100 * 1024 * 1024;
const exportTtl: Duration = Duration::from_secs(30 * 60);

pub(super) struct ExportStore {
    dir: PathBuf,
    shutdown: CancellationToken,
}

impl ExportStore {
    pub(super) fn new(dir: PathBuf, shutdown: CancellationToken) -> Result<Arc<Self>, std::io::Error> {
        fs::create_dir_all(&dir)?;
        cleanupLegacyExports(&dir);
        Ok(Arc::new(Self { dir, shutdown }))
    }

    pub(super) async fn handleCreate(
        self: &Arc<Self>,
        request: Request,
        acceptLang: Option<&str>,
    ) -> Response {
        let contentType = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|raw| raw.split(';').next().unwrap_or("").trim().to_ascii_lowercase());
        if contentType.as_deref() != Some("application/octet-stream") {
            let locale = Language.resolve(acceptLang);
            let msg = Language.translate(&locale, "导出内容必须是文件数据");
            return jsonWithStatus(StatusCode::BAD_REQUEST, json!({ "message": msg }));
        }
        if let Some(len) = request
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()?.trim().parse::<usize>().ok())
            && len > maxExportBytes
        {
            return statusResponse(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let bytes = match to_bytes(request.into_body(), maxExportBytes).await {
            Ok(b) => b,
            Err(err) => {
                let status = if std::error::Error::source(&err)
                    .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
                {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                };
                return statusResponse(status);
            }
        };
        let id = Uuid::new_v4().to_string();
        let targetPath = self.dir.join(&id);
        let dirClone = self.dir.clone();
        let pathClone = targetPath.clone();
        let writeOutcome = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            fs::create_dir_all(&dirClone)?;
            let mut temp = NamedTempFile::new_in(&dirClone)?;
            temp.write_all(&bytes)?;
            temp.as_file().sync_all()?;
            temp.persist(&pathClone).map_err(|e| e.error)?;
            Ok(())
        })
        .await;
        if !matches!(writeOutcome, Ok(Ok(()))) {
            return statusResponse(StatusCode::INTERNAL_SERVER_ERROR);
        }

        let shutdown = self.shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown.cancelled() => {}
                _ = tokio::time::sleep(exportTtl) => {
                    let _ = tokio::task::spawn_blocking(move || fs::remove_file(targetPath)).await;
                }
            }
        });
        jsonWithStatus(
            StatusCode::OK,
            json!({ "url": format!("/api/mobile/exports/{id}") }),
        )
    }

    pub(super) async fn handleGet(&self, id: &str, headOnly: bool) -> Response {
        if !isValidExportId(id) {
            return statusResponse(StatusCode::BAD_REQUEST);
        }
        let path = self.dir.join(id);
        let readOutcome = tokio::task::spawn_blocking(move || -> std::io::Result<(u64, Vec<u8>)> {
            let meta = fs::metadata(&path)?;
            if !meta.is_file() {
                return Err(std::io::Error::new(ErrorKind::NotFound, "not a file"));
            }
            let size = meta.len();
            let bytes = if headOnly {
                Vec::new()
            } else {
                fs::read(&path)?
            };
            Ok((size, bytes))
        })
        .await;
        match readOutcome {
            Ok(Ok((size, bytes))) => {
                let mut resp = Response::new(Body::from(bytes));
                resp.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/octet-stream"),
                );
                if let Ok(lenVal) = HeaderValue::from_str(&size.to_string()) {
                    resp.headers_mut().insert(header::CONTENT_LENGTH, lenVal);
                }
                resp.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                resp
            }
            Ok(Err(err)) if err.kind() == ErrorKind::NotFound => {
                statusResponse(StatusCode::NOT_FOUND)
            }
            _ => statusResponse(StatusCode::INTERNAL_SERVER_ERROR),
        }
    }

    pub(super) async fn handleDelete(&self, id: &str) -> Response {
        if !isValidExportId(id) {
            return statusResponse(StatusCode::BAD_REQUEST);
        }
        let path = self.dir.join(id);
        let _ = tokio::task::spawn_blocking(move || match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        })
        .await;
        statusResponse(StatusCode::NO_CONTENT)
    }
}

fn isValidExportId(raw: &str) -> bool {
    if raw.len() != 36
        || raw
            .bytes()
            .any(|b| !matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
    {
        return false;
    }
    Uuid::parse_str(raw).is_ok_and(|u| u.get_version() == Some(Version::Random))
}

fn cleanupLegacyExports(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(fileType) = entry.file_type() else {
            continue;
        };
        if !fileType.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(text) = name.to_str() else {
            continue;
        };
        if isValidExportId(text) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn jsonWithStatus(status: StatusCode, value: serde_json::Value) -> Response {
    let mut resp = (status, Json(value)).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn statusResponse(status: StatusCode) -> Response {
    let mut resp = status.into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

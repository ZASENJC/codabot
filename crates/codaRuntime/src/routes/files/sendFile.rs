//! 流式文件响应，对照 Express 5 `res.sendFile`（send 1.x）：类型、长度、`Last-Modified`、弱 ETag、单段 Range。
//! 读锁随响应正文持有到发送结束或连接断开。
use super::{
    super::Fail,
    fsPath::{fail, ioFail, readLock},
};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde_json::json;
use std::{
    io::{Seek, SeekFrom},
    path::Path,
    time::UNIX_EPOCH,
};
use tokio::io::AsyncReadExt;

const chunkBytes: usize = 64 * 1024;

// ACT: 只列工作区里常见的类型，其余按二进制下载；需要时在此补充。
pub(super) fn contentType(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "txt" | "log" => "text/plain; charset=utf-8",
        "md" | "markdown" => "text/markdown; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "vtt" => "text/vtt; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "yaml" | "yml" => "text/yaml; charset=utf-8",
        "xml" => "application/xml",
        "srt" => "application/x-subrip",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "wasm" => "application/wasm",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "ico" => "image/vnd.microsoft.icon",
        "tif" | "tiff" => "image/tiff",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "mp4" => "video/mp4",
        "m4v" => "video/x-m4v",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

fn percentEncode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// 与 `content-disposition` 库一致：非 ASCII 文件名另带 `filename*`。
pub(in crate::routes) fn attachment(name: &str) -> Option<HeaderValue> {
    let printable = |c: char| (' '..='~').contains(&c);
    let fallback: String = name
        .chars()
        .map(|c| if printable(c) { c } else { '?' })
        .collect();
    let quoted = fallback.replace('\\', "\\\\").replace('"', "\\\"");
    let mut value = format!("attachment; filename=\"{quoted}\"");
    if fallback != name {
        value.push_str("; filename*=UTF-8''");
        value.push_str(&percentEncode(name));
    }
    HeaderValue::from_str(&value).ok()
}

enum Range {
    Full,
    Part(u64, u64),
    Unsatisfiable,
}

/// 对应 range-parser 的 `combine`：合并后只剩一段才返回部分内容。
fn parseRange(value: &str, size: u64) -> Range {
    let Some(list) = value.trim_start().strip_prefix("bytes=") else {
        return Range::Full;
    };
    let mut spans: Vec<(u64, u64)> = list
        .split(',')
        .filter_map(|item| {
            let (start, end) = item.trim().split_once('-')?;
            let last = size.checked_sub(1)?;
            let (start, end) = if start.is_empty() {
                (size.saturating_sub(end.parse().ok()?), last)
            } else if end.is_empty() {
                (start.parse().ok()?, last)
            } else {
                (start.parse().ok()?, end.parse::<u64>().ok()?.min(last))
            };
            (start <= end).then_some((start, end))
        })
        .collect();
    spans.sort_unstable();
    spans.dedup_by(|next, previous| {
        let joined = next.0 <= previous.1.saturating_add(1);
        if joined {
            previous.1 = previous.1.max(next.1);
        }
        joined
    });
    match spans.as_slice() {
        [] => Range::Unsatisfiable,
        [(start, end)] => Range::Part(*start, *end),
        _ => Range::Full,
    }
}

fn parseDate(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc2822(value)
        .ok()
        .map(|d| d.timestamp())
}

/// `path` 须是调用方已解析并确认是普通文件的路径。
pub(in crate::routes) async fn send(
    path: std::path::PathBuf,
    method: &Method,
    request: &HeaderMap,
    extra: HeaderMap,
) -> Result<Response, Fail> {
    let target = path.clone();
    let (guard, mut file, meta) = tokio::task::spawn_blocking(move || {
        let guard = readLock(&target)?;
        let file = std::fs::File::open(&target).map_err(ioFail)?;
        let meta = file.metadata().map_err(ioFail)?;
        Ok::<_, Fail>((guard, file, meta))
    })
    .await
    .map_err(|_| super::super::unavailable())??;
    if !meta.is_file() {
        return Err(ioFail(std::io::ErrorKind::NotFound.into()));
    }
    let size = meta.len();
    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
    let millis = modified
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let etag = format!("W/\"{size:x}-{millis:x}\"");
    let lastModified = DateTime::<Utc>::from(modified)
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string();
    let read = |key: header::HeaderName| request.get(key).and_then(|v| v.to_str().ok());

    let mut headers = extra;
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(value) = HeaderValue::from_str(&lastModified) {
        headers.insert(header::LAST_MODIFIED, value);
    }
    if let Ok(value) = HeaderValue::from_str(&etag) {
        headers.insert(header::ETAG, value);
    }

    let noCache = read(header::CACHE_CONTROL).is_some_and(|v| v.contains("no-cache"));
    let fresh = match read(header::IF_NONE_MATCH) {
        Some(list) => list
            .split(',')
            .any(|item| item.trim() == "*" || item.trim() == etag),
        None => read(header::IF_MODIFIED_SINCE)
            .and_then(parseDate)
            .zip(parseDate(&lastModified))
            .is_some_and(|(since, changed)| changed <= since),
    };
    if fresh && !noCache {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(contentType(&path)),
    );

    let rangeFresh = read(header::IF_RANGE).is_none_or(|condition| {
        if condition.contains('"') {
            condition.contains(&etag)
        } else {
            parseDate(condition)
                .zip(parseDate(&lastModified))
                .is_some_and(|(since, changed)| changed <= since)
        }
    });
    let range = match read(header::RANGE) {
        Some(value) if rangeFresh => parseRange(value, size),
        _ => Range::Full,
    };
    let (status, start, length) = match range {
        Range::Full => (StatusCode::OK, 0, size),
        Range::Part(start, end) => {
            if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
                headers.insert(header::CONTENT_RANGE, value);
            }
            (StatusCode::PARTIAL_CONTENT, start, end - start + 1)
        }
        Range::Unsatisfiable => {
            let status = StatusCode::RANGE_NOT_SATISFIABLE;
            let mut response = (
                status,
                axum::Json(json!({"code": 416, "data": null, "message": "Range Not Satisfiable"})),
            )
                .into_response();
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return Ok(response);
        }
    };
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if *method == Method::HEAD {
        return Ok((status, headers, Body::empty()).into_response());
    }
    file.seek(SeekFrom::Start(start))
        .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "文件操作失败"))?;
    let stream = futures_util::stream::try_unfold(
        (tokio::fs::File::from_std(file), length, guard),
        |(mut file, remaining, guard)| async move {
            if remaining == 0 {
                return Ok::<_, std::io::Error>(None);
            }
            let mut chunk = vec![0; remaining.min(chunkBytes as u64) as usize];
            let read = file.read(&mut chunk).await?;
            if read == 0 {
                // 文件被外部进程截短：中断响应，避免客户端把短内容当完整文件。
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            chunk.truncate(read);
            Ok(Some((
                bytes::Bytes::from(chunk),
                (file, remaining - read as u64, guard),
            )))
        },
    );
    Ok((status, headers, Body::from_stream(stream)).into_response())
}

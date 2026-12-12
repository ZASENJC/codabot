//! 桌面剪贴板的格式选择与文件转换。文件和图片处理都在阻塞线程完成。
use super::super::unavailable;
use super::{Fail, Out, Shell, TurnError, invalidField};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    io::Cursor,
    path::{Path, PathBuf},
};
use url::Url;

const maxClipboardFileBytes: u64 = 100 * 1024 * 1024;
const maxClipboardTextBytes: usize = 3 * 1024 * 1024;

fn mediaType(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "jpeg" | "jpg" => "image/jpeg",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "avi" => "video/x-msvideo",
        "m4v" | "mp4" => "video/mp4",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => return None,
    })
}

fn clipboardPaths(text: &str) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in text.split('\n') {
        let trimmed = line.trim_end_matches('\r').trim();
        let mut value = trimmed;
        if (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
            || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2)
        {
            value = &value[1..value.len() - 1];
        } else {
            value = value
                .strip_prefix(['"', '\''])
                .unwrap_or(value)
                .strip_suffix(['"', '\''])
                .unwrap_or(value);
        }
        if value.is_empty() {
            continue;
        }
        let resolved = if value
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("file:"))
        {
            let Ok(url) = Url::parse(value) else { continue };
            let Ok(path) = url.to_file_path() else {
                continue;
            };
            path.to_string_lossy().into_owned()
        } else {
            value.to_owned()
        };
        let bytes = resolved.as_bytes();
        let isWindowsDrive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        let isUnc = resolved.starts_with("\\\\");
        let isUnix = resolved.starts_with('/');
        if (isWindowsDrive || isUnc || isUnix) && seen.insert(resolved.clone()) {
            out.push(PathBuf::from(resolved));
        }
    }
    out
}

fn readClipboardFile(path: &Path) -> Result<Option<Value>, Fail> {
    let meta = std::fs::metadata(path).map_err(|_| TurnError::bad("无法读取剪贴板中的文件"))?;
    if !meta.is_file() {
        return Ok(None);
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_owned();
    if meta.len() > maxClipboardFileBytes {
        return Err(TurnError::new(
            StatusCode::BAD_REQUEST,
            format!("剪贴板文件“{name}”超过 100 MB"),
        )
        .into());
    }
    let Some(mimeType) = mediaType(path) else {
        return Err(TurnError::new(
            StatusCode::BAD_REQUEST,
            format!("剪贴板文件“{name}”不是支持的图片、视频或音频"),
        )
        .into());
    };
    let bytes = std::fs::read(path).map_err(|_| TurnError::bad("无法读取剪贴板中的文件"))?;
    Ok(Some(json!({
        "name": name,
        "mimeType": mimeType,
        "data": STANDARD.encode(&bytes),
    })))
}

fn clipboardError(_: String) -> TurnError {
    TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "系统剪贴板操作失败")
}

pub(super) async fn read(shell: &dyn Shell, input: Map<String, Value>) -> Result<Out, Fail> {
    let filesRequested = match input.get("format") {
        None => false,
        Some(Value::String(v)) if v == "image" => {
            let image = shell.readClipboardImage().await.map_err(clipboardError)?;
            return Ok(Out::Data(
                json!({ "image":image.map(|bytes| STANDARD.encode(bytes)) }),
            ));
        }
        Some(Value::String(v)) if v == "files" => true,
        Some(_) => return Err(invalidField("format")),
    };
    let text = shell
        .readClipboardText()
        .await
        .map_err(clipboardError)?
        .unwrap_or_default();
    if !filesRequested {
        return Ok(Out::Data(json!({"text":text})));
    }
    let mut files = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        for path in clipboardPaths(&text) {
            if let Some(entry) = readClipboardFile(&path)? {
                out.push(entry);
            }
        }
        Ok::<_, Fail>(out)
    })
    .await
    .map_err(|_| unavailable())??;
    if files.is_empty()
        && let Ok(Some(image)) = shell.readClipboardImage().await
    {
        files.push(json!({
            "name":"clipboard-image.png",
            "mimeType":"image/png",
            "data":STANDARD.encode(image),
        }));
    }
    Ok(Out::Data(json!({"files":files})))
}

fn png(raw: String) -> Result<Vec<u8>, Fail> {
    let invalid = || TurnError::bad("图片数据无效");
    let decoded = STANDARD.decode(raw.as_bytes()).map_err(|_| invalid())?;
    let img = image::load_from_memory(&decoded).map_err(|_| invalid())?;
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|_| invalid())?;
    Ok(out.into_inner())
}

pub(super) async fn write(shell: &dyn Shell, mut input: Map<String, Value>) -> Result<Out, Fail> {
    let imageRequested = match input.get("format") {
        None => false,
        Some(Value::String(v)) if v == "image" => true,
        Some(_) => return Err(invalidField("format")),
    };
    for key in ["text", "image"] {
        if input.get(key).is_some_and(|v| !v.is_string()) {
            return Err(invalidField(key));
        }
    }
    if imageRequested {
        let raw = match input.remove("image") {
            Some(Value::String(v)) if !v.is_empty() => v,
            _ => return Err(TurnError::bad("缺少图片数据").into()),
        };
        let bytes = tokio::task::spawn_blocking(move || png(raw))
            .await
            .map_err(|_| unavailable())??;
        shell
            .writeClipboardImage(bytes)
            .await
            .map_err(|msg| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, msg))?;
    } else {
        let Some(Value::String(text)) = input.remove("text") else {
            return Err(TurnError::bad("缺少剪贴板内容").into());
        };
        let encodedLen = serde_json::to_string(&text).map_or(usize::MAX, |s| s.len());
        if encodedLen > maxClipboardTextBytes {
            return Err(TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "复制内容过大").into());
        }
        shell
            .writeClipboardText(text)
            .await
            .map_err(clipboardError)?;
    }
    Ok(Out::Data(Value::Null))
}

//! 把聊天里的网络图片存进工作区 `assets/chatImages`，对照 `utils/workspace/chatImages.ts`。
use super::{
    super::{Fail, guard, strictObject, text},
    Out, Scope, blocking,
    fsPath::{self, badRequest, fail},
    outbound::{self, DownloadError},
    textSnapshot::revision,
};
use axum::http::StatusCode;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Weak},
    time::Duration,
};

const maxImageBytes: usize = 20 * 1024 * 1024;
const outputDirectory: &str = "assets/chatImages";
const formats: &[(&str, &str)] = &[
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/webp", "webp"),
    ("image/gif", "gif"),
    ("image/avif", "avif"),
    ("image/bmp", "bmp"),
];

type Key = (PathBuf, String);
/// 同一工作区同一地址的并发导入排队，后到者直接命中缓存文件。
static inflight: LazyLock<Mutex<HashMap<Key, Weak<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);

fn turn(key: Key) -> Arc<tokio::sync::Mutex<()>> {
    let mut map = inflight.lock();
    map.retain(|_, entry| entry.strong_count() > 0);
    if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
        return existing;
    }
    let created = Arc::new(tokio::sync::Mutex::new(()));
    map.insert(key, Arc::downgrade(&created));
    created
}

fn imageType(bytes: &[u8]) -> Result<(&'static str, &'static str), Fail> {
    let at = |start: usize, tag: &[u8]| bytes.get(start..start + tag.len()) == Some(tag);
    let found = if bytes.len() >= 24 && at(0, b"\x89PNG\r\n\x1a\n") && at(12, b"IHDR") {
        Some(0)
    } else if bytes.len() >= 4 && at(0, &[255, 216, 255]) {
        Some(1)
    } else if bytes.len() >= 13 && (at(0, b"GIF87a") || at(0, b"GIF89a")) {
        Some(3)
    } else if bytes.len() >= 16
        && at(0, b"RIFF")
        && at(8, b"WEBP")
        && (at(12, b"VP8 ") || at(12, b"VP8L") || at(12, b"VP8X"))
    {
        Some(2)
    } else if bytes.len() >= 26 && at(0, b"BM") {
        Some(5)
    } else if bytes.len() >= 16 && at(4, b"ftyp") {
        let end = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        (end >= 16
            && end <= bytes.len()
            && (8..end.saturating_sub(3))
                .step_by(4)
                .any(|offset| at(offset, b"avif") || at(offset, b"avis")))
        .then_some(4)
    } else {
        None
    };
    if let Some(index) = found {
        return Ok(formats[index]);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    let svg = head
        .match_indices("<svg")
        .any(|(i, _)| head[i + 4..].starts_with(|c: char| c.is_whitespace() || c == '>'));
    Err(badRequest(if svg {
        "暂不支持网络 SVG 图片，请使用 PNG、JPEG、WebP、GIF、AVIF 或 BMP"
    } else {
        "下载内容不是支持的图片，可能返回了网页或登录页面"
    }))
}

fn cached(root: &Path, hash: &str) -> Result<Option<Value>, Fail> {
    for (mimeType, extension) in formats {
        let path = format!("{outputDirectory}/{hash}.{extension}");
        let target = fsPath::resolve(root, &path, true)?;
        let usable = match fs::metadata(&target) {
            Ok(info) => info.is_file() && info.len() > 0 && info.len() <= maxImageBytes as u64,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(fsPath::ioFail(error)),
        };
        if usable {
            return Ok(Some(json!({"path": path, "mimeType": mimeType})));
        }
    }
    Ok(None)
}

fn store(root: &Path, hash: &str, bytes: &[u8]) -> Result<Value, Fail> {
    let (mimeType, extension) = imageType(bytes)?;
    let path = format!("{outputDirectory}/{hash}.{extension}");
    let output = fsPath::resolve(root, outputDirectory, true)?;
    let candidate = fsPath::resolve(root, &path, true)?;
    let _guard = fsPath::writeLock(&[&candidate])?;
    fs::create_dir_all(&output).map_err(fsPath::ioFail)?;
    let target = fsPath::resolve(root, &path, false)?;
    fsPath::writeAtomic(&target, bytes, true)?;
    Ok(json!({"path": path, "mimeType": mimeType}))
}

pub(super) async fn handle(scope: Scope, input: Map<String, Value>) -> Result<Out, Fail> {
    strictObject(&input, &["directory", "url"])?;
    let directory = text(&input, "directory", 1, 4096)?.to_owned();
    let url = text(&input, "url", 1, 16384)?.to_owned();
    guard::appRequest(&scope.caller)?;
    let root = blocking(move || scope.root(&directory)).await?;
    let url = outbound::remoteAddress(&url, false)?;
    let hash = revision(url.as_str().as_bytes());
    let turn = turn((root.clone(), url.to_string()));
    let _turn = turn.lock().await;
    let (lookup, name) = (root.clone(), hash.clone());
    if let Some(found) = blocking(move || cached(&lookup, &name)).await? {
        return Ok(Out::Data(found));
    }
    let download = outbound::download(
        url,
        maxImageBytes,
        "聊天图片",
        false,
        "image/avif,image/webp,image/png,image/jpeg,image/gif,image/bmp",
    );
    let bytes = match tokio::time::timeout(Duration::from_secs(30), download).await {
        Err(_) => {
            return Err(fail(
                StatusCode::GATEWAY_TIMEOUT,
                "图片下载超时（30 秒），请检查网络后重试",
            ));
        }
        Ok(Err(DownloadError::Rejected(rejected))) => return Err(rejected),
        Ok(Err(DownloadError::Network)) => {
            return Err(fail(
                StatusCode::BAD_GATEWAY,
                "图片下载连接失败，请检查图片地址、网络或 HTTPS 证书",
            ));
        }
        Ok(Ok(bytes)) => bytes,
    };
    blocking(move || store(&root, &hash, &bytes))
        .await
        .map(Out::Data)
}

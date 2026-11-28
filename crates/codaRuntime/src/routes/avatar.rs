//! 账号头像：按「签发方 + 租户 + 用户」内容寻址存放在 `data/account/avatars`，与 TS 版同一布局。
use super::{Control, Fail, Reply};
use crate::turn::TurnError;
use axum::http::StatusCode;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_core::{
    desktopAccount::DesktopAccountSnapshot,
    storage::{FileKind, ScopedFiles, StorageError, WriteMode},
};
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::LazyLock};

const maxBytes: usize = 5 * 1024 * 1024;
const maxDimension: u32 = 8192;
const maxBase64Chars: usize = maxBytes.div_ceil(3) * 4 + 128;
static filePattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{64}\.(?:png|jpg|webp|gif)$").unwrap());
static dataPrefix: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^data:image/[a-z0-9.+-]+;base64,").unwrap());
static base64Shape: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9+/]+={0,2}$").unwrap());

fn failure(status: StatusCode, message: &str) -> Fail {
    TurnError::new(status, message).into()
}

fn storage(error: StorageError) -> Fail {
    TurnError::new(
        StatusCode::from_u16(error.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE),
        "服务暂时不可用，请稍后再试",
    )
    .into()
}

fn accountKey(snapshot: &DesktopAccountSnapshot) -> String {
    let text = format!(
        "{}\n{}\n{}",
        snapshot.issuer,
        snapshot.tenant.asStr(),
        snapshot.userId
    );
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 只认真实图片头：PNG、JPEG、WebP、GIF，并读出宽高。
fn inspect(bytes: &[u8]) -> Option<(&'static str, &'static str, u32, u32)> {
    if bytes.len() < 16 {
        return None;
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (mime, ext) = match reader.format()? {
        image::ImageFormat::Png => ("image/png", "png"),
        image::ImageFormat::Jpeg => ("image/jpeg", "jpg"),
        image::ImageFormat::WebP => ("image/webp", "webp"),
        image::ImageFormat::Gif => ("image/gif", "gif"),
        _ => return None,
    };
    let (width, height) = reader.into_dimensions().ok()?;
    (width > 0 && height > 0).then_some((mime, ext, width, height))
}

fn dataUrl(mime: &str, bytes: &[u8]) -> Value {
    json!({"avatarDataUrl": format!("data:{mime};base64,{}", STANDARD.encode(bytes))})
}

fn decode(raw: &str) -> Result<Vec<u8>, Fail> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(failure(StatusCode::BAD_REQUEST, "请提供有效的头像图片数据"));
    }
    let tooLarge = || failure(StatusCode::PAYLOAD_TOO_LARGE, "自定义头像图片不能超过 5MB");
    if trimmed.chars().count() > maxBase64Chars {
        return Err(tooLarge());
    }
    let stripped: String = dataPrefix
        .replace(trimmed, "")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if stripped.is_empty() || !stripped.len().is_multiple_of(4) || !base64Shape.is_match(&stripped)
    {
        return Err(failure(
            StatusCode::BAD_REQUEST,
            "头像图片 base64 编码格式无效",
        ));
    }
    let bytes = STANDARD
        .decode(stripped)
        .map_err(|_| failure(StatusCode::BAD_REQUEST, "头像图片 base64 编码格式无效"))?;
    if bytes.is_empty() {
        return Err(failure(StatusCode::BAD_REQUEST, "请提供有效的头像图片数据"));
    }
    if bytes.len() > maxBytes {
        return Err(tooLarge());
    }
    Ok(bytes)
}

fn open(data: &Path, create: bool) -> Result<Option<ScopedFiles>, Fail> {
    let account = data.join("account");
    if create {
        std::fs::create_dir_all(&account).map_err(|e| storage(e.into()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&account, std::fs::Permissions::from_mode(0o700));
        }
    }
    match ScopedFiles::openUnleased(&account) {
        Ok(files) => Ok(Some(files)),
        Err(error) if error.code() == "ENOENT" => Ok(None),
        Err(error) => Err(storage(error)),
    }
}

fn names(files: &ScopedFiles, key: &str) -> Result<Vec<String>, Fail> {
    match files.list("avatars") {
        Ok(entries) => Ok(entries
            .into_iter()
            .filter(|e| {
                e.kind == FileKind::File
                    && e.name.starts_with(&format!("{key}."))
                    && filePattern.is_match(&e.name)
            })
            .map(|e| e.name)
            .collect()),
        Err(error) if error.code() == "ENOENT" => Ok(Vec::new()),
        Err(error) => Err(storage(error)),
    }
}

fn removeAll(files: &ScopedFiles, names: &[String], except: Option<&str>) -> Result<(), Fail> {
    for name in names.iter().filter(|n| Some(n.as_str()) != except) {
        match files.remove(&format!("avatars/{name}"), false) {
            Ok(()) => {}
            Err(error) if error.code() == "ENOENT" => {}
            Err(error) => return Err(storage(error)),
        }
    }
    Ok(())
}

fn readSync(data: &Path, key: &str) -> Result<Value, Fail> {
    let empty = json!({"avatarDataUrl": Value::Null});
    let Some(files) = open(data, false)? else {
        return Ok(empty);
    };
    let Some(name) = names(&files, key)?.into_iter().next() else {
        return Ok(empty);
    };
    let bytes = match files.read(&format!("avatars/{name}"), maxBytes + 1024) {
        Ok(bytes) => bytes,
        Err(error) if error.code() == "ENOENT" => return Ok(empty),
        Err(error) => return Err(storage(error)),
    };
    Ok(inspect(&bytes).map_or(empty, |(mime, ..)| dataUrl(mime, &bytes)))
}

fn saveSync(data: &Path, key: &str, set: Option<Vec<u8>>) -> Result<Value, Fail> {
    let Some(bytes) = set else {
        if let Some(files) = open(data, false)? {
            removeAll(&files, &names(&files, key)?, None)?;
        }
        return Ok(json!({"avatarDataUrl": Value::Null}));
    };
    let (mime, ext, ..) = inspect(&bytes).expect("调用方已校验图片");
    let files = open(data, true)?.ok_or_else(|| storage(StorageError::Invalid))?;
    files.mkdir("avatars", true).map_err(storage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            data.join("account").join("avatars"),
            std::fs::Permissions::from_mode(0o700),
        );
    }
    let name = format!("{key}.{ext}");
    files
        .write(&format!("avatars/{name}"), &bytes, WriteMode::Atomic, None)
        .map_err(storage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            data.join("account").join("avatars").join(&name),
            std::fs::Permissions::from_mode(0o600),
        );
    }
    removeAll(&files, &names(&files, key)?, Some(&name))?;
    Ok(dataUrl(mime, &bytes))
}

async fn currentKey(control: &Control) -> Result<Option<String>, Fail> {
    let Some(account) = &control.account else {
        return Ok(None);
    };
    let current = account
        .currentAccount()
        .await
        .map_err(super::account::fail)?;
    Ok(current
        .snapshot
        .as_ref()
        .filter(|_| current.signedIn)
        .map(accountKey))
}

pub(super) async fn read(control: &Control) -> Reply {
    let Some(key) = currentKey(control).await? else {
        return Ok((json!({"avatarDataUrl": Value::Null}), "成功"));
    };
    let _queue = control.avatarQueue.lock().await;
    let data = control.data.clone();
    let value = tokio::task::spawn_blocking(move || readSync(&data, &key))
        .await
        .map_err(|_| storage(StorageError::Invalid))??;
    Ok((value, "成功"))
}

pub(super) async fn save(control: &Control, input: &Map<String, Value>) -> Reply {
    super::strictObject(input, &["action", "dataBase64"])?;
    let action = match input.get("action") {
        None => None,
        Some(Value::String(s)) if matches!(s.as_str(), "set" | "reset") => Some(s.as_str()),
        Some(_) => return Err(super::invalidField("action")),
    };
    let base64 = match input.get("dataBase64") {
        None => None,
        Some(Value::String(s))
            if !s.trim().is_empty() && s.trim().chars().count() <= maxBase64Chars =>
        {
            Some(s.trim())
        }
        Some(_) => return Err(super::invalidField("dataBase64")),
    };
    let Some(key) = currentKey(control).await? else {
        return Err(failure(StatusCode::UNAUTHORIZED, "尚未登录账号"));
    };
    let set = match action.unwrap_or(if base64.is_some() { "set" } else { "reset" }) {
        "reset" => None,
        _ => {
            let raw = base64
                .ok_or_else(|| failure(StatusCode::BAD_REQUEST, "请提供有效的头像图片数据"))?;
            let bytes = decode(raw)?;
            let Some((_, _, width, height)) = inspect(&bytes) else {
                return Err(failure(
                    StatusCode::BAD_REQUEST,
                    "仅支持 PNG、JPEG、WebP 或 GIF 格式的有效图片",
                ));
            };
            if width > maxDimension || height > maxDimension {
                return Err(failure(
                    StatusCode::BAD_REQUEST,
                    &format!("自定义头像图片宽高不能超过 {maxDimension}px"),
                ));
            }
            Some(bytes)
        }
    };
    let _queue = control.avatarQueue.lock().await;
    let data = control.data.clone();
    let value = tokio::task::spawn_blocking(move || saveSync(&data, &key, set))
        .await
        .map_err(|_| storage(StorageError::Invalid))??;
    Ok((value, "成功"))
}

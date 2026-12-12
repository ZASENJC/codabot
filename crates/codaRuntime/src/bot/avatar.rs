//! 头像媒体校验、缩放、内容寻址写入和孤儿文件清理。
use crate::turnError::TurnError;
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use ::image::{DynamicImage, ImageFormat, codecs::jpeg::JpegEncoder, imageops::FilterType};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Cursor, ErrorKind},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub(crate) const maxBotAvatarBytes: usize = 5 * 1024 * 1024;
pub(crate) const maxBotAvatarDimension: u32 = 8192;
pub(crate) const maxAvatarBase64Length: usize = maxBotAvatarBytes.div_ceil(3) * 4 + 128;

#[derive(Debug, Clone)]
pub(crate) struct ImageMeta {
    pub mimeType: &'static str,
    pub ext: &'static str,
    pub width: u32,
    pub height: u32,
    pub animated: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct PreparedBotAvatar {
    pub fileName: String,
    pub relativePath: String,
    pub bytes: Vec<u8>,
}

pub(crate) enum BotAvatarMutation {
    Builtin(String),
    Custom(PreparedBotAvatar),
    Reset,
}

/// 从二进制头部解析 PNG/GIF/WebP/JPEG 真实图片格式、尺寸与动图标记（对齐 `inspectImageBytes`）。
pub(crate) fn inspectImageBytes(bytes: &[u8]) -> Option<ImageMeta> {
    if bytes.len() < 16 {
        return None;
    }
    // PNG: 89 50 4E 47 + IHDR
    if bytes.len() >= 24 && bytes[0..4] == [0x89, 0x50, 0x4e, 0x47] {
        let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        if width == 0 || height == 0 {
            return None;
        }
        return Some(ImageMeta {
            mimeType: "image/png",
            ext: ".png",
            width,
            height,
            animated: false,
        });
    }
    // GIF: GIF87a / GIF89a
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        let width = u32::from(u16::from_le_bytes(bytes[6..8].try_into().ok()?));
        let height = u32::from(u16::from_le_bytes(bytes[8..10].try_into().ok()?));
        if width == 0 || height == 0 {
            return None;
        }
        let mut descriptors = 0u32;
        let scanEnd = bytes.len().saturating_sub(1).min(65536);
        for i in 13..scanEnd {
            if bytes[i] == 0x2c && (bytes[i - 1] == 0x00 || bytes[i - 1] == 0x3b) {
                descriptors += 1;
                if descriptors > 1 {
                    break;
                }
            }
        }
        return Some(ImageMeta {
            mimeType: "image/gif",
            ext: ".gif",
            width,
            height,
            animated: descriptors > 1,
        });
    }
    // WebP: RIFF....WEBP
    if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let chunk = &bytes[12..16];
        let mut width = 0u32;
        let mut height = 0u32;
        let mut animated = false;
        if chunk == b"VP8X" {
            animated = (bytes[20] & 0x02) != 0;
            width = 1
                + (u32::from(bytes[24])
                    | (u32::from(bytes[25]) << 8)
                    | (u32::from(bytes[26]) << 16));
            height = 1
                + (u32::from(bytes[27])
                    | (u32::from(bytes[28]) << 8)
                    | (u32::from(bytes[29]) << 16));
        } else if chunk == b"VP8 " && bytes.len() >= 30 {
            width = u32::from(u16::from_le_bytes(bytes[26..28].try_into().ok()?) & 0x3fff);
            height = u32::from(u16::from_le_bytes(bytes[28..30].try_into().ok()?) & 0x3fff);
        } else if chunk == b"VP8L" && bytes.len() >= 25 {
            let bits = u32::from_le_bytes(bytes[21..25].try_into().ok()?);
            width = (bits & 0x3fff) + 1;
            height = ((bits >> 14) & 0x3fff) + 1;
        }
        if width == 0 || height == 0 {
            return None;
        }
        return Some(ImageMeta {
            mimeType: "image/webp",
            ext: ".webp",
            width,
            height,
            animated,
        });
    }
    // JPEG: FF D8 FF
    if bytes[0..3] == [0xff, 0xd8, 0xff] {
        let mut offset = 2usize;
        while offset + 9 < bytes.len() {
            if bytes[offset] != 0xff {
                offset += 1;
                continue;
            }
            let marker = bytes[offset + 1];
            if marker == 0xff {
                offset += 1;
                continue;
            }
            if matches!(marker, 0xd8 | 0xd9 | 0x01 | 0xd0..=0xd7) {
                offset += 2;
                continue;
            }
            if offset + 4 >= bytes.len() {
                break;
            }
            let segLen = usize::from(u16::from_be_bytes(bytes[offset + 2..offset + 4].try_into().ok()?));
            if segLen < 2 || offset + 2 + segLen > bytes.len() {
                break;
            }
            if matches!(
                marker,
                0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
            ) {
                if offset + 9 <= bytes.len() {
                    let height = u32::from(u16::from_be_bytes(bytes[offset + 5..offset + 7].try_into().ok()?));
                    let width = u32::from(u16::from_be_bytes(bytes[offset + 7..offset + 9].try_into().ok()?));
                    if width > 0 && height > 0 {
                        return Some(ImageMeta {
                            mimeType: "image/jpeg",
                            ext: ".jpg",
                            width,
                            height,
                            animated: false,
                        });
                    }
                }
                break;
            }
            offset += 2 + segLen;
        }
    }
    None
}

/// 解码前端上传的头像 base64（兼容带或不带 `data:image/...;base64,` 前缀）。
pub(crate) fn decodeBotAvatarBase64(raw: &str) -> Result<Vec<u8>, TurnError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TurnError::bad("请提供有效的头像图片数据"));
    }
    if trimmed.len() > maxAvatarBase64Length {
        return Err(TurnError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "自定义头像图片不能超过 5MB",
        ));
    }
    let body = if let Some(rest) = trimmed
        .strip_prefix("data:image/")
        .or_else(|| trimmed.strip_prefix("DATA:IMAGE/"))
    {
        if let Some((mime, data)) = rest.split_once(";base64,") {
            if mime.is_empty()
                || !mime
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
            {
                return Err(TurnError::bad("头像图片 base64 编码格式无效"));
            }
            data
        } else {
            return Err(TurnError::bad("头像图片 base64 编码格式无效"));
        }
    } else if let Some(idx) = trimmed.to_ascii_lowercase().find(";base64,") {
        let prefix = &trimmed[..idx];
        let lower = prefix.to_ascii_lowercase();
        if let Some(mime) = lower.strip_prefix("data:image/")
            && !mime.is_empty()
            && mime
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'))
        {
            &trimmed[idx + ";base64,".len()..]
        } else {
            return Err(TurnError::bad("头像图片 base64 编码格式无效"));
        }
    } else {
        trimmed
    };
    let stripped: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    if stripped.is_empty() || !stripped.len().is_multiple_of(4) {
        return Err(TurnError::bad("头像图片 base64 编码格式无效"));
    }
    let bytes = STANDARD
        .decode(&stripped)
        .map_err(|_| TurnError::bad("头像图片 base64 编码格式无效"))?;
    if bytes.is_empty() {
        return Err(TurnError::bad("请提供有效的头像图片数据"));
    }
    if bytes.len() > maxBotAvatarBytes {
        return Err(TurnError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "自定义头像图片不能超过 5MB",
        ));
    }
    Ok(bytes)
}

fn resizeAvatarStatic(bytes: &[u8], mimeType: &str) -> Option<Vec<u8>> {
    let format = match mimeType {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::WebP,
        "image/gif" => ImageFormat::Gif,
        _ => return None,
    };
    let img = ::image::load_from_memory_with_format(bytes, format).ok()?;
    let maxSide = 512u32;
    let maxOutBytes = 1_500_000usize;
    let (mut w, mut h) = (img.width(), img.height());
    if w > maxSide {
        h = ((f64::from(h) * f64::from(maxSide) / f64::from(w)).round() as u32).max(1);
        w = maxSide;
    }
    if h > maxSide {
        w = ((f64::from(w) * f64::from(maxSide) / f64::from(h)).round() as u32).max(1);
        h = maxSide;
    }
    let rgba = DynamicImage::ImageRgba8(img.into_rgba8());
    loop {
        let scaled = rgba.resize_exact(w, h, FilterType::Lanczos3);
        let mut pngBuf = Cursor::new(Vec::new());
        let pngOk = scaled.write_to(&mut pngBuf, ImageFormat::Png).is_ok();
        let pngBytes = pngBuf.into_inner();
        let mut jpegBytes = Vec::new();
        let jpegOk = JpegEncoder::new_with_quality(&mut jpegBytes, 80)
            .encode_image(&scaled)
            .is_ok();
        let best = match (pngOk, jpegOk) {
            (true, true) => {
                if jpegBytes.len() < pngBytes.len() {
                    Some(jpegBytes)
                } else {
                    Some(pngBytes)
                }
            }
            (true, false) => Some(pngBytes),
            (false, true) => Some(jpegBytes),
            (false, false) => None,
        };
        if let Some(data) = best
            && data.len() <= maxOutBytes
        {
            return Some(data);
        }
        for quality in [70u8, 55, 40] {
            let mut buf = Vec::new();
            if JpegEncoder::new_with_quality(&mut buf, quality)
                .encode_image(&scaled)
                .is_ok()
                && buf.len() <= maxOutBytes
            {
                return Some(buf);
            }
        }
        if w == 1 && h == 1 {
            return None;
        }
        w = (u64::from(w) * 3 / 4).max(1) as u32;
        h = (u64::from(h) * 3 / 4).max(1) as u32;
    }
}

pub(crate) fn prepareCustomBotAvatar(
    rawBytes: Vec<u8>,
    allowResize: bool,
) -> Result<PreparedBotAvatar, TurnError> {
    if rawBytes.is_empty() {
        return Err(TurnError::bad("头像图片文件为空"));
    }
    let mut meta = inspectImageBytes(&rawBytes)
        .ok_or_else(|| TurnError::bad("仅支持 PNG、JPEG、WebP 或 GIF 格式的有效图片"))?;
    let mut bytes = rawBytes;
    let needsResize = bytes.len() > maxBotAvatarBytes
        || meta.width > maxBotAvatarDimension
        || meta.height > maxBotAvatarDimension;
    if needsResize {
        if !allowResize || meta.animated {
            return Err(if bytes.len() > maxBotAvatarBytes {
                TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "自定义头像图片不能超过 5MB")
            } else {
                TurnError::bad(&format!(
                    "自定义头像图片宽高不能超过 {maxBotAvatarDimension}px"
                ))
            });
        }
        bytes = resizeAvatarStatic(&bytes, meta.mimeType).ok_or_else(|| {
            TurnError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "自定义头像图片过大，请裁剪或压缩后重试",
            )
        })?;
        meta = inspectImageBytes(&bytes).ok_or_else(|| {
            TurnError::bad("自定义头像图片处理失败，请更换图片后重试")
        })?;
        if bytes.len() > maxBotAvatarBytes
            || meta.width > maxBotAvatarDimension
            || meta.height > maxBotAvatarDimension
        {
            return Err(TurnError::bad("自定义头像图片处理失败，请更换图片后重试"));
        }
    }
    let digest = Sha256::digest(&bytes);
    let hex = format!("{digest:x}");
    let fileName = format!("{}{}", &hex[..16], meta.ext);
    Ok(PreparedBotAvatar {
        relativePath: format!("assets/avatars/{fileName}"),
        fileName,
        bytes,
    })
}

fn isSymlinkMeta(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn ensureSafeSubdirectory(
    parentReal: &Path,
    name: &str,
    create: bool,
) -> Result<Option<PathBuf>, TurnError> {
    let target = parentReal.join(name);
    let mut meta = match fs::symlink_metadata(&target) {
        Ok(m) => Some(m),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => {
            return Err(TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("访问头像目录失败：{e}"),
            ));
        }
    };
    if meta.is_none() {
        if !create {
            return Ok(None);
        }
        fs::create_dir(&target).map_err(|e| {
            TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("创建头像目录失败：{e}"),
            )
        })?;
        meta = Some(fs::symlink_metadata(&target).map_err(|e| {
            TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("读取头像目录失败：{e}"),
            )
        })?);
    }
    let m = meta.unwrap();
    let realTarget = coda_core::path::canonicalizePath(&target).ok();
    if !m.is_dir()
        || isSymlinkMeta(&m)
        || !realTarget.as_deref().is_some_and(|real| {
            coda_core::path::isSameOrWithinPath(real, &target)
                && coda_core::path::isSameOrWithinPath(&target, real)
        })
    {
        if create {
            return Err(TurnError::forbidden("不能通过符号链接访问头像目录"));
        }
        return Ok(None);
    }
    Ok(Some(target))
}

fn resolveSafeAvatarsDir(realHome: &Path, create: bool) -> Result<Option<PathBuf>, TurnError> {
    let Some(assetsDir) = ensureSafeSubdirectory(realHome, "assets", create)? else {
        return Ok(None);
    };
    ensureSafeSubdirectory(&assetsDir, "avatars", create)
}

fn atomicWriteBytes(path: &Path, bytes: &[u8]) -> Result<(), TurnError> {
    let parent = path
        .parent()
        .ok_or_else(|| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "头像路径无效"))?;
    let temp = parent.join(format!(".tmp-avatar-{}", Uuid::new_v4().simple()));
    fs::write(&temp, bytes).map_err(|e| {
        let _ = fs::remove_file(&temp);
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("写入头像失败：{e}"),
        )
    })?;
    if let Err(e) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("保存头像失败：{e}"),
        ));
    }
    Ok(())
}

pub(crate) fn writePreparedBotAvatar(
    home: &Path,
    prepared: &PreparedBotAvatar,
) -> Result<(), TurnError> {
    let realHome = coda_core::path::canonicalizePath(home)
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let avatarsDir = resolveSafeAvatarsDir(&realHome, true)?
        .ok_or_else(|| TurnError::forbidden("不能通过符号链接访问头像目录"))?;
    let targetPath = avatarsDir.join(&prepared.fileName);
    if let Ok(m) = fs::symlink_metadata(&targetPath)
        && isSymlinkMeta(&m)
    {
        return Err(TurnError::forbidden("不能通过符号链接访问头像目录"));
    }
    let key = PathKey::resolve(&targetPath)
        .map_err(|e| TurnError::new(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT), e.to_string()))?;
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], LockKind::Write, false, None, Some(Duration::from_secs(10)))
        .map_err(|e| TurnError::new(StatusCode::from_u16(e.status()).unwrap_or(StatusCode::CONFLICT), e.to_string()))?;
    atomicWriteBytes(&targetPath, &prepared.bytes)
}

pub(crate) fn isCustomBotAvatar(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("assets/avatars/") else {
        return false;
    };
    let Some((hash, ext)) = rest.split_once('.') else {
        return false;
    };
    hash.len() == 16
        && hash
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && matches!(ext, "png" | "jpg" | "webp" | "gif")
}

fn isAvatarFileName(name: &str) -> bool {
    isCustomBotAvatar(&format!("assets/avatars/{name}"))
}

/// 清理 `~/.coda/assets/avatars` 下已不被任何 Coda 引用的内容寻址头像文件。
pub(super) fn pruneUnusedBotAvatars<'a>(
    home: &Path,
    references: impl Iterator<Item = &'a str>,
) -> Result<(), TurnError> {
    let realHome = match coda_core::path::canonicalizePath(home) {
        Ok(p) => p,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
            ));
        }
    };
    let Some(dir) = resolveSafeAvatarsDir(&realHome, false)? else {
        return Ok(());
    };
    let referenced: HashSet<&str> = references
        .filter(|a| isCustomBotAvatar(a))
        .filter_map(|a| a.strip_prefix("assets/avatars/"))
        .collect();
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(_) => return Ok(()),
    };
    for entry in entries.flatten() {
        let Ok(fileName) = entry.file_name().into_string() else {
            continue;
        };
        if !isAvatarFileName(&fileName) || referenced.contains(fileName.as_str()) {
            continue;
        }
        let Ok(Some(rechecked)) = resolveSafeAvatarsDir(&realHome, false) else {
            return Ok(());
        };
        if rechecked != dir {
            return Ok(());
        }
        let fullPath = dir.join(&fileName);
        let Ok(meta) = fs::symlink_metadata(&fullPath) else {
            continue;
        };
        if !meta.is_file() || isSymlinkMeta(&meta) {
            continue;
        }
        let _ = fs::remove_file(&fullPath);
    }
    Ok(())
}

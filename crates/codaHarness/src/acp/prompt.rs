//! 将通过校验的用户输入同时投影成 ACP 内容和本地展示附件，不持有连接与会话。
use super::AcpError;
use super::api::{AcpMessageAttachment, AcpPromptAttachment};
use base64::Engine as _;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const maxFileAttachmentBytes: u64 = 512 * 1024;
const maxBinaryFileAttachmentBytes: u64 = 10 * 1024 * 1024;
const maxImageAttachmentBase64Bytes: usize = 22 * 1024 * 1024;
const maxAudioAttachmentBase64Bytes: usize = 22 * 1024 * 1024;

/// 组装发给 ACP `session/prompt` 的内容块：校验图片与工作区文件边界（防越界读取）。
pub(super) fn buildPromptBlocks(
    directory: &str,
    text: &str,
    attachments: &[AcpPromptAttachment],
) -> Result<(Vec<Value>, Vec<AcpMessageAttachment>), AcpError> {
    let mut blocks = Vec::new();
    let mut display = Vec::new();
    let root = coda_core::path::canonicalizePath(Path::new(directory))
        .map_err(|_| AcpError::bad("PATH_INVALID", "会话工作区目录无效"))?;

    if !text.trim().is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }

    for attachment in attachments {
        match attachment {
            AcpPromptAttachment::Image {
                data,
                mimeType,
                name,
            } => {
                let mime = mimeType.trim();
                if !mime.starts_with("image/") || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "图片附件格式无效"));
                }
                if data.len() > maxImageAttachmentBase64Bytes {
                    return Err(AcpError::bad(
                        "ATTACHMENT_TOO_LARGE",
                        "图片附件超过大小上限",
                    ));
                }
                blocks.push(json!({
                    "type": "image",
                    "data": data,
                    "mimeType": mime,
                }));
                display.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name: name.clone().unwrap_or_else(|| "image".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Audio {
                data,
                mimeType,
                name,
            } => {
                let mime = mimeType.trim();
                if !mime.starts_with("audio/") || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "音频附件格式无效"));
                }
                if data.len() > maxAudioAttachmentBase64Bytes {
                    return Err(AcpError::bad(
                        "ATTACHMENT_TOO_LARGE",
                        "音频附件超过大小上限",
                    ));
                }
                blocks.push(json!({
                    "type": "audio",
                    "data": data,
                    "mimeType": mime,
                }));
                display.push(AcpMessageAttachment {
                    kind: "audio".to_owned(),
                    name: name.clone().unwrap_or_else(|| "audio".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Resource { name, uri, mimeType, body } => {
                let mut resource = json!({"uri":uri,"mimeType":mimeType});
                match body {
                    super::api::ResourceBody::Text(text) => resource["text"] = json!(text),
                    super::api::ResourceBody::Blob(data) => resource["blob"] = json!(data),
                }
                blocks.push(json!({"type":"resource","resource":resource}));
                display.push(AcpMessageAttachment {
                    kind: "file".into(), name: name.clone(), path: None, mimeType: Some(mimeType.clone()),
                });
            }
            AcpPromptAttachment::File { path } => {
                let rel = path.trim();
                if rel.is_empty() {
                    continue;
                }
                let candidate = if Path::new(rel).is_absolute() {
                    PathBuf::from(rel)
                } else {
                    root.join(rel)
                };
                let canonical = coda_core::path::canonicalizePath(&candidate).map_err(|_| {
                    AcpError::notFound("FILE_NOT_FOUND", format!("找不到引用文件：{rel}"))
                })?;
                if !canonical.starts_with(&root) || !canonical.is_file() {
                    return Err(AcpError::bad(
                        "PATH_INVALID",
                        format!("只允许附加当前工作区内的文件：{rel}"),
                    ));
                }
                let meta = std::fs::metadata(&canonical).map_err(|_| {
                    AcpError::bad("FILE_READ_FAILED", format!("无法读取文件：{rel}"))
                })?;
                let uri = format!("file://{}", canonical.to_string_lossy());
                let displayRel = canonical
                    .strip_prefix(&root)
                    .unwrap_or(&canonical)
                    .to_string_lossy()
                    .into_owned();
                let fileName = canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| displayRel.clone());
                if let Some(binaryMime) = binaryMimeForPath(&canonical) {
                    if meta.len() > maxBinaryFileAttachmentBytes {
                        return Err(AcpError::bad(
                            "ATTACHMENT_TOO_LARGE",
                            format!("文件 {rel} 超过 10 MiB 引用上限"),
                        ));
                    }
                    let rawBytes = std::fs::read(&canonical).map_err(|_| {
                        AcpError::bad("FILE_READ_FAILED", format!("无法读取文件：{rel}"))
                    })?;
                    let blob = base64::engine::general_purpose::STANDARD.encode(rawBytes);
                    blocks.push(json!({
                        "type": "resource",
                        "resource": {
                            "uri": uri,
                            "blob": blob,
                            "mimeType": binaryMime,
                        }
                    }));
                    display.push(AcpMessageAttachment {
                        kind: "file".to_owned(),
                        name: fileName,
                        path: Some(displayRel),
                        mimeType: Some(binaryMime.to_owned()),
                    });
                } else {
                    if meta.len() > maxFileAttachmentBytes {
                        return Err(AcpError::bad(
                            "ATTACHMENT_TOO_LARGE",
                            format!("文件 {rel} 超过 512 KiB 引用上限"),
                        ));
                    }
                    let content = std::fs::read_to_string(&canonical).map_err(|_| {
                        AcpError::bad(
                            "FILE_READ_FAILED",
                            format!("文件 {rel} 不是有效的 UTF-8 文本"),
                        )
                    })?;
                    blocks.push(json!({
                        "type": "resource",
                        "resource": {
                            "uri": uri,
                            "text": content,
                            "mimeType": "text/plain",
                        }
                    }));
                    display.push(AcpMessageAttachment {
                        kind: "file".to_owned(),
                        name: fileName,
                        path: Some(displayRel),
                        mimeType: Some("text/plain".to_owned()),
                    });
                }
            }
        }
    }

    Ok((blocks, display))
}

fn binaryMimeForPath(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some("application/pdf"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "ogg" => Some("audio/ogg"),
        "m4a" => Some("audio/mp4"),
        "flac" => Some("audio/flac"),
        "mp4" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        _ => None,
    }
}

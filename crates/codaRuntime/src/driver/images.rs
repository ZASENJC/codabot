use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::KernelToolResult;
use coda_core::storage::{ScopedFiles, WriteMode};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// 工具结果中的图像存入受限附件目录；模型在 E 的逐次投影中按 SHA 读取。
pub(super) fn pack(
    mut result: KernelToolResult,
    files: &ScopedFiles,
    cancel: &CancellationToken,
) -> Result<KernelToolResult> {
    let observation = Uuid::new_v4();
    let mut images = Vec::new();
    for (index, part) in result.content.iter_mut().enumerate() {
        let KernelContent::Image { mime_type, data } = part else {
            continue;
        };
        ensure!(!cancel.is_cancelled(), KernelError("ABORTED"));
        let mime = mime_type.to_ascii_lowercase();
        let suffix = mime
            .strip_prefix("image/")
            .filter(|s| {
                s.len() <= 128
                    && s.bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    && s.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b".+-".contains(&b)
                    })
            })
            .ok_or_else(|| anyhow!("INVALID_IMAGE_MIME"))?;
        let ext = match suffix {
            "jpeg" => "jpg",
            "svg+xml" => "svg",
            "vnd.microsoft.icon" | "x-icon" => "ico",
            s => s,
        };
        let bytes = STANDARD.decode(data.as_bytes())?;
        ensure!(!bytes.is_empty(), "EMPTY_IMAGE");
        let path = format!(".agent/attachments/{:x}.{ext}", Sha256::digest(&bytes));
        files.mkdir(".agent/attachments", true)?;
        if let Err(e) = files.write(&path, &bytes, WriteMode::Exclusive, None) {
            if e.code() != "EEXIST" {
                return Err(e.into());
            }
            ensure!(
                files.read(&path, bytes.len())? == bytes,
                "IMAGE_ATTACHMENT_CHANGED"
            );
        }
        images.push(json!({"index":index,"reference":{"id":format!("tool:{observation}:{index}"),"path":path,"sourcePath":path,"mimeType":mime,"bytes":bytes.len()}}));
        *part = KernelContent::Text {
            text: format!("[Image attachment saved; read the original when needed: {path}]"),
        };
    }
    let details = &mut result.details.0;
    if details["codaHostToolResult"] != 1 {
        *details = json!({"codaHostToolResult":1,"details":details.take()});
    }
    details["images"] = json!(images);
    Ok(result)
}

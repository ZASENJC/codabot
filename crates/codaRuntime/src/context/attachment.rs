use super::{ProjectionHost, checkCancellation, hash};
use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_core::storage::ScopedFiles;
use coda_kernel::embedded::{CancellationToken, Content};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reference {
    pub id: String,
    path: String,
    sourcePath: String,
    mimeType: String,
    pub bytes: u64,
    pub note: Option<String>,
}

fn validExtension(s: &str) -> bool {
    let alpha = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    s.len() <= 128
        && s.bytes().next().is_some_and(alpha)
        && s.bytes().all(|b| alpha(b) || b".+-".contains(&b))
}

fn pathParts(path: &str) -> Option<(&str, &str)> {
    let (digest, ext) = path.strip_prefix(".agent/attachments/")?.split_once('.')?;
    (digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && validExtension(ext))
    .then_some((digest, ext))
}

impl Reference {
    pub(super) fn parse(value: &Value) -> Result<Self> {
        let invalid = || anyhow!("图片附件引用无效");
        let r: Self = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        let kind = r
            .mimeType
            .strip_prefix("image/")
            .filter(|s| validExtension(s))
            .ok_or_else(invalid)?;
        let ext = match kind {
            "jpeg" => "jpg",
            "svg+xml" => "svg",
            "vnd.microsoft.icon" | "x-icon" => "ico",
            other => other,
        };
        ensure!(
            !r.id.is_empty()
                && r.id.encode_utf16().count() <= 1024
                && !r.id.chars().any(|c| c.is_ascii_control())
                && (1..=9_007_199_254_740_991).contains(&r.bytes)
                && pathParts(&r.path).is_some_and(|(_, e)| e == ext)
                && pathParts(&r.sourcePath).is_some()
                && r.note
                    .as_ref()
                    .is_none_or(|s| s.encode_utf16().count() <= 2048)
                && value.get("note").is_none_or(Value::is_string),
            "图片附件引用无效"
        );
        Ok(r)
    }

    pub(super) fn inTool(part: &Value) -> Result<Option<Self>> {
        let Some(reference) = part.get("codaImage") else {
            return Ok(None);
        };
        ensure!(
            part["type"] == "text"
                && part["text"].is_string()
                && part.get("textSignature").is_none_or(Value::is_string)
                && part.as_object().is_some_and(|o| o.keys().all(|k| matches!(
                    k.as_str(),
                    "type" | "text" | "textSignature" | "codaImage"
                ))),
            "历史工具图片附件引用无效"
        );
        Self::parse(reference).map(Some)
    }

    pub(super) fn offloadedText(&self) -> String {
        format!(
            "图片已移出本次模型上下文，附件保留在 {}；需要查看时可用 read 重新读取。",
            self.sourcePath
        )
    }

    pub(super) fn read(&self, files: &ScopedFiles, cancel: &CancellationToken) -> Result<Content> {
        checkCancellation(cancel)?;
        let limit = usize::try_from(self.bytes)?;
        ensure!(limit <= super::imageBudget, "MODEL_IMAGES_TOO_LARGE");
        let bytes = files.read(&self.path, limit)?;
        checkCancellation(cancel)?;
        let (expected, _) = pathParts(&self.path).ok_or_else(|| anyhow!("图片附件引用无效"))?;
        ensure!(
            bytes.len() == limit && hash(&bytes) == expected,
            "图片附件内容校验失败：{}",
            self.path
        );
        Ok(Content::Image {
            mime_type: self.mimeType.clone(),
            data: STANDARD.encode(bytes),
        })
    }
}

fn mentionPath(input: &str) -> Result<String> {
    ensure!(
        !input.is_empty()
            && input.encode_utf16().count() <= 4096
            && !input.starts_with(['/', '\\'])
            && !input
                .chars()
                .any(|c| c.is_ascii_control() || "<>:\"|?*".contains(c)),
        "用户图片路径无效"
    );
    let parts: Vec<_> = input
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    ensure!(
        !parts.is_empty() && !parts.contains(&".."),
        "用户图片路径无效"
    );
    Ok(parts.join("/"))
}

fn boundedText(value: &Value, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= max)
}

/// 先解析归档的媒体记录、拒绝视频，之后才能检查目标用户消息的编辑状态。
pub(super) fn imageMentions(data: &Value) -> Result<Vec<&Value>> {
    let attachments = data["attachments"]
        .as_array()
        .ok_or_else(|| anyhow!("用户附件记录无效"))?;
    let mentions = data
        .get("mentions")
        .map(|v| v.as_array().ok_or_else(|| anyhow!("用户提及记录无效")))
        .transpose()?
        .map(Vec::as_slice)
        .unwrap_or_default();
    ensure!(
        attachments.len() <= 20 && mentions.len() <= 20,
        "用户媒体数量超过上限"
    );
    for a in attachments {
        ensure!(
            a.as_object().is_some_and(|fields| fields.len() == 3)
                && boundedText(&a["name"], 255)
                && boundedText(&a["path"], 4096)
                && boundedText(&a["mimeType"], 128),
            "用户附件记录无效"
        );
    }
    ensure!(
        data.get("imageSnapshots").is_none_or(Value::is_array),
        "用户图片快照记录无效"
    );
    ensure!(
        !attachments.iter().any(|a| a["mimeType"]
            .as_str()
            .is_some_and(|m| m.starts_with("video/")))
            && !mentions.iter().any(|m| m["dataType"] == "VIDEO"),
        super::MediaRejection::Video
    );
    Ok(mentions
        .iter()
        .filter(|m| matches!(m["dataType"].as_str(), Some("IMAGE" | "MASK")))
        .collect())
}

/// 核对历史中的提及顺序和持久化快照。只有没有快照的旧提及才调用宿主附件导入。
pub(super) fn userReferences(
    data: &Value,
    images: Vec<&Value>,
    rowId: &str,
    host: &mut (impl ProjectionHost + ?Sized),
    cancel: &CancellationToken,
) -> Result<Vec<Reference>> {
    let saved = data
        .get("imageSnapshots")
        .map(|s| {
            s.as_array()
                .filter(|a| a.len() == images.len())
                .ok_or_else(|| anyhow!("用户图片快照与提及数量不一致"))
        })
        .transpose()?;
    let mut references = Vec::with_capacity(images.len());
    for (index, mention) in images.into_iter().enumerate() {
        checkCancellation(cancel)?;
        let id = mention["id"]
            .as_str()
            .ok_or_else(|| anyhow!("用户图片标识无效"))?;
        let relative = mention["value"]["url"]
            .as_str()
            .ok_or_else(|| anyhow!("用户图片路径无效"))?;
        let mimeType = mention["value"]["mimeType"]
            .as_str()
            .filter(|s| s.starts_with("image/"))
            .ok_or_else(|| anyhow!("用户图片类型无效"))?;
        let mut reference = if let Some(snapshots) = saved {
            Reference::parse(&snapshots[index])?
        } else {
            Reference::parse(&host.snapshotImage(id, &mentionPath(relative)?, mimeType, cancel)?)?
        };
        ensure!(reference.id == id, "用户图片快照与原始提及不匹配");
        reference.id = format!("user:{rowId}:0:{index}");
        references.push(reference);
    }
    Ok(references)
}

pub(super) fn existingOffloads(branch: &[Value]) -> Result<HashSet<String>> {
    let mut ids = HashSet::new();
    for row in branch
        .iter()
        .filter(|r| r["type"] == "custom" && r["customType"] == "codaImageOffload")
    {
        let data = &row["data"];
        for key in ["images", "thinking"] {
            let list = data[key]
                .as_array()
                .ok_or_else(|| anyhow!("历史图片卸载记录无效"))?;
            for v in list {
                let s = v.as_str().ok_or_else(|| anyhow!("历史图片卸载记录无效"))?;
                if key == "images" {
                    ids.insert(s.to_owned());
                }
            }
        }
    }
    Ok(ids)
}

//! Bot 上传目录与 CLI 的工作目录不同，按本次消息读取已授权快照，不向 CLI 开放 Bot 根目录。
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_docs::format::{FileKind, classifyFile, decodeTextBytes};

const mib: usize = 1024 * 1024;
const maxBatch: usize = 20 * mib;

pub(super) fn withNames(text: &str, files: &[Value]) -> String {
    if files.is_empty() {
        return text.to_owned();
    }
    let names = files.iter().map(|a| &a["name"]).collect::<Vec<_>>();
    format!("{text}\n[附件名称] {}", json!(names))
}

impl LocalTurn<'_> {
    pub(super) async fn prepareAttachments(
        &self,
        caps: &AcpPromptCapabilities,
    ) -> Result<Vec<AcpPromptAttachment>> {
        let Some(items) = self
            .request
            .input
            .attachments
            .as_ref()
            .filter(|items| !items.is_empty())
        else {
            return Ok(vec![]);
        };
        let exec = self.exec;
        let client = exec
            .host
            .workspaceClient(&exec.workspace, &self.request.context);
        let files = Arc::new(Leases::open(&exec.workspace, client)?.scope("")?);
        let mut remaining = maxBatch;
        let mut outbound = maxBatch;
        let mut output = Vec::with_capacity(items.len());
        for item in items {
            let name = item["name"].as_str().context("缺少文件名")?.to_owned();
            let path = item["path"].as_str().context("缺少附件路径")?.to_owned();
            let mimeType = item["mimeType"]
                .as_str()
                .context("缺少附件类型")?
                .to_ascii_lowercase();
            ensure!(
                crate::continuity::uploadPath(&path)
                    && !name
                        .chars()
                        .any(|c| c.is_control() || matches!(c, '/' | '\\')),
                "只能发送对话中上传的附件"
            );
            ensure!(
                mimeType
                    .split_once('/')
                    .is_some_and(|(kind, sub)| !kind.is_empty()
                        && !sub.is_empty()
                        && kind
                            .bytes()
                            .chain(sub.bytes())
                            .all(|b| b.is_ascii_alphanumeric() || b".+-_".contains(&b))),
                "附件类型无效"
            );
            let limit = if mimeType.starts_with("audio/") {
                ensure!(
                    caps.audio,
                    "当前内核或模型没有声明原生音频输入能力，请换用支持音频的模型"
                );
                if self.kernel == "agy" {
                    16 * mib
                } else {
                    12 * mib
                }
            } else if mimeType.starts_with("image/") {
                ensure!(caps.image, "当前内核或模型不支持图片输入");
                16 * mib
            } else {
                ensure!(
                    !mimeType.starts_with("video/") && classifyFile(&path, &mimeType).is_some(),
                    "不支持此附件类型：{name}"
                );
                10 * mib
            };
            let source = files.clone();
            let rel = path.clone();
            let bytes = tokio::task::spawn_blocking(move || {
                source.read(&rel, limit.min(remaining))
            })
            .await?
            .with_context(|| {
                format!(
                    "无法读取 {name}，请检查文件是否存在、单文件上限 {} MiB 和总上限 20 MiB",
                    limit / mib
                )
            })?;
            ensure!(!bytes.is_empty(), "附件为空：{name}");
            remaining -= bytes.len();
            let mut outgoingSize = bytes.len();
            let payload = if mimeType.starts_with("image/") {
                AcpPromptAttachment::Image {
                    data: STANDARD.encode(bytes),
                    mimeType,
                    name: Some(name),
                }
            } else if mimeType.starts_with("audio/") {
                let (bytes, mimeType) = if self.kernel == "codex" {
                    audio::codex(
                        exec.host.dataDir(),
                        bytes,
                        limit.min(outbound),
                        &self.signals.cancelled,
                    )
                    .await?
                } else {
                    (bytes, mimeType)
                };
                outgoingSize = bytes.len();
                AcpPromptAttachment::Audio {
                    data: STANDARD.encode(bytes),
                    mimeType,
                    name: Some(name),
                }
            } else {
                let uri = format!("coda://{path}");
                let kind = classifyFile(&path, &mimeType).context("附件格式无效")?;
                let (body, mimeType) = match kind {
                    FileKind::Document(_) if self.kernel == "agy" && caps.embeddedContext => {
                        (ResourceBody::Blob(STANDARD.encode(bytes)), mimeType)
                    }
                    kind => {
                        let text = match kind {
                            FileKind::PlainText => {
                                decodeTextBytes(&bytes).map_err(|e| anyhow!(e.message))?
                            }
                            FileKind::Document(format) => coda_docs::extract::extractDocumentText(
                                &path,
                                bytes,
                                format,
                                Some(&self.signals.cancelled),
                            )
                            .await
                            .map_err(|e| anyhow!(e.message))?,
                        };
                        ensure!(!text.trim().is_empty(), "文件没有可读取的正文：{name}");
                        ensure!(
                            text.len() <= 512 * 1024,
                            "文件正文超过 512 KiB，请拆分后发送：{name}"
                        );
                        outgoingSize = text.len();
                        (ResourceBody::Text(text), "text/plain".to_owned())
                    }
                };
                AcpPromptAttachment::Resource {
                    name,
                    uri,
                    mimeType,
                    body,
                }
            };
            outbound = outbound
                .checked_sub(outgoingSize)
                .context("转换后的附件总计超过 20 MiB")?;
            output.push(payload);
        }
        Ok(output)
    }
}

//! 生成请求的临时正文投影。原始正文属于历史权威，此处只追加分支元数据。
#[path = "attachment.rs"]
mod attachment;
#[path = "pruning.rs"]
mod pruning;
pub(super) use pruning::{collapseOldestTools, pruneCompactionMessages, shortenOldestTools};

use super::{HistoryView, ProjectedMessage, jsJson};
use anyhow::{Result, anyhow, bail, ensure};
use attachment::Reference;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_core::{model::maxModelBodyBytes, storage::ScopedFiles};
use coda_kernel::{
    KernelError,
    embedded::{CancellationToken, Content, Message, ModelRequest, RequestPurpose},
    transport::plainToolText,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

const imageBudget: usize = 20 * 1024 * 1024;

/// 交给公开入口的可读媒体诊断。普通 I/O 故障沿用原始错误。
#[derive(Debug, Clone, Copy)]
pub enum MediaRejection {
    LegacyUserImage,
    /// 视频提及。视频附件作为 codaKernel/1.1 路径引用块随消息发送。
    Video,
    /// 用户图片按单段文字的消息逐请求重放，带音视频块的消息不能同时带图片提及。
    MixedMedia,
}

impl MediaRejection {
    pub fn status(self) -> u16 {
        match self {
            Self::LegacyUserImage => 409,
            Self::Video | Self::MixedMedia => 422,
        }
    }
}

/// 音频、视频附件随用户消息作为路径引用块发送，返回对应的块类型。
pub fn mediaAttachmentKind(attachment: &Value) -> Option<&'static str> {
    let mime = attachment["mimeType"].as_str()?;
    if mime.starts_with("audio/") {
        Some("audio")
    } else if mime.starts_with("video/") {
        Some("video")
    } else {
        None
    }
}

/// 与 Bun `checkMediaTypes` 相同：拒绝视频提及，以及图片提及与音视频附件同条发送。
pub fn checkMediaTypes(attachments: &[Value], mentions: &[Value]) -> Result<(), MediaRejection> {
    let kind = |m: &Value| m["dataType"].as_str().map(str::to_owned);
    if mentions.iter().any(|m| kind(m).as_deref() == Some("VIDEO")) {
        return Err(MediaRejection::Video);
    }
    if attachments.iter().any(|a| mediaAttachmentKind(a).is_some())
        && mentions
            .iter()
            .any(|m| matches!(kind(m).as_deref(), Some("IMAGE" | "MASK")))
    {
        return Err(MediaRejection::MixedMedia);
    }
    Ok(())
}

impl std::fmt::Display for MediaRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::LegacyUserImage => "此分支含有旧版用户图片附件记录。原生内核无法重放该记录，已保留原会话；请在新会话重新提及图片。",
            Self::Video => "视频提及暂不随消息发送。请改为添加视频附件，或提供需要分析的画面截图。",
            Self::MixedMedia => "图片提及与音频、视频附件请分两条消息发送。",
        })
    }
}

impl std::error::Error for MediaRejection {}

pub struct ProjectionOptions {
    /// 本次已复核的 grant 所声明的图像能力。
    pub vision: bool,
    /// 持久会话注册裁剪；临时会话与团队按各自现行注册情况传入。
    pub prune: bool,
    /// 仅当本轮 profile 注册了进度投影才读取/追加进度行。
    pub progress: bool,
    pub nowMs: i64,
}

/// 与历史视图属于同一个会话及工作区；追加走持有原会话锁的历史写入者。
/// 附件操作使用受限文件句柄，调用方在阻塞 I/O 工作线程上执行投影。
pub trait ProjectionHost {
    fn files(&self) -> &ScopedFiles;
    fn appendCustom(&mut self, kind: &str, data: Value) -> Result<()>;
    /// 老记录只有工作区内的媒体提及。使用本轮有权读的工作区，将其导入为与新附件相同的发送快照。
    fn snapshotImage(
        &mut self,
        id: &str,
        relative: &str,
        mimeType: &str,
        cancel: &CancellationToken,
    ) -> Result<Value>;
    /// 调用当前回合的进度 tracker。宿主持有开始时间、页面反馈状态及活动工具集。
    fn nextProgressNote(
        &mut self,
        steps: usize,
        hasTodoPlan: bool,
        nowMs: i64,
    ) -> Result<Option<String>>;
}

fn checkCancellation(cancel: &CancellationToken) -> Result<()> {
    ensure!(!cancel.is_cancelled(), KernelError("ABORTED"));
    Ok(())
}

fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

/// open 与生成共用。在最近压缩保留范围内，旧用户附件无稳定的原生消息定位。
pub fn checkUserImageHistory(branch: &[Value]) -> Result<()> {
    let first = branch
        .iter()
        .rev()
        .find(|r| r["type"] == "compaction")
        .and_then(|r| r["firstKeptEntryId"].as_str())
        .and_then(|id| branch.iter().position(|r| r["id"] == id))
        .unwrap_or(0);
    ensure!(
        !branch[first..].iter().any(|r| (r["type"] == "custom"
            && r["customType"] == "codaImageAttachment")
            || (r["type"] == "message"
                && r["message"]["role"] == "user"
                && r["message"]["content"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|p| p.get("codaImage").is_some())))),
        MediaRejection::LegacyUserImage
    );
    Ok(())
}

fn userText(message: &Value) -> Option<&str> {
    let content = &message["content"];
    content
        .as_str()
        .or_else(|| match content.as_array()?.as_slice() {
            [p] if p["type"] == "text" => p["text"].as_str(),
            _ => None,
        })
}

struct UserImages {
    messageIndex: usize,
    textHash: String,
    occurrence: usize,
    matches: usize,
    refs: Vec<Reference>,
}

fn userImages(
    history: &HistoryView,
    edited: &HashSet<&str>,
    host: &mut (impl ProjectionHost + ?Sized),
    cancel: &CancellationToken,
) -> Result<Vec<UserImages>> {
    let mut users = HashMap::new();
    let mut byText: HashMap<&str, Vec<&str>> = HashMap::new();
    for (i, p) in history
        .messages
        .iter()
        .enumerate()
        .filter(|(_, p)| p.message["role"] == "user")
    {
        let text = userText(&p.message);
        let occurrence = text.map(|t| {
            let ids = byText.entry(t).or_default();
            ids.push(p.entryId.as_str());
            ids.len() - 1
        });
        users.insert(p.entryId.as_str(), (i, text, occurrence));
    }
    let originals: HashMap<_, _> = history
        .branch
        .iter()
        .filter_map(|r| Some((r["id"].as_str()?, r)))
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for row in history.branch.iter().filter(|r| {
        r["type"] == "custom"
            && matches!(
                r["customType"].as_str(),
                Some("codaAttachments" | "codaUserMessage")
            )
    }) {
        let data = &row["data"];
        let id = data["messageId"]
            .as_str()
            .ok_or_else(|| anyhow!("用户附件记录缺少消息标识"))?;
        let Some(&(index, text, occurrence)) = users.get(id) else {
            continue;
        };
        let images = attachment::imageMentions(data)?;
        if images.is_empty() {
            continue;
        }
        ensure!(
            text.is_some()
                && originals
                    .get(id)
                    .is_some_and(|r| r["type"] == "message" && r["message"]["role"] == "user")
                && seen.insert(id),
            "用户媒体需要绑定到唯一的单段文字消息，此分支无法安全重放。请重新发送附件或提及。"
        );
        ensure!(
            !edited.contains(id),
            "此分支改写过含媒体的用户消息，请重新发送该消息及其引用。"
        );
        let rowId = row["id"]
            .as_str()
            .ok_or_else(|| anyhow!("用户附件记录缺少标识"))?;
        let refs = attachment::userReferences(data, images, rowId, host, cancel)?;
        if let (Some(t), Some(n)) = (text, occurrence) {
            out.push(UserImages {
                messageIndex: index,
                textHash: hash(t.as_bytes()),
                occurrence: n,
                matches: byText[t].len(),
                refs,
            });
        }
    }
    Ok(out)
}

// 原行与投影内容相同也可能是用户主动编辑过。
pub(super) fn effectiveEdits(branch: &[Value]) -> HashSet<&str> {
    let boundary = branch.iter().rposition(|r| r["type"] == "compaction");
    let kept = boundary
        .and_then(|i| branch[i]["firstKeptEntryId"].as_str())
        .and_then(|id| branch.iter().position(|r| r["id"] == id));
    branch
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            r["type"] == "context_edit"
                && boundary.is_none_or(|b| *i > b || (kept.is_some_and(|k| *i >= k) && *i < b))
        })
        .filter_map(|(_, r)| r["targetId"].as_str())
        .collect()
}

/// 旧裁剪和压缩估算只承认同名、按序且各出现一次的调用与回执。计量点前只核对身份。
pub(super) fn plainToolLengths(
    messages: &[ProjectedMessage],
    start: usize,
    edited: &HashSet<&str>,
) -> Vec<Option<usize>> {
    #[derive(Default)]
    struct Pair<'a> {
        name: Option<&'a str>,
        result: Option<usize>,
        invalid: bool,
    }
    let mut pairs = HashMap::<&str, Pair>::new();
    for (index, row) in messages.iter().enumerate() {
        let message = &row.message;
        if message["role"] == "assistant" {
            for block in message["content"].as_array().into_iter().flatten() {
                if block["type"] == "toolCall"
                    && let Some(id) = block["id"].as_str()
                    && let Some(name) = block["name"].as_str()
                {
                    let pair = pairs.entry(id).or_default();
                    pair.invalid |= pair.name.replace(name).is_some()
                        || name.trim().is_empty()
                        || matches!(message["stopReason"].as_str(), Some("error" | "aborted"));
                }
            }
        } else if message["role"] == "toolResult"
            && let Some(id) = message["toolCallId"].as_str()
        {
            let pair = pairs.entry(id).or_default();
            pair.invalid |= pair.result.replace(index).is_some()
                || pair.name.is_none()
                || pair.name != message["toolName"].as_str();
        }
    }
    let mut lengths = vec![None; messages.len()];
    for (id, pair) in pairs {
        let (Some(index), Some(name)) = (pair.result, pair.name) else {
            continue;
        };
        if index < start || pair.invalid || id.trim().is_empty() {
            continue;
        }
        let row = &messages[index];
        let message = &row.message;
        if message["isError"] == false
            && message.get("structuredContent").is_none()
            && !edited.contains(row.entryId.as_str())
            && let Some([part]) = message["content"].as_array().map(Vec::as_slice)
            && part["type"] == "text"
            && part.as_object().is_some_and(|o| o.len() == 2)
            && let Some(text) = part["text"].as_str()
            && plainToolText(name, &message["details"], text)
        {
            lengths[index] = Some(text.encode_utf16().count());
        }
    }
    lengths
}

struct ToolBody<'a> {
    messageIndex: usize,
    callId: &'a str,
    parts: &'a [Value],
    refs: Vec<Option<Reference>>,
}

fn toolBodies<'a>(
    history: &HistoryView,
    projected: &'a [Cow<'_, Value>],
) -> Result<Vec<ToolBody<'a>>> {
    let mut out = Vec::new();
    for (index, message) in projected
        .iter()
        .enumerate()
        .filter(|(_, m)| m["role"] == "toolResult")
    {
        let original = &history.messages[index].message["content"];
        let mut trusted = HashMap::new();
        for part in original
            .as_array()
            .ok_or_else(|| anyhow!("工具结果正文无效"))?
        {
            if let Some(r) = Reference::inTool(part)? {
                trusted.insert(r.id.clone(), r);
            }
        }
        if trusted.is_empty() && *original == message["content"] {
            continue;
        }
        let parts = message["content"]
            .as_array()
            .ok_or_else(|| anyhow!("工具结果正文无效"))?;
        let mut refs = Vec::with_capacity(parts.len());
        for part in parts {
            let r = Reference::inTool(part)?;
            ensure!(
                r.as_ref().is_none_or(|r| trusted.get(&r.id) == Some(r)),
                "工具图片引用无效或不属于本次工具结果"
            );
            refs.push(r);
        }
        out.push(ToolBody {
            messageIndex: index,
            callId: message["toolCallId"]
                .as_str()
                .ok_or_else(|| anyhow!("工具标识无效"))?,
            parts,
            refs,
        });
    }
    Ok(out)
}

fn wrappedBytes(messages: &[Cow<'_, Value>], request: &ModelRequest) -> Result<usize> {
    let mut bytes = jsJson(&serde_json::to_value((
        &request.system_prompt,
        &request.tools,
    ))?)
    .len();
    for m in messages {
        let fallback;
        let content = if let Some(v) = m.get("content").or_else(|| m.get("summary")) {
            v
        } else {
            fallback = Value::String(format!(
                "{}{}",
                m["command"].as_str().unwrap_or_default(),
                m["output"].as_str().unwrap_or_default()
            ));
            &fallback
        };
        bytes += 128;
        if let Some(parts) = content.as_array() {
            bytes += 2 + parts.len().saturating_sub(1) + parts.len() * 128;
            for part in parts {
                let wire = match part["type"].as_str() {
                    Some("toolCall") => {
                        json!({"name":part["name"], "arguments":jsJson(&part["arguments"]), "id":part["id"]})
                    }
                    Some("text") => json!({"type":"text", "text":part["text"]}),
                    _ => {
                        bytes += jsJson(part).len();
                        continue;
                    }
                };
                bytes += jsJson(&wire).len();
            }
        } else {
            bytes += jsJson(content).len();
        }
    }
    Ok(bytes)
}

fn offloads(
    history: &HistoryView,
    messages: &[Cow<'_, Value>],
    ordered: &[(usize, &Reference)],
    request: &ModelRequest,
    options: &ProjectionOptions,
    host: &mut (impl ProjectionHost + ?Sized),
    cancel: &CancellationToken,
) -> Result<HashSet<String>> {
    if ordered.is_empty() {
        return Ok(HashSet::new());
    }
    let mut offloaded = attachment::existingOffloads(history.branch)?;
    let mut sizes = HashMap::<&str, u128>::new();
    let mut ids = Vec::new();
    for &(_, r) in ordered {
        if !offloaded.contains(&r.id) {
            if !sizes.contains_key(r.id.as_str()) {
                ids.push(r.id.as_str());
            }
            *sizes.entry(&r.id).or_default() += u128::from(r.bytes.div_ceil(3)) * 4;
        }
    }
    if ids.is_empty() {
        return Ok(offloaded);
    }
    ensure!(options.vision, KernelError("MODEL_VISION_UNSUPPORTED"));
    let inline = messages
        .iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|p| p["type"] == "image")
        .filter_map(|p| p["data"].as_str())
        .map(str::len)
        .sum();
    let budget = imageBudget
        .saturating_sub(inline)
        .min(maxModelBodyBytes.saturating_sub(wrappedBytes(messages, request)?))
        as u128;
    let mut remaining: u128 = sizes.values().sum();
    let mut images = Vec::new();
    for id in ids {
        if remaining <= budget {
            break;
        }
        remaining -= sizes[id];
        offloaded.insert(id.to_owned());
        images.push(id);
    }
    if !images.is_empty() {
        let thinking: Vec<_> = messages
            .iter()
            .filter(|m| {
                m["role"] == "assistant"
                    && m["content"]
                        .as_array()
                        .is_some_and(|p| p.iter().any(|b| b["type"] == "thinking"))
            })
            .map(|m| hash(jsJson(m).as_bytes()))
            .collect();
        checkCancellation(cancel)?;
        host.appendCustom(
            "codaImageOffload",
            json!({"images":images,"thinking":thinking}),
        )?;
    }
    Ok(offloaded)
}

fn plainBlock(part: &Value) -> Result<Content> {
    let fields = part
        .as_object()
        .ok_or_else(|| anyhow!("工具结果正文无效"))?;
    match part["type"].as_str() {
        Some("text") if fields.len() == 2 => Ok(Content::Text {
            text: part["text"]
                .as_str()
                .ok_or_else(|| anyhow!("工具文字无效"))?
                .into(),
        }),
        Some("image") if fields.len() == 3 => {
            let mime_type = part["mimeType"]
                .as_str()
                .ok_or_else(|| anyhow!("工具图片类型无效"))?
                .to_owned();
            let data = part["data"]
                .as_str()
                .ok_or_else(|| anyhow!("工具图片数据无效"))?;
            ensure!(
                data.len() <= imageBudget && STANDARD.decode(data).is_ok(),
                "工具图片数据无效"
            );
            Ok(Content::Image {
                mime_type,
                data: data.into(),
            })
        }
        // 存档中的媒体引用已在内核读入或提交时核对过工作区边界，这里按契约解码并复核路径形式。
        Some("audio" | "video" | "resource") => {
            let part: coda_contracts::KernelContent =
                serde_json::from_value(part.clone()).map_err(|_| anyhow!("工具媒体块无效"))?;
            let content = coda_kernel::media::content(part)?;
            coda_kernel::media::checkForm(&content)?;
            Ok(content)
        }
        _ => bail!("工具结果正文无效"),
    }
}

fn toolContent(
    body: ToolBody<'_>,
    offloaded: &HashSet<String>,
    files: &ScopedFiles,
    cancel: &CancellationToken,
) -> Result<Vec<Content>> {
    let mut content = Vec::new();
    for (part, r) in body.parts.iter().zip(body.refs) {
        match r {
            None => content.push(plainBlock(part)?),
            Some(r) if offloaded.contains(&r.id) => content.push(Content::Text {
                text: r.offloadedText(),
            }),
            Some(r) => {
                content.push(Content::Text {
                    text: part["text"]
                        .as_str()
                        .ok_or_else(|| anyhow!("工具文字无效"))?
                        .into(),
                });
                content.push(r.read(files, cancel)?);
            }
        }
    }
    ensure!(content.len() <= 1024, "TOO_MANY_TOOL_RESULT_BLOCKS");
    Ok(content)
}

fn contentBytes(parts: &[Content]) -> usize {
    parts
        .iter()
        .map(|p| match p {
            Content::Text { text } => text.len(),
            Content::Image { mime_type, data } => mime_type.len() + data.len(),
            // 上游收到的是占位文本。
            Content::Audio { .. } | Content::Video { .. } | Content::Resource { .. } => {
                coda_kernel::embedded::format_media_placeholder(p).map_or(0, |t| t.len())
            }
        })
        .sum()
}

fn apply(
    request: &mut ModelRequest,
    users: Vec<UserImages>,
    tools: Vec<ToolBody<'_>>,
    offloaded: &HashSet<String>,
    files: &ScopedFiles,
    cancel: &CancellationToken,
) -> Result<()> {
    let count = users.len() + tools.len();
    ensure!(
        count <= 4000 && count <= request.messages.len(),
        "TOO_MANY_MODEL_OVERRIDES"
    );
    let mut userTargets: HashMap<String, Vec<usize>> = HashMap::new();
    let mut toolTargets = HashMap::new();
    for (i, m) in request.messages.iter().enumerate() {
        match m {
            Message::User { content } if !users.is_empty() => {
                if let [Content::Text { text }] = content.as_slice() {
                    userTargets
                        .entry(hash(text.as_bytes()))
                        .or_default()
                        .push(i);
                }
            }
            Message::Tool { call_id, .. } => ensure!(
                toolTargets.insert(call_id.clone(), i).is_none(),
                "AMBIGUOUS_TOOL_RESULT"
            ),
            _ => (),
        }
    }
    let mut bytes = 0;
    let mut seen = HashSet::new();
    for u in users {
        let targets = userTargets
            .get(&u.textHash)
            .ok_or_else(|| anyhow!("UNKNOWN_USER_MEDIA_TARGET"))?;
        ensure!(
            targets.len() == u.matches && u.occurrence < u.matches,
            "AMBIGUOUS_USER_MEDIA_TARGET"
        );
        let index = targets[u.occurrence];
        ensure!(
            seen.insert(index) && (1..=20).contains(&u.refs.len()),
            "INVALID_USER_MEDIA"
        );
        let Message::User { content } = &mut request.messages[index] else {
            bail!("INVALID_USER_MEDIA_TARGET")
        };
        let start = content.len();
        for (i, r) in u.refs.into_iter().enumerate() {
            content.push(Content::Text {
                text: format!("{{{{ref {}}}}}", i + 1),
            });
            if offloaded.contains(&r.id) {
                content.push(Content::Text {
                    text: r.offloadedText(),
                });
            } else {
                content.push(r.read(files, cancel)?);
                if let Some(text) = r.note.filter(|s| !s.is_empty()) {
                    ensure!(text.len() <= 2048, "INVALID_IMAGE_NOTE");
                    content.push(Content::Text { text });
                }
            }
        }
        bytes += contentBytes(&content[start..]);
        ensure!(bytes <= maxModelBodyBytes, "MODEL_OVERRIDES_TOO_LARGE");
    }
    for tool in tools {
        let index = toolTargets
            .remove(tool.callId)
            .ok_or_else(|| anyhow!("UNKNOWN_OR_DUPLICATE_TOOL_RESULT"))?;
        bytes += tool.callId.len();
        let Message::Tool { result, .. } = &mut request.messages[index] else {
            bail!("INVALID_TOOL_RESULT_TARGET")
        };
        let content = toolContent(tool, offloaded, files, cancel)?;
        bytes += contentBytes(&content);
        ensure!(bytes <= maxModelBodyBytes, "MODEL_OVERRIDES_TOO_LARGE");
        result.content = content;
    }
    Ok(())
}

/// 在 beforeModel 刷新与摘要同步完成后调用。摘要传输沿用内核已选正文，只有生成请求应用这些覆盖。
pub fn projectRequest(
    history: &HistoryView,
    mut request: ModelRequest,
    options: &ProjectionOptions,
    host: &mut (impl ProjectionHost + ?Sized),
    cancel: &CancellationToken,
    workspace: &str,
) -> Result<(ModelRequest, HashSet<String>)> {
    checkCancellation(cancel)?;
    let mut progress = HashSet::new();
    if request.purpose != RequestPurpose::Generation {
        return Ok((request, progress));
    }
    checkUserImageHistory(history.branch)?;
    let mut messages: Vec<_> = history
        .messages
        .iter()
        .map(|p| Cow::Borrowed(&p.message))
        .collect();
    let edited = effectiveEdits(history.branch);
    if options.prune || options.progress {
        let lengths = plainToolLengths(history.messages, 0, &edited);
        if options.prune {
            pruning::prune(
                &mut messages,
                &lengths,
                history.branch,
                options.nowMs,
                host,
                cancel,
                workspace,
            )?;
        }
        if options.progress {
            progress = pruning::progress(
                &mut messages,
                &lengths,
                history.branch,
                host,
                options,
                cancel,
            )?;
        }
    }
    let tools = toolBodies(history, &messages)?;
    let users = userImages(history, &edited, host, cancel)?;
    let mut ordered: Vec<_> = users
        .iter()
        .flat_map(|u| u.refs.iter().map(|r| (u.messageIndex, r)))
        .chain(
            tools
                .iter()
                .flat_map(|t| t.refs.iter().flatten().map(|r| (t.messageIndex, r))),
        )
        .collect();
    ordered.sort_by_key(|(index, _)| *index);
    let offloaded = offloads(
        history, &messages, &ordered, &request, options, host, cancel,
    )?;
    apply(&mut request, users, tools, &offloaded, host.files(), cancel)?;
    checkCancellation(cancel)?;
    Ok((request, progress))
}

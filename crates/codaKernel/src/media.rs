//! codaKernel/1.1 的音频、视频与资源引用块。块里只有工作区相对路径，不内联字节。
//! 进程内嵌入时内核不核对路径，宿主在五个来源核对：用户输入（`Kernel::run`）、插话与其余待提交
//! 消息（`Store::append`）、工具结果（`CheckedTools`）、模型回复（`Store::complete`）和
//! 读回的会话历史（`Store::load`）。
use crate::kernel::{KernelError, Result};
use coda::embedded::{
    Block, BoxFuture, CancellationToken, Content, Invocation, Message, ReadPair, ToolDefinition,
    ToolHost, ToolResult,
    media_blocks::{core_block, core_content, format_media_placeholder, validate_media_path},
};
use coda_contracts::KernelContent;
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

const invalidMedia: KernelError = KernelError("INVALID_MEDIA");
pub(crate) const invalidPath: KernelError = KernelError("INVALID_MEDIA_PATH");
const maxSafeInteger: u64 = 9_007_199_254_740_991;

fn size(value: Option<i64>) -> Result<Option<u64>> {
    value
        .map(|n| u64::try_from(n).map_err(|_| invalidMedia))
        .transpose()
}
fn wireSize(value: Option<u64>) -> Result<Option<i64>> {
    value
        .map(|n| {
            if n <= maxSafeInteger {
                Ok(n as i64)
            } else {
                Err(invalidMedia)
            }
        })
        .transpose()
}
fn wire<T: TryFrom<String>>(value: String) -> Result<T> {
    value.try_into().map_err(|_| invalidMedia)
}

/// 契约块 → 内核块。字段取值范围已由契约限定，这里只换表示。
pub fn content(part: KernelContent) -> Result<Content> {
    Ok(match part {
        KernelContent::Text { text } => Content::Text { text },
        KernelContent::Image { mime_type, data } => Content::Image {
            mime_type,
            data: data.into(),
        },
        KernelContent::Audio {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        } => Content::Audio {
            path: path.into(),
            mime_type: mime_type.into(),
            bytes: size(bytes)?,
            duration_ms: size(duration_ms)?,
            sha256: sha256.map(Into::into),
            name,
        },
        KernelContent::Video {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        } => Content::Video {
            path: path.into(),
            mime_type: mime_type.into(),
            bytes: size(bytes)?,
            duration_ms: size(duration_ms)?,
            sha256: sha256.map(Into::into),
            name,
        },
        KernelContent::Resource {
            path,
            mime_type,
            bytes,
            sha256,
            name,
        } => Content::Resource {
            path: path.into(),
            mime_type: mime_type.map(Into::into),
            bytes: size(bytes)?,
            sha256: sha256.map(Into::into),
            name,
        },
    })
}

/// 会话存档中的助手块与用户块共用契约块。
pub(crate) fn block(part: KernelContent) -> Result<Block> {
    Ok(match content(part)? {
        Content::Text { text } => Block::Text { text },
        Content::Image { mime_type, data } => Block::Image { mime_type, data },
        Content::Audio {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        } => Block::Audio {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        },
        Content::Video {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        } => Block::Video {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        },
        Content::Resource {
            path,
            mime_type,
            bytes,
            sha256,
            name,
        } => Block::Resource {
            path,
            mime_type,
            bytes,
            sha256,
            name,
        },
    })
}

/// 内核块 → 契约块（工具结果事件）。图片沿用原错误码。
pub fn kernelContent(part: Content) -> Result<KernelContent> {
    Ok(match part {
        Content::Text { text } => KernelContent::Text { text },
        Content::Image { data, mime_type } => KernelContent::Image {
            data: data
                .try_into()
                .map_err(|_| KernelError("INVALID_TOOL_IMAGE"))?,
            mime_type,
        },
        Content::Audio {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        } => KernelContent::Audio {
            path: wire(path)?,
            mime_type: wire(mime_type)?,
            bytes: wireSize(bytes)?,
            duration_ms: wireSize(duration_ms)?,
            sha256: sha256.map(wire).transpose()?,
            name,
        },
        Content::Video {
            path,
            mime_type,
            bytes,
            duration_ms,
            sha256,
            name,
        } => KernelContent::Video {
            path: wire(path)?,
            mime_type: wire(mime_type)?,
            bytes: wireSize(bytes)?,
            duration_ms: wireSize(duration_ms)?,
            sha256: sha256.map(wire).transpose()?,
            name,
        },
        Content::Resource {
            path,
            mime_type,
            bytes,
            sha256,
            name,
        } => KernelContent::Resource {
            path: wire(path)?,
            mime_type: mime_type.map(wire).transpose()?,
            bytes: wireSize(bytes)?,
            sha256: sha256.map(wire).transpose()?,
            name,
        },
    })
}

/// 存档行。protocol 与 core 两侧的 JSON 形状不同，媒体块经内核的 `core_content`/`core_block`
/// 取得 codaKernel/1.1 形状（`type` 标签、`mimeType`、`durationMs`，缺省字段不写出）。
/// 文字、图片等其余块由调用方按原格式写出。
pub fn row(part: &Content) -> Option<Value> {
    contentPath(part)?;
    serde_json::to_value(core_content(part)).ok()
}
pub(crate) fn blockRow(block: &Block) -> Option<Value> {
    blockPath(block)?;
    serde_json::to_value(core_block(block)).ok()
}

/// 契约块的上游文字投影；文字与图片返回 `None`。
pub fn placeholder(part: &KernelContent) -> Option<String> {
    match part {
        KernelContent::Text { .. } | KernelContent::Image { .. } => None,
        _ => content(part.clone())
            .ok()
            .and_then(|c| format_media_placeholder(&c)),
    }
}

/// 与 s6 `estimate_message_tokens` 一致的字符估算；文字与图片由调用方自己计算。
pub fn estimatedChars(part: &Content) -> Option<usize> {
    match part {
        Content::Text { .. } | Content::Image { .. } => None,
        Content::Audio { .. } => Some(1600),
        Content::Video { .. } => Some(3200),
        Content::Resource { path, .. } => Some(128 + path.len()),
    }
}
pub(crate) fn blockChars(block: &Block) -> Option<usize> {
    match block {
        Block::Audio { .. } => Some(1600),
        Block::Video { .. } => Some(3200),
        Block::Resource { path, .. } => Some(128 + path.len()),
        Block::Text { .. }
        | Block::Image { .. }
        | Block::Thinking { .. }
        | Block::ToolCall { .. } => None,
    }
}

fn contentPath(part: &Content) -> Option<&str> {
    match part {
        Content::Audio { path, .. }
        | Content::Video { path, .. }
        | Content::Resource { path, .. } => Some(path),
        Content::Text { .. } | Content::Image { .. } => None,
    }
}
fn blockPath(block: &Block) -> Option<&str> {
    match block {
        Block::Audio { path, .. } | Block::Video { path, .. } | Block::Resource { path, .. } => {
            Some(path)
        }
        Block::Text { .. }
        | Block::Image { .. }
        | Block::Thinking { .. }
        | Block::ToolCall { .. } => None,
    }
}

/// 解析后的位置必须仍在工作区内。已存在的部分取真实路径比较，挡住经符号链接越界；
/// 尚不存在的尾段没有链接可跟，按字面拼接。悬空链接一律拒绝，以免目标日后出现在区外。
fn checkPath(root: &Path, path: &str) -> Result<()> {
    validate_media_path(path).map_err(|_| invalidPath)?;
    let root = coda_core::path::canonicalizePath(root).map_err(|_| invalidPath)?;
    let mut probe: PathBuf = root.join(path);
    loop {
        match coda_core::path::canonicalizePath(&probe) {
            Ok(real) if coda_core::path::isSameOrWithinPath(&root, &real) => return Ok(()),
            Ok(_) => return Err(invalidPath),
            Err(e)
                if e.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(&probe).is_err() =>
            {
                if !probe.pop() || !coda_core::path::isSameOrWithinPath(&root, &probe) {
                    return Err(invalidPath);
                }
            }
            Err(_) => return Err(invalidPath),
        }
    }
}

/// 只核对路径形式、不访问磁盘。只用于已在内核读入或提交时核对过边界的存档内容。
pub fn checkForm(part: &Content) -> Result<()> {
    match contentPath(part) {
        Some(path) => validate_media_path(path).map_err(|_| invalidPath),
        None => Ok(()),
    }
}

// ACT: 只在出现媒体块时访问磁盘，次数等于媒体块数；没有缓存，块很多时再按会话缓存已核对的路径。
pub fn checkContent(workspace: &str, content: &[Content]) -> Result<()> {
    content
        .iter()
        .filter_map(contentPath)
        .try_for_each(|path| checkPath(Path::new(workspace), path))
}
pub(crate) fn checkBlocks(workspace: &str, blocks: &[Block]) -> Result<()> {
    blocks
        .iter()
        .filter_map(blockPath)
        .try_for_each(|path| checkPath(Path::new(workspace), path))
}
pub(crate) fn checkMessage(workspace: &str, message: &Message) -> Result<()> {
    match message {
        Message::System { content } | Message::User { content } => checkContent(workspace, content),
        Message::Custom(custom) => checkContent(workspace, &custom.content),
        Message::Tool { result, .. } => checkContent(workspace, &result.content),
        Message::Assistant { blocks }
        | Message::Aborted {
            partial: blocks, ..
        } => checkBlocks(workspace, blocks),
        Message::Summary { .. } => Ok(()),
    }
}

/// 所有工具宿主（Bun 桥与原生工具）都经这一层，进度与终态结果都先核对媒体路径。
pub(crate) struct CheckedTools {
    pub inner: Arc<dyn ToolHost>,
    pub workspace: Arc<str>,
    pub record: Arc<parking_lot::Mutex<crate::kernel::Record>>,
}
impl ToolHost for CheckedTools {
    fn definitions(&self, session_id: &str, run_id: &str) -> anyhow::Result<Vec<ToolDefinition>> {
        self.inner.definitions(session_id, run_id)
    }
    fn review<'a>(
        &'a self,
        call: &'a Invocation,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, anyhow::Result<bool>> {
        self.inner.review(call, cancel)
    }
    fn can_read_pair(&self, first: &Invocation, second: &Invocation) -> bool {
        if self.record.lock().dispatch.is_some() {
            return false;
        }
        self.inner.can_read_pair(first, second)
    }
    fn execute_read_pair<'a>(
        &'a self,
        first: &'a Invocation,
        second: &'a Invocation,
        cancel: CancellationToken,
    ) -> BoxFuture<'a, anyhow::Result<ReadPair<'a>>> {
        Box::pin(async move {
            if self.record.lock().dispatch.is_some() {
                return Err(KernelError("TOOL_RECOVERY_REQUIRED").into());
            }
            let pair = self.inner.execute_read_pair(first, second, cancel).await?;
            // 只读调用没有副作用派发凭据。按引擎取回结果的顺序逐项检查，不能提前轮询下一项。
            Ok(
                pair.map(|finish| -> BoxFuture<'a, anyhow::Result<ToolResult>> {
                    Box::pin(async move {
                        let result = finish.await?;
                        checkContent(&self.workspace, &result.content)?;
                        Ok(result)
                    })
                }),
            )
        })
    }
    fn execute<'a>(
        &'a self,
        call: &'a Invocation,
        update: &'a (dyn Fn(ToolResult) -> anyhow::Result<()> + Send + Sync),
        cancel: CancellationToken,
    ) -> BoxFuture<'a, anyhow::Result<ToolResult>> {
        Box::pin(async move {
            let checked = |result: ToolResult| -> anyhow::Result<()> {
                checkContent(&self.workspace, &result.content)?;
                update(result)
            };
            let result = self.inner.execute(call, &checked, cancel.clone()).await?;
            checkContent(&self.workspace, &result.content)?;
            if !cancel.is_cancelled()
                && let Some(dispatch) = &self.record.lock().dispatch
            {
                dispatch.received(&call.call.id, &call.call.name);
            }
            Ok(result)
        })
    }
}

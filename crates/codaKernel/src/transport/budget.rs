use anyhow::Result;
use coda::embedded::{Block, Content, Message, ModelRequest};

// 与 pi estimateTokens 一致：JS String.length 计 UTF-16 单元，每条消息单独向上取整。
fn chars(text: &str) -> usize {
    text.encode_utf16().count()
}

pub(super) fn promptTokens(request: &ModelRequest) -> Result<usize> {
    let tools = if request.tools.is_empty() {
        0
    } else {
        chars(&serde_json::to_string(&request.tools)?)
    };
    let mut tokens = (chars(&request.system_prompt) + tools).div_ceil(4);
    for message in &request.messages {
        let length = match message {
            Message::Custom(crate::embedded::CustomMessage { content, .. })
            | Message::User { content }
            | Message::System { content }
            | Message::Tool {
                result: coda::embedded::ToolResult { content, .. },
                ..
            } => content
                .iter()
                .map(|part| match part {
                    Content::Text { text } => chars(text),
                    Content::Image { .. } => 4800,
                    // 与 s6 estimate_message_tokens 相同的保守估算，高于占位文本的实际长度。
                    Content::Audio { .. } | Content::Video { .. } | Content::Resource { .. } => {
                        crate::media::estimatedChars(part).unwrap_or_default()
                    }
                })
                .sum(),
            Message::Assistant { blocks }
            | Message::Aborted {
                partial: blocks, ..
            } => {
                let mut length = 0;
                for block in blocks {
                    length += match block {
                        Block::Text { text } | Block::Thinking { text } => chars(text),
                        Block::ToolCall { call } => {
                            chars(&call.name) + chars(&serde_json::to_string(&call.args)?)
                        }
                        Block::Image { .. } => 4800,
                        Block::Audio { .. } | Block::Video { .. } | Block::Resource { .. } => {
                            crate::media::blockChars(block).unwrap_or_default()
                        }
                    };
                }
                length
            }
            Message::Summary { text } => chars(text),
        };
        tokens += length.div_ceil(4);
    }
    Ok(tokens)
}

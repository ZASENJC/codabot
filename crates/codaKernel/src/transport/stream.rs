//! 将两种协议的 SSE 转成完整内核消息。
use super::{
    DesktopModelTransport, Emit, StreamTransientError, TransportFailure, TransportFailureKind,
    isContextLengthExceeded, isTransientStreamCode, nextFrameWithIdle,
};
use anyhow::{Result, anyhow, bail, ensure};
use coda::embedded::{Block, ModelDelta, ModelReply, ToolCall, Usage};
use coda_core::model::{Finish, ProxyModelFrames};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct CompletionChoice {
    index: u16,
    delta: Option<coda_core::model::Delta>,
    message: Option<serde::de::IgnoredAny>,
    #[serde(rename = "finish_reason")]
    finish: Option<Finish>,
}

#[derive(Deserialize)]
struct CompletionEnvelope {
    #[serde(default)]
    choices: Vec<CompletionChoice>,
    usage: Option<coda_core::model::Usage>,
    error: Option<Value>,
}

#[derive(Default)]
struct CallParts {
    id: String,
    name: String,
    args: Option<String>,
}
impl CallParts {
    fn finish(self) -> Result<Block> {
        ensure!(
            !self.id.trim().is_empty() && !self.name.trim().is_empty(),
            "工具调用不完整"
        );
        let raw = self.args.ok_or_else(|| anyhow!("工具调用缺少参数"))?;
        let Value::Object(args) = crate::schema::args(if raw.is_empty() { "{}" } else { &raw })
            .map_err(|_| anyhow!("无效的工具参数"))?
        else {
            bail!("工具参数必须是对象")
        };
        Ok(Block::ToolCall {
            call: ToolCall {
                id: self.id,
                name: self.name,
                args,
            },
        })
    }
}

fn appendText(
    blocks: &mut Vec<Block>,
    thinking: bool,
    fragment: String,
    new: bool,
    emit: &Emit<'_>,
) -> Result<()> {
    if new
        || !matches!(
            (thinking, blocks.last()),
            (true, Some(Block::Thinking { .. })) | (false, Some(Block::Text { .. }))
        )
    {
        blocks.push(if thinking {
            Block::Thinking {
                text: String::new(),
            }
        } else {
            Block::Text {
                text: String::new(),
            }
        });
    }
    let block_id = format!("block{}", blocks.len());
    let Some(Block::Text { text } | Block::Thinking { text }) = blocks.last_mut() else {
        bail!("无效流块")
    };
    text.push_str(&fragment);
    if !fragment.is_empty() {
        emit(if thinking {
            ModelDelta::Thinking {
                block_id,
                delta: fragment,
            }
        } else {
            ModelDelta::Text {
                block_id,
                delta: fragment,
            }
        })?;
    }
    Ok(())
}

pub(super) async fn completionsReply(
    mut frames: ProxyModelFrames,
    emit: &Emit<'_>,
) -> Result<ModelReply> {
    let mut blocks = vec![];
    let mut calls: BTreeMap<u16, CallParts> = BTreeMap::new();
    let mut finish = None;
    let mut usage = None;
    let mut finished = false;
    loop {
        let data = nextFrameWithIdle(&mut frames).await?;
        if data == b"[DONE]" {
            if !finished {
                return Err(TransportFailure::new(
                    TransportFailureKind::InvalidStreamResponse,
                    "模型流结束状态无效",
                )
                .into());
            }
            break;
        }
        let envelope: CompletionEnvelope = serde_json::from_slice(&data).map_err(|_| {
            TransportFailure::new(
                TransportFailureKind::InvalidStreamResponse,
                "模型流 JSON 无效",
            )
        })?;
        if let Some(errVal) = envelope.error {
            let errObj = errVal.as_object();
            let errCode = errObj
                .and_then(|o| o.get("code").or_else(|| o.get("type")))
                .or_else(|| errVal.get("code").or_else(|| errVal.get("type")))
                .and_then(Value::as_str);
            let errMsg = errObj
                .and_then(|o| o.get("message"))
                .or_else(|| errVal.get("message"))
                .and_then(Value::as_str);
            if isContextLengthExceeded(errCode, errMsg) {
                return Err(crate::KernelError("MODEL_CONTEXT_LIMIT").into());
            }
            if errCode.is_some_and(isTransientStreamCode) {
                return Err(StreamTransientError {
                    code: errCode.unwrap_or_default().to_owned(),
                    message: errMsg.unwrap_or("上游模型流暂时过载或限流").to_owned(),
                    retryAfterSecs: None,
                }
                .into());
            }
            return Err(TransportFailure::new(
                TransportFailureKind::InvalidStreamResponse,
                "上游模型流返回错误",
            )
            .into());
        }
        ensure!(
            envelope.choices.len() <= 1
                && (!envelope.choices.is_empty() || envelope.usage.is_some())
                && envelope.usage.as_ref().is_none_or(|u| {
                    [u.input, u.output, u.cacheRead(), u.cacheWrite()]
                        .into_iter()
                        .all(|n| n <= i32::MAX as u64)
                }),
            "模型流响应格式无效"
        );
        if let Some(u) = envelope.usage {
            let (read, write) = (u.cacheRead(), u.cacheWrite());
            usage = Some(Usage {
                input: u.input.saturating_sub(read).saturating_sub(write),
                output: u.output,
                cache_read: read,
                cache_write: write,
            });
        }
        for choice in envelope.choices {
            ensure!(
                choice.index == 0 && !finished && choice.message.is_none(),
                "模型流响应格式无效"
            );
            if choice.finish.is_some() {
                finished = true;
                finish = choice.finish;
            }
            if let Some(delta) = choice.delta {
                ensure!(
                    delta.calls.len() <= 128 && delta.calls.iter().all(|t| t.index < 128),
                    "工具调用片段过多"
                );
                for (thinking, s) in [(true, delta.reasoning), (false, delta.content)] {
                    if let Some(s) = s.filter(|v| !v.is_empty()) {
                        appendText(&mut blocks, thinking, s, false, emit)?;
                    }
                }
                for tool in delta.calls {
                    let call = calls.entry(tool.index).or_default();
                    if let Some(id) = tool.id {
                        call.id.push_str(&id);
                    }
                    if let Some(f) = tool.function {
                        if let Some(name) = f.name {
                            call.name.push_str(&name);
                        }
                        if let Some(args) = f.arguments {
                            call.args.get_or_insert_with(String::new).push_str(&args);
                        }
                    }
                }
            }
        }
    }
    match finish {
        Some(Finish::Stop) if calls.is_empty() => (),
        Some(Finish::ToolCalls) if !calls.is_empty() => {
            for (i, (index, call)) in calls.into_iter().enumerate() {
                ensure!(index as usize == i, "工具调用片段不完整");
                blocks.push(call.finish()?);
            }
        }
        Some(Finish::Length) => {
            return Err(TransportFailure::new(
                TransportFailureKind::OutputTruncated,
                "模型输出被截断",
            )
            .into());
        }
        Some(Finish::ContentFilter) => {
            return Err(TransportFailure::new(
                TransportFailureKind::ContentRefused,
                "模型输出被过滤",
            )
            .into());
        }
        _ => {
            return Err(TransportFailure::new(
                TransportFailureKind::InvalidStreamResponse,
                "模型流结束状态无效",
            )
            .into());
        }
    }
    if blocks.is_empty() {
        return Err(TransportFailure::new(
            TransportFailureKind::InvalidStreamResponse,
            "模型没有返回内容",
        )
        .into());
    }
    Ok(ModelReply { blocks, usage })
}

/// 原生 Messages 的块必须完整关闭，才能将组装的工具参数交回内核审查。
enum NativeBlock {
    Text,
    Thinking(String),
    Redacted,
    Tool(CallParts, Value),
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().ok_or_else(|| anyhow!("模型流字段无效"))
}
fn nativeUsage(v: &Value, previous: &mut Option<Usage>) -> Result<()> {
    if v.is_null() {
        return Ok(());
    }
    ensure!(v.is_object(), "用量格式无效");
    let u = previous.get_or_insert_with(Usage::default);
    for (key, out) in [
        ("input_tokens", &mut u.input),
        ("output_tokens", &mut u.output),
        ("cache_read_input_tokens", &mut u.cache_read),
        ("cache_creation_input_tokens", &mut u.cache_write),
    ] {
        if let Some(n) = v.get(key).filter(|n| !n.is_null()) {
            *out = n
                .as_u64()
                .filter(|n| *n <= i32::MAX as u64)
                .ok_or_else(|| anyhow!("用量格式无效"))?;
        }
    }
    Ok(())
}

fn signedReplayIndex(blocks: &[Block], signedCount: usize) -> usize {
    // 编码时会跳过 Thinking 与空文本块，记录签名块位置时须同步扣除它们以免插入错位。
    blocks
        .iter()
        .filter(|b| {
            !matches!(b, Block::Thinking { .. })
                && !matches!(b, Block::Text { text } if text.is_empty())
        })
        .count()
        + signedCount
}

impl DesktopModelTransport {
    pub(super) async fn messagesReply(
        &self,
        mut frames: ProxyModelFrames,
        emit: &Emit<'_>,
    ) -> Result<ModelReply> {
        let mut blocks = Vec::new();
        let mut signed = Vec::new();
        let mut active = None;
        let mut position = 0u64;
        let mut start = false;
        let mut finish = None;
        let mut usage = None;
        loop {
            let data = nextFrameWithIdle(&mut frames).await?;
            let e = crate::schema::args(std::str::from_utf8(&data)?).map_err(|_| {
                TransportFailure::new(
                    TransportFailureKind::InvalidStreamResponse,
                    "模型流 JSON 无效",
                )
            })?;
            let index = e["index"].as_u64();
            match field(&e, "type")? {
                "ping" => (),
                "message_start" if !start => {
                    start = true;
                    nativeUsage(&e["message"]["usage"], &mut usage)?;
                }
                "content_block_start"
                    if start && finish.is_none() && active.is_none() && index == Some(position) =>
                {
                    let b = &e["content_block"];
                    active = Some(match field(b, "type")? {
                        "text" => {
                            appendText(&mut blocks, false, field(b, "text")?.into(), true, emit)?;
                            NativeBlock::Text
                        }
                        "thinking" => {
                            appendText(
                                &mut blocks,
                                true,
                                field(b, "thinking")?.into(),
                                true,
                                emit,
                            )?;
                            NativeBlock::Thinking(
                                b["signature"].as_str().unwrap_or_default().to_owned(),
                            )
                        }
                        "redacted_thinking" => {
                            let replayIndex = signedReplayIndex(&blocks, signed.len());
                            signed.push((
                                replayIndex,
                                json!({"type":"redacted_thinking","data":field(b,"data")?}),
                            ));
                            NativeBlock::Redacted
                        }
                        "tool_use" if b["input"].is_object() => NativeBlock::Tool(
                            CallParts {
                                id: field(b, "id")?.into(),
                                name: field(b, "name")?.into(),
                                args: None,
                            },
                            b["input"].clone(),
                        ),
                        _ => bail!("不支持的模型流内容块"),
                    });
                }
                "content_block_delta" if active.is_some() && index == Some(position) => {
                    let d = &e["delta"];
                    match (active.as_mut(), field(d, "type")?) {
                        (Some(NativeBlock::Text), "text_delta") => {
                            appendText(&mut blocks, false, field(d, "text")?.into(), false, emit)?
                        }
                        (Some(NativeBlock::Thinking(_)), "thinking_delta") => appendText(
                            &mut blocks,
                            true,
                            field(d, "thinking")?.into(),
                            false,
                            emit,
                        )?,
                        (Some(NativeBlock::Thinking(signature)), "signature_delta") => {
                            signature.push_str(field(d, "signature")?)
                        }
                        (Some(NativeBlock::Tool(call, initial)), "input_json_delta")
                            if initial.as_object().is_some_and(Map::is_empty) =>
                        {
                            call.args
                                .get_or_insert_with(String::new)
                                .push_str(field(d, "partial_json")?)
                        }
                        _ => bail!("模型流增量与内容块不匹配"),
                    }
                }
                "content_block_stop" if active.is_some() && index == Some(position) => {
                    match active.take() {
                        Some(NativeBlock::Tool(mut call, initial)) => {
                            if call.args.is_none() {
                                call.args = Some(serde_json::to_string(&initial)?);
                            }
                            blocks.push(call.finish()?);
                        }
                        Some(NativeBlock::Thinking(signature)) if !signature.is_empty() => {
                            let Some(Block::Thinking { text }) = blocks.last() else {
                                bail!("思考块缺失")
                            };
                            let replayIndex = signedReplayIndex(&blocks, signed.len());
                            signed.push((
                                replayIndex,
                                json!({"type":"thinking","thinking":text,"signature":signature}),
                            ));
                        }
                        _ => (),
                    }
                    position += 1;
                }
                "message_delta" if start && active.is_none() && finish.is_none() => {
                    finish = Some(field(&e["delta"], "stop_reason")?.to_owned());
                    nativeUsage(&e["usage"], &mut usage)?;
                }
                "message_stop" if finish.is_some() && active.is_none() => break,
                "error" => {
                    let errObj = e.get("error").and_then(Value::as_object);
                    let errCode = errObj
                        .and_then(|o| o.get("type").or_else(|| o.get("code")))
                        .or_else(|| e.get("code"))
                        .and_then(Value::as_str);
                    let errMsg = errObj
                        .and_then(|o| o.get("message"))
                        .or_else(|| e.get("message"))
                        .and_then(Value::as_str);
                    if isContextLengthExceeded(errCode, errMsg) {
                        return Err(crate::KernelError("MODEL_CONTEXT_LIMIT").into());
                    }
                    if errCode.is_some_and(isTransientStreamCode) {
                        return Err(StreamTransientError {
                            code: errCode.unwrap_or_default().to_owned(),
                            message: errMsg.unwrap_or("上游模型流暂时过载或限流").to_owned(),
                            retryAfterSecs: None,
                        }
                        .into());
                    }
                    return Err(TransportFailure::new(
                        TransportFailureKind::InvalidStreamResponse,
                        "上游模型流返回错误",
                    )
                    .into());
                }
                _ => {
                    return Err(TransportFailure::new(
                        TransportFailureKind::InvalidStreamResponse,
                        "模型流顺序或类型无效",
                    )
                    .into());
                }
            }
        }
        let firstCall = blocks.iter().find_map(|block| {
            if let Block::ToolCall { call } = block {
                Some(call)
            } else {
                None
            }
        });
        match (finish.as_deref(), firstCall) {
            (Some("end_turn" | "stop_sequence"), None) if !blocks.is_empty() => (),
            (Some("tool_use"), Some(call)) => {
                if !signed.is_empty() {
                    self.signed.lock().insert(call.id.clone(), signed);
                }
            }
            (Some("max_tokens" | "model_context_window_exceeded"), _) => {
                return Err(TransportFailure::new(
                    TransportFailureKind::OutputTruncated,
                    "模型输出被截断",
                )
                .into());
            }
            (Some("refusal"), _) => {
                return Err(TransportFailure::new(
                    TransportFailureKind::ContentRefused,
                    "模型拒绝生成",
                )
                .into());
            }
            _ => {
                return Err(TransportFailure::new(
                    TransportFailureKind::InvalidStreamResponse,
                    "模型流结束状态无效",
                )
                .into());
            }
        }
        Ok(ModelReply { blocks, usage })
    }
}

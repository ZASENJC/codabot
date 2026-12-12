//! 无状态 Responses：每次发送分支历史，同一工具续轮携回签名思考项。
use super::{
    DesktopModelTransport, Emit, StreamTransientError, TransportFailure, TransportFailureKind,
    blockText, isContextLengthExceeded, isTransientStreamCode, nextFrameWithIdle, plain,
};
use anyhow::{Result, anyhow, bail, ensure};
use coda::embedded::{
    Block, Content, Message, ModelDelta, ModelReply, ModelRequest, ToolCall, Usage,
};
use coda_core::model::ProxyModelFrames;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| anyhow!("Responses 字段不完整"))
}

// pi 历史会把 Responses 的 call_id 与输出项 id 以 | 相连。
fn callIds(id: &str) -> (&str, Option<&str>) {
    id.split_once('|')
        .map_or((id, None), |(call, item)| (call, Some(item)))
}

impl DesktopModelTransport {
    fn responsesAssistant(&self, blocks: &[Block]) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        let signed = blocks
            .iter()
            .find_map(|block| match block {
                Block::ToolCall { call } => Some(&call.id),
                _ => None,
            })
            .and_then(|id| self.signed.lock().get(id).cloned());
        for block in blocks {
            match block {
                Block::Text { text } => {
                    let t = self.scrub(text);
                    if !t.is_empty() {
                        items.push(json!({"role":"assistant","content":t}));
                    }
                }
                Block::Thinking { .. } => (),
                Block::ToolCall { call } => {
                    let (id, item) = callIds(&call.id);
                    let mut args = Value::Object(call.args.clone());
                    self.scrubValue(&mut args);
                    let mut f = json!({"type":"function_call","name":call.name,"call_id":id,"arguments":serde_json::to_string(&args)?});
                    if let Some(item) = item.filter(|id| signed.is_some() && id.starts_with("fc_"))
                    {
                        f["id"] = json!(item);
                    }
                    items.push(f);
                }
                Block::Image { .. } => return Err(crate::KernelError("MODEL_IMAGE_ROLE").into()),
                Block::Audio { .. } | Block::Video { .. } | Block::Resource { .. } => {
                    items.push(json!({"role":"assistant","content":self.scrub(&blockText(block)?)}))
                }
            }
        }
        if let Some(signed) = signed {
            for (index, item) in signed {
                ensure!(index <= items.len(), "思考项与工具历史不匹配");
                items.insert(index, item);
            }
        }
        if items.is_empty() {
            items.push(json!({"role":"assistant","content":"（无正文）"}));
        }
        Ok(items)
    }

    pub(super) fn responsesPayload(&self, req: &ModelRequest) -> Result<Value> {
        let mut input = Vec::new();
        let mut imageBytes = 0;
        if !req.system_prompt.is_empty() {
            input.push(json!({"role":"system","content":self.scrub(&req.system_prompt)}));
        }
        for msg in &req.messages {
            let item = match msg {
                Message::System { content } => {
                    json!({"role":"system","content":self.scrub(&plain(content)?)})
                }
                Message::Summary { text } => json!({"role":"user","content":self.scrub(text)}),
                Message::Custom(crate::embedded::CustomMessage { content, .. })
                | Message::User { content } => {
                    super::multipartMessage("user", self.parts(content, &mut imageBytes)?)
                }
                Message::Assistant { blocks } => {
                    input.extend(self.responsesAssistant(blocks)?);
                    continue;
                }
                Message::Tool {
                    call_id, result, ..
                } => {
                    let output = if result
                        .content
                        .iter()
                        .any(|p| matches!(p, Content::Image { .. }))
                    {
                        let mut parts = self.parts(&result.content, &mut imageBytes)?;
                        if result.is_error {
                            parts.insert(0, json!({"type":"input_text","text":"[tool error]"}));
                        }
                        Value::Array(parts)
                    } else {
                        let text = self.scrub(&plain(&result.content)?);
                        let text = if text.trim().is_empty() {
                            "(no tool output)".to_owned()
                        } else {
                            text
                        };
                        Value::String(if result.is_error {
                            format!("[tool error]\n{text}")
                        } else {
                            text
                        })
                    };
                    let mut item =
                        json!({"type":"function_call_output","call_id":callIds(call_id).0});
                    item["output"] = output;
                    item
                }
                Message::Aborted { .. } => bail!("中止历史须经内核投影"),
            };
            input.push(item);
        }
        let mut body = json!({"model":self.upstream,"input":null,"store":false,"stream":true});
        body["input"] = Value::Array(input);
        if !req.tools.is_empty() {
            body["tools"] = Value::Array(req.tools.iter().map(|t| {
                let mut schema = Value::Object(t.parameters.clone());
                self.scrubValue(&mut schema);
                json!({"type":"function","name":t.name,"description":self.scrub(&t.description),"parameters":schema,"strict":false})
            }).collect());
        }
        Ok(body)
    }

    pub(super) async fn responsesReply(
        &self,
        mut frames: ProxyModelFrames,
        emit: &Emit<'_>,
    ) -> Result<ModelReply> {
        let mut stream = Output::default();
        loop {
            let data = nextFrameWithIdle(&mut frames).await?;
            // 终态可能回显深层工具声明，C3 参数深度限制只在取出真正要执行的参数时应用。
            let e: Value = serde_json::from_slice(&data).map_err(|_| {
                TransportFailure::new(
                    TransportFailureKind::InvalidStreamResponse,
                    "Responses 流 JSON 无效",
                )
            })?;
            match string(&e, "type")? {
                "response.output_text.delta" | "response.refusal.delta" => {
                    stream.delta(&e, false, emit)?
                }
                "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                    stream.delta(&e, true, emit)?
                }
                "response.output_item.added" => {
                    let index = index(&e)?;
                    ensure!(stream.active.insert(index), "模型重复开始输出项");
                }
                "response.output_item.done" => {
                    let index = index(&e)?;
                    stream.active.remove(&index);
                    ensure!(
                        stream.done.insert(index, e["item"].clone()).is_none(),
                        "模型重复结束输出项"
                    );
                }
                "response.completed" => return stream.finish(self, &e["response"], emit),
                "response.incomplete" => {
                    return Err(
                        match e["response"]["incomplete_details"]["reason"].as_str() {
                            Some("max_output_tokens") => TransportFailure::new(
                                TransportFailureKind::OutputTruncated,
                                "模型输出被截断",
                            ),
                            Some("content_filter") => TransportFailure::new(
                                TransportFailureKind::ContentRefused,
                                "模型输出被过滤",
                            ),
                            _ => TransportFailure::new(
                                TransportFailureKind::InvalidStreamResponse,
                                "模型回复未完成",
                            ),
                        }
                        .into(),
                    );
                }
                "error" | "response.failed" => {
                    let errCode = e["code"]
                        .as_str()
                        .or_else(|| e["error"]["code"].as_str())
                        .or_else(|| e["error"]["type"].as_str())
                        .or_else(|| e["response"]["error"]["code"].as_str())
                        .or_else(|| e["response"]["error"]["type"].as_str());
                    let errMsg = e["message"]
                        .as_str()
                        .or_else(|| e["error"]["message"].as_str())
                        .or_else(|| e["response"]["error"]["message"].as_str());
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
                        "模型生成失败或已取消",
                    )
                    .into());
                }
                "response.cancelled" => {
                    return Err(TransportFailure::new(
                        TransportFailureKind::InvalidStreamResponse,
                        "模型生成失败或已取消",
                    )
                    .into());
                }
                // 工具只取完整终态中的参数；增量、心跳和生命周期通知不触发工具。
                _ => (),
            }
        }
    }
}

fn index(event: &Value) -> Result<usize> {
    let index = event["output_index"]
        .as_u64()
        .filter(|i| *i < 4000)
        .ok_or_else(|| anyhow!("模型输出序号无效"))?;
    Ok(index as usize)
}

#[derive(Default)]
struct Output {
    active: std::collections::BTreeSet<usize>,
    done: BTreeMap<usize, Value>,
    fragments: BTreeMap<(usize, bool), String>,
}

fn emitText(i: usize, thinking: bool, text: &str, emit: &Emit<'_>) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let block_id = format!("item{i}");
    let delta = text.to_owned();
    emit(if thinking {
        ModelDelta::Thinking { block_id, delta }
    } else {
        ModelDelta::Text { block_id, delta }
    })
}

impl Output {
    fn delta(&mut self, event: &Value, thinking: bool, emit: &Emit<'_>) -> Result<()> {
        let i = index(event)?;
        let fragment = string(event, "delta")?;
        self.fragments
            .entry((i, thinking))
            .or_default()
            .push_str(fragment);
        emitText(i, thinking, fragment, emit)
    }

    fn finish(
        mut self,
        transport: &DesktopModelTransport,
        response: &Value,
        emit: &Emit<'_>,
    ) -> Result<ModelReply> {
        ensure!(
            response["status"] == "completed" && response["error"].is_null(),
            "模型回复未正常完成"
        );
        // 有些兼容端只在 output_item.done 给完整内容。完整 response.output 还可能补回加密思考。
        let items = if let Some(items) = response["output"].as_array().filter(|v| !v.is_empty()) {
            ensure!(
                items.len() <= 4000
                    && self
                        .done
                        .keys()
                        .chain(&self.active)
                        .all(|i| *i < items.len()),
                "模型终态缺少输出项"
            );
            items.clone()
        } else {
            ensure!(
                self.active.is_empty() && self.done.keys().copied().eq(0..self.done.len()),
                "模型输出项未完整结束"
            );
            std::mem::take(&mut self.done).into_values().collect()
        };
        let mut blocks = vec![];
        let mut signed = vec![];
        // 仅统计实际会进入后续回放的项，避免无 encrypted_content 的推理项造成插入下标错位。
        let mut replayIndex = 0usize;
        for (i, item) in items.iter().enumerate() {
            ensure!(
                item.get("status").is_none_or(|v| v == "completed"),
                "模型输出项未完成"
            );
            match string(item, "type")? {
                "function_call" => {
                    blocks.push(functionCall(item)?);
                    replayIndex += 1;
                }
                "reasoning" | "message" => {
                    let thinking = item["type"] == "reasoning";
                    let mut text = outputText(item, thinking)?;
                    let streamed = self.fragments.remove(&(i, thinking)).unwrap_or_default();
                    if text.is_empty() && thinking {
                        text = streamed.clone();
                    }
                    let suffix = text
                        .strip_prefix(&streamed)
                        .ok_or_else(|| anyhow!("模型输出与增量不一致"))?;
                    emitText(i, thinking, suffix, emit)?;
                    if thinking {
                        if let Some(replay) = reasoningItem(item)? {
                            signed.push((replayIndex, replay));
                            replayIndex += 1;
                        }
                        blocks.push(Block::Thinking { text });
                    } else {
                        if !text.is_empty() {
                            replayIndex += 1;
                        }
                        blocks.push(Block::Text { text });
                    }
                }
                _ => bail!("模型返回未请求的输出类型"),
            }
        }
        ensure!(
            self.fragments.is_empty() && !blocks.is_empty(),
            "模型终态内容不完整"
        );
        let usage = usage(&response["usage"])?;
        if !signed.is_empty()
            && let Some(id) = blocks.iter().find_map(|b| match b {
                Block::ToolCall { call } => Some(&call.id),
                _ => None,
            })
        {
            transport.signed.lock().insert(id.clone(), signed);
        }
        Ok(ModelReply { blocks, usage })
    }
}

fn outputText(item: &Value, thinking: bool) -> Result<String> {
    let parts = if thinking {
        item["summary"]
            .as_array()
            .filter(|a| !a.is_empty())
            .or_else(|| item["content"].as_array())
    } else {
        ensure!(item["role"] == "assistant", "模型回复角色无效");
        Some(
            item["content"]
                .as_array()
                .ok_or_else(|| anyhow!("模型缺少输出正文"))?,
        )
    };
    let mut text = String::new();
    for part in parts.into_iter().flatten() {
        let key = match (thinking, string(part, "type")?) {
            (false, "output_text") | (true, "summary_text" | "reasoning_text") => "text",
            (false, "refusal") => "refusal",
            _ => bail!("模型输出正文类型无效"),
        };
        text.push_str(string(part, key)?);
    }
    Ok(text)
}

fn reasoningItem(item: &Value) -> Result<Option<Value>> {
    // store: false 下只有携带非空加密内容的推理项才能回放，否则上游会报 Item not found。
    let Some(encrypted) = item["encrypted_content"].as_str().filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let mut replay = json!({"type":"reasoning","encrypted_content":encrypted,"summary":[]});
    if let Some(id) = item["id"].as_str() {
        replay["id"] = json!(id);
    }
    if let Some(summary) = item["summary"].as_array() {
        let summaries = summary
            .iter()
            .map(|part| Ok(json!({"type":"summary_text","text":string(part,"text")?})))
            .collect::<Result<Vec<_>>>()?;
        replay["summary"] = Value::Array(summaries);
    }
    Ok(Some(replay))
}

fn functionCall(item: &Value) -> Result<Block> {
    let call = string(item, "call_id")?;
    let name = string(item, "name")?;
    ensure!(
        !call.trim().is_empty() && !call.contains('|') && !name.trim().is_empty(),
        "工具调用缺少有效标识"
    );
    let id = match item["id"].as_str() {
        Some(id) if id.starts_with("fc_") && !id.contains('|') => format!("{call}|{id}"),
        _ => call.to_owned(),
    };
    let Value::Object(args) =
        crate::schema::args(string(item, "arguments")?).map_err(|_| anyhow!("工具调用参数无效"))?
    else {
        bail!("工具调用参数必须为对象")
    };
    Ok(Block::ToolCall {
        call: ToolCall {
            id,
            name: name.to_owned(),
            args,
        },
    })
}

fn usage(value: &Value) -> Result<Option<Usage>> {
    if value.is_null() {
        return Ok(None);
    }
    let count = |v: &Value| {
        v.as_u64()
            .filter(|n| *n <= i32::MAX as u64)
            .ok_or_else(|| anyhow!("模型用量无效"))
    };
    let input = count(&value["input_tokens"])?;
    let cached = &value["input_tokens_details"]["cached_tokens"];
    let cache_read = if cached.is_null() { 0 } else { count(cached)? };
    ensure!(cache_read <= input, "模型缓存用量无效");
    Ok(Some(Usage {
        input: input - cache_read,
        output: count(&value["output_tokens"])?,
        cache_read,
        cache_write: 0,
    }))
}

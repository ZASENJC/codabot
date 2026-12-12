//! 单次工具调用。先发运行中事件，授权后统一记账，最后写回会话和模型上下文。
use super::*;
use crate::approval::ApprovedCall;
use coda_science::tools::ScienceToolContext;

fn textToolResult(outcome: Result<Value, String>) -> anyhow::Result<KernelToolResult> {
    let wire = match outcome {
        Ok(value) => {
            let text = serde_json::to_string(&value)?;
            json!({ "content": [{ "type": "text", "text": text }], "details": value })
        }
        Err(message) => {
            json!({ "content": [{ "type": "text", "text": message }], "isError": true })
        }
    };
    toolResult(wire)
}

fn toolResultText(result: &KernelToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|part| match part {
            KernelContent::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 交给模型的工具结果：文字原样；浏览器截图只给支持视觉的模型，否则换成一句说明，不把 base64 当文字塞进上下文。
fn modelToolContent(result: &KernelToolResult, vision: bool) -> Vec<Content> {
    result
        .content
        .iter()
        .filter_map(|part| match part {
            KernelContent::Text { text } => Some(Content::Text { text: text.clone() }),
            KernelContent::Image { .. } if vision => coda_kernel::media::content(part.clone()).ok(),
            KernelContent::Image { .. } => Some(Content::Text {
                text: "（截图已省略：所选模型不支持图片输入）".to_owned(),
            }),
            _ => None,
        })
        .collect()
}

pub(super) fn buildWorkspaceScienceTools(
    isLocal: bool,
    scienceMemoryCtx: Option<&crate::memory::MemoryContext>,
    withBrowser: bool,
) -> Vec<ToolDefinition> {
    let mut tools = Vec::new();
    for desc in scienceToolDescriptorsForMode(ToolCatalogMode::ScienceWorkspace) {
        if !isLocal && desc.name.as_str() == "zoteroLibrary" {
            continue;
        }
        if let Ok(Value::Object(params)) = serde_json::to_value(&desc.parameters) {
            tools.push(ToolDefinition {
                name: desc.name.to_string(),
                description: desc.description,
                parameters: params,
            });
        }
    }
    if let Some(memCtx) = scienceMemoryCtx {
        let desc = memCtx.descriptor();
        if let (Some(description), Some(params)) = (
            desc.get("description").and_then(Value::as_str),
            desc.get("parameters").and_then(Value::as_object),
        ) {
            tools.push(ToolDefinition {
                name: "memory".to_owned(),
                description: description.to_owned(),
                parameters: params.clone(),
            });
        }
    }
    if withBrowser && let Value::Object(params) = browserParameters() {
        tools.push(ToolDefinition {
            name: "browser".to_owned(),
            description: browserToolDescription.to_owned(),
            parameters: params,
        });
    }
    tools
}

#[derive(Default)]
pub(super) struct Answer {
    pub(super) thinking: String,
    pub(super) text: String,
}

impl Answer {
    fn callback(
        answer: &Arc<Mutex<Self>>,
        tx: &mpsc::UnboundedSender<Bytes>,
    ) -> ChatStreamCallback {
        let answer = answer.clone();
        let tx = tx.clone();
        Arc::new(move |delta| {
            let (kind, delta) = match delta {
                ChatStreamDelta::Thinking(d) => {
                    answer.lock().thinking.push_str(&d);
                    ("thinking", d)
                }
                ChatStreamDelta::Text(d) => {
                    answer.lock().text.push_str(&d);
                    ("text", d)
                }
            };
            sendNdjsonEvent(&tx, &json!({"type":kind,"delta":delta}));
        })
    }

    fn fallback(&mut self, tx: &mpsc::UnboundedSender<Bytes>, reply: &ModelReply) {
        if !self.thinking.trim().is_empty() && !self.text.trim().is_empty() {
            return;
        }
        let (text, thinking) = extractReplyTextAndThinking(reply);
        if let Some(delta) = thinking
            && self.thinking.trim().is_empty()
        {
            sendNdjsonEvent(tx, &json!({"type":"thinking","delta":delta}));
            self.thinking = delta;
        }
        if !text.is_empty() && self.text.trim().is_empty() {
            sendNdjsonEvent(tx, &json!({"type":"text","delta":text}));
            self.text = text;
        }
    }
}

pub(super) struct ChatTurn<'a> {
    pub(super) tx: &'a mpsc::UnboundedSender<Bytes>,
    pub(super) cancel: &'a CancellationToken,
    pub(super) model: &'a ScienceChatApprovalHost,
    pub(super) approval: &'a TurnApproval,
    pub(super) recorded: Vec<Value>,
}

pub(super) enum Completion {
    Done,
    Cancelled,
    Failed(String, &'static str),
}

impl ChatTurn<'_> {
    pub(super) async fn run(
        &mut self,
        mut messages: Vec<Message>,
        thinkingLevel: Option<RunOptionsThinkingLevel>,
        systemPrompt: &str,
        tools: &[ToolDefinition],
        calls: Option<&ToolCalls<'_>>,
        answer: &Arc<Mutex<Answer>>,
    ) -> Completion {
        let callback = Answer::callback(answer, self.tx);
        for step in 0..maxChatRequests {
            if self.cancel.is_cancelled() {
                return Completion::Cancelled;
            }
            if step > 0 {
                let mut output = answer.lock();
                if !output.text.is_empty() && !output.text.ends_with('\n') {
                    output.text.push_str("\n\n");
                    sendNdjsonEvent(self.tx, &json!({"type":"text","delta":"\n\n"}));
                }
            }
            let response = self
                .model
                .chatClient
                .completeStreamWithTools(
                    &self.model.bound,
                    StreamChatRequest {
                        thinkingLevel,
                        systemPrompt,
                        messages: messages.clone(),
                        tools: if calls.is_some() {
                            tools.to_vec()
                        } else {
                            Vec::new()
                        },
                        onDelta: callback.clone(),
                        cancel: self.cancel,
                    },
                )
                .await;
            let reply = match response {
                Ok(reply) => reply,
                Err(err) if self.cancel.is_cancelled() || err.code == "CANCELLED" => {
                    return Completion::Cancelled;
                }
                Err(err) => return Completion::Failed(err.message, err.code),
            };
            answer.lock().fallback(self.tx, &reply);
            let Some(calls) = calls else {
                return Completion::Done;
            };
            let mut results = Vec::new();
            for block in &reply.blocks {
                let Block::ToolCall { call } = block else {
                    continue;
                };
                if self.cancel.is_cancelled() {
                    return Completion::Cancelled;
                }
                let call = ToolCall {
                    toolCallId: call.id.clone(),
                    name: call.name.clone(),
                    label: None,
                    params: Value::Object(call.args.clone()),
                    revision: 1,
                };
                match self.tool(calls, call).await {
                    Ok(result) => results.push(result),
                    Err(_) if self.cancel.is_cancelled() => return Completion::Cancelled,
                    Err(message) => return Completion::Failed(message, "TOOL_APPROVAL_FAILED"),
                }
            }
            if results.is_empty() {
                return Completion::Done;
            }
            messages.push(Message::Assistant {
                blocks: reply.blocks,
            });
            messages.extend(results);
        }
        if self.cancel.is_cancelled() {
            return Completion::Cancelled;
        }
        Completion::Failed(
            format!(
                "本轮已连续请求模型 {maxChatRequests} 次仍未做完，先停在这里；回复「继续」可接着做"
            ),
            "REQUEST_LIMIT",
        )
    }
}

pub(super) struct ToolCalls<'a> {
    pub session: &'a SessionTurn,
    pub context: ScienceToolContext,
    pub authority: &'a crate::model::ModelAuthority,
    pub local: bool,
    pub memory: Option<ScienceWorkspaceMemory>,
    pub browser: Option<Arc<dyn BrowserBridge>>,
    pub asker: Option<Arc<dyn Asker>>,
}

// 策略拒绝和工具故障交回模型，审查通道失效则必须终止整个回合。
enum Failure {
    Report(String),
    Stop(String),
}

impl ToolCalls<'_> {
    async fn memory(
        &self,
        approved: &ApprovedCall,
        bound: &Arc<BoundModel>,
    ) -> anyhow::Result<KernelToolResult> {
        let Some((store, context, _)) = &self.memory else {
            return textToolResult(Err("当前论文工作区记忆未启用".into()));
        };
        let embedder = store.embedder(bound).await.ok().flatten();
        let result = store
            .execute(context, approved.params().clone(), embedder)
            .await
            .map(|mut value| {
                value
                    .get_mut("details")
                    .map(Value::take)
                    .unwrap_or_default()
            })
            .map_err(|error| error.message);
        if result.is_ok() {
            store.spawnIndexMemories(
                self.authority,
                self.local,
                context.leaseClient().map(str::to_owned),
            );
        }
        textToolResult(result)
    }

    async fn browser(
        &self,
        callId: &str,
        approved: &ApprovedCall,
        cancel: &CancellationToken,
    ) -> anyhow::Result<KernelToolResult> {
        let Some(bridge) = &self.browser else {
            return textToolResult(Err("受控浏览器当前不可用".to_owned()));
        };
        // 与 Coda 按工作区、会话隔离。停止或断页时优先取消进行中的操作。
        let context = BrowserContext {
            instanceId: "browser".to_owned(),
            pluginId: "browser".to_owned(),
            callId: callId.to_owned(),
            workspaceId: Some(self.session.dir.to_string_lossy().into_owned()),
            ownerSessionId: format!("science:{}", self.session.sessionId),
            isOwner: true,
            restricted: false,
            mobile: false,
        };
        let guard = approved.turnGuard();
        let args = approved.params().as_object().cloned().unwrap_or_default();
        let pending = callBrowser(
            BrowserTurnCall {
                bridge: bridge.as_ref(),
                context: &context,
                turnGuard: Some(&guard),
                asker: self.asker.as_ref(),
                cancel,
            },
            args,
        );
        tokio::select! {
            biased;
            _ = cancel.cancelled() => textToolResult(Err("浏览器操作已取消".to_owned())),
            res = pending => match res {
                Ok(output) => Ok(output.result),
                Err(failure) => hostFailureToResult(&failure),
            },
        }
    }

    async fn execute(
        &self,
        call: &ToolCall,
        model: &Arc<BoundModel>,
        approval: &TurnApproval,
        cancel: &CancellationToken,
    ) -> Result<KernelToolResult, Failure> {
        validateLocalOwnerScienceTool(self.local, &call.name, &call.params)
            .map_err(|message| Failure::Report(message.to_owned()))?;
        let approved = approval
            .review(call, cancel)
            .await
            .and_then(|()| approval.take(call))
            .map_err(|denied| {
                if denied.isToolError() {
                    Failure::Report(denied.to_string())
                } else {
                    Failure::Stop(denied.to_string())
                }
            })?;
        approved
            .checkActive()
            .map_err(|denied| Failure::Stop(denied.to_string()))?;
        let raw = match call.name.as_str() {
            "memory" => self.memory(&approved, model).await,
            "browser" => self.browser(&call.toolCallId, &approved, cancel).await,
            _ => textToolResult(
                executeScienceTool(
                    &self.context,
                    ToolCatalogMode::ScienceWorkspace,
                    &call.name,
                    approved.params(),
                    cancel,
                )
                .await
                .map_err(|err| err.message),
            ),
        };
        // 所有成功返回的工具结果（含工具自身错误）在这里统一记账和脱敏一次。
        raw.map(|result| approved.finish(result, false))
            .map_err(|e| Failure::Report(e.to_string()))
    }
}

impl ChatTurn<'_> {
    /// 只有不可恢复的审批错误才没有模型消息。三种结果都保留一个终态工具记录。
    async fn tool(&mut self, tools: &ToolCalls<'_>, call: ToolCall) -> Result<Message, String> {
        let args = redactSecrets(&call.params);
        sendNdjsonEvent(
            self.tx,
            &json!({"type":"tool","tool":{
                "id":call.toolCallId,"name":call.name,"status":"running","args":args
            }}),
        );
        let outcome = tools
            .execute(&call, &self.model.bound, self.approval, self.cancel)
            .await;
        let failed = if self.cancel.is_cancelled() {
            "interrupted"
        } else {
            "error"
        };
        let (status, details, reply) = match outcome {
            Ok(result) => {
                let is_error = result.is_error == Some(true);
                let content = modelToolContent(&result, self.model.bound.description().vision);
                let (status, details) = if is_error {
                    (failed, json!({"error":toolResultText(&result)}))
                } else {
                    ("success", result.details.0)
                };
                (
                    status,
                    details,
                    Ok(ToolResult {
                        content,
                        details: Value::Null,
                        is_error,
                    }),
                )
            }
            Err(Failure::Report(message)) => {
                let details = json!({"error":message});
                let result = ToolResult {
                    content: vec![Content::Text { text: message }],
                    details: Value::Null,
                    is_error: true,
                };
                (failed, details, Ok(result))
            }
            Err(Failure::Stop(message)) => (failed, json!({"error":message}), Err(message)),
        };
        let mut entry = json!({"id":call.toolCallId,"name":call.name,"status":status});
        entry["args"] = args;
        entry["result"] = details;
        sendNdjsonEvent(self.tx, &json!({"type":"tool","tool":entry}));
        self.recorded.push(entry);
        reply.map(|result| Message::Tool {
            call_id: call.toolCallId,
            name: call.name,
            result,
        })
    }
}

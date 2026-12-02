//! Science 单模型流式语义研讨路由：`/api/science/chat/{stream,stop}`。
//! 支持将 `pinnedRefs` 文献/知识卡分块注入上下文，在模型支持工具调用时开放工作区只读检索工具
//! （`literatureSearch` 与 `scienceKnowledge` 的 `search`/`read`），并将完整回合历史落盘至 `sci-<sessionId>.json`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    isDesktopLocalOwner, mapScienceError, ndjsonResponse, parsePinnedRefs,
    parseThinkingLevelOpt, relayIdentityFor, requireAuthorizedWriteLease,
    requireDirectoryField, requireModelAuthority, resolveAuthorizedDir, sendNdjsonEvent,
    sessions::{loadOrCreateStoredSession, saveStoredSession, validateSessionId},
};
use crate::{
    routes::{Caller, Control, Fail, Out, trimmed, unavailable},
    science::{
        modelBridge::{AuthorityScienceChatClient, StreamChatRequest, extractReplyTextAndThinking},
        toolBridge::{ScienceContextParams, buildScienceToolContext},
    },
    turn::TurnError,
};
use coda_kernel::embedded::{Block, Content, Message, ToolDefinition, ToolResult};
use coda_science::{
    prompts::scienceSystemPromptText,
    roundtable::{ChatStreamCallback, ChatStreamDelta, buildPinnedContext},
    tools::{ToolCatalogMode, executeScienceTool, scienceToolDescriptorsForMode},
    workspace::nowIsoUtc,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const maxChatToolTurns: usize = 6;

fn buildReadonlyScienceTools() -> Vec<ToolDefinition> {
    let mut tools = Vec::new();
    for desc in scienceToolDescriptorsForMode(ToolCatalogMode::ScienceWorkspace) {
        match desc.name.as_str() {
            "literatureSearch" => {
                if let Ok(Value::Object(params)) = serde_json::to_value(&desc.parameters) {
                    tools.push(ToolDefinition {
                        name: desc.name.to_string(),
                        description: desc.description,
                        parameters: params,
                    });
                }
            }
            "scienceKnowledge" => {
                if let Ok(Value::Object(mut params)) = serde_json::to_value(&desc.parameters) {
                    if let Some(Value::Object(props)) = params.get_mut("properties") {
                        props.insert(
                            "action".to_owned(),
                            json!({
                                "type": "string",
                                "enum": ["search", "read"],
                                "description": "Read-only search or page/line read on the paper workspace"
                            }),
                        );
                    }
                    tools.push(ToolDefinition {
                        name: desc.name.to_string(),
                        description: "Read-only hybrid search (`search`) and page/line reader (`read`) on the current paper workspace literature and knowledge base.".to_owned(),
                        parameters: params,
                    });
                }
            }
            _ => {}
        }
    }
    tools
}

fn validateReadonlyChatTool(name: &str, args: &Value) -> Result<(), String> {
    match name {
        "literatureSearch" => Ok(()),
        "scienceKnowledge" => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            if matches!(action, "search" | "read") {
                Ok(())
            } else {
                Err("单模型研讨对话仅开放只读文献/知识库检索（search / read），写操作请使用圆桌卡片保存或右侧导入面板".to_owned())
            }
        }
        _ => Err(format!("单模型研讨未开放工具：{name}")),
    }
}

fn pushConversationMessage(out: &mut Vec<Message>, msg: Message) {
    match (out.last_mut(), &msg) {
        (Some(Message::User { content: prev }), Message::User { content: next }) => {
            prev.extend(next.iter().cloned());
        }
        _ => out.push(msg),
    }
}

fn buildHistoryMessages(storedMessages: &[Value], currentPrompt: &str) -> Vec<Message> {
    let mut out = Vec::new();
    for item in storedMessages {
        let Some(role) = item.get("role").and_then(Value::as_str) else {
            continue;
        };
        let text = item
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if text.is_empty() {
            continue;
        }
        match role {
            "user" => pushConversationMessage(
                &mut out,
                Message::User {
                    content: vec![Content::Text {
                        text: text.to_owned(),
                    }],
                },
            ),
            "assistant" => {
                if out.is_empty() {
                    continue;
                }
                pushConversationMessage(
                    &mut out,
                    Message::Assistant {
                        blocks: vec![Block::Text {
                            text: text.to_owned(),
                        }],
                    },
                );
            }
            "roundtable" => {
                if out.is_empty() {
                    continue;
                }
                pushConversationMessage(
                    &mut out,
                    Message::Assistant {
                        blocks: vec![Block::Text {
                            text: format!("[此前圆桌主持收束结论]\n{text}"),
                        }],
                    },
                );
            }
            _ => {}
        }
    }
    pushConversationMessage(
        &mut out,
        Message::User {
            content: vec![Content::Text {
                text: currentPrompt.to_owned(),
            }],
        },
    );
    out
}

pub(super) async fn stream(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Out, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let prompt = trimmed(input, "prompt", 1, 128_000)?.to_owned();
    let modelId = trimmed(input, "modelId", 1, 256)?.to_owned();
    let thinkingLevel = parseThinkingLevelOpt(input.get("thinkingLevel"))?;
    let (pinnedUi, pinnedCore) = parsePinnedRefs(input.get("pinnedRefs"));

    let isLocal = isDesktopLocalOwner(caller);
    if modelId.starts_with("custom:") && !isLocal {
        return Err(TurnError::forbidden("接力或配对连接不可使用本机离线自定义供应商").into());
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(control, caller, &dir, lease)?;

    let authority = requireModelAuthority(control)?.clone();
    let relayId = relayIdentityFor(caller);
    let dataRoot = control.data.clone();
    let memoryStore = control.memory.clone();
    let outbound = control.scienceOutbound()?;

    let existingStored = tokio::task::spawn_blocking({
        let dir = dir.clone();
        let sessionId = sessionId.clone();
        let promptTitle: String = prompt.chars().take(48).collect();
        move || loadOrCreateStoredSession(&dir, &sessionId, &promptTitle, "single")
    })
    .await
    .map_err(|_| unavailable())?
    .map_err(mapScienceError)?;

    let cancel = CancellationToken::new();
    let runUuid = control.scienceRuns.registerChat(&dir, &sessionId, cancel.clone());
    let (tx, rx) = mpsc::unbounded_channel();
    let runs = control.scienceRuns.clone();
    let taskCancel = cancel.clone();

    tokio::spawn(async move {
        struct ChatCleanup {
            runs: Arc<crate::science::ScienceRunRegistry>,
            dir: PathBuf,
            sessionId: String,
            runUuid: Uuid,
        }
        impl Drop for ChatCleanup {
            fn drop(&mut self) {
                self.runs.clearChat(&self.dir, &self.sessionId, self.runUuid);
            }
        }
        let _cleanup = ChatCleanup {
            runs: runs.clone(),
            dir: dir.clone(),
            sessionId: sessionId.clone(),
            runUuid,
        };

        let assistantEntryId = Uuid::new_v4().to_string();
        let userCreatedAt = nowIsoUtc();
        sendNdjsonEvent(&tx, &json!({ "type": "session", "sessionId": sessionId }));
        sendNdjsonEvent(
            &tx,
            &json!({ "type": "entry", "entryId": assistantEntryId, "role": "assistant" }),
        );

        let chatClient = AuthorityScienceChatClient::new(
            authority.clone(),
            dir.clone(),
            isLocal,
            relayId.clone(),
        );
        let bound = match chatClient.bindForRequest(&modelId, None, &taskCancel).await {
            Ok(b) => b,
            Err(err) => {
                if taskCancel.is_cancelled() || err.code == "CANCELLED" {
                    sendNdjsonEvent(&tx, &json!({ "type": "done", "cancelled": true }));
                } else {
                    sendNdjsonEvent(
                        &tx,
                        &json!({ "type": "error", "message": err.message, "code": err.code }),
                    );
                }
                return;
            }
        };

        let pinnedContext = buildPinnedContext(&dir, &pinnedCore);
        let composedPrompt = if pinnedContext.is_empty() {
            prompt.clone()
        } else {
            format!("{pinnedContext}\n\n### 当前研究提问\n\n{prompt}")
        };
        let systemPrompt = format!(
            "{}\n\n你处于科研工作区单模型研讨模式：严格以工作区文献、知识卡与搜索结果为准作答；如需要查证工作区文献原文或最新公开论文，可调用只读检索工具 `scienceKnowledge`（`search`/`read`）或 `literatureSearch`。",
            scienceSystemPromptText()
        );
        let mut kernelMessages = buildHistoryMessages(&existingStored.messages, &composedPrompt);

        let tools = if bound.description().toolCalls {
            buildReadonlyScienceTools()
        } else {
            Vec::new()
        };

        let mut toolCtx = if !tools.is_empty() {
            buildScienceToolContext(ScienceContextParams {
                dataRoot: dataRoot.clone(),
                workspace: Some(dir.clone()),
                clientId: leaseOwned.clone(),
                outbound: Some(outbound.clone()),
                model: Some(&authority),
                memory: Some(&memoryStore),
                localOwner: isLocal,
                relayIdentity: relayId.clone(),
                visionModelId: None,
                resolveDirectory: None,
                openWorkspaceHandler: None,
            })
            .await
            .ok()
        } else {
            None
        };

        let accum = Arc::new(Mutex::new((String::new(), String::new())));
        let mut recordedTools: Vec<Value> = Vec::new();
        let mut finalError: Option<(String, String)> = None;
        let mut completed = false;

        for turnIdx in 0..maxChatToolTurns {
            if taskCancel.is_cancelled() {
                break;
            }
            if turnIdx > 0 {
                let mut g = accum.lock();
                if !g.1.is_empty() && !g.1.ends_with('\n') {
                    g.1.push_str("\n\n");
                    sendNdjsonEvent(&tx, &json!({ "type": "text", "delta": "\n\n" }));
                }
            }

            let txDelta = tx.clone();
            let accumDelta = Arc::clone(&accum);
            let cb: ChatStreamCallback = Arc::new(move |delta| match delta {
                ChatStreamDelta::Thinking(d) => {
                    accumDelta.lock().0.push_str(&d);
                    sendNdjsonEvent(&txDelta, &json!({ "type": "thinking", "delta": d }));
                }
                ChatStreamDelta::Text(d) => {
                    accumDelta.lock().1.push_str(&d);
                    sendNdjsonEvent(&txDelta, &json!({ "type": "text", "delta": d }));
                }
            });

            let reply = match chatClient
                .completeStreamWithTools(
                    &bound,
                    StreamChatRequest {
                        thinkingLevel,
                        systemPrompt: &systemPrompt,
                        messages: kernelMessages.clone(),
                        tools: if toolCtx.is_some() {
                            tools.clone()
                        } else {
                            Vec::new()
                        },
                        onDelta: cb,
                        cancel: &taskCancel,
                    },
                )
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    if !taskCancel.is_cancelled() && err.code != "CANCELLED" {
                        finalError = Some((err.message, err.code.to_owned()));
                    }
                    break;
                }
            };

            let (stepText, stepThinking) = extractReplyTextAndThinking(&reply);
            if let Some(t) = stepThinking
                && accum.lock().0.trim().is_empty()
            {
                accum.lock().0 = t.clone();
                sendNdjsonEvent(&tx, &json!({ "type": "thinking", "delta": t }));
            }
            if !stepText.is_empty() && accum.lock().1.trim().is_empty() {
                accum.lock().1 = stepText.clone();
                sendNdjsonEvent(&tx, &json!({ "type": "text", "delta": stepText }));
            }

            let toolCalls: Vec<_> = reply
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::ToolCall { call } => Some(call.clone()),
                    _ => None,
                })
                .collect();

            if toolCalls.is_empty() {
                completed = true;
                break;
            }

            kernelMessages.push(Message::Assistant {
                blocks: reply.blocks.clone(),
            });

            let Some(ctx) = toolCtx.as_mut() else {
                completed = true;
                break;
            };

            for tc in toolCalls {
                if taskCancel.is_cancelled() {
                    break;
                }
                let argsVal = Value::Object(tc.args.clone());
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "tool",
                        "tool": {
                            "id": tc.id,
                            "name": tc.name,
                            "status": "running",
                            "args": argsVal,
                        }
                    }),
                );

                let execOutcome = if let Err(msg) = validateReadonlyChatTool(&tc.name, &argsVal) {
                    Err(msg)
                } else {
                    executeScienceTool(
                        ctx,
                        ToolCatalogMode::ScienceWorkspace,
                        &tc.name,
                        &argsVal,
                        &taskCancel,
                    )
                    .await
                    .map_err(|e| e.message)
                };

                let (statusStr, resultVal, isError, resultText) = match execOutcome {
                    Ok(v) => {
                        let s = serde_json::to_string(&v).unwrap_or_else(|_| v.to_string());
                        ("success", v, false, s)
                    }
                    Err(msg) if taskCancel.is_cancelled() => (
                        "interrupted",
                        json!({ "error": msg }),
                        true,
                        msg,
                    ),
                    Err(msg) => ("error", json!({ "error": msg }), true, msg),
                };

                let toolEntry = json!({
                    "id": tc.id,
                    "name": tc.name,
                    "status": statusStr,
                    "args": argsVal,
                    "result": resultVal,
                });
                sendNdjsonEvent(&tx, &json!({ "type": "tool", "tool": toolEntry }));
                recordedTools.push(toolEntry);

                kernelMessages.push(Message::Tool {
                    call_id: tc.id,
                    name: tc.name,
                    result: ToolResult {
                        content: vec![Content::Text { text: resultText }],
                        details: Value::Null,
                        is_error: isError,
                    },
                });
            }

            if turnIdx + 1 == maxChatToolTurns {
                completed = !taskCancel.is_cancelled();
            }
        }

        let cancelled = !completed && (taskCancel.is_cancelled() || finalError.is_none());
        let (finalThinking, finalText) = {
            let g = accum.lock();
            (g.0.clone(), g.1.clone())
        };

        let mut stored = existingStored;
        if stored.session.title == "新科研研讨" || stored.session.title == "科研研讨" {
            stored.session.title = prompt.chars().take(48).collect();
        }
        stored.messages.push(json!({
            "id": format!("u-{}", Uuid::new_v4()),
            "role": "user",
            "content": prompt,
            "pinnedRefs": (!pinnedUi.is_empty()).then_some(pinnedUi),
            "createdAt": userCreatedAt,
        }));
        stored.messages.push(json!({
            "id": format!("a-{assistantEntryId}"),
            "entryId": assistantEntryId,
            "role": "assistant",
            "content": finalText,
            "thinking": (!finalThinking.trim().is_empty()).then_some(&finalThinking),
            "thinkingCollapsed": true,
            "tools": (!recordedTools.is_empty()).then_some(&recordedTools),
            "modelId": modelId,
            "thinkingLevel": thinkingLevel,
            "cancelled": cancelled.then_some(true),
            "error": finalError.as_ref().map(|(m, _)| m),
            "createdAt": nowIsoUtc(),
        }));
        let _ = tokio::task::spawn_blocking(move || saveStoredSession(&dir, leaseOwned.as_deref(), &mut stored)).await;

        if let Some((message, code)) = finalError {
            sendNdjsonEvent(
                &tx,
                &json!({ "type": "error", "message": message, "code": code }),
            );
            return;
        }
        if !finalThinking.trim().is_empty() {
            sendNdjsonEvent(
                &tx,
                &json!({ "type": "thinking", "content": finalThinking, "done": true }),
            );
        }
        if !finalText.is_empty() {
            sendNdjsonEvent(
                &tx,
                &json!({ "type": "text", "content": finalText, "done": true }),
            );
        }
        sendNdjsonEvent(
            &tx,
            &json!({ "type": "done", "cancelled": cancelled, "entryId": assistantEntryId }),
        );
    });

    Ok(Out::Raw(ndjsonResponse(rx, cancel)))
}

pub(super) async fn stop(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let stopped = control.scienceRuns.cancelChat(&dir, &sessionId);
    Ok(json!({ "stopped": stopped }))
}

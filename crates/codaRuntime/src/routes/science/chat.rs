//! Science 单模型流式语义研讨路由：`/api/science/chat/{stream,answer,stop}`。
//! 支持将 `pinnedRefs` 文献/知识卡分块注入上下文，在模型支持工具调用时开放当前工作区工具
//! （`literatureSearch`、`literatureFeed`、`scienceKnowledge`、`runScienceFigure`、`scienceOcrWorkflow` 及本机 `zoteroLibrary`），
//! 统一接入 `TurnApproval` / `reviewToolCall()` 授权审查，并对非桌面本机连接统一拦截 Zotero、本地脚本执行及本机磁盘 PDF 导入；
//! 完整回合历史落盘至 `sci-<sessionId>.json`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    deriveSessionTitle, isDesktopLocalOwner, mapScienceError, ndjsonResponse, parseAttachedQuotes,
    parsePinnedRefs, parseThinkingLevelOpt, relayIdentityFor, requireAuthorizedWriteLease,
    requireDirectoryField, requireModelAuthority, resolveAuthorizedDir, sendNdjsonEvent,
    sessions::{loadOrCreateStoredSession, saveStoredSession, validateSessionId},
};
use crate::{
    approval::{ApprovalHost, ApprovalOptions, Asker, ToolCall, TurnApproval, redactSecrets},
    model::BoundModel,
    policy::{PermissionMode, TrustedReviewContext},
    profile::{
        BotChannel, BotSeat, Device, Entry as ProfileEntry, PageBridges, Platform, Profile,
        Workbench,
    },
    routes::{Caller, Control, Fail, Out, invalidField, settings::SettingsStore, trimmed, unavailable},
    science::{
        PendingApprovalsMap,
        modelBridge::{AuthorityScienceChatClient, StreamChatRequest, extractReplyTextAndThinking},
        toolBridge::{
            ScienceContextParams, buildScienceToolContext, validateLocalOwnerScienceTool,
        },
    },
    tools::RunTarget,
    turn::TurnError,
};
use anyhow::{Context as _, bail};
use async_trait::async_trait;
use axum::http::StatusCode;
use bytes::Bytes;
use coda_kernel::embedded::{Block, Content, Message, ToolDefinition, ToolResult};
use coda_science::{
    prompts::scienceSystemPromptText,
    roundtable::{ChatStreamCallback, ChatStreamDelta, buildPinnedContext},
    tools::{ToolCatalogMode, executeScienceTool, scienceToolDescriptorsForMode},
    workspace::nowIsoUtc,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, path::PathBuf, sync::Arc};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const maxChatToolTurns: usize = 6;

struct ScienceChatApprovalHost {
    toolNames: HashSet<String>,
    isOwner: bool,
    dataRoot: PathBuf,
    botsRoot: PathBuf,
    bundleTools: Option<PathBuf>,
    protectedRoots: Vec<PathBuf>,
    settings: Arc<SettingsStore>,
    workspace: PathBuf,
    chatClient: AuthorityScienceChatClient,
    bound: Arc<BoundModel>,
}

#[async_trait]
impl ApprovalHost for ScienceChatApprovalHost {
    fn activeRevision(&self, _target: &RunTarget, name: &str) -> Option<u64> {
        self.toolNames.contains(name).then_some(1)
    }

    async fn reviewContext(&self) -> anyhow::Result<TrustedReviewContext> {
        let isOwner = self.isOwner;
        let data = self.dataRoot.clone();
        let bots = self.botsRoot.clone();
        let bundle = self.bundleTools.clone();
        let protected = self.protectedRoots.clone();
        let workspace = self.workspace.clone();
        let settings = self.settings.clone();
        tokio::task::spawn_blocking(move || {
            let home = std::env::home_dir().context("缺少用户主目录")?;
            let mut ctx = crate::desktop::catalog::reviewContext(
                &data,
                &bots,
                bundle.as_deref(),
                &protected,
                &home,
                &workspace,
            )?;
            ctx.mode = if isOwner {
                let root = settings.read().map_err(|e| anyhow::anyhow!(e.message))?;
                root.get("settings")
                    .and_then(|s| s.get("botPermissionMode"))
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or(PermissionMode::Auto)
            } else {
                // 受限配对设备绝不继承本机主人的 Auto/Full 模式，强制按严格模式审查并拦截敏感写入。
                PermissionMode::Ask
            };
            Ok(ctx)
        })
        .await?
    }

    fn hasMediaModels(&self) -> bool {
        false
    }

    async fn mediaModels(&self, _cancel: &CancellationToken) -> anyhow::Result<Vec<Value>> {
        bail!("Science 对话不经授权卡查询媒体模型")
    }

    async fn intentModel(
        &self,
        systemPrompt: String,
        prompt: String,
        cancel: &CancellationToken,
    ) -> anyhow::Result<String> {
        self.chatClient
            .completeIntentText(&self.bound, &systemPrompt, &prompt, cancel)
            .await
    }
}

struct ScienceChatAsker {
    tx: mpsc::UnboundedSender<Bytes>,
    pendingApprovals: PendingApprovalsMap,
    taskCancel: CancellationToken,
}

#[async_trait]
impl Asker for ScienceChatAsker {
    async fn ask(
        &self,
        toolCallId: &str,
        request: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        if self.taskCancel.is_cancelled() || cancel.is_cancelled() || self.tx.is_closed() {
            return Err("已取消授权".into());
        }
        let (respTx, respRx) = oneshot::channel();
        {
            let mut map = self.pendingApprovals.lock();
            if self.taskCancel.is_cancelled() || cancel.is_cancelled() {
                return Err("已取消授权".into());
            }
            map.insert(toolCallId.to_owned(), respTx);
        }
        struct PendingGuard {
            map: PendingApprovalsMap,
            key: String,
        }
        impl Drop for PendingGuard {
            fn drop(&mut self) {
                self.map.lock().remove(&self.key);
            }
        }
        let _guard = PendingGuard {
            map: Arc::clone(&self.pendingApprovals),
            key: toolCallId.to_owned(),
        };

        sendNdjsonEvent(
            &self.tx,
            &json!({
                "type": "approval",
                "approval": {
                    "toolCallId": toolCallId,
                    "request": request,
                }
            }),
        );

        tokio::select! {
            biased;
            _ = self.taskCancel.cancelled() => Err("已取消授权".into()),
            _ = cancel.cancelled() => Err("已取消授权".into()),
            res = respRx => match res {
                Ok(val) => Ok(val),
                Err(_) => Err("已取消授权".into()),
            },
        }
    }
}

fn buildWorkspaceScienceTools(
    isLocal: bool,
    scienceMemoryCtx: Option<&crate::memory::MemoryContext>,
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
    tools
}

pub(super) type ScienceWorkspaceMemory = (
    Arc<crate::memory::MemoryStore>,
    crate::memory::MemoryContext,
    String,
);

/// `Ok(None)`：用户关闭了本地记忆；`Err`：记忆库打不开，原因要告诉模型，免得它拿别的文件顶替。
pub(super) fn prepareScienceWorkspaceMemorySync(
    host: &crate::desktop::DesktopHost,
    dir: &std::path::Path,
    leaseClient: Option<&str>,
) -> Result<Option<ScienceWorkspaceMemory>, String> {
    let conf = host.settings().map_err(|e| format!("读取设置失败：{e}"))?;
    let memCfg = crate::memory::parseSettingsConfig(&conf);
    if !memCfg.enabled {
        return Ok(None);
    }
    let store = host.scienceMemoryStore(dir).map_err(|e| e.to_string())?;
    let wsName = crate::routes::settings::readWorkspaceDisplayName(dir);
    let leaseOwned = leaseClient.map(str::to_owned);
    let target =
        crate::memory::ArchiveTarget::scienceWorkspace(dir, &wsName).withLease(leaseOwned.clone());
    let _ = store.reconcileTargetIfPresent(&target);
    let ctx =
        crate::memory::MemoryContext::forScienceWorkspace(&wsName, dir).withLease(leaseOwned);

    let l0 = store.digestAbstract("__science__").ok().flatten();
    let sItems = store.pinnedMemories("science:workspace").unwrap_or_default();
    let mut block = String::new();
    if l0.is_some() || !sItems.is_empty() {
        let mut lines = Vec::new();
        if let Some(abs) = l0 {
            lines.push(format!("课题摘要：{abs}"));
        }
        for item in sItems {
            lines.push(format!("- {item}"));
        }
        block = format!(
            "<science_workspace_memory>\n以下为本论文工作区沉淀的核心假设、研究规范与锁定结论（来自本工作区 .coda/science/memories/MEMORY.md，与其他工作区及个人记忆完全隔离）；研究者本轮提问优先：\n{}\n</science_workspace_memory>",
            lines.join("\n")
        );
    }
    Ok(Some((store, ctx, block)))
}

/// 记忆库打不开时给模型的说明（单聊系统提示与圆桌提问共用）。
pub(super) fn scienceMemoryUnavailableNotice(reason: &str) -> String {
    format!(
        "<science_workspace_memory>\n本论文工作区记忆（.coda/science/memories/）本轮打不开：{reason}\n研究者要读取、整理或沉淀工作区记忆时，先如实说明记忆库暂不可用及原因，建议在右侧「记忆」面板重试；不要拿工作区里的其他文件冒充工作区记忆。\n</science_workspace_memory>"
    )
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
    let attachedQuotes = parseAttachedQuotes(input.get("quotes"));

    let isLocal = isDesktopLocalOwner(caller);
    if modelId.starts_with("custom:") && !isLocal {
        return Err(TurnError::forbidden("接力或配对连接不可使用本机离线自定义供应商").into());
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let leaseOwned = requireAuthorizedWriteLease(&dir, lease)?;

    let authority = requireModelAuthority(control)?.clone();
    let policy = control.botPolicy()?;
    let relayId = relayIdentityFor(caller);
    let isOwner = isLocal || relayId.is_some();
    let dataRoot = control.data.clone();
    let botsRoot = control.bots.clone();
    let bundleTools = control.bundleTools().map(std::path::Path::to_path_buf);
    let protectedRoots = control.protectedRoots().to_vec();
    let settingsStore = control.settings().clone();
    let scienceState = control.scienceState();
    let memoryStore = control.memory.clone();
    let hostForSciMem = control.desktopHost.clone();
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
    let (runUuid, pendingApprovals) =
        control.scienceRuns.registerChat(&dir, &sessionId, cancel.clone());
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
        let bound = Arc::new(match chatClient.bindForRequest(&modelId, None, &taskCancel).await {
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
        });

        let sciWorkspaceMemory = if isOwner {
            let dirForMem = dir.clone();
            let hostClone = hostForSciMem.clone();
            let leaseForMem = leaseOwned.clone();
            tokio::task::spawn_blocking(move || {
                prepareScienceWorkspaceMemorySync(&hostClone, &dirForMem, leaseForMem.as_deref())
            })
            .await
            .unwrap_or_else(|_| Err("打开记忆库的任务异常中断".to_owned()))
        } else {
            Ok(None)
        };
        let memoryUnavailable = sciWorkspaceMemory.as_ref().err().cloned();
        let sciWorkspaceMemory = sciWorkspaceMemory.ok().flatten();
        let memoryEnabled = sciWorkspaceMemory.is_some();

        let pinnedContext = buildPinnedContext(&dir, &pinnedCore);
        let composedPrompt = if pinnedContext.is_empty() {
            prompt.clone()
        } else {
            format!("{pinnedContext}\n\n### 当前研究提问\n\n{prompt}")
        };
        let memSystemAddon = sciWorkspaceMemory
            .as_ref()
            .map(|(_, _, block)| {
                if block.is_empty() {
                    "\n\n你可使用 `memory` 工具检索或记录本论文工作区的重要研究假设、口径规范、关键文献结论与阶段进展（记忆仅垂直保存在当前论文工作区，不跨工作区共享）。".to_owned()
                } else {
                    format!(
                        "\n\n你可使用 `memory` 工具检索或记录本论文工作区的重要研究假设、口径规范、关键文献结论与阶段进展（记忆仅垂直保存在当前论文工作区，不跨工作区共享）。\n\n{block}"
                    )
                }
            })
            .or_else(|| {
                memoryUnavailable
                    .as_deref()
                    .map(|reason| format!("\n\n{}", scienceMemoryUnavailableNotice(reason)))
            })
            .unwrap_or_default();
        let systemPrompt = format!(
            "{}\n\n你处于科研工作区单模型研讨模式：严格以工作区文献、知识卡与搜索结果为准作答；可按需调用工作区工具检索公开论文/订阅动态、查询或保存知识卡、导入文献、浏览与读取工作区内文件、读取文稿并通过 `scienceManuscript(proposeEdit)` 提交待审阅修改建议（不直接覆盖原文），以及运行和查看科研绘图快照。{}",
            scienceSystemPromptText(),
            memSystemAddon
        );
        let mut kernelMessages = buildHistoryMessages(&existingStored.messages, &composedPrompt);

        let tools = if bound.description().toolCalls {
            buildWorkspaceScienceTools(
                isLocal,
                sciWorkspaceMemory.as_ref().map(|(_, ctx, _)| ctx),
            )
        } else {
            Vec::new()
        };
        let defaultVisionModelId = bound.description().vision.then(|| modelId.clone());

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
                visionModelId: defaultVisionModelId,
                resolveDirectory: None,
                openWorkspaceHandler: None,
            })
            .await
            .ok()
        } else {
            None
        };

        let toolNames: HashSet<String> = tools.iter().map(|t| t.name.clone()).collect();
        let approvalHost = Arc::new(ScienceChatApprovalHost {
            toolNames,
            isOwner,
            dataRoot: dataRoot.clone(),
            botsRoot,
            bundleTools,
            protectedRoots,
            settings: settingsStore,
            workspace: dir.clone(),
            chatClient: chatClient.clone(),
            bound: bound.clone(),
        });
        let profileEntry = if isOwner {
            ProfileEntry::Bot {
                channel: BotChannel::Page {
                    device: if isLocal {
                        Device::Local
                    } else {
                        Device::AccountRelay
                    },
                    localClient: isLocal,
                    bridges: PageBridges {
                        question: true,
                        canvas: false,
                        workbench: false,
                        harness: false,
                    },
                },
                seat: BotSeat::Solo,
            }
        } else {
            ProfileEntry::Work {
                device: Device::Paired,
                localClient: false,
                child: false,
                bridges: PageBridges::default(),
            }
        };
        let approval = TurnApproval::new(ApprovalOptions {
            target: RunTarget {
                sessionId: sessionId.clone(),
                runId: runUuid.to_string(),
            },
            host: approvalHost,
            policy,
            question: isOwner.then(|| {
                Arc::new(ScienceChatAsker {
                    tx: tx.clone(),
                    pendingApprovals: pendingApprovals.clone(),
                    taskCancel: taskCancel.clone(),
                }) as Arc<dyn Asker>
            }),
            ownerWords: if isOwner {
                vec![prompt.clone()]
            } else {
                Vec::new()
            },
            profile: Profile::new(
                Platform::Desktop,
                profileEntry,
                Workbench::Missing,
                memoryEnabled,
            )
            .withScience(scienceState),
            initialGuard: Default::default(),
        });

        let accum = Arc::new(Mutex::new((String::new(), String::new())));
        let mut recordedTools: Vec<Value> = Vec::new();
        let mut finalError: Option<(String, String)> = None;
        let mut completed = false;

        'turns: for turnIdx in 0..maxChatToolTurns {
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
                    break 'turns;
                }
                let argsVal = Value::Object(tc.args.clone());
                let uiArgs = redactSecrets(&argsVal);
                sendNdjsonEvent(
                    &tx,
                    &json!({
                        "type": "tool",
                        "tool": {
                            "id": tc.id,
                            "name": tc.name,
                            "status": "running",
                            "args": uiArgs,
                        }
                    }),
                );

                let outcome: Result<Value, String> = if let Err(msg) =
                    validateLocalOwnerScienceTool(isLocal, &tc.name, &argsVal)
                {
                    Err(msg.to_owned())
                } else {
                    let call = ToolCall {
                        toolCallId: tc.id.clone(),
                        name: tc.name.clone(),
                        label: None,
                        params: argsVal.clone(),
                        revision: 1,
                    };
                    let approvedRes = match approval.review(&call, &taskCancel).await {
                        Ok(()) => approval.take(&call),
                        Err(denied) => Err(denied),
                    };
                    match approvedRes {
                        Ok(approved) => {
                            if let Err(denied) = approved.checkActive() {
                                let msg = denied.to_string();
                                let statusStr = if taskCancel.is_cancelled() {
                                    "interrupted"
                                } else {
                                    finalError = Some((msg.clone(), "TOOL_APPROVAL_FAILED".to_owned()));
                                    "error"
                                };
                                let toolEntry = json!({
                                    "id": tc.id,
                                    "name": tc.name,
                                    "status": statusStr,
                                    "args": uiArgs,
                                    "result": json!({ "error": msg }),
                                });
                                sendNdjsonEvent(&tx, &json!({ "type": "tool", "tool": toolEntry }));
                                recordedTools.push(toolEntry);
                                break 'turns;
                            }
                            if tc.name == "memory" {
                                if let Some((ref sciStore, ref sciMemCtx, _)) = sciWorkspaceMemory {
                                    let memEmbedder = bound.embedding(sciStore).await.ok().flatten();
                                    let res = sciStore
                                        .execute(sciMemCtx, approved.params().clone(), memEmbedder)
                                        .await
                                        .map(|val| redactSecrets(&val["details"]))
                                        .map_err(|e| e.message);
                                    if res.is_ok() {
                                        let sciLease = sciMemCtx.leaseClient().map(str::to_owned);
                                        authority.spawnIndexMemoriesWithLease(
                                            sciStore.clone(),
                                            isLocal,
                                            sciLease,
                                        );
                                    }
                                    res
                                } else {
                                    Err("当前论文工作区记忆未启用".into())
                                }
                            } else {
                                executeScienceTool(
                                    ctx,
                                    ToolCatalogMode::ScienceWorkspace,
                                    &tc.name,
                                    approved.params(),
                                    &taskCancel,
                                )
                                .await
                                .map(|val| redactSecrets(&val))
                                .map_err(|e| e.message)
                            }
                        }
                        Err(denied) if denied.isToolError() => Err(denied.to_string()),
                        Err(denied) => {
                            let msg = denied.to_string();
                            let statusStr = if taskCancel.is_cancelled() {
                                "interrupted"
                            } else {
                                finalError = Some((msg.clone(), "TOOL_APPROVAL_FAILED".to_owned()));
                                "error"
                            };
                            let toolEntry = json!({
                                "id": tc.id,
                                "name": tc.name,
                                "status": statusStr,
                                "args": uiArgs,
                                "result": json!({ "error": msg }),
                            });
                            sendNdjsonEvent(&tx, &json!({ "type": "tool", "tool": toolEntry }));
                            recordedTools.push(toolEntry);
                            break 'turns;
                        }
                    }
                };

                let (statusStr, resultVal, isError, resultText) = match outcome {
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
                    "args": uiArgs,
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
        approval.close();

        let cancelled = !completed && (taskCancel.is_cancelled() || finalError.is_none());
        let (finalThinking, finalText) = {
            let g = accum.lock();
            (g.0.clone(), g.1.clone())
        };

        let mut stored = existingStored;
        if stored.session.title == "新科研研讨" || stored.session.title == "科研研讨" {
            stored.session.title = deriveSessionTitle(&prompt, &attachedQuotes);
        }
        stored.messages.push(json!({
            "id": format!("u-{}", Uuid::new_v4()),
            "role": "user",
            "content": prompt,
            "pinnedRefs": (!pinnedUi.is_empty()).then_some(pinnedUi),
            "quotes": (!attachedQuotes.is_empty()).then_some(&attachedQuotes),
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
            "quotes": (!attachedQuotes.is_empty()).then_some(&attachedQuotes),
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

pub(super) async fn answer(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let isLocal = isDesktopLocalOwner(caller);
    if !isLocal && relayIdentityFor(caller).is_none() {
        return Err(TurnError::forbidden("仅本机或同账号接力主人可确认工具授权").into());
    }
    let rawDir = requireDirectoryField(input, "directory")?;
    let sessionIdRaw = trimmed(input, "sessionId", 1, 96)?;
    let sessionId = validateSessionId(sessionIdRaw)?;
    let toolCallId = trimmed(input, "toolCallId", 1, 128)?;
    let skipped = input.get("skipped").and_then(Value::as_bool).unwrap_or(false);
    let answerVal = input.get("answer").cloned().unwrap_or(Value::Null);
    if !skipped
        && !answerVal
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        && !input.get("values").is_some_and(Value::is_object)
    {
        return Err(invalidField("answer"));
    }

    let dir = resolveAuthorizedDir(control, caller, rawDir)?;
    let _ = requireAuthorizedWriteLease(&dir, lease)?;

    let mut payload = json!({
        "answer": answerVal,
        "skipped": skipped,
    });
    if let Some(values) = input.get("values")
        && !values.is_null()
    {
        payload["values"] = values.clone();
    }

    control
        .scienceRuns
        .answerChatApproval(&dir, &sessionId, toolCallId, payload)
        .map_err(|msg| TurnError::new(StatusCode::CONFLICT, msg))?;
    Ok(json!({ "accepted": true }))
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

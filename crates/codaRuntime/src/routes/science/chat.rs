//! Science 单模型流式语义研讨路由：`/api/science/chat/{stream,answer,stop}`。
//! 支持将 `pinnedRefs` 文献/知识卡分块注入上下文，在模型支持工具调用时开放当前工作区工具
//! （`literatureSearch`、`literatureFeed`、`scienceKnowledge`、`scienceManuscript`、`runScienceFigure`、`scienceOcrWorkflow`、
//! 工作区 `memory`，以及仅限桌面本机主人的 `zoteroLibrary` 与受控浏览器 `browser`），
//! 统一接入 `TurnApproval` / `reviewToolCall()` 授权审查，并对非桌面本机连接统一拦截 Zotero、本地脚本执行及本机磁盘 PDF 导入；
//! 每次执行结果都经 `ApprovedCall::finish` 记回合护栏（`browser` 置回合污点、`memory` 记本机内容指纹）并统一脱敏，
//! `browser` 与 Coda 回合共用 `builtinTools::callBrowser`（外传闸门的主人卡走本会话内联授权卡通道）；
//! 每轮最多请求模型 `maxChatRequests` 次，完整回合历史落盘至 `sci-<sessionId>.json`，续聊时为历史回复附带执行附注（工具调用摘要与中途停下的原因）。
#![allow(non_snake_case, non_upper_case_globals)]

mod toolCalls;
use super::{
    deriveSessionTitle, isDesktopLocalOwner, mapScienceError, ndjsonResponse, parseAttachedQuotes,
    parsePinnedRefs, parseThinkingLevelOpt, relayIdentityFor, requireAuthorizedWriteLease,
    requireDirectoryField, requireModelAuthority, resolveAuthorizedDir, sendNdjsonEvent,
    sessions::{
        StoredScienceSession, appendTurn, loadOrCreateStoredSession, persist, validateSessionId,
    },
};
use crate::{
    approval::{ApprovalHost, ApprovalOptions, Asker, ToolCall, TurnApproval, redactSecrets},
    builtinTools::{
        BrowserTurnCall, browserParameters, browserPrompt, browserToolDescription, callBrowser,
        hostFailureToResult,
    },
    driver::toolResult,
    model::BoundModel,
    policy::{PermissionMode, TrustedReviewContext},
    profile::{
        BotChannel, BotSeat, Device, Entry as ProfileEntry, PageBridges, Platform, Profile,
        Workbench,
    },
    routes::{
        Caller, Control, Fail, Out, invalidField, settings::SettingsStore, trimmed, unavailable,
    },
    science::{
        PendingApprovalsMap, ScienceRunRegistry,
        modelBridge::{AuthorityScienceChatClient, StreamChatRequest, extractReplyTextAndThinking},
        toolBridge::{
            ScienceContextParams, buildScienceToolContext, validateLocalOwnerScienceTool,
        },
    },
    tools::RunTarget,
    turn::TurnError,
};
use anyhow::bail;
use async_trait::async_trait;
use axum::http::StatusCode;
use bytes::Bytes;
use coda_contracts::{KernelContent, KernelToolResult, RunOptionsThinkingLevel};
use coda_host::{BrowserBridge, BrowserContext};
use coda_kernel::embedded::{Block, Content, Message, ModelReply, ToolDefinition, ToolResult};
use coda_science::{
    prompts::scienceSystemPromptText,
    roundtable::{ChatStreamCallback, ChatStreamDelta, PinnedReference, buildPinnedContext},
    tools::{ToolCatalogMode, executeScienceTool, scienceToolDescriptorsForMode},
    workspace::nowIsoUtc,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{collections::HashSet, path::PathBuf, sync::Arc};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use toolCalls::{Answer, ChatTurn, Completion, ToolCalls, buildWorkspaceScienceTools};
use uuid::Uuid;

/// 单轮研讨最多请求模型的次数，与 Coda 单聊每回合的上限一致；用完仍要调工具时以 `REQUEST_LIMIT` 暂停。
const maxChatRequests: usize = 64;
/// 续聊历史里每条回复最多附带的工具调用摘要条数与单条参数长度。
const historyToolDigestItems: usize = 30;
const historyToolDigestArgChars: usize = 160;
/// 开放受控浏览器时追加的系统提示；通用操作规范沿用内置工具的 `browserPrompt`。
const scienceBrowserNote: &str = "本机受控浏览器 `browser` 可用：需要浏览网页、查找文献线索或核对出版信息时使用；它不下载文件，找到论文后改用 DOI 或 arXiv 编号经 `scienceKnowledge`（`importPaper`）导入工作区。研究者可在窗口顶部的浏览器状态胶囊里查看画面、接管或关闭浏览器。";

/// Science 单聊与圆桌席位查阅共用的审查宿主：主人按设置里的权限模式，非主人强制严格模式。
pub(super) struct ScienceChatApprovalHost {
    pub(super) toolNames: HashSet<String>,
    pub(super) isOwner: bool,
    pub(super) roots: crate::desktop::catalog::Roots,
    pub(super) settings: Arc<SettingsStore>,
    pub(super) workspace: PathBuf,
    pub(super) chatClient: AuthorityScienceChatClient,
    pub(super) bound: Arc<BoundModel>,
}

/// 审查用的入口画像：主人（本机或账号接力）按 Coda 页面独聊，配对设备按受限工作入口。
/// `question` 表示本轮能否向主人弹授权卡。
pub(super) fn scienceProfileEntry(isOwner: bool, isLocal: bool, question: bool) -> ProfileEntry {
    if isOwner {
        ProfileEntry::Bot {
            channel: BotChannel::Page {
                device: if isLocal {
                    Device::Local
                } else {
                    Device::AccountRelay
                },
                localClient: isLocal,
                bridges: PageBridges {
                    question,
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
    }
}

#[async_trait]
impl ApprovalHost for ScienceChatApprovalHost {
    fn activeRevision(&self, _target: &RunTarget, name: &str) -> Option<u64> {
        self.toolNames.contains(name).then_some(1)
    }

    async fn reviewContext(&self) -> anyhow::Result<TrustedReviewContext> {
        let isOwner = self.isOwner;
        let roots = self.roots.clone();
        let workspace = self.workspace.clone();
        let settings = self.settings.clone();
        tokio::task::spawn_blocking(move || {
            let mut ctx = roots.workspaceReview(&workspace)?;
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

/// 研讨会话可用的受控浏览器：仅桌面本机主人回合，原生浏览器桥已装配且内置 `browser` 未被停用或卸载（与 Coda 回合同一开关）。
fn scienceBrowser(control: &Control, isLocal: bool) -> Option<Arc<dyn BrowserBridge>> {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    if isLocal
        && !control.desktopHost.isMobile()
        && crate::builtinTools::isEnabled(&control.data, "browser")
    {
        return control
            .browser
            .get()
            .cloned()
            .map(|bridge| bridge as Arc<dyn BrowserBridge>);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let _ = (control, isLocal);
    None
}

/// 科研工具与记忆的执行结果统一成工具结果，交给 `ApprovedCall::finish` 记回合护栏并脱敏（只在那里做一次）。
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
    let ctx = crate::memory::MemoryContext::forScienceWorkspace(&wsName, dir).withLease(leaseOwned);

    let l0 = store.digestAbstract("__science__").ok().flatten();
    let sItems = store
        .pinnedMemories("science:workspace")
        .unwrap_or_default();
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

pub(super) fn clipChars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_owned(),
    }
}

/// 历史回复的执行附注：调用过的工具只留摘要（名称、截断后的参数与成败），中途停下时附原因，
/// 续聊时模型知道那一轮做过什么、停在哪，不必重做；只调了工具、没写正文的回复也靠它留在历史里。
fn assistantHistoryNote(item: &Value) -> String {
    let clipSafe = |text: &str| {
        let redacted = redactSecrets(&Value::String(text.to_owned()));
        clipChars(
            redacted.as_str().unwrap_or_default(),
            historyToolDigestArgChars,
        )
    };
    let tools = item
        .get("tools")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let skipped = tools.len().saturating_sub(historyToolDigestItems);
    let mut lines: Vec<String> = tools[skipped..]
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name").and_then(Value::as_str)?;
            let args = tool
                .get("args")
                .map(|a| clipChars(&a.to_string(), historyToolDigestArgChars))
                .unwrap_or_default();
            let outcome = match tool.get("status").and_then(Value::as_str) {
                Some("success") => "成功".to_owned(),
                status => {
                    let status = match status {
                        Some("error") => "失败",
                        Some("interrupted") => "已中断",
                        _ => "未完成",
                    };
                    match tool.pointer("/result/error").and_then(Value::as_str) {
                        Some(err) => format!("{status}：{}", clipSafe(err)),
                        None => status.to_owned(),
                    }
                }
            };
            Some(format!("- {name} {args} → {outcome}"))
        })
        .collect();
    if skipped > 0 {
        lines.insert(0, format!("- （更早的 {skipped} 次调用从略）"));
    }
    if !lines.is_empty() {
        lines.insert(0, "这条回复调用过的工具：".to_owned());
    }
    if let Some(err) = item
        .get("error")
        .and_then(Value::as_str)
        .filter(|e| !e.trim().is_empty())
    {
        lines.push(format!("这条回复中途停下：{}", clipSafe(err)));
    }
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "<coda_turn_log>\n（系统按实际执行记录附注，不是回复正文；回复里不要输出这段）\n{}\n</coda_turn_log>",
        lines.join("\n")
    )
}

fn buildHistoryMessages(storedMessages: &[Value], currentPrompt: &str) -> Vec<Message> {
    let mut out = Vec::new();
    for item in storedMessages {
        let Some(role) = item.get("role").and_then(Value::as_str) else {
            continue;
        };
        let content = item
            .get("content")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let note = if role == "assistant" {
            assistantHistoryNote(item)
        } else {
            String::new()
        };
        let text = [content, note.as_str()].join("\n\n").trim().to_owned();
        if text.is_empty() {
            continue;
        }
        match role {
            "user" => pushConversationMessage(
                &mut out,
                Message::User {
                    content: vec![Content::Text { text }],
                },
            ),
            "assistant" => {
                if out.is_empty() {
                    continue;
                }
                pushConversationMessage(
                    &mut out,
                    Message::Assistant {
                        blocks: vec![Block::Text { text }],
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

/// 单模型与圆桌共用会话文件和用户消息格式。持久化时仍使用开轮拿到的租约。
pub(super) struct SessionTurn {
    pub(super) dir: PathBuf,
    pub(super) sessionId: String,
    pub(super) prompt: String,
    pub(super) quotes: Vec<Value>,
    lease: Option<String>,
    pinnedUi: Vec<Value>,
    stored: StoredScienceSession,
}

impl SessionTurn {
    pub(super) async fn load(
        dir: PathBuf,
        sessionId: String,
        lease: Option<String>,
        prompt: String,
        pinnedUi: Vec<Value>,
        quotes: Vec<Value>,
        mode: &'static str,
    ) -> Result<Self, Fail> {
        let title: String = prompt.chars().take(48).collect();
        let (dir, sessionId, stored) = tokio::task::spawn_blocking(move || {
            let stored = loadOrCreateStoredSession(&dir, &sessionId, &title, mode);
            (dir, sessionId, stored)
        })
        .await
        .map_err(|_| unavailable())?;
        Ok(Self {
            dir,
            sessionId,
            lease,
            prompt,
            pinnedUi,
            quotes,
            stored: stored.map_err(mapScienceError)?,
        })
    }

    pub(super) async fn save(self, createdAt: String, reply: Value) -> Result<(), Value> {
        let Self {
            dir,
            lease,
            prompt,
            quotes,
            pinnedUi,
            mut stored,
            ..
        } = self;
        if stored.messages.is_empty()
            && matches!(
                stored.session.title.as_str(),
                "新科研研讨" | "新圆桌研讨" | "科研研讨"
            )
        {
            stored.session.title = deriveSessionTitle(&prompt, &quotes);
        }
        let user = json!({
            "id": format!("u-{}", Uuid::new_v4()),
            "role": "user",
            "content": prompt,
            "pinnedRefs": (!pinnedUi.is_empty()).then_some(pinnedUi),
            "quotes": (!quotes.is_empty()).then_some(quotes),
            "createdAt": createdAt,
        });
        persist(move || appendTurn(&dir, lease.as_deref(), stored, [user, reply])).await
    }

    pub(super) fn registration(
        &self,
        runs: Arc<ScienceRunRegistry>,
        id: Uuid,
        clear: fn(&ScienceRunRegistry, &std::path::Path, &str, Uuid),
    ) -> Registration {
        Registration {
            runs,
            id,
            dir: self.dir.clone(),
            sessionId: self.sessionId.clone(),
            clear,
        }
    }
}

/// 只回收本次登记。圆桌必须在等待事件通道排空前撤销登记，释放注册表持有的发送端。
pub(super) struct Registration {
    runs: Arc<ScienceRunRegistry>,
    id: Uuid,
    dir: PathBuf,
    sessionId: String,
    clear: fn(&ScienceRunRegistry, &std::path::Path, &str, Uuid),
}

impl Drop for Registration {
    fn drop(&mut self) {
        (self.clear)(&self.runs, &self.dir, &self.sessionId, self.id);
    }
}

struct SingleChat {
    session: SessionTurn,
    modelId: String,
    thinkingLevel: Option<RunOptionsThinkingLevel>,
    pinned: Vec<PinnedReference>,
    tx: mpsc::UnboundedSender<Bytes>,
    cancel: CancellationToken,
    registration: Registration,
    pending: PendingApprovalsMap,
}

impl SingleChat {
    async fn bind(&self, host: &ChatHost) -> Option<(AuthorityScienceChatClient, Arc<BoundModel>)> {
        let client = AuthorityScienceChatClient::new(
            host.authority.clone(),
            self.session.dir.clone(),
            host.local,
            host.relay.clone(),
        );
        let bound = match client
            .bindForRequest(&self.modelId, None, &self.cancel)
            .await
        {
            Ok(bound) => Arc::new(bound),
            Err(err) => {
                if self.cancel.is_cancelled() || err.code == "CANCELLED" {
                    sendNdjsonEvent(&self.tx, &json!({"type":"done","cancelled":true}));
                } else {
                    sendNdjsonEvent(
                        &self.tx,
                        &json!({"type":"error","message":err.message,"code":err.code}),
                    );
                }
                return None;
            }
        };
        Some((client, bound))
    }

    fn messages(&self) -> Vec<Message> {
        let session = &self.session;
        let pinned = buildPinnedContext(&session.dir, &self.pinned);
        let composed;
        let prompt = if pinned.is_empty() {
            session.prompt.as_str()
        } else {
            composed = format!("{pinned}\n\n### 当前研究提问\n\n{}", session.prompt);
            &composed
        };
        buildHistoryMessages(&session.stored.messages, prompt)
    }

    fn approval(
        &self,
        model: Arc<ScienceChatApprovalHost>,
        policy: Arc<crate::policy::BotPolicy>,
        science: crate::profile::ScienceState,
        local: bool,
        memoryEnabled: bool,
    ) -> (TurnApproval, Option<Arc<dyn Asker>>) {
        let owner = model.isOwner;
        // 审查授权卡和浏览器的主人卡共用本会话的内联通道。
        let asker = owner.then(|| {
            Arc::new(ScienceChatAsker {
                tx: self.tx.clone(),
                pendingApprovals: self.pending.clone(),
                taskCancel: self.cancel.clone(),
            }) as Arc<dyn Asker>
        });
        let approval = TurnApproval::new(ApprovalOptions {
            target: RunTarget {
                sessionId: self.session.sessionId.clone(),
                runId: self.registration.id.to_string(),
            },
            host: model,
            policy,
            standing: None,
            question: asker.clone(),
            ownerWords: if owner {
                vec![self.session.prompt.clone()]
            } else {
                Vec::new()
            },
            profile: Profile::new(
                Platform::Desktop,
                scienceProfileEntry(owner, local, true),
                Workbench::Missing,
                memoryEnabled,
            )
            .withScience(science),
            initialGuard: Default::default(),
        });
        (approval, asker)
    }

    async fn run(self, host: ChatHost) {
        let entryId = Uuid::new_v4().to_string();
        let createdAt = nowIsoUtc();
        sendNdjsonEvent(
            &self.tx,
            &json!({"type":"session","sessionId":self.session.sessionId}),
        );
        sendNdjsonEvent(
            &self.tx,
            &json!({"type":"entry","entryId":entryId,"role":"assistant"}),
        );
        let Some((client, bound)) = self.bind(&host).await else {
            return;
        };
        let memory = host.workspaceMemory(&self.session).await;
        let messages = self.messages();
        let canCall = bound.description().toolCalls;
        let withBrowser = canCall && host.browser.is_some();
        let system = systemPrompt(&memory, withBrowser);
        let memory = memory.ok().flatten();
        let tools = if canCall {
            buildWorkspaceScienceTools(
                host.local,
                memory.as_ref().map(|(_, context, _)| context),
                withBrowser,
            )
        } else {
            Vec::new()
        };
        let context = if tools.is_empty() {
            None
        } else {
            host.toolContext(
                &self.session,
                bound.description().vision.then(|| self.modelId.clone()),
            )
            .await
        };
        let owner = host.local || host.relay.is_some();
        let model = Arc::new(ScienceChatApprovalHost {
            toolNames: tools.iter().map(|t| t.name.clone()).collect(),
            isOwner: owner,
            roots: host.roots,
            settings: host.settings,
            workspace: self.session.dir.clone(),
            chatClient: client,
            bound,
        });
        let (approval, asker) = self.approval(
            model.clone(),
            host.policy,
            host.science,
            host.local,
            memory.is_some(),
        );
        let calls = context.map(|context| ToolCalls {
            session: &self.session,
            context,
            authority: &host.authority,
            local: host.local,
            memory,
            browser: host.browser,
            asker,
        });
        let mut turn = ChatTurn {
            tx: &self.tx,
            cancel: &self.cancel,
            model: &model,
            approval: &approval,
            recorded: Vec::new(),
        };
        let answer = Arc::new(Mutex::new(Answer::default()));
        let completion = turn
            .run(
                messages,
                self.thinkingLevel,
                &system,
                &tools,
                calls.as_ref(),
                &answer,
            )
            .await;
        approval.close();
        let answer = std::mem::take(&mut *answer.lock());
        let tools = turn.recorded;
        self.finish(entryId, createdAt, answer, tools, completion)
            .await;
    }

    async fn finish(
        self,
        entryId: String,
        userCreatedAt: String,
        answer: Answer,
        tools: Vec<Value>,
        completion: Completion,
    ) {
        let Self {
            session,
            modelId,
            thinkingLevel,
            tx,
            cancel,
            registration: _registration,
            ..
        } = self;
        let cancelled = match &completion {
            Completion::Done => false,
            Completion::Cancelled => true,
            Completion::Failed(..) => cancel.is_cancelled(),
        };
        let error = match &completion {
            Completion::Failed(message, _) => Some(message),
            _ => None,
        };
        let thinking = (!answer.thinking.trim().is_empty()).then_some(answer.thinking);
        let mut reply = json!({
            "id":format!("a-{entryId}"),"entryId":entryId,"role":"assistant",
            "content":answer.text,"thinking":thinking,"thinkingCollapsed":true,
            "tools":null,"modelId":modelId,"thinkingLevel":thinkingLevel,
            "quotes":(!session.quotes.is_empty()).then_some(&session.quotes),
            "cancelled":cancelled.then_some(true),"error":error,"createdAt":nowIsoUtc(),
        });
        if !tools.is_empty() {
            reply["tools"] = Value::Array(tools);
        }
        if let Err(event) = session.save(userCreatedAt, reply).await {
            sendNdjsonEvent(&tx, &event);
            return;
        }
        if let Completion::Failed(message, code) = completion {
            sendNdjsonEvent(&tx, &json!({"type":"error","message":message,"code":code}));
            return;
        }
        if let Some(content) = thinking {
            sendNdjsonEvent(
                &tx,
                &json!({"type":"thinking","content":content,"done":true}),
            );
        }
        if !answer.text.is_empty() {
            sendNdjsonEvent(
                &tx,
                &json!({"type":"text","content":answer.text,"done":true}),
            );
        }
        sendNdjsonEvent(
            &tx,
            &json!({"type":"done","cancelled":cancelled,"entryId":entryId}),
        );
    }
}

fn systemPrompt(
    memory: &Result<Option<ScienceWorkspaceMemory>, String>,
    withBrowser: bool,
) -> String {
    let mut prompt = format!(
        "{}\n\n你处于科研工作区单模型研讨模式：严格以工作区文献、知识卡与搜索结果为准作答；可按需调用工作区工具检索公开论文/订阅动态、查询或保存知识卡、导入文献、浏览与读取工作区内文件、读取文稿并通过 `scienceManuscript(proposeEdit)` 提交待审阅修改建议（不直接覆盖原文），以及运行和查看科研绘图快照。研究者交代的多步任务在本轮连续做完，不要每完成一步就停下来问是否继续；只有缺少必要信息或需要研究者拍板时才停下提问。",
        scienceSystemPromptText(),
    );
    match memory {
        Ok(Some((_, _, block))) => {
            prompt.push_str("\n\n你可使用 `memory` 工具检索或记录本论文工作区的重要研究假设、口径规范、关键文献结论与阶段进展（记忆仅垂直保存在当前论文工作区，不跨工作区共享）。");
            if !block.is_empty() {
                prompt.push_str("\n\n");
                prompt.push_str(block);
            }
        }
        Ok(None) => {}
        Err(reason) => {
            prompt.push_str("\n\n");
            prompt.push_str(&scienceMemoryUnavailableNotice(reason));
        }
    }
    if withBrowser {
        prompt.push_str(&format!("\n\n{scienceBrowserNote}\n{browserPrompt}"));
    }
    prompt
}

// 这里只捕获本轮用到的宿主快照，流式任务不持有 Control。
struct ChatHost {
    authority: crate::model::ModelAuthority,
    policy: Arc<crate::policy::BotPolicy>,
    roots: crate::desktop::catalog::Roots,
    settings: Arc<SettingsStore>,
    science: crate::profile::ScienceState,
    memory: Arc<crate::memory::MemoryStore>,
    desktop: Arc<crate::desktop::DesktopHost>,
    outbound: Arc<coda_science::outbound::ScienceOutbound>,
    browser: Option<Arc<dyn BrowserBridge>>,
    local: bool,
    relay: Option<(coda_core::oidc::Tenant, String)>,
}

impl ChatHost {
    fn capture(control: &Control, caller: &Caller, local: bool) -> Result<Self, Fail> {
        Ok(Self {
            authority: requireModelAuthority(control)?.clone(),
            policy: control.botPolicy()?,
            local,
            relay: relayIdentityFor(caller),
            roots: control.reviewRoots(),
            settings: control.settings().clone(),
            science: control.scienceState(),
            memory: control.memory.clone(),
            desktop: control.desktopHost.clone(),
            outbound: control.scienceOutbound()?,
            browser: scienceBrowser(control, local),
        })
    }

    async fn toolContext(
        &self,
        session: &SessionTurn,
        visionModelId: Option<String>,
    ) -> Option<coda_science::tools::ScienceToolContext> {
        buildScienceToolContext(ScienceContextParams {
            dataRoot: self.roots.data.clone(),
            workspace: Some(session.dir.clone()),
            clientId: session.lease.clone(),
            outbound: Some(self.outbound.clone()),
            model: Some(&self.authority),
            memory: Some(&self.memory),
            localOwner: self.local,
            relayIdentity: self.relay.clone(),
            visionModelId,
            resolveDirectory: None,
            openWorkspaceHandler: None,
        })
        .await
        .ok()
    }

    async fn workspaceMemory(
        &self,
        session: &SessionTurn,
    ) -> Result<Option<ScienceWorkspaceMemory>, String> {
        if !self.local && self.relay.is_none() {
            return Ok(None);
        }
        let dir = session.dir.clone();
        let parent = self.desktop.clone();
        let lease = session.lease.clone();
        tokio::task::spawn_blocking(move || {
            prepareScienceWorkspaceMemorySync(&parent, &dir, lease.as_deref())
        })
        .await
        .unwrap_or_else(|_| Err("打开记忆库的任务异常中断".to_owned()))
    }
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

    let host = ChatHost::capture(control, caller, isLocal)?;
    let session = SessionTurn::load(
        dir,
        sessionId,
        leaseOwned,
        prompt,
        pinnedUi,
        attachedQuotes,
        "single",
    )
    .await?;
    let cancel = CancellationToken::new();
    let (runUuid, pending) =
        control
            .scienceRuns
            .registerChat(&session.dir, &session.sessionId, cancel.clone());
    let registration = session.registration(
        control.scienceRuns.clone(),
        runUuid,
        ScienceRunRegistry::clearChat,
    );
    let (tx, rx) = mpsc::unbounded_channel();
    let task = SingleChat {
        session,
        modelId,
        thinkingLevel,
        pinned: pinnedCore,
        tx,
        cancel: cancel.clone(),
        registration,
        pending,
    };
    tokio::spawn(task.run(host));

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
    let skipped = input
        .get("skipped")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let answerVal = input.get("answer").cloned().unwrap_or(Value::Null);
    if !skipped
        && !answerVal.as_str().is_some_and(|s| !s.trim().is_empty())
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

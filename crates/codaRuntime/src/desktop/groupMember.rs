//! 群聊成员宿主适配。每个成员按自己的卡片和根触发权限打开资源，房间独占排队与结算。
use super::{DesktopHost, catalog, inputs};
use crate::{
    driver::Driver,
    files::FileGrant,
    groupRoom::{
        host::{MemberRequest, RoomAdapter, RoomServices},
        mention::RosterMember,
        worker::{MemberTools, PreparedMember},
    },
    history::{HistoryDirectory, roomMessage::RoomModelFallback},
    memory::MemoryContext,
    model::BoundModel,
    policy::{BotIdentity, BotPlugins, BotPolicy, PinnedMemory},
    profile::{BotChannel, BotSeat, Device, Entry as ProfileEntry, Platform, Profile},
    request::{Language, RequestContext, RequestSource},
    settings::readJson,
    tools::RunTarget,
};
use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use coda_contracts::RunOptions;
use coda_core::{lease::Leases, storage::ScopedFiles};
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::OwnedRwLockReadGuard;

impl DesktopHost {
    pub(super) fn roomServices(&self) -> RoomServices {
        RoomServices {
            botsHome: self.botsDir().to_path_buf(),
            sessionClient: self.sessionClient().to_owned(),
            activity: self.activity().clone(),
            interactions: self.interactions().clone(),
            snapshotImage: inputs::snapshotImage,
            adapter: Arc::new(self.clone()),
        }
    }
}

#[async_trait]
impl RoomAdapter for DesktopHost {
    fn enter(&self) -> Option<OwnedRwLockReadGuard<()>> {
        self.shutdownEnter()
    }

    fn roster(&self, groupFile: &str) -> Result<Vec<RosterMember>> {
        let reg = readJson(&self.bots, "bots.json")?;
        let Some(members) = reg["bots"][groupFile]["members"].as_array() else {
            anyhow::bail!("目标会话不是群聊");
        };
        let ctx = RequestContext::local(None, Arc::new(Language));
        let mut out = Vec::new();
        for item in members {
            let Some(mFile) = item.as_str() else {
                continue;
            };
            // 仅保留仍登记在册的非群聊单个成员。
            if !reg["bots"][mFile].is_object() || reg["bots"][mFile]["members"].is_array() {
                continue;
            }
            let name = self
                .botName(mFile, &ctx)
                .unwrap_or_else(|_| mFile.trim_end_matches(".jsonl").to_owned());
            out.push(RosterMember {
                file: mFile.to_owned(),
                name,
                storeId: crate::botIdentity::storeId(mFile),
            });
        }
        Ok(out)
    }

    fn displayName(&self, groupFile: &str) -> String {
        let ctx = RequestContext::local(None, Arc::new(Language));
        self.botName(groupFile, &ctx)
            .unwrap_or_else(|_| "群聊".into())
    }

    fn releaseMember(&self, workspace: &Path, sessionId: &str) {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(browser) = self.browserBridge() {
            let owner = crate::executors::browser::BrowserOwner {
                workspaceId: Some(workspace.to_string_lossy().into_owned()),
                ownerSessionId: sessionId.to_owned(),
            };
            tokio::spawn(async move {
                browser.closeOwner(&owner).await;
            });
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let _ = (workspace, sessionId);
    }

    async fn prepareMember(&self, request: MemberRequest<'_>) -> Result<PreparedMember> {
        // 成员间的级联和打断继承根请求，不改变设备权限或提问通道。
        let authority = &request.trigger.authority;
        let localClient = authority.localClient;
        let hasQuestion = authority.hasQuestion;
        let device = if authority.restricted {
            Device::Paired
        } else {
            match authority.origin {
                RequestSource::Local => Device::Local,
                RequestSource::Relay(_) => Device::AccountRelay,
                RequestSource::Paired(_) => Device::Paired,
            }
        };
        let ctx = RequestContext::withSource(
            authority.origin.clone(),
            localClient,
            None,
            Arc::new(Language),
        );
        let selection = readMemberModelConfig(self, &request.member.file).await?;
        let (model, fallback) =
            bindMemberModelWithRelayFallback(self, &ctx, &selection.modelId, request.cancel)
                .await?;
        let conf = self.settings()?;
        let memoryEnabled = crate::memory::parseSettingsConfig(&conf).enabled;
        let workbench = self.workbench()?;
        let science = self.science()?;
        let meta = self.readBotMeta(&request.member.file)?;
        let seat = if meta["isDefault"] == true {
            BotSeat::Default
        } else {
            BotSeat::Solo
        };
        let profile = Profile::new(
            if self.isMobile() {
                Platform::Phone
            } else {
                Platform::Desktop
            },
            ProfileEntry::Bot {
                channel: BotChannel::GroupRoom {
                    device,
                    localClient,
                    hasQuestion,
                },
                seat,
            },
            workbench,
            memoryEnabled,
        )
        .withScience(science);

        let (fileGrant, files) = memberWorkspace(self, &request, &ctx, &profile, &meta)?;
        let groupName = request.groupName();
        let (policy, memory, pinned) = memberMemory(self, &request, &profile, &groupName).await?;
        let identity = memberIdentity(
            self,
            &request,
            groupName,
            &meta,
            fileGrant.boundWorkspace.as_deref(),
        );
        let (systemPrompt, runtimeContext) = self
            .prompt(
                request.botsHome(),
                &profile,
                Some(identity),
                pinned,
                None,
                &policy,
                true,
            )
            .await?;

        // 人设与模型就绪后再读取房间窗口，保证工具边界追读从同一游标开始。
        let (member, tools) = request
            .project(files, model.description().vision, fallback)
            .await?;
        let catalog = MemberCatalog {
            profile,
            fileGrant,
            policy,
            memory,
        }
        .open(self, &ctx, &request, model.clone(), tools)
        .await?;
        let options = memberOptions(
            request.runId,
            &model.description().modelId,
            selection,
            systemPrompt,
            member.content(&runtimeContext),
        )?;
        member.bind(
            catalog.approval.clone(),
            options,
            |history, config, events| {
                let driver = Driver::open(
                    history,
                    model,
                    config,
                    catalog.tools.clone(),
                    events,
                    request.cancel.clone(),
                )?;
                catalog.attach(driver.handles())?;
                Ok(driver)
            },
        )
    }
}

fn memberWorkspace(
    host: &DesktopHost,
    request: &MemberRequest<'_>,
    ctx: &RequestContext,
    profile: &Profile,
    meta: &Value,
) -> Result<(FileGrant, ScopedFiles)> {
    let memberStoreId = request.member.storeId.as_str();
    let botsHome = request.botsHome();
    let boundWorkspace = if profile.ownerContext() {
        meta["workspace"]
            .as_str()
            .and_then(|d| host.resolveWorkspace(ctx, d).ok())
    } else {
        None
    };
    let workDir = boundWorkspace
        .clone()
        .unwrap_or_else(|| botsHome.join(memberStoreId));
    let _ = std::fs::create_dir_all(&workDir);
    let fileGrant = FileGrant {
        workspace: botsHome.to_path_buf(),
        clientId: host.workspaceClient(botsHome, ctx).into(),
        botStoreId: Some(memberStoreId.to_owned()),
        boundWorkspace,
        globalSkills: Some(host.dataDir().join("skills")),
        userHome: host.userHomeDir(),
        restricted: profile.restricted(),
    };
    let botsLease = Leases::open(botsHome, host.workspaceClient(botsHome, ctx))?;
    botsLease.claim()?;
    let files = botsLease.scope("")?;
    Ok((fileGrant, files))
}

async fn memberMemory(
    host: &DesktopHost,
    request: &MemberRequest<'_>,
    profile: &Profile,
    groupName: &str,
) -> Result<(Arc<BotPolicy>, Option<MemoryContext>, Option<PinnedMemory>)> {
    let botsHome = request.botsHome();
    let memberFile = request.member.file.as_str();
    let memberName = request.member.name.as_str();
    let profileForPolicy = profile.clone();
    let (policy, memAccessOpt) = tokio::task::spawn_blocking(move || -> Result<_> {
        let policy = BotPolicy::shared()?;
        let access = if profileForPolicy.ownerMemory() {
            profileForPolicy.botMemoryAccess(&policy, Cancellation::new())?
        } else {
            None
        };
        Ok((policy, access))
    })
    .await
    .context("初始化策略池失败")??;
    let roomsList = [(request.groupFile(), groupName)];
    let memoryCtx = memAccessOpt.map(|acc| {
        let convert = |scopes: Vec<crate::policy::MemoryScope>| {
            scopes
                .into_iter()
                .map(|s| match s {
                    crate::policy::MemoryScope::Owner => crate::memory::MemoryScope::Owner,
                    crate::policy::MemoryScope::SelfMemory => crate::memory::MemoryScope::Agent,
                    crate::policy::MemoryScope::Room => crate::memory::MemoryScope::Room,
                })
                .collect::<Vec<_>>()
        };
        MemoryContext::forBot(
            crate::memory::BotMemoryBinding {
                botFile: memberFile,
                botName: memberName,
                speaker: "主人",
                isGroup: false,
                rooms: &roomsList,
                externalConnector: false,
                allowPinned: profile.ownerMemory(),
            },
            &convert(acc.read),
            &convert(acc.write),
        )
        .withBotHome(botsHome, memberFile, memberName, false)
    });

    // 受限或禁记忆回合不读置顶内容。
    let pinned = if profile.ownerMemory() {
        let pinnedSelf = host
            .memoryStore()
            .pinnedMemories(&format!("agent:{memberFile}"))
            .unwrap_or_default();
        let pinnedRoom = host
            .memoryStore()
            .pinnedMemories(&format!("room:{}", request.groupFile()))
            .unwrap_or_default();
        (!pinnedSelf.is_empty() || !pinnedRoom.is_empty()).then_some(PinnedMemory {
            selfItems: pinnedSelf,
            room: pinnedRoom,
        })
    } else {
        None
    };
    Ok((policy, memoryCtx, pinned))
}

fn memberIdentity(
    host: &DesktopHost,
    request: &MemberRequest<'_>,
    groupName: String,
    meta: &Value,
    boundWorkspace: Option<&Path>,
) -> BotIdentity {
    let memberName = request.member.name.as_str();
    let memberStoreId = request.member.storeId.as_str();
    let pluginsBinding: Option<BotPlugins> = meta
        .get("plugins")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok());
    // 默认 Coda 未设自定义人设时回退到角色原始设计人设 `cards["persona"]`（#13c）。
    let memberPersona = meta["persona"].as_str().map(str::to_owned).or_else(|| {
        (meta["isDefault"] == true)
            .then(|| host.defaultCodaPersona())
            .flatten()
    });
    BotIdentity {
        name: memberName.to_owned(),
        storeId: Some(memberStoreId.to_owned()),
        workspace: boundWorkspace
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| meta["workspace"].as_str().map(str::to_owned)),
        workspaceMissing: Some(meta["workspace"].is_string() && boundWorkspace.is_none()),
        members: None,
        isDefault: meta["isDefault"].as_bool(),
        room: Some(groupName),
        roomMembers: None,
        groupRoomMode: Some(true),
        groupAddressed: Some(request.trigger.addressed),
        groupPeers: Some(request.peers()),
        groupPreemptedNotice: request.preemptedNotice(),
        preset: meta
            .get("preset")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok()),
        persona: memberPersona,
        plugins: pluginsBinding,
    }
}

struct MemberCatalog {
    profile: Profile,
    fileGrant: FileGrant,
    policy: Arc<BotPolicy>,
    memory: Option<MemoryContext>,
}

impl MemberCatalog {
    async fn open(
        self,
        host: &DesktopHost,
        ctx: &RequestContext,
        request: &MemberRequest<'_>,
        model: Arc<BoundModel>,
        tools: MemberTools,
    ) -> Result<catalog::OpenedCatalog> {
        let trigger = request.trigger;
        let memberFile = request.member.file.as_str();
        let memberSessionId = request.sessionId;
        let runId = request.runId;
        let target = RunTarget {
            sessionId: memberSessionId.to_owned(),
            runId: runId.to_owned(),
        };
        let resolveDirectory = {
            let host = host.clone();
            let ctx = ctx.clone();
            Arc::new(move |dir: &str| host.resolveWorkspace(&ctx, dir).map_err(|e| e.message))
                as Arc<dyn Fn(&str) -> Result<PathBuf, String> + Send + Sync>
        };
        let checkWorkbench = {
            let host = host.clone();
            Arc::new(move || host.workbench())
                as Arc<dyn Fn() -> Result<crate::profile::Workbench> + Send + Sync>
        };
        let checkScience = {
            let host = host.clone();
            Arc::new(move || host.science())
                as Arc<dyn Fn() -> Result<crate::profile::ScienceState> + Send + Sync>
        };
        let accountScope = if host.plugins().is_some() {
            crate::plugins::currentAccountScope(host.account().map(Arc::as_ref)).await
        } else {
            None
        };

        catalog::open(
            catalog::CatalogInput {
                data: host.dataDir().to_path_buf(),
                bots: request.botsHome().to_path_buf(),
                file: Some(memberFile.to_owned()),
                bundleTools: host.bundleTools().cloned(),
                protectedRoots: host.protectedRoots().to_vec(),
                openDocuments: host.openDocuments(),
                profile: self.profile,
                target,
                fileGrant: self.fileGrant,
                memory: self.memory.map(|m| (host.memoryStore().clone(), m)),
                model,
                policy: self.policy,
                pages: tools.pages,
                canvas: None,
                connectionId: None,
                ownerWords: trigger.ownerWords.clone(),
                loadedGroups: Vec::new(),
                delegation: None,
                allowedTools: None,
                collab: Some(json!({ "file": memberFile, "depth": trigger.cascadeDepth })),
                mcp: host.mcpClients().cloned(),
                plugins: host.plugins().cloned(),
                pageControl: host.pageControl().cloned(),
                resolveDirectory: Some(resolveDirectory),
                checkWorkbench: Some(checkWorkbench),
                checkScience: Some(checkScience),
                pinnedWorkPage: None,
                accountScope,
                host: Some(host.clone()),
                source: trigger.authority.origin.clone(),
                lease: None,
                // 群成员回合没有权限连接器长期授权。
                standing: None,
                initialGuard: tools.initialGuard,
                goal: None,
                services: None,
                extraHostTools: tools.extraHostTools,
            },
            request.cancel,
        )
        .await
    }
}

fn memberOptions(
    runId: &str,
    modelId: &str,
    selection: MemberModelConfig,
    systemPrompt: String,
    runContent: Vec<Value>,
) -> Result<RunOptions> {
    let mut modelOption = json!({ "modelId": modelId });
    if let Some((prov, mid)) = modelId
        .strip_prefix("custom:")
        .and_then(|s| s.split_once(':'))
    {
        modelOption = json!({ "modelId": mid, "customProviderId": prov });
    }
    let thinkingStr = selection
        .thinking
        .as_deref()
        .map(|v| match v.trim() {
            "ultra" => "xhigh",
            "none" => "off",
            other => other,
        })
        .filter(|v| v.parse::<coda_contracts::RunOptionsThinkingLevel>().is_ok());
    Ok(serde_json::from_value(json!({
        "runId": runId,
        "model": modelOption,
        "systemPrompt": systemPrompt,
        "content": runContent,
        "thinkingLevel": thinkingStr,
        "contextWindow": selection.contextWindow.filter(|&n| n > 0),
        "maxOutputTokens": selection.maxOutputTokens.filter(|&n| n > 0),
    }))?)
}

#[derive(Default)]
struct MemberModelConfig {
    modelId: String,
    thinking: Option<String>,
    contextWindow: Option<u64>,
    maxOutputTokens: Option<u64>,
}

/// 读取成员主会话记录的自身模型、思考强度、上下文与输出上限（G-4），若未选过则回退设置默认模型。
async fn readMemberModelConfig(host: &DesktopHost, memberFile: &str) -> Result<MemberModelConfig> {
    let botsHome = host.botsDir().to_path_buf();
    let sessionClient = host.sessionClient().to_owned();
    let file = memberFile.to_owned();
    let parsed = tokio::task::spawn_blocking(move || -> Result<Option<MemberModelConfig>> {
        let dirStr = botsHome.to_str().context("Bot 目录路径无效")?;
        let dir = HistoryDirectory::open(dirStr, ".agent/sessions", &sessionClient)
            .map_err(|e| anyhow!("无法打开成员主会话目录：{}", e.0))?;
        if let Ok(view) = dir.read(&file)
            && let Ok((Some(modelId), thinking)) = view.work.lastSelection(view.work.lastLeaf())
            && !modelId.trim().is_empty()
        {
            let branch = view.work.branch(view.work.lastLeaf()).unwrap_or_default();
            let reasoning = branch
                .iter()
                .rev()
                .find(|r| r["customType"] == "codaReasoning")
                .map(|r| &r["data"]);
            return Ok(Some(MemberModelConfig {
                modelId,
                thinking: thinking.or_else(|| {
                    reasoning
                        .and_then(|d| d.get("thinkingLevel"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                }),
                contextWindow: reasoning
                    .and_then(|d| d.get("contextWindow"))
                    .and_then(Value::as_u64),
                maxOutputTokens: reasoning
                    .and_then(|d| d.get("maxOutputTokens"))
                    .and_then(Value::as_u64),
            }));
        }
        Ok(None)
    })
    .await
    .context("读取成员模型配置失败")??;
    if let Some(cfg) = parsed {
        return Ok(cfg);
    }
    Ok(MemberModelConfig {
        modelId: host.defaultBotModelId().await?,
        ..Default::default()
    })
}

/// 绑定成员模型；若处于同账号接力模式且成员绑了本机离线自定义模型（`custom:*`），
/// 临时回退该账号默认在线模型并返回温和提示角标（D6）。
async fn bindMemberModelWithRelayFallback(
    host: &DesktopHost,
    ctx: &RequestContext,
    configuredModelId: &str,
    cancel: &CancellationToken,
) -> Result<(Arc<BoundModel>, Option<RoomModelFallback>)> {
    if matches!(ctx.source, RequestSource::Relay(_)) && configuredModelId.starts_with("custom:") {
        let onlineFallback = host.defaultOnlineAccountModelId().await?;
        let bound = host
            .bindModelWithAccess(ctx, host.botsDir(), &onlineFallback, None, false, cancel)
            .await?;
        let info = RoomModelFallback {
            configuredModelId: configuredModelId.to_owned(),
            effectiveModelId: onlineFallback,
            reason: "接力模式下不可调用本机自定义模型，本次已临时使用账号默认在线模型".into(),
        };
        return Ok((bound, Some(info)));
    }
    match host
        .bindModelWithAccess(ctx, host.botsDir(), configuredModelId, None, false, cancel)
        .await
    {
        Ok(bound) => Ok((bound, None)),
        Err(firstErr) => {
            // 若成员记录的模型已下线，尝试回退默认可用模型并在角标说明。
            if let Ok(defaultModel) = host.defaultBotModelId().await
                && defaultModel != configuredModelId
                && let Ok(bound) = host
                    .bindModelWithAccess(ctx, host.botsDir(), &defaultModel, None, false, cancel)
                    .await
            {
                let info = RoomModelFallback {
                    configuredModelId: configuredModelId.to_owned(),
                    effectiveModelId: defaultModel,
                    reason: format!("原配置模型暂不可用（{firstErr}），已临时回退默认模型"),
                };
                return Ok((bound, Some(info)));
            }
            Err(firstErr)
        }
    }
}

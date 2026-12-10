use super::*;

/// G 在验过临时会话入参后传递引用。Client 始终只调用该会话自己的页面回调。
pub enum SingleReference {
    Plugin {
        plugin: String,
        names: Option<Vec<String>>,
    },
    Client(ToolDescriptor),
}

pub fn singleAgentTools(
    profile: &Profile,
    catalog: &ToolCatalog,
    references: &[SingleReference],
    policy: &BotPolicy,
    cancel: Cancellation,
) -> Result<Vec<Registration>> {
    if !matches!(profile.entry(), Entry::SingleAgent { .. }) {
        return Err(invalid("仅临时会话可提交页面工具"));
    }
    let rules = policy.botToolPolicy(cancel)?;
    let mut result = Vec::new();
    for reference in references {
        match reference {
            SingleReference::Client(descriptor) => {
                checkSource(descriptor.name.as_str(), None, &rules)?;
                result.push(Registration {
                    source: Source::Client,
                    descriptor: descriptor.clone(),
                    guidelines: vec![],
                });
            }
            SingleReference::Plugin { plugin, names } => {
                let (prompt, readOnly, builtin) = match catalog.plugins.get(plugin) {
                    Some(PluginState::Ready {
                        prompt,
                        readOnly,
                        builtin,
                    }) => (prompt, *readOnly, *builtin),
                    Some(PluginState::Failed(error)) => {
                        return Err(PluginError::new(500, "PLUGIN_LOAD_FAILED", error));
                    }
                    _ => return Err(invalid("临时会话所选插件未安装或未启用")),
                };
                let available: Vec<_> = catalog
                    .tools
                    .iter()
                    .filter(|tool| {
                        matches!(&tool.source, Source::Plugin(p) if p == plugin)
                            && pluginVisible(profile, tool.name(), plugin, readOnly)
                    })
                    .collect();
                if let Some(selected) = names
                    && selected
                        .iter()
                        .any(|name| !available.iter().any(|t| t.name() == name))
                {
                    return Err(invalid("插件未提供所选工具"));
                }
                for item in available {
                    if names
                        .as_ref()
                        .is_none_or(|n| n.iter().any(|s| s == item.name()))
                    {
                        checkSource(item.name(), builtin.then_some(plugin.as_str()), &rules)?;
                        result.push(item.withRules(Some(prompt)));
                    }
                }
            }
        }
    }
    checkNames(&result)?;
    if result.len() > 256 {
        return Err(invalid("工具数量超过内核上限"));
    }
    Ok(result)
}

pub struct McpTools {
    pub tools: Vec<Registration>,
    pub pluginError: Option<PluginError>,
}

/// 只选择对外 MCP 的注册。target 参数包装、连接鉴权与调用时重新绑定目录留给 MCP 入口。
/// 旧入口在基础工具创建失败时仍提供页面与管理工具，由 getAppState 报告插件错误。
pub fn mcpTools(
    profile: &Profile,
    catalog: &ToolCatalog,
    policy: &BotPolicy,
    cancel: Cancellation,
) -> Result<McpTools> {
    if !matches!(profile.entry(), Entry::Mcp) {
        return Err(invalid("仅 MCP 入口可装配对外工具"));
    }
    let independent: Vec<_> = catalog
        .tools
        .iter()
        .filter(|t| t.source == Source::Mcp && mcpVisible(profile, t.name()))
        .cloned()
        .collect();
    checkNames(&independent)?;
    let rules = policy.botToolPolicy(cancel)?;
    match catalog.base(profile, &rules, false) {
        Ok(tools) => Ok(McpTools {
            tools,
            pluginError: None,
        }),
        Err(error) => Ok(McpTools {
            tools: independent,
            pluginError: Some(error),
        }),
    }
}

fn excludedFromTeam(name: &str) -> bool {
    matches!(
        name,
        "subAgent"
            | "runTeam"
            | "report"
            | "askUser"
            | "delegate"
            | "teamResources"
            | "requestInput"
            | "loadTools"
            | "updateGoal"
            | "bash"
            | "bashOutput"
            | "bashStop"
            | "otherAgentMemory"
            | "listProjects"
            | "openInHarness"
            | "workbench"
            | "listBots"
            | "readBotChat"
            | "messageBot"
            | "replyInGroup"
            | "interruptGroupMember"
            | "copyBotFile"
            | "routine"
            | "listAppOperations"
            | "appOperation"
            | "literatureSearch"
            | "literatureFeed"
            | "zoteroLibrary"
            | "listScienceProjects"
            | "createScienceProject"
            | "scienceKnowledge"
            | "scienceManuscript"
            | "runScienceFigure"
            | "scienceOcrWorkflow"
            | "openInScience"
            | "openScienceProject"
            | "workspaceCfPreflight"
            | "workspaceCfDeploy"
            | "openInWorkspace"
            // 强制主人授权卡的协作空间工具：团队成员会话没有主人授权通道（workWorkspaceToolkitDesign §8）。
            | "workspaceSurveyUpsert"
            | "workspaceDocDelete"
            | "workspaceDocRestore"
            | "workspaceDocShare"
            | "workspaceTodoDelete"
            | "workspaceSurveyImportCsv"
            | "workspaceAttachmentUpload"
            | "vpsListSessions"
            | "vpsTerminalOpen"
            | "vpsTerminalTakeover"
            | "vpsTerminalSnapshot"
            | "vpsTerminalSend"
            | "vpsTerminalWait"
            | "vpsAgentTranscript"
            | "vpsExec"
            | "vpsHostConnect"
            | "vpsFilesList"
            | "vpsFileRead"
            | "vpsFilesTransfer"
            | "vpsFilesMkdir"
            | "vpsFilesDelete"
            | "vpsPortsList"
            | "vpsPortForward"
            | "vpsGitReview"
            | "vpsSyncStatus"
            | "vpsSyncDetail"
            | "vpsSyncHandoff"
            | "vpsSyncControl"
            | "vpsSyncResolve"
            | "vpsWorktreeOpen"
            | "vpsWorktreeArchive"
    )
}

pub struct TeamMember<'a> {
    pub selection: Option<&'a [String]>,
    /// 已由 G 按实际启用的团队、该成员的委派图和深度为其构造。
    pub privateTools: &'a [Registration],
    pub supportTools: &'a [Registration],
    /// Work 的 subAgent 持有 runtime 追加 memory 之后的列表；runTeam 的闭包只持有基础注册。
    pub fromSubAgent: bool,
    pub canDelegate: bool,
    pub coordinatorInput: bool,
}

/// 仅接收 createRunTeamTool 的宿主注册或 Work subAgent 的继承集，不能把整份 Coda 注册传给成员。
/// 团队工具不参与 Coda 的按组折叠；绑定与发送者仍须满足。受限标志随 profile 传给 D 的执行检查。
pub fn teamTools(
    profile: &Profile,
    catalog: &ToolCatalog,
    bindings: &Bindings,
    member: TeamMember<'_>,
    policy: &BotPolicy,
    cancel: Cancellation,
) -> Result<Vec<Registration>> {
    if profile.chatOnly() || matches!(profile.entry(), Entry::SingleAgent { .. }) {
        return Err(invalid("当前回合不能创建团队成员"));
    }
    let rules = policy.botToolPolicy(cancel.clone())?;
    let mut available: Vec<_> = catalog
        .base(profile, &rules, true)?
        .into_iter()
        .filter(|tool| {
            !excludedFromTeam(tool.name())
                && tool.name() != "mailbox"
                && match &tool.source {
                    Source::Plugin(_) | Source::ExternalMcp { .. } => true,
                    Source::Host => {
                        matches!(tool.name(), "workspaceFiles" | "runtimeInfo")
                            || document(tool.name())
                            || member.inheritsWorkMemory(profile, tool.name())
                    }
                    _ => false,
                }
        })
        .collect();
    for tool in member.privateTools {
        let Source::TeamPlugin(plugin) = &tool.source else {
            return Err(invalid("团队私有工具来源不符"));
        };
        if profile.restricted() && (restrictedPlugin(plugin) || restrictedPlugin(tool.name())) {
            continue;
        }
        // 团队私有包即便与某内置插件同名，也不属于宿主验真的那个实例。
        checkSource(tool.name(), None, &rules)?;
        available.push(tool.withRules(None));
    }
    checkNames(&available)?;
    if let Some(names) = member.selection {
        if names
            .iter()
            .any(|name| !available.iter().any(|t| t.name() == name))
        {
            return Err(invalid("团队成员配置了不可用工具"));
        }
        available.retain(|t| names.iter().any(|name| t.name() == name));
    }
    let mut extra = Vec::new();
    for tool in member.supportTools {
        if tool.source != Source::Team {
            return Err(invalid("团队控制工具来源不符"));
        }
        match tool.name() {
            "teamResources" => available.push(tool.withRules(None)),
            "delegate" if member.canDelegate => extra.push(tool.withRules(None)),
            "requestInput" if member.coordinatorInput => extra.push(tool.withRules(None)),
            "delegate" | "requestInput" => (),
            _ => return Err(invalid("未知团队控制工具")),
        }
    }
    if profile.channel().is_some() {
        available.retain(|tool| rules.allowed(tool, bindings));
        available = senderSubset(profile, available, policy, cancel)?;
    }
    available.extend(extra);
    checkNames(&available)?;
    if available.len() > 256 {
        return Err(invalid("工具数量超过内核上限"));
    }
    Ok(available)
}

impl TeamMember<'_> {
    fn inheritsWorkMemory(&self, profile: &Profile, name: &str) -> bool {
        matches!(profile.entry(), Entry::Work { .. }) && name == "memory" && self.fromSubAgent
    }
}

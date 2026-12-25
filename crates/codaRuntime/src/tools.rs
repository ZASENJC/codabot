//! 只装配描述符。每个候选项的来源、插件实例和状态由宿主注册，策略返回的名字只能收窄这份注册。
#![allow(non_snake_case)]

mod entries;
mod groups;
use crate::policy::{BotPolicy, SenderTool};
pub use crate::policy::{BotToolPolicy, ToolGroup};
use crate::profile::{BotChannel, BotSeat, Entry, Profile, ScienceState, Workbench};
use coda_contracts::ToolDescriptor;
use coda_plugin_host::{Cancellation, PluginError, Result};
pub use entries::{McpTools, SingleReference, TeamMember, mcpTools, singleAgentTools, teamTools};
pub(crate) use groups::kernelModuleTools;
pub use groups::{RunTarget, RunTools, ToolChange, ToolSnapshot, loadedToolGroups};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, Default, Debug)]
pub struct Bindings {
    /// None 表示使用所有已启用插件，Some(空集) 只保留核心与连接器插件。
    pub tools: Option<BTreeSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Plugin(String),
    /// 已按 Coda / Work 的 MCP 服务器配置取得的目录。
    ExternalMcp {
        enabled: bool,
        codaEnabled: bool,
    },
    Host,
    /// MCP 的 target 包装和独立管理工具，由该入口登记。
    Mcp,
    /// 临时会话自己的页面回调，永远不能按名字转为宿主执行器。
    Client,
    TeamPlugin(String),
    Team,
    LoadTools,
}

#[derive(Clone, Debug)]
pub struct Registration {
    pub source: Source,
    pub descriptor: ToolDescriptor,
    pub guidelines: Vec<String>,
}

impl Registration {
    pub fn name(&self) -> &str {
        self.descriptor.name.as_str()
    }

    /// 对应 withToolRules；插件说明排在该工具自带的规则之前。
    fn withRules(&self, pluginPrompt: Option<&str>) -> Self {
        let mut seen = HashSet::new();
        let rules: Vec<_> = pluginPrompt
            .into_iter()
            .chain(self.guidelines.iter().map(String::as_str))
            .map(trimJs)
            .filter(|s| !s.is_empty() && seen.insert(*s))
            .collect();
        let mut tool = self.clone();
        if !rules.is_empty() {
            tool.descriptor.description = format!(
                "{}\n\nRules:\n- {}",
                trimJs(&tool.descriptor.description),
                rules.join("\n- ")
            );
        }
        tool.guidelines.clear();
        tool
    }
}

pub(crate) fn trimJs(text: &str) -> &str {
    text.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{0085}')
}

#[derive(Clone, Debug)]
pub enum PluginState {
    Disabled,
    Failed(String),
    /// builtin 只由宿主校验过的内置发行实例赋予，不能取自包名或插件的自述。
    Ready {
        prompt: String,
        readOnly: bool,
        builtin: bool,
    },
}

/// G 从已授权实例的 describe/createTools 取得当前配置和当前上下文的实际声明。
/// 保留 createAgentTools 的注册顺序；不按字典序排序，不凭插件名虚构声明。
#[derive(Default)]
pub struct ToolCatalog {
    pub plugins: BTreeMap<String, PluginState>,
    pub tools: Vec<Registration>,
}

fn duplicate(name: &str) -> PluginError {
    PluginError::invalid(format!("工具名称重复：{name}"))
}
fn invalid(message: &str) -> PluginError {
    PluginError::invalid(message)
}

fn checkNames<'a>(tools: impl IntoIterator<Item = &'a Registration>) -> Result<()> {
    let mut names = HashSet::new();
    for tool in tools {
        if !names.insert(tool.name()) {
            return Err(duplicate(tool.name()));
        }
        if tool.name().encode_utf16().count() > 1024 {
            return Err(invalid("工具名称超过 C3 限制"));
        }
    }
    Ok(())
}

fn restrictedPlugin(name: &str) -> bool {
    matches!(
        name,
        "qqOfficial"
            | "permissionConnector"
            | "mailbox"
            | "pluginBuilder"
            | "ffmpeg"
            | "browser"
            | "webFetch"
            | "qqOnebot"
    )
}

pub(crate) fn isScienceModuleTool(name: &str) -> bool {
    #[cfg(feature = "science")]
    {
        crate::science::toolBridge::isScienceToolName(name)
    }
    #[cfg(not(feature = "science"))]
    {
        let _ = name;
        false
    }
}

fn document(name: &str) -> bool {
    matches!(
        name,
        "switchPanel" | "getDocument" | "openDocument" | "writeDocument"
    )
}

/// 由发起回合的手机执行的只读查询。
pub(crate) fn deviceTool(name: &str) -> bool {
    matches!(
        name,
        "currentLocation" | "nearbyPlaces" | "planRoute" | "localWeather"
    )
}

fn hostReserved(name: &str) -> bool {
    document(name)
        || matches!(
            name,
            "runtimeInfo"
                | "currentLocation"
                | "nearbyPlaces"
                | "planRoute"
                | "localWeather"
                | "news"
                | "harnessProject"
                | "workspaceFiles"
                | "runTeam"
                | "listAppOperations"
                | "appOperation"
                | "memory"
                | "report"
                | "subAgent"
                | "loadTools"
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
                | "botPlugins"
                | "botPersona"
                | "botAvatar"
                | "botWorkspace"
                | "botGroupMembers"
                | "todoPlan"
                | "updateGoal"
                | "delegate"
                | "teamResources"
                | "requestInput"
                | "getAppState"
                | "openProject"
                | "getSettings"
                | "updateSettings"
                | "runAgent"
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
        )
}

// 合并注册和按入口选取都经过这一处；即使真正的内置插件被禁用也不释放保留名。
fn checkSource(name: &str, verifiedPlugin: Option<&str>, rules: &BotToolPolicy) -> Result<()> {
    let owner = rules
        .builtinToolPlugins
        .iter()
        .find(|(_, names)| names.iter().any(|n| n == name))
        .map(|(id, _)| id.as_str());
    if hostReserved(name) || owner.is_some() && owner != verifiedPlugin {
        return Err(invalid("工具名称由受信宿主或指定内置插件保留"));
    }
    Ok(())
}

/// 不依赖外部程序、后台常驻或桌面窗口，可以在手机上执行的内置工具。
pub(crate) fn phonePlugin(plugin: &str) -> bool {
    matches!(
        plugin,
        "askUser"
            | "webSearch"
            | "webFetch"
            | "biliEyes"
            | "files"
            | "documents"
            | "mediaGeneration"
    )
}

fn pluginVisible(profile: &Profile, name: &str, plugin: &str, readOnly: bool) -> bool {
    if profile.restricted() && (restrictedPlugin(name) || restrictedPlugin(plugin)) {
        return false;
    }
    match plugin {
        "canvas" => profile.hasCanvas(),
        "askUser" => profile.hasQuestion(),
        "mailbox" => profile.mainMailbox(),
        // 会话内授予只在 App 页面上主人的单聊回合（本机与同账号接力）：后台回合不能给自己授权。
        "permissionConnector" => profile.grantControl(),
        "skillOperator" | "pluginBuilder" | "mediaGeneration" => profile.hasWorkspace(),
        "files" => !(readOnly && matches!(name, "write" | "edit" | "downloadImage")),
        "documents" => {
            profile.hasWorkspace()
                && !(readOnly && matches!(name, "docEdit" | "docCreate" | "docProposeChanges"))
        }
        "harnessRemote" => {
            !matches!(profile.entry(), Entry::Mcp)
                && !profile.restricted()
                && profile.isLocalHost()
                && !matches!(profile.entry(), Entry::Work { child: true, .. })
                // 只开放给本机页面回合：连接器、例行任务、转达与今后新增的渠道一律不展开
                && matches!(profile.channel(), None | Some(BotChannel::Page { .. }))
        }
        "workspace" => {
            if profile.workbench() == Workbench::Missing {
                return false;
            }
            match name {
                "workspaceCfPreflight" | "workspaceCfDeploy" => {
                    !matches!(profile.entry(), Entry::Mcp)
                        && !matches!(profile.channel(), Some(BotChannel::GroupRoom { .. }))
                        && !profile.restricted()
                        && profile.isLocalHost()
                }
                "openInWorkspace" => {
                    !matches!(profile.entry(), Entry::Mcp)
                        && !profile.restricted()
                        && profile.sender().owner
                        && profile.workbench() == Workbench::Enabled
                        && (matches!(profile.channel(), Some(BotChannel::Page { .. }))
                            || matches!(profile.entry(), Entry::Work { .. }))
                }
                _ => true,
            }
        }
        _ => true,
    }
}

fn hostVisible(profile: &Profile, name: &str) -> bool {
    let bot = profile.channel().is_some();
    let mcp = matches!(profile.entry(), Entry::Mcp);
    let work = matches!(profile.entry(), Entry::Work { .. });
    let groupRoom = matches!(profile.channel(), Some(BotChannel::GroupRoom { .. }));
    match name {
        "harnessProject" => matches!(profile.channel(), Some(BotChannel::Page { .. }))
            && profile.sender().owner && !profile.restricted() && !profile.chatOnly(),
        "news" => bot && !profile.restricted() && profile.sender().owner,
        "runtimeInfo" | "workspaceFiles" | "runTeam" => true,
        "listAppOperations" | "appOperation" => !mcp,
        "memory" => profile.ownerMemory(),
        "subAgent" => work,
        "report" => matches!(profile.entry(), Entry::Work { child: true, .. }),
        "listProjects" => bot && profile.workbench() != Workbench::Missing,
        "openInHarness" => bot && !groupRoom && profile.workbench() == Workbench::Enabled,
        "workbench" => profile.hasWorkbenchBridge(),
        "literatureSearch"
        | "literatureFeed"
        | "listScienceProjects"
        | "createScienceProject"
        | "scienceKnowledge"
        | "scienceManuscript"
        | "scienceOcrWorkflow" => bot && profile.science() != ScienceState::Missing,
        "zoteroLibrary" => {
            bot && profile.science() != ScienceState::Missing && !profile.restricted()
        }
        "openInScience" => bot && profile.hasSciencePageBridge(),
        "listBots" | "readBotChat" | "copyBotFile" | "routine" => bot,
        "messageBot" => bot && !groupRoom,
        "bash" => bot || profile.hasHarnessShell(),
        "bashOutput" | "bashStop" => profile.hasHarnessShell(),
        "otherAgentMemory" => (bot || work) && !profile.restricted(),
        "replyInGroup" | "interruptGroupMember" => groupRoom,
        "botGroupMembers" => bot && !groupRoom,
        "botPlugins" | "botPersona" | "botAvatar" | "botWorkspace" => bot,
        "todoPlan" => matches!(profile.channel(), Some(BotChannel::Page { .. })),
        "updateGoal" => {
            matches!(
                profile.entry(),
                Entry::Bot {
                    channel: BotChannel::Page { .. },
                    seat: BotSeat::Default | BotSeat::Solo,
                } | Entry::Work { child: false, .. }
            ) && !profile.restricted()
                && !profile.chatOnly()
                && profile.ownerContext()
                && profile.sender().owner
        }
        n if deviceTool(n) => profile.hasDevice(),
        n if document(n) => work || profile.hasWorkbenchBridge(),
        _ => false,
    }
}

fn mcpVisible(profile: &Profile, name: &str) -> bool {
    matches!(profile.entry(), Entry::Mcp)
        && match name {
            "news" | "harnessProject" | "getAppState" | "getSettings" | "updateSettings" | "runAgent"
            | "listAppOperations" | "appOperation" => true,
            "openProject" => profile.workbench() == Workbench::Enabled,
            "literatureSearch"
            | "literatureFeed"
            | "listScienceProjects"
            | "createScienceProject"
            | "scienceKnowledge"
            | "scienceManuscript"
            | "runScienceFigure"
            | "scienceOcrWorkflow" => profile.science() != ScienceState::Missing,
            "zoteroLibrary" => profile.science() != ScienceState::Missing && !profile.restricted(),
            "openScienceProject" => profile.science() == ScienceState::Enabled,
            n => document(n) && profile.workbench() != Workbench::Missing,
        }
}

impl ToolCatalog {
    /// 手机本机只有手机自己能执行的查询和内置工具，其余工具一律没有。
    fn phone(&self, profile: &Profile, rules: &BotToolPolicy) -> Result<Vec<Registration>> {
        let mut prompted = HashSet::new();
        let mut tools = Vec::new();
        for item in &self.tools {
            match &item.source {
                Source::Host if deviceTool(item.name()) && profile.hasDevice() => {
                    tools.push(item.withRules(None));
                }
                Source::Plugin(plugin) if profile.phoneTools() && phonePlugin(plugin) => {
                    // 加载失败的插件只影响自己，不妨碍聊天。
                    let Some(PluginState::Ready {
                        prompt,
                        readOnly,
                        builtin: true,
                    }) = self.plugins.get(plugin)
                    else {
                        continue;
                    };
                    if !pluginVisible(profile, item.name(), plugin, *readOnly) {
                        continue;
                    }
                    checkSource(item.name(), Some(plugin), rules)?;
                    tools.push(item.withRules(prompted.insert(plugin).then_some(prompt.as_str())));
                }
                _ => {}
            }
        }
        checkNames(&tools)?;
        Ok(tools)
    }

    fn base(
        &self,
        profile: &Profile,
        rules: &BotToolPolicy,
        forTeam: bool,
    ) -> Result<Vec<Registration>> {
        if matches!(profile.entry(), Entry::SingleAgent { .. }) {
            return Err(invalid("临时会话必须显式选择工具"));
        }
        if profile.chatOnly() {
            return self.phone(profile, rules);
        }
        for (name, state) in &self.plugins {
            if let PluginState::Failed(error) = state
                && !(profile.restricted() && restrictedPlugin(name))
            {
                return Err(PluginError::new(500, "PLUGIN_LOAD_FAILED", error));
            }
        }
        // 非发行身份的包（含被改写的内置包）不能提供保留工具名。保护不变，但只让这一个插件不可用，
        // 其余工具照常装配；整个目录出错会让该轮所有对话以 503 结束，且日志没有任何线索。
        let mut rejected = HashSet::new();
        for item in &self.tools {
            if let Source::Plugin(plugin) = &item.source
                && let Some(PluginState::Ready { builtin, .. }) = self.plugins.get(plugin)
                && checkSource(item.name(), builtin.then_some(plugin.as_str()), rules).is_err()
                && rejected.insert(plugin)
            {
                tracing::warn!(
                    "插件「{plugin}」不是受信发行身份却提供了保留工具名「{}」（内置插件被改写？），本插件暂不可用",
                    item.name()
                );
            }
        }
        let mut tools = Vec::new();
        let mut firstPlugin = HashSet::new();
        for item in &self.tools {
            let name = item.name();
            let mut prompt = None;
            let visible = match &item.source {
                Source::Plugin(plugin) => {
                    if rejected.contains(plugin) {
                        continue;
                    }
                    let Some(PluginState::Ready {
                        prompt: text,
                        readOnly,
                        builtin,
                    }) = self.plugins.get(plugin)
                    else {
                        continue;
                    };
                    if !pluginVisible(profile, name, plugin, *readOnly) {
                        continue;
                    }
                    checkSource(name, builtin.then_some(plugin.as_str()), rules)?;
                    if firstPlugin.insert(plugin) {
                        prompt = Some(text.as_str());
                    }
                    true
                }
                Source::Host => {
                    hostVisible(profile, name)
                        || forTeam
                            && matches!(profile.entry(), Entry::Mcp)
                            && profile.workbench() != Workbench::Missing
                            && document(name)
                }
                Source::ExternalMcp {
                    enabled: true,
                    codaEnabled,
                } if !matches!(profile.entry(), Entry::Mcp)
                    && !profile.restricted()
                    && (profile.channel().is_none() || *codaEnabled) =>
                {
                    checkSource(name, None, rules)?;
                    true
                }
                Source::Mcp => !forTeam && mcpVisible(profile, name),
                _ => false,
            };
            if visible {
                if !forTeam && matches!(profile.entry(), Entry::Mcp) {
                    let mut item = item.clone();
                    item.descriptor.description =
                        std::iter::once(item.descriptor.description.as_str())
                            .chain(prompt.filter(|s| !s.is_empty()))
                            .chain(item.guidelines.iter().map(String::as_str))
                            .collect::<Vec<_>>()
                            .join("\n");
                    item.guidelines.clear();
                    tools.push(item);
                } else {
                    tools.push(item.withRules(prompt));
                }
            }
        }
        checkNames(&tools)?;
        Ok(tools)
    }
}

impl BotToolPolicy {
    fn allowed(&self, item: &Registration, bindings: &Bindings) -> bool {
        if item.name() == "mailbox" {
            return matches!(&item.source, Source::Plugin(plugin) if plugin == "mailbox");
        }
        let plugin = match &item.source {
            Source::Plugin(plugin) => Some(plugin),
            _ => self
                .builtinToolPlugins
                .iter()
                .find(|(_, tools)| tools.iter().any(|name| name == item.name()))
                .map(|(plugin, _)| plugin),
        };
        let Some(plugin) = plugin else {
            return true;
        };
        bindings.tools.as_ref().is_none_or(|bound| {
            self.coreBotToolPlugins.contains(plugin)
                || self.connectorBotToolPlugins.contains(plugin)
                || bound.contains(plugin)
        })
    }
}

/// QJS 只收到名字与发送者。按宿主注册顺序取交集，保持来源与 schema，未知名字无法添加能力。
fn senderSubset(
    profile: &Profile,
    tools: Vec<Registration>,
    policy: &BotPolicy,
    cancel: Cancellation,
) -> Result<Vec<Registration>> {
    if profile.channel().is_none() || profile.chatOnly() {
        return Ok(tools);
    }
    let names: Vec<_> = tools
        .iter()
        .map(|tool| SenderTool {
            name: tool.name().into(),
        })
        .collect();
    let allowed: HashSet<_> = policy
        .senderTools(&names, &profile.sender(), cancel)?
        .into_iter()
        .collect();
    Ok(tools
        .into_iter()
        .filter(|tool| allowed.contains(tool.name()))
        .collect())
}

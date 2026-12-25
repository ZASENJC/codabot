//! 回合来源由验过身份的宿主入口构造。这些类型没有反序列化入口，不能从页面参数恢复权限。
#![allow(non_snake_case)]

mod resources;
use crate::policy::{
    BotIdentity, BotPolicy, PromptInput, PromptOutput, ScienceMode, Sender, WorkbenchMode,
};
use coda_plugin_host::{Cancellation, Result as PolicyResult};
pub use resources::{PromptResources, ResourceReload};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Local,
    AccountRelay,
    Paired,
}

/// 指实际运行进程的平台。例行和连接器没有页面，仍受手机本机纯对话限制。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Desktop,
    Phone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Workbench {
    Missing,
    Background,
    Enabled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScienceState {
    Missing,
    Installed,
    Enabled,
}

#[derive(Clone, Copy, Default)]
pub struct PageBridges {
    pub question: bool,
    pub canvas: bool,
    pub workbench: bool,
    /// 回合来自 Harness 页面（Work 入口）：本机主人的顶层回合开放本机终端与后台服务。
    pub harness: bool,
    /// 手机发起的单聊，手机可代为查询位置、附近地点与天气。
    pub device: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BotSeat {
    Default,
    Solo,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MemberTurn {
    Private,
}

#[derive(Clone)]
pub enum BotChannel {
    Page {
        device: Device,
        localClient: bool,
        bridges: PageBridges,
    },
    /// sender 已由连接器对照绑定账号判定，会话取自已验证的入站事件。
    Connector {
        sender: Sender,
        chat: crate::request::ConnectorTurn,
    },
    /// 旧记录缺少 restricted 时，沿用调度器按 localClient 推导的保守边界。
    Routine {
        localClient: bool,
        restricted: Option<bool>,
        /// 例行任务 ID；旧调用方没有时为 None，权限连接器不匹配任务卡授权。
        routineId: Option<String>,
    },
    /// Bot 之间转达。来源权限来自父回合，不能由被委派者指定。
    Relay {
        localClient: bool,
        restricted: bool,
        member: MemberTurn,
        sender: Sender,
        externalConnector: bool,
    },
    /// 无主持实时共享群聊成员回合（`botGroupChatDesign` §4.6）：天然隔离 `harnessRemote`/`mailbox`/`updateGoal`/`workbench`。
    GroupRoom {
        device: Device,
        localClient: bool,
        hasQuestion: bool,
    },
}

#[derive(Clone)]
pub enum Entry {
    Bot {
        channel: BotChannel,
        seat: BotSeat,
    },
    Work {
        device: Device,
        localClient: bool,
        child: bool,
        bridges: PageBridges,
    },
    SingleAgent {
        workspace: bool,
    },
    Mcp,
}

#[derive(Clone)]
pub struct Profile {
    platform: Platform,
    entry: Entry,
    workbench: Workbench,
    science: ScienceState,
    memoryEnabled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SkillAccess {
    None,
    Workspace,
    /// Coda 还须和该身份绑定的 skills 取交集，未绑定才可使用全部。
    Owner,
}

#[derive(PartialEq, Eq)]
pub enum QqMemory<'a> {
    None,
    CurrentGroup(&'a str),
    /// QQ 私聊：带本私聊的记忆；主人私聊另可按问话带上别的会话（跨会话查询）。
    CurrentChat(&'a str),
    MatchQuery,
}

fn appOwner() -> Sender {
    Sender {
        id: "owner".into(),
        name: "主人".into(),
        owner: true,
    }
}

impl Profile {
    pub fn new(
        platform: Platform,
        entry: Entry,
        workbench: Workbench,
        memoryEnabled: bool,
    ) -> Self {
        Self {
            platform,
            entry,
            workbench,
            science: ScienceState::Missing,
            memoryEnabled,
        }
    }

    pub fn withScience(mut self, science: ScienceState) -> Self {
        self.science = science;
        self
    }

    /// MCP 画布由已验连接提供，不向该入口开放通用页面提问。
    pub(crate) fn bindMcpCanvas(&mut self) {
        if self.workbench == Workbench::Missing {
            return;
        }
        let memory = self.ownerMemory();
        if let Entry::Work { bridges, .. } = &mut self.entry {
            bridges.canvas = true;
            bridges.question = false;
            self.platform = Platform::Desktop;
            self.memoryEnabled = memory;
        }
    }

    /// MCP 与 A2A 团队复用工作区已解析的产品、记忆开关，只改变团队实际拥有的页面通道。
    pub(crate) fn forTeam(self, localClient: bool, canvas: bool) -> Self {
        Self {
            platform: Platform::Desktop,
            entry: Entry::Work {
                device: Device::Local,
                localClient,
                child: false,
                bridges: PageBridges {
                    canvas,
                    ..Default::default()
                },
            },
            ..self
        }
    }

    /// Work 子文件沿用父页面、设备、工作区与记忆授权，只增加向父回合上报的身份。
    pub(crate) fn workChild(&self) -> Self {
        let mut child = self.clone();
        if let Entry::Work { child: flag, .. } = &mut child.entry {
            *flag = true;
        }
        child
    }

    pub fn entry(&self) -> &Entry {
        &self.entry
    }
    pub fn workbench(&self) -> Workbench {
        self.workbench
    }
    pub fn science(&self) -> ScienceState {
        self.science
    }

    pub fn channel(&self) -> Option<&BotChannel> {
        match &self.entry {
            Entry::Bot { channel, .. } => Some(channel),
            _ => None,
        }
    }

    fn device(&self) -> Option<Device> {
        match &self.entry {
            Entry::Bot {
                channel: BotChannel::Page { device, .. } | BotChannel::GroupRoom { device, .. },
                ..
            }
            | Entry::Work { device, .. } => Some(*device),
            _ => None,
        }
    }

    pub fn restricted(&self) -> bool {
        match self.channel() {
            Some(BotChannel::Routine {
                restricted,
                localClient,
                ..
            }) => restricted.unwrap_or(!localClient),
            Some(BotChannel::Relay { restricted, .. }) => *restricted,
            _ => self.device() == Some(Device::Paired),
        }
    }

    /// 仅当前电脑本机前端发起的主人交互回合（非账号接力、非手机配对、非例行或外部连接器）或本地 MCP。
    pub fn isLocalHost(&self) -> bool {
        matches!(self.entry, Entry::Mcp)
            || (self.device() == Some(Device::Local)
                && self.localClient()
                && !self.restricted()
                && self.sender().owner)
    }

    pub fn localClient(&self) -> bool {
        if self.restricted() {
            return false;
        }
        match &self.entry {
            Entry::Bot {
                channel:
                    BotChannel::Page { localClient, .. }
                    | BotChannel::Routine { localClient, .. }
                    | BotChannel::Relay { localClient, .. }
                    | BotChannel::GroupRoom { localClient, .. },
                ..
            }
            | Entry::Work { localClient, .. } => *localClient,
            Entry::Mcp => true,
            _ => false,
        }
    }

    pub fn sender(&self) -> Sender {
        match self.channel() {
            Some(BotChannel::Connector { sender, .. } | BotChannel::Relay { sender, .. }) => {
                sender.clone()
            }
            _ => appOwner(),
        }
    }

    pub fn ownerWordsOnly(&self) -> bool {
        matches!(self.channel(), Some(BotChannel::Connector { sender, chat }) if sender.owner && chat.groupId().is_some())
    }

    pub fn chatOnly(&self) -> bool {
        self.platform == Platform::Phone
            || self.channel().is_some() && (self.restricted() || !self.sender().owner)
    }

    /// 原生 iOS 本机主人在页面上的单聊：不经电脑，开放手机自己能执行的内置工具。
    /// 群聊、后台回合与 Android 仍只聊天，插件包、MCP、终端与跨会话操作一律不开放。
    pub fn phoneTools(&self) -> bool {
        cfg!(target_os = "ios")
            && self.platform == Platform::Phone
            && matches!(
                self.channel(),
                Some(BotChannel::Page {
                    device: Device::Local,
                    localClient: true,
                    ..
                })
            )
            && self.ownerContext()
    }

    /// 本回合可以执行工具，需要提问、授权与工作目录。
    pub fn runsTools(&self) -> bool {
        !self.chatOnly() || self.phoneTools()
    }

    /// 先用此边界选择可以读取的资源，再给策略构造输入。手机主人回合仍读取主人的说明。
    pub fn ownerContext(&self) -> bool {
        matches!(self.entry, Entry::Bot { .. } | Entry::Work { .. })
            && !self.restricted()
            && self.sender().owner
    }

    pub(crate) fn phoneMemory(&self) -> bool {
        cfg!(target_os = "ios") && self.platform == Platform::Phone && self.ownerMemory()
            && matches!(self.channel(), Some(BotChannel::Page { device: Device::Local, .. } | BotChannel::GroupRoom { .. }))
    }

    pub fn ownerMemory(&self) -> bool {
        self.ownerContext() && self.memoryEnabled && !self.ownerWordsOnly()
    }

    pub fn skillAccess(&self) -> SkillAccess {
        if self.chatOnly() || matches!(self.entry, Entry::SingleAgent { .. } | Entry::Mcp) {
            SkillAccess::None
        } else if self.restricted() {
            SkillAccess::Workspace
        } else {
            SkillAccess::Owner
        }
    }

    pub fn qqMemory(&self) -> QqMemory<'_> {
        if !self.memoryEnabled || self.restricted() {
            return QqMemory::None;
        }
        match self.channel() {
            Some(BotChannel::Connector { chat, sender })
                if chat.groupId().is_some()
                    && (!sender.owner || self.platform == Platform::Desktop) =>
            {
                QqMemory::CurrentGroup(&chat.targetId)
            }
            Some(BotChannel::Connector { chat, .. }) if chat.chatType == "c2c" => {
                QqMemory::CurrentChat(&chat.targetId)
            }
            Some(_) if self.platform == Platform::Desktop && self.sender().owner => {
                QqMemory::MatchQuery
            }
            _ => QqMemory::None,
        }
    }

    pub fn hasQuestion(&self) -> bool {
        if !self.runsTools() {
            return false;
        }
        match &self.entry {
            Entry::Bot {
                channel: BotChannel::Page { bridges, .. },
                ..
            }
            | Entry::Work { bridges, .. } => bridges.question,
            Entry::Bot {
                channel: BotChannel::GroupRoom { hasQuestion, .. },
                ..
            } => *hasQuestion,
            Entry::SingleAgent { .. } => true,
            _ => false,
        }
    }

    pub fn hasCanvas(&self) -> bool {
        match &self.entry {
            Entry::Work { bridges, .. } => bridges.canvas && !self.chatOnly(),
            Entry::Mcp => self.workbench != Workbench::Missing,
            _ => false,
        }
    }

    /// Harness 页面里本机主人的顶层回合：开放本机终端（bash，含后台服务）。
    /// 配对设备、账号接力、子任务与只聊天的回合都不开放。
    pub fn hasHarnessShell(&self) -> bool {
        matches!(&self.entry, Entry::Work { child: false, bridges, .. } if bridges.harness)
            && self.isLocalHost()
            && !self.chatOnly()
    }

    pub fn hasWorkbenchBridge(&self) -> bool {
        matches!(self.channel(), Some(BotChannel::Page { bridges, .. }) if bridges.workbench)
            && self.workbench != Workbench::Missing
            && !self.chatOnly()
    }

    /// 主人在手机上发起并等待的单聊。手机本机的纯对话回合也开放这几个只读查询。
    pub fn hasDevice(&self) -> bool {
        matches!(self.channel(), Some(BotChannel::Page { bridges, .. }) if bridges.device)
            && self.ownerContext()
    }

    pub fn hasSciencePageBridge(&self) -> bool {
        matches!(self.channel(), Some(BotChannel::Page { .. }))
            && self.science == ScienceState::Enabled
            && !self.chatOnly()
    }

    pub fn mainMailbox(&self) -> bool {
        self.platform == Platform::Desktop
            && matches!(&self.entry, Entry::Bot {
                channel: BotChannel::Page { device: Device::Local, localClient: true, bridges },
                seat: BotSeat::Default
            } if bridges.question)
    }

    /// 权限连接器的会话内授予（docs/imConnectorDesign.md §6.4）：App 页面上主人的单聊回合，
    /// 有提问通道、不受限；QQ、例行任务、转达、群聊主持、Work 与对外 MCP 都没有。
    pub fn grantControl(&self) -> bool {
        matches!(&self.entry, Entry::Bot {
            channel: BotChannel::Page { bridges, .. },
            seat: BotSeat::Default | BotSeat::Solo,
        } if bridges.question)
            && self.ownerContext()
            && !self.restricted()
            && !self.chatOnly()
    }

    /// App 里主人的对话（Coda 页面，工作台与 Harness 里的 Coda，含其子任务）可以用 bash 或写文件改 `settings.json`。
    /// QQ 等外部连接器、例行任务、转达、配对设备与受限回合、只聊天回合和对外 MCP 都不行（docs/imConnectorDesign.md §13）。
    pub fn editsSettings(&self) -> bool {
        matches!(
            &self.entry,
            Entry::Bot {
                channel: BotChannel::Page { .. },
                ..
            } | Entry::Work { .. }
        ) && self.ownerContext()
            && !self.chatOnly()
    }

    pub fn hasWorkspace(&self) -> bool {
        self.runsTools() && !matches!(self.entry, Entry::SingleAgent { workspace: false })
    }

    pub fn longTurnStatus(&self) -> bool {
        self.channel().is_some()
            && (self.chatOnly() || !matches!(self.channel(), Some(BotChannel::Routine { .. })))
    }

    pub fn persistLocalStatus(&self) -> bool {
        self.chatOnly() || !matches!(self.channel(), Some(BotChannel::GroupRoom { .. }))
    }

    /// F 将范围映射到真实账号、Coda 和群存储键。外部连接器（包括其后续转达）不能写主记忆库。
    pub fn botMemoryAccess(
        &self,
        policy: &BotPolicy,
        cancel: Cancellation,
    ) -> PolicyResult<Option<crate::policy::MemoryAccess>> {
        use crate::policy::{MemoryAccessInput, PolicyInput, PolicyOutput, RelayKind};
        let Some(channel) = self.channel() else {
            return Ok(None);
        };
        if (self.chatOnly() && !self.phoneMemory()) || !self.memoryEnabled {
            return Ok(None);
        }
        let relay = match channel {
            BotChannel::Page { .. } => None,
            BotChannel::Routine { .. } => Some(RelayKind::Timer),
            BotChannel::GroupRoom { .. } => Some(RelayKind::Group),
            _ => Some(RelayKind::Bot),
        };
        let input = MemoryAccessInput {
            room: matches!(relay, Some(RelayKind::Group)),
            relay,
        };
        let PolicyOutput::MemoryAccess(mut access) =
            policy.callBot(PolicyInput::MemoryAccess(input), cancel)?
        else {
            return Err(coda_plugin_host::PluginError::internal(
                "记忆策略返回类型错误",
            ));
        };
        if matches!(
            channel,
            BotChannel::Connector { .. }
                | BotChannel::Relay {
                    externalConnector: true,
                    ..
                }
        ) {
            access.write.clear();
        }
        Ok(Some(access))
    }

    /// 连接器访客只带自己群的公开记忆。调用方按 qqMemory 查找对应群，不可传入其他群的正文。
    pub fn botPrompt(
        &self,
        policy: &BotPolicy,
        mut input: PromptInput,
        cancel: Cancellation,
    ) -> PolicyResult<PromptOutput> {
        if self.channel().is_none() {
            return Err(coda_plugin_host::PluginError::invalid(
                "此入口没有 Coda 人设",
            ));
        }
        input.sender = self.sender();
        input.chatOnly =
            self.platform == Platform::Phone && !self.restricted() && input.sender.owner;
        input.phoneTools &= input.chatOnly && self.phoneTools();
        if input.chatOnly {
            input.sender = appOwner();
        }
        let isGroupRoom = matches!(self.channel(), Some(BotChannel::GroupRoom { .. }));
        input.workbench = Some(if isGroupRoom {
            WorkbenchMode::Off
        } else {
            match self.workbench {
                Workbench::Enabled => WorkbenchMode::Work,
                Workbench::Background => WorkbenchMode::Background,
                Workbench::Missing => WorkbenchMode::Off,
            }
        });
        input.science = Some(match self.science {
            ScienceState::Enabled if isGroupRoom => ScienceMode::Background,
            ScienceState::Enabled => ScienceMode::Science,
            ScienceState::Installed => ScienceMode::Background,
            ScienceState::Missing => ScienceMode::Off,
        });
        if self.chatOnly() {
            input.identity = input.identity.map(|id| BotIdentity {
                name: id.name,
                isDefault: id.isDefault,
                preset: id.preset,
                persona: id.persona,
                room: id.room.filter(|_| isGroupRoom),
                groupRoomMode: id.groupRoomMode.filter(|_| isGroupRoom),
                groupAddressed: id.groupAddressed.filter(|_| isGroupRoom),
                groupPeers: id.groupPeers.filter(|_| isGroupRoom),
                groupPreemptedNotice: id.groupPreemptedNotice.filter(|_| isGroupRoom),
                ..Default::default()
            });
            input.workbench = None;
            input.science = None;
        }
        if (self.chatOnly() && !self.phoneMemory()) || !self.ownerMemory() {
            input.pinned = None;
        }
        if self.qqMemory() == QqMemory::None {
            input.qqGroupMemorySection = None;
        }
        if self.restricted() {
            input.sender.owner = false;
        }
        if self.restricted() || !input.sender.owner {
            input.userName = None;
        }
        let mut output = policy.prompt(&input, cancel)?;
        if self.restricted() {
            output.systemPrompt.push_str("\n\n# Restricted device\nThis turn comes from a locally paired restricted device. It belongs to the owner, but the device can only chat: there are no files, terminal, workbench, plugins, external MCP, memory or QQ capabilities, and it cannot change settings or authorization on the computer. If those are needed, ask the owner to do it on the computer itself; never claim you have done them.");
        }
        if self.restricted() || input.chatOnly {
            // 手机没有插件或工程。只保留当前房间身份和允许的记忆，不注入桌面绑定说明。
            output.runtimeContext.retain(|section| {
                !self.restricted() && ((self.phoneMemory() && section.starts_with("<pinned_memory "))
                    || (isGroupRoom && (section.starts_with("<group_members>") || section.starts_with("<group_preempted_notice>"))))
            });
        }
        Ok(output)
    }
}

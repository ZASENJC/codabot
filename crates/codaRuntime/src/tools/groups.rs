use super::*;
#[cfg(any(feature = "work", feature = "science"))]
use serde::Deserialize;
use serde_json::{Value, json};

fn loadTool(groups: &[ToolGroup]) -> Result<Registration> {
    let names: Vec<_> = groups.iter().map(|g| g.name.as_str()).collect();
    let list: Vec<_> = groups
        .iter()
        .map(|g| format!("- {}: {} ({})", g.name, g.description, g.tools.join(", ")))
        .collect();
    let descriptor = serde_json::from_value(json!({
        "name": "loadTools",
        "description": format!("Some tools are collapsed by default and not in this turn's tool list. Expand a group when needed; it stays available for the rest of the session. Expandable groups:\n{}", list.join("\n")),
        "parameters": {
            "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
            "properties": { "groups": { "type": "array", "minItems": 1, "items": { "type": "string", "enum": names }, "description": "Groups to expand" } },
            "required": ["groups"], "additionalProperties": false
        }
    })).map_err(|_| invalid("展开工具的描述无效"))?;
    Ok(Registration { source: Source::LoadTools, descriptor, guidelines: vec!["When the work needs a collapsed tool, expand its group with loadTools first and call the tool in the next step. Do not re-expand loaded groups or expand groups just to try them. Only pass group names listed in loadTools; if a needed group is not listed, it is not enabled or bound for this session.".into()] }.withRules(None))
}

fn intersectGroups(groups: &[ToolGroup], tools: &[Registration]) -> Vec<ToolGroup> {
    let names: HashSet<_> = tools.iter().map(Registration::name).collect();
    groups
        .iter()
        .filter_map(|g| {
            let tools: Vec<_> = g
                .tools
                .iter()
                .filter(|n| names.contains(n.as_str()))
                .cloned()
                .collect();
            (!tools.is_empty()).then(|| ToolGroup { tools, ..g.clone() })
        })
        .collect()
}

/// B 提供当前 leaf 的祖先链（从根到叶）。遇到最近的坏旧记录时使用空组，绝不回读其他分支。
/// 支持 HostHistory 的 custom 条目；C3 的宿主行由 B 投影后传入。
pub fn loadedToolGroups<'a>(branch: impl DoubleEndedIterator<Item = &'a Value>) -> Vec<String> {
    branch
        .rev()
        .find(|row| row["type"] == "custom" && row["customType"] == "codaToolGroups")
        .and_then(|row| row["data"]["groups"].as_array())
        .map(|names| {
            names
                .iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunTarget {
    pub sessionId: String,
    pub runId: String,
}

/// 从本次授权的注册项生成声明，供下一次模型请求和逐次授权共用。
#[derive(Clone, Debug)]
pub struct ToolSnapshot {
    pub revision: u64,
    pub tools: Vec<Registration>,
    pub groups: Vec<ToolGroup>,
    pub loaded: Vec<String>,
}

impl ToolSnapshot {
    pub fn descriptors(&self) -> impl Iterator<Item = &ToolDescriptor> {
        self.tools.iter().map(|item| &item.descriptor)
    }
}

pub enum ToolChange<'a> {
    Expand(&'a [String]),
    /// 已激活插件对应的工具名来自受信注册，匹配到原折叠组时自动展开。
    Rebind {
        bindings: Bindings,
        expandTools: &'a [String],
    },
    SelectBranch(&'a [String]),
}

/// 仅绑定一个运行。G 在线程/异步回合的临界区内持有此值，关闭后丢弃。
/// 更新回调须在同一临界区内完成内核 setTools 和必要的分支落盘，失败后停止此运行。
pub struct RunTools {
    target: RunTarget,
    profile: Profile,
    bindings: Bindings,
    botRules: BotToolPolicy,
    initialGroups: Vec<ToolGroup>,
    current: Option<ToolSnapshot>,
}

fn allowed(
    profile: &Profile,
    catalog: &ToolCatalog,
    bindings: &Bindings,
    rules: &BotToolPolicy,
    policy: &BotPolicy,
    cancel: Cancellation,
) -> Result<Vec<Registration>> {
    let tools = senderSubset(
        profile,
        catalog.base(profile, rules, false)?,
        policy,
        cancel,
    )?;
    if profile.channel().is_none() {
        return Ok(tools);
    }
    Ok(tools
        .into_iter()
        .filter(|t| rules.allowed(t, bindings))
        .collect())
}

/// 内部 MCP 通过搜索动态取工具声明，沿用 Bot 身份、实际登记、插件绑定与发送者交集。
/// 不桥接其他 MCP、记忆写入、跨 Bot 历史、权限连接器或 CLI 本身已有的终端。
pub(crate) fn kernelModuleTools(
    profile: &Profile,
    catalog: &ToolCatalog,
    bindings: &Bindings,
    policy: &BotPolicy,
) -> Result<Vec<Registration>> {
    let rules = policy.botToolPolicy(Cancellation::new())?;
    let mut tools = allowed(
        profile,
        catalog,
        bindings,
        &rules,
        policy,
        Cancellation::new(),
    )?;
    tools.retain(|tool| match &tool.source {
        Source::Plugin(id) => !matches!(
            id.as_str(),
            "permissionConnector" | "pluginBuilder" | "qqOfficial" | "qqOnebot" | "mailbox"
        ),
        Source::Host => {
            matches!(
                tool.name(),
                "news"
                    | "harnessProject"
                    | "runtimeInfo"
                    | "workspaceFiles"
                    | "listAppOperations"
                    | "appOperation"
                    | "listProjects"
                    | "openInHarness"
                    | "workbench"
                    | "switchPanel"
                    | "getDocument"
                    | "openDocument"
                    | "writeDocument"
            ) || isScienceModuleTool(tool.name())
        }
        _ => false,
    });
    Ok(tools)
}

fn snapshot(
    revision: u64,
    mut tools: Vec<Registration>,
    groups: Vec<ToolGroup>,
    loaded: &[String],
) -> Result<ToolSnapshot> {
    let mut unique = HashSet::new();
    let loaded: Vec<_> = loaded
        .iter()
        .filter(|name| {
            groups.iter().any(|g| g.name == name.as_str()) && unique.insert(name.as_str())
        })
        .cloned()
        .collect();
    let hidden: HashSet<_> = groups
        .iter()
        .filter(|group| !loaded.contains(&group.name))
        .flat_map(|g| g.tools.iter().map(String::as_str))
        .collect();
    tools.retain(|tool| !hidden.contains(tool.name()));
    if !groups.is_empty() {
        tools.push(loadTool(&groups)?);
        // 分支只保存组序。每次从当前目录重建常驻项、loadTools 和各组，组内保持注册顺序。
        // 跨组工具须等所有所属组都展开，归到最后展开的组，避免后续展开重排旧声明。
        let mut order = BTreeMap::new();
        for (index, name) in loaded.iter().enumerate() {
            if let Some(group) = groups.iter().find(|g| &g.name == name) {
                for tool in &group.tools {
                    order.insert(tool.as_str(), index + 1);
                }
            }
        }
        tools.sort_by_key(|tool| {
            if tool.source == Source::LoadTools {
                Some(0)
            } else {
                order.get(tool.name()).copied()
            }
        });
    }
    if tools.len() > 256 {
        return Err(invalid("工具数量超过内核上限"));
    }
    Ok(ToolSnapshot {
        revision,
        tools,
        groups,
        loaded,
    })
}

impl RunTools {
    pub fn open(
        target: RunTarget,
        profile: Profile,
        catalog: &ToolCatalog,
        bindings: Bindings,
        branchGroups: &[String],
        policy: &BotPolicy,
        cancel: Cancellation,
    ) -> Result<Self> {
        if target.sessionId.is_empty() || target.runId.is_empty() {
            return Err(invalid("缺少运行标识"));
        }
        if !matches!(profile.entry(), Entry::Bot { .. } | Entry::Work { .. }) {
            return Err(invalid("仅持久会话可动态更新工具"));
        }
        if cancel.isCancelled() {
            return Err(PluginError::cancelled());
        }
        #[cfg_attr(not(any(feature = "science", feature = "work")), allow(unused_mut))]
        let mut botRules = if profile.runsTools() {
            policy.botToolPolicy(cancel.clone())?
        } else {
            BotToolPolicy::default()
        };
        #[cfg(feature = "science")]
        if !profile.chatOnly() && profile.science() != ScienceState::Missing {
            #[derive(Deserialize)]
            struct ScienceGroupRaw {
                name: String,
                label: String,
                description: String,
                tools: Vec<String>,
            }
            if !botRules.botToolGroups.iter().any(|g| g.name == "science")
                && let Ok(parsed) = serde_json::from_value::<ScienceGroupRaw>(
                    coda_science::tools::scienceBotToolGroupEntry(),
                )
            {
                botRules.botToolGroups.push(ToolGroup {
                    name: parsed.name,
                    label: parsed.label,
                    description: parsed.description,
                    tools: parsed.tools,
                });
            }
        }
        #[cfg(feature = "work")]
        if !profile.chatOnly() && profile.workbench() != Workbench::Missing {
            #[derive(Deserialize)]
            struct WorkspaceGroupRaw {
                name: String,
                label: String,
                description: String,
                tools: Vec<String>,
            }
            if !botRules.botToolGroups.iter().any(|g| g.name == "workspace")
                && let Ok(parsed) = serde_json::from_value::<WorkspaceGroupRaw>(
                    coda_work::workspaceBotToolGroupEntry(),
                )
            {
                botRules.botToolGroups.push(ToolGroup {
                    name: parsed.name,
                    label: parsed.label,
                    description: parsed.description,
                    tools: parsed.tools,
                });
            }
        }
        let tools = allowed(&profile, catalog, &bindings, &botRules, policy, cancel)?;
        // 原 profile 在开轮时固定能折叠的名字，后来才绑定的插件不会凭空新增折叠组。
        let initialGroups = if profile.channel().is_some() {
            intersectGroups(&botRules.botToolGroups, &tools)
        } else {
            vec![]
        };
        let current = Some(snapshot(1, tools, initialGroups.clone(), branchGroups)?);
        Ok(Self {
            target,
            profile,
            bindings,
            botRules,
            initialGroups,
            current,
        })
    }

    pub fn current(&self) -> Result<&ToolSnapshot> {
        self.current.as_ref().ok_or_else(|| {
            PluginError::new(409, "TOOL_STATE_UNKNOWN", "工具更新失败，该运行已失效")
        })
    }

    /// 校验 target 后才允许发布；publish 的第三项要求将新 loaded 写入本分支 codaToolGroups。
    /// 策略、注册或发布失败都使后续读取失败，避免旧声明继续执行已撤回的工具。
    pub fn setTools(
        &mut self,
        target: &RunTarget,
        catalog: &ToolCatalog,
        change: ToolChange<'_>,
        policy: &BotPolicy,
        cancel: Cancellation,
        publish: impl FnOnce(&RunTarget, &ToolSnapshot, bool) -> Result<()>,
    ) -> Result<()> {
        if *target != self.target {
            return Err(PluginError::new(409, "STALE_RUN", "工具更新不属于当前运行"));
        }
        if cancel.isCancelled() {
            self.current = None;
            return Err(PluginError::cancelled());
        }
        let previous = self.current()?;
        let mut loaded = previous.loaded.clone();
        let mut selectedBranch = false;
        let mut nextBindings = None;
        match change {
            ToolChange::Expand(names) => {
                if names.is_empty()
                    || names
                        .iter()
                        .any(|n| !previous.groups.iter().any(|g| &g.name == n))
                {
                    return Err(invalid("工具组不存在"));
                }
                if names.iter().all(|name| loaded.contains(name)) {
                    return Ok(());
                }
                loaded.extend_from_slice(names);
            }
            ToolChange::Rebind {
                bindings,
                expandTools,
            } => {
                loaded.extend(
                    self.initialGroups
                        .iter()
                        .filter(|g| g.tools.iter().any(|name| expandTools.contains(name)))
                        .map(|g| g.name.clone()),
                );
                nextBindings = Some(bindings);
            }
            ToolChange::SelectBranch(names) => {
                loaded = names.to_vec();
                selectedBranch = true;
            }
        }
        let revision = previous
            .revision
            .checked_add(1)
            .ok_or_else(|| invalid("工具修订溢出"))?;
        let previousLoaded = previous.loaded.clone();
        self.current = None;
        let tools = allowed(
            &self.profile,
            catalog,
            nextBindings.as_ref().unwrap_or(&self.bindings),
            &self.botRules,
            policy,
            cancel,
        )?;
        let groups = intersectGroups(&self.initialGroups, &tools);
        let next = snapshot(revision, tools, groups, &loaded)?;
        publish(
            target,
            &next,
            !selectedBranch && next.loaded != previousLoaded,
        )?;
        self.current = Some(next);
        if let Some(bindings) = nextBindings {
            self.bindings = bindings;
        }
        Ok(())
    }
}

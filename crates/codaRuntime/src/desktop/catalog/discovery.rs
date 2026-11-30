use super::*;
pub(super) struct Discovery {
    pub roots: Roots,
    pub bridge: Arc<ToolBridge>,
    pub profile: Profile,
    pub target: RunTarget,
    pub pages: Arc<PageInteractions>,
    pub binding: Value,
    pub plugins: Option<Arc<PluginRuntime>>,
}
pub(super) struct Discovered {
    pub catalog: ToolCatalog,
    pub candidates: Option<Candidates>,
    pub plugins: BTreeMap<String, String>,
    /// 原生宿主已加载并启用的 v2 插件；其工具已并入 `catalog.tools`。
    pub native: Vec<ReadyPlugin>,
    /// `workspace` 已由原生 v2 插件宿主接管（含加载失败态），不再重复注册 N1-F 静态文件工具。
    pub nativeWorkspace: bool,
    /// `mediaGeneration` 由 N3-D 原生媒体注册表接管（仅 N4-E1 开启且未由 v2 插件接管时）。
    pub nativeMedia: bool,
}
impl Discovered {
    /// 实例标识与代号，供逐次授权时核对该代实例仍然有效。
    pub fn gates(&self) -> BTreeMap<String, (String, u64)> {
        self.native
            .iter()
            .map(|p| (p.id.clone(), (p.instanceId.clone(), p.generation)))
            .collect()
    }
}
/// 原生插件的工具按插件名并入 Bun 登记的顺序（插件在前、宿主工具在后）。
fn mergeNative(result: &mut Discovered) {
    let mut pending: std::collections::VecDeque<_> = result
        .native
        .iter()
        .map(|p| {
            let tools: Vec<_> = p
                .tools
                .iter()
                .map(|descriptor| Registration {
                    source: Source::Plugin(p.id.clone()),
                    descriptor: descriptor.clone(),
                    guidelines: vec![],
                })
                .collect();
            (p.id.clone(), tools)
        })
        .collect();
    let mut merged = Vec::new();
    for tool in std::mem::take(&mut result.catalog.tools) {
        let key = match &tool.source {
            Source::Plugin(id) => Some(id.as_str()),
            _ => None,
        };
        while pending
            .front()
            .is_some_and(|(id, _)| key.is_none_or(|k| id.as_str() < k))
        {
            merged.extend(pending.pop_front().into_iter().flat_map(|(_, t)| t));
        }
        merged.push(tool);
    }
    merged.extend(pending.into_iter().flat_map(|(_, t)| t));
    result.catalog.tools = merged;
}
impl Discovery {
    pub async fn get(&self, cancel: &CancellationToken) -> Result<Discovered> {
        let mut catalog = ToolCatalog::default();
        let mut plugins = BTreeMap::new();
        let conf = self.roots.conf()?;
        let mode = self.roots.mode(&conf)?;
        if mode != WorkspaceMode::Unavailable {
            catalog.plugins.insert(
                "workspace".into(),
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: mode == WorkspaceMode::ReadOnly,
                    builtin: true,
                },
            );
        }
        let mut result = Discovered {
            catalog,
            candidates: None,
            plugins: BTreeMap::new(),
            native: Vec::new(),
            nativeWorkspace: false,
            nativeMedia: false,
        };
        if self.profile.chatOnly() {
            return Ok(result);
        }
        let mut owned = std::collections::BTreeSet::new();
        if let Some(runtime) = &self.plugins {
            for item in runtime.snapshot(&conf, None).await {
                if item.id == "workspace" {
                    result.nativeWorkspace = true;
                }
                owned.insert(item.id.clone());
                let state = match item.state {
                    NativeState::Failed(message) => PluginState::Failed(message),
                    NativeState::Ready(plugin) => {
                        let state = PluginState::Ready {
                            prompt: plugin.prompt.clone(),
                            readOnly: plugin.readOnly,
                            builtin: plugin.builtin,
                        };
                        result.native.push(*plugin);
                        state
                    }
                };
                result.catalog.plugins.insert(item.id, state);
            }
        }
        if self.binding["nativeRegistry"] == true
            && !owned.contains("mediaGeneration")
            && crate::media::defaultNativeMedia().is_some()
            && crate::registry::media::isMediaPluginEnabled(
                &self.roots.data,
                self.roots.bundle.as_deref(),
                &conf,
            )
        {
            owned.insert("mediaGeneration".into());
            result.nativeMedia = true;
            result.catalog.plugins.insert(
                "mediaGeneration".into(),
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: false,
                    builtin: true,
                },
            );
        }
        // 尚未收到过目录的一代视为未连接，不等握手。
        let Some(generation) = self.bridge.current().filter(|g| g.catalog().is_some()) else {
            mergeNative(&mut result);
            return Ok(result);
        };
        // 缓存目录可能早于界面的停用、卸载、覆盖或配置改动；核对与绑定都用这次重读的结果。
        let listing = generation
            .refreshCatalog(cancel)
            .await?
            .context("工具桥目录缺失")?;
        let nativePluginsActive = self.plugins.is_some();
        for raw in listing.plugins.iter() {
            let name = raw["name"].as_str().context("工具桥目录缺少名称")?;
            if owned.contains(name) {
                continue;
            }
            if nativePluginsActive {
                // N2-E 桌面切缺省并停用 v1：所有桌面工具插件由原生宿主承载，
                // 工具桥回报的其余项（仅可能是旧 v1 残留或已停用项）绝不作为 Ready 经桥装配。
                let err = raw["loadError"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let state = match err {
                    Some(msg) => PluginState::Failed(msg),
                    None => PluginState::Disabled,
                };
                result.catalog.plugins.insert(name.into(), state);
                continue;
            }
            let enabled = raw["enabled"].as_bool().context("工具桥启用状态无效")?;
            let state = if !enabled {
                PluginState::Disabled
            } else if let Some(err) = raw["loadError"].as_str().filter(|s| !s.is_empty()) {
                PluginState::Failed(err.into())
            } else {
                let Some((revision, builtin)) = self.roots.plugin(name)? else {
                    bail!("插件在读取期间已停用：{name}")
                };
                ensure!(
                    raw["revision"].as_str() == Some(&revision),
                    "插件在读取期间已变更：{name}"
                );
                plugins.insert(name.to_owned(), revision);
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: name == "workspace" && mode != WorkspaceMode::ReadWrite,
                    builtin,
                }
            };
            result.catalog.plugins.insert(name.into(), state);
        }
        // Bun 按 binding 自行装配工具，桌面端告知所有工具插件均由原生宿主接管，避免 Bun 再 loadTool/createTools。
        let mut binding = self.binding.clone();
        if nativePluginsActive {
            binding["nativePluginsAll"] = json!(true);
        }
        if !owned.is_empty() {
            binding["nativePlugins"] = json!(owned);
        }
        let candidates = generation
            .discover(
                self.target.clone(),
                &self.profile,
                self.pages.clone(),
                &listing,
                binding,
                cancel,
            )
            .await?;
        for item in candidates.tools() {
            if self.binding["nativeRegistry"] == true
                && (crate::registry::tools::isNativeOwnedHostTool(item.descriptor.name.as_str())
                    || crate::tools::collabBridgeTool(item.descriptor.name.as_str()))
            {
                continue;
            }
            if crate::tools::collabBridgeTool(item.descriptor.name.as_str()) {
                ensure!(
                    item.origin == "host" && self.binding["collab"].is_object(),
                    "协作工具未绑定到本轮主人上下文"
                );
            }
            let source = if let Some(id) = item.origin.strip_prefix("plugin:") {
                if owned.contains(id) {
                    continue;
                }
                ensure!(
                    !nativePluginsActive,
                    "桌面插件已由原生宿主接管，拒绝经工具桥提供插件工具"
                );
                ensure!(
                    matches!(
                        result.catalog.plugins.get(id),
                        Some(PluginState::Ready { .. })
                    ),
                    "候选工具来自未启用插件"
                );
                Source::Plugin(id.into())
            } else if let Some(id) = item.origin.strip_prefix("teamPlugin:") {
                ensure!(
                    self.binding["team"]["member"].is_string() && !id.is_empty(),
                    "团队私有插件不属于本轮"
                );
                Source::TeamPlugin(id.into())
            } else {
                match item.origin.as_str() {
                    "host" => Source::Host,
                    "externalMcp"
                        if self.binding["includeMcp"] == true
                            && item.descriptor.name.starts_with("mcp_") =>
                    {
                        Source::ExternalMcp {
                            enabled: true,
                            codaEnabled: self.profile.channel().is_some(),
                        }
                    }
                    _ => bail!("未知工具来源"),
                }
            };
            result.catalog.tools.push(Registration {
                source,
                descriptor: item.descriptor.clone(),
                guidelines: item.guidelines.clone(),
            });
        }
        result.candidates = Some(candidates);
        result.plugins = plugins;
        mergeNative(&mut result);
        Ok(result)
    }
}
pub(crate) struct SingleProbe {
    pub data: PathBuf,
    pub bots: PathBuf,
    pub bundleTools: Option<PathBuf>,
    pub protectedRoots: Vec<PathBuf>,
    pub bridge: Arc<ToolBridge>,
    pub profile: Profile,
    pub policy: Arc<BotPolicy>,
    pub workspace: PathBuf,
    pub target: RunTarget,
    pub plugins: Option<Arc<PluginRuntime>>,
}
pub(crate) async fn singleDescriptors(
    probe: SingleProbe,
    refs: &[SingleReference],
    cancel: &CancellationToken,
) -> Result<Vec<ToolDescriptor>> {
    let roots = Roots {
        data: probe.data,
        bots: probe.bots,
        bundle: probe.bundleTools,
        protected: probe.protectedRoots,
    };
    let review = roots.review(
        &std::env::home_dir().context("缺少用户目录")?,
        &probe.workspace,
        false,
    )?;
    let mode = roots.mode(&roots.conf()?)?;
    let binding = json!({"cwd":probe.workspace,"protectedPaths":review.protectedPluginPaths,"botStoreId":null,"botWorkspace":null,"restricted":probe.profile.restricted(),"localClient":probe.profile.localClient(),"includeMcp":false,"question":true,"canvas":null,"documents":false,"sessionId":probe.target.sessionId,"runId":probe.target.runId,"modelId":null});
    let d = Discovery {
        roots,
        bridge: probe.bridge,
        profile: probe.profile.clone(),
        target: probe.target,
        pages: Arc::new(PageInteractions {
            canvas: None,
            singleQuestion: Some(Arc::new(crate::desktop::single::ProbeQuestion)),
            question: None,
            workbench: None,
            ..Default::default()
        }),
        binding,
        plugins: probe.plugins,
    };
    let discovered = d.get(cancel).await?;
    let mut catalog = discovered.catalog;
    if !discovered.nativeWorkspace {
        for raw in mode.descriptors() {
            catalog
                .tools
                .push(registration(Source::Plugin("workspace".into()), &raw)?);
        }
    }
    Ok(crate::tools::singleAgentTools(
        &probe.profile,
        &catalog,
        refs,
        &probe.policy,
        Cancellation::new(),
    )?
    .into_iter()
    .map(|r| r.descriptor)
    .collect())
}

use super::*;
pub(super) struct Discovery {
    pub roots: Roots,
    pub bridge: Arc<ToolBridge>,
    pub profile: Profile,
    pub target: RunTarget,
    pub pages: Arc<PageInteractions>,
    pub binding: Value,
}
pub(super) struct Discovered {
    pub catalog: ToolCatalog,
    pub candidates: Option<Candidates>,
    pub plugins: BTreeMap<String, String>,
}
impl Discovery {
    pub async fn get(&self, cancel: &CancellationToken) -> Result<Discovered> {
        let mut catalog = ToolCatalog::default();
        let mut plugins = BTreeMap::new();
        let mode = self.roots.mode(&self.roots.conf()?)?;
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
        };
        if self.profile.chatOnly() {
            return Ok(result);
        }
        let Some((generation, listing)) = self
            .bridge
            .current()
            .and_then(|g| g.catalog().map(|c| (g, c)))
        else {
            return Ok(result);
        };
        for raw in listing.plugins.iter() {
            let name = raw["name"].as_str().context("工具桥目录缺少名称")?;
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
        let candidates = generation
            .discover(
                self.target.clone(),
                &self.profile,
                self.pages.clone(),
                &listing,
                self.binding.clone(),
                cancel,
            )
            .await?;
        for item in candidates.tools() {
            if matches!(
                item.descriptor.name.as_str(),
                "messageBot" | "postToGroup" | "waitGroup"
            ) {
                ensure!(
                    item.origin == "host" && self.binding["collab"].is_object(),
                    "协作工具未绑定到本轮主人上下文"
                );
            }
            let source = if let Some(id) = item.origin.strip_prefix("plugin:") {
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
        }),
        binding,
    };
    let mut catalog = d.get(cancel).await?.catalog;
    for raw in mode.descriptors() {
        catalog
            .tools
            .push(registration(Source::Plugin("workspace".into()), &raw)?);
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

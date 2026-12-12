use super::*;
pub(super) struct Discovery {
    pub roots: Roots,
    pub profile: Profile,
    pub target: RunTarget,
    pub mediaFallback: bool,
    pub plugins: Option<Arc<PluginRuntime>>,
}
#[derive(Clone)]
pub(super) struct ReadyBuiltinPlugin {
    pub plugin: &'static dyn crate::builtinTools::BuiltinToolPlugin,
    pub config: Arc<serde_json::Map<String, Value>>,
    pub tools: Vec<crate::builtinTools::BuiltinToolSpec>,
}

pub(super) struct Discovered {
    pub catalog: ToolCatalog,
    /// 原生宿主已加载并启用的 v2 插件；其工具已并入 `catalog.tools`。
    pub native: Vec<ReadyPlugin>,
    /// 原生 Rust 内置工具插件（`builtinTools::BuiltinToolRegistry`）；其工具已并入 `catalog.tools`。
    pub builtin: Vec<ReadyBuiltinPlugin>,
    /// `files`（原 `workspace`）已由原生 v2 插件或原生内置工具接管（含加载失败态），不再重复注册 N1-F 静态文件工具。
    pub nativeWorkspace: bool,
    /// `mediaGeneration` 由 N3-D 原生媒体注册表接管（桌面缺省；仅当未由 v2 插件与原生内置工具接管时）。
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
/// 将原生插件与原生内置工具按插件名有序并入目录（插件在前、宿主工具在后）。
fn mergeNative(result: &mut Discovered) {
    let mut byPlugin: BTreeMap<String, Vec<Registration>> = BTreeMap::new();
    for p in &result.native {
        let tools = p
            .tools
            .iter()
            .map(|descriptor| Registration {
                source: Source::Plugin(p.id.clone()),
                descriptor: descriptor.clone(),
                guidelines: vec![],
            })
            .collect();
        byPlugin.insert(p.id.clone(), tools);
    }
    for p in &result.builtin {
        let tools = p
            .tools
            .iter()
            .map(|spec| Registration {
                source: Source::Plugin(p.plugin.id().to_owned()),
                descriptor: spec.descriptor.clone(),
                guidelines: spec.guidelines.clone(),
            })
            .collect();
        byPlugin.insert(p.plugin.id().to_owned(), tools);
    }
    let mut pending: std::collections::VecDeque<_> = byPlugin.into_iter().collect();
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
    pub async fn get(&self, _cancel: &CancellationToken) -> Result<Discovered> {
        let mut catalog = ToolCatalog::default();
        let conf = self.roots.conf()?;
        let mode = self.roots.mode(&conf)?;
        if mode != WorkspaceMode::Unavailable {
            catalog.plugins.insert(
                "files".into(),
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: mode == WorkspaceMode::ReadOnly,
                    builtin: true,
                },
            );
        }
        let mut result = Discovered {
            catalog,
            native: Vec::new(),
            builtin: Vec::new(),
            nativeWorkspace: false,
            nativeMedia: false,
        };
        if self.profile.chatOnly() {
            return Ok(result);
        }
        let mut owned = std::collections::BTreeSet::new();
        if let Some(runtime) = &self.plugins {
            for &plugin in crate::builtinTools::BuiltinToolRegistry::all() {
                let id = plugin.id();
                if id == "notionImport" {
                    owned.insert(id.to_owned());
                    continue;
                }
                if id == "workspace" && self.profile.workbench() == Workbench::Missing {
                    continue;
                }
                if id == "files" {
                    result.nativeWorkspace = true;
                }
                owned.insert(id.to_owned());
                if id == "mediaGeneration" && runtime.services().nativeMedia().is_none() {
                    continue;
                }
                #[cfg(feature = "harness")]
                if id == "harnessRemote"
                    && !crate::productState::isHarnessEnabled(&self.roots.data)
                {
                    continue;
                }
                match crate::builtinTools::isRemoved(&self.roots.data, id) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(message) => {
                        result.catalog.plugins.insert(id.to_owned(), PluginState::Failed(message));
                        continue;
                    }
                }
                match crate::builtinTools::isDisabled(&self.roots.data, id) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(message) => {
                        result.catalog.plugins.insert(id.to_owned(), PluginState::Failed(message));
                        continue;
                    }
                }
                let merged = crate::builtinTools::mergeRuleDefaults(
                    &plugin.configRules(),
                    conf.pointer(&format!("/toolConfigs/{id}")),
                );
                match plugin.validateConfig(merged) {
                    Err(message) => {
                        result
                            .catalog
                            .plugins
                            .insert(id.to_owned(), PluginState::Failed(message));
                    }
                    Ok(validated) => {
                        let readOnly = id == "files"
                            && validated
                                .get("readOnly")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                        let configArc = Arc::new(validated);
                        let mut specs = plugin.describeTools(&configArc);
                        if id == "workspace" && self.profile.workbench() == Workbench::Background {
                            specs.retain(|spec| spec.descriptor.name.as_str() != "openInWorkspace");
                        }
                        result.catalog.plugins.insert(
                            id.to_owned(),
                            PluginState::Ready {
                                prompt: plugin.prompt().to_owned(),
                                readOnly,
                                builtin: true,
                            },
                        );
                        result.builtin.push(ReadyBuiltinPlugin {
                            plugin,
                            config: configArc,
                            tools: specs,
                        });
                    }
                }
            }
        }
        if let Some(runtime) = &self.plugins {
            for item in runtime.snapshot(&conf, None).await {
                if item.id == "files" {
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
        if self.mediaFallback
            && !owned.contains("mediaGeneration")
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
        mergeNative(&mut result);
        Ok(result)
    }
}
pub(crate) struct SingleProbe {
    pub data: PathBuf,
    pub bots: PathBuf,
    pub bundleTools: Option<PathBuf>,
    pub protectedRoots: Vec<PathBuf>,
    pub profile: Profile,
    pub policy: Arc<BotPolicy>,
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
    let mode = roots.mode(&roots.conf()?)?;
    let d = Discovery {
        roots,
        profile: probe.profile.clone(),
        target: probe.target,
        mediaFallback: false,
        plugins: probe.plugins,
    };
    let discovered = d.get(cancel).await?;
    let mut catalog = discovered.catalog;
    if !discovered.nativeWorkspace {
        for raw in mode.descriptors() {
            catalog
                .tools
                .push(registration(Source::Plugin("files".into()), &raw)?);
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

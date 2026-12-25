//! 桌面回合和对外 MCP 的一次性插件快照。先判定实现归属，再读取启停与配置。
//! 入口各自决定声明顺序和可见范围，执行及动态展开仍重新核验权限与实例代号。
use crate::{
    files::WorkspaceMode,
    plugins::{
        NativeState, PluginRuntime, ReadyPlugin,
        builtin::{BuiltinToolPlugin, BuiltinToolSpec, isDisabled, isRemoved, mergeRuleDefaults},
    },
    profile::Workbench,
    tools::{PluginState, ToolCatalog},
};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::Path, sync::Arc};

/// 协作空间工具是否在本机 `/mcp` 开放：以唯一工具目录（`coda_work::toolCatalog`）的出口为准，
/// 只在 Coda 对话里用的工具（CF 预检 / 部署、页面跳转）不开放（设计 workWorkspaceToolkitDesign §5.3）。
#[cfg(feature = "work")]
pub(crate) fn workspaceToolOnMcp(name: &str) -> bool {
    coda_work::workspaceToolSpec(name)
        .is_some_and(|spec| spec.openIn(coda_work::WorkspaceToolCatalogMode::LocalMcp))
}

#[cfg(not(feature = "work"))]
pub(crate) fn workspaceToolOnMcp(_name: &str) -> bool {
    false
}

/// MCP 发起的代理回合也使用 Turn。只有对外直接列举的工具走 Mcp。
#[derive(Clone, Copy)]
pub(crate) enum Surface {
    Turn(Workbench),
    Mcp(Workbench),
}

pub(crate) struct ReadyBuiltinPlugin {
    pub plugin: &'static dyn BuiltinToolPlugin,
    pub config: Arc<Map<String, Value>>,
    pub tools: Vec<BuiltinToolSpec>,
}

#[derive(Default)]
pub(crate) struct Discovered {
    pub catalog: ToolCatalog,
    pub native: Vec<ReadyPlugin>,
    pub builtin: Vec<ReadyBuiltinPlugin>,
    /// 原生实现接管后，即便停用或配置损坏也不回退到静态文件工具。
    pub nativeWorkspace: bool,
    /// 仅当内置和 v2 插件都未接管时，才允许媒体注册表提供工具。
    pub nativeMedia: bool,
}

impl Discovered {
    pub fn new(mode: WorkspaceMode) -> Self {
        let mut result = Self::default();
        if mode != WorkspaceMode::Unavailable {
            result.catalog.plugins.insert(
                "files".into(),
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: mode == WorkspaceMode::ReadOnly,
                    builtin: true,
                },
            );
        }
        result
    }

    /// 实例标识与代号，供逐次授权时核对该代实例仍然有效。
    pub fn gates(&self) -> BTreeMap<String, (String, u64)> {
        self.native
            .iter()
            .map(|p| (p.id.clone(), (p.instanceId.clone(), p.generation)))
            .collect()
    }

    pub async fn addPlugins(
        &mut self,
        surface: Surface,
        data: &Path,
        bundle: Option<&Path>,
        runtime: Option<&Arc<PluginRuntime>>,
        conf: &Value,
        mediaFallback: bool,
    ) {
        let mut ownsMedia = false;
        if let Some(runtime) = runtime {
            ownsMedia = self.addBuiltins(surface, data, runtime, conf);
            for item in runtime.snapshot(conf, None).await {
                self.nativeWorkspace |= item.id == "files";
                ownsMedia |= item.id == "mediaGeneration";
                let state = match item.state {
                    NativeState::Failed(message) => PluginState::Failed(message),
                    NativeState::Ready(plugin) => {
                        let state = PluginState::Ready {
                            prompt: plugin.prompt.clone(),
                            readOnly: plugin.readOnly,
                            builtin: plugin.builtin,
                        };
                        self.native.push(*plugin);
                        state
                    }
                };
                self.catalog.plugins.insert(item.id, state);
            }
        }
        if mediaFallback && !ownsMedia && super::media::isMediaPluginEnabled(data, bundle, conf) {
            self.nativeMedia = true;
            self.catalog.plugins.insert(
                "mediaGeneration".into(),
                PluginState::Ready {
                    prompt: String::new(),
                    readOnly: false,
                    builtin: true,
                },
            );
        }
    }

    /// 只装配随应用编译的内置工具，不读取插件包目录。返回是否已有媒体生成。
    pub fn addBuiltins(
        &mut self,
        surface: Surface,
        data: &Path,
        runtime: &Arc<PluginRuntime>,
        conf: &Value,
    ) -> bool {
        let mut ownsMedia = false;
        for &plugin in runtime.config().builtins.all() {
            let id = plugin.id();
            self.nativeWorkspace |= id == "files";
            ownsMedia |= id == "mediaGeneration";
            match id {
                "notionImport" => continue,
                "workspace"
                    if matches!(
                        surface,
                        Surface::Turn(Workbench::Missing) | Surface::Mcp(Workbench::Missing)
                    ) =>
                {
                    continue;
                }
                "mediaGeneration" if runtime.services().nativeMedia().is_none() => continue,
                "harnessRemote" if matches!(surface, Surface::Mcp(_)) => continue,
                #[cfg(feature = "harness")]
                "harnessRemote" if !crate::productState::isHarnessEnabled(data) => continue,
                _ => {}
            }
            let state = match prepareBuiltin(plugin, data, conf, surface) {
                Ok(None) => continue,
                Err(message) => PluginState::Failed(message),
                Ok(Some(ready)) => {
                    let readOnly = id == "files"
                        && ready
                            .config
                            .get("readOnly")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                    self.builtin.push(ready);
                    PluginState::Ready {
                        prompt: plugin.prompt().to_owned(),
                        readOnly,
                        builtin: true,
                    }
                }
            };
            self.catalog.plugins.insert(id.to_owned(), state);
        }
        ownsMedia
    }
}

fn prepareBuiltin(
    plugin: &'static dyn BuiltinToolPlugin,
    data: &Path,
    conf: &Value,
    surface: Surface,
) -> Result<Option<ReadyBuiltinPlugin>, String> {
    let id = plugin.id();
    if isRemoved(data, id)? || isDisabled(data, id)? {
        return Ok(None);
    }
    let merged = mergeRuleDefaults(
        &plugin.configRules(),
        conf.pointer(&format!("/toolConfigs/{id}")),
    );
    let config = Arc::new(plugin.validateConfig(merged)?);
    let mut tools = plugin.describeTools(&config);
    if id == "workspace" {
        match surface {
            Surface::Mcp(_) => {
                tools.retain(|spec| workspaceToolOnMcp(spec.descriptor.name.as_str()))
            }
            Surface::Turn(Workbench::Background) => {
                tools.retain(|spec| spec.descriptor.name.as_str() != "openInWorkspace")
            }
            Surface::Turn(_) => {}
        }
    }
    Ok(Some(ReadyBuiltinPlugin {
        plugin,
        config,
        tools,
    }))
}

use super::*;
use crate::registry::discovery::{Discovered, Surface};
use crate::tools::{Registration, phonePlugin};
pub(super) struct Discovery {
    pub roots: Roots,
    pub profile: Profile,
    pub mediaFallback: bool,
    pub plugins: Option<Arc<PluginRuntime>>,
    /// 手机本机回合可用的内置工具。
    pub phoneTools: bool,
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
    result.catalog.tools = byPlugin.into_values().flatten().collect();
}

impl Discovery {
    /// 仅在当前请求共用已读设置；展开插件时从磁盘重新取快照。
    pub async fn get(&self, conf: &Value, mode: WorkspaceMode) -> Discovered {
        let mut result = Discovered::new(mode);
        if !self.profile.chatOnly() {
            result
                .addPlugins(
                    Surface::Turn(self.profile.workbench()),
                    &self.roots.data,
                    self.roots.bundle.as_deref(),
                    self.plugins.as_ref(),
                    conf,
                    self.mediaFallback,
                )
                .await;
            mergeNative(&mut result);
        } else if self.phoneTools {
            // 只用随应用编译的工具，手机不读取也不加载插件包。
            if let Some(runtime) = self.plugins.as_ref() {
                result.addBuiltins(
                    Surface::Turn(self.profile.workbench()),
                    &self.roots.data,
                    runtime,
                    conf,
                );
            }
            result.builtin.retain(|item| phonePlugin(item.plugin.id()));
            result.catalog.plugins.retain(|id, _| phonePlugin(id));
            mergeNative(&mut result);
        }
        result
    }
}

pub(in crate::desktop) async fn singleDescriptors(
    roots: Roots,
    profile: Profile,
    plugins: Option<Arc<PluginRuntime>>,
    refs: &[SingleReference],
) -> Result<Vec<ToolDescriptor>> {
    let policy = BotPolicy::start()?;
    let conf = roots.conf()?;
    let mode = roots.mode(&conf)?;
    let probe = Discovery {
        roots,
        profile,
        mediaFallback: false,
        plugins,
        phoneTools: false,
    };
    let discovered = probe.get(&conf, mode).await;
    let mut catalog = discovered.catalog;
    if !discovered.nativeWorkspace {
        for raw in mode.descriptors() {
            catalog
                .tools
                .push(registrationFromRaw(Source::Plugin("files".into()), &raw)?);
        }
    }
    Ok(crate::tools::singleAgentTools(
        &probe.profile,
        &catalog,
        refs,
        &policy,
        Cancellation::new(),
    )?
    .into_iter()
    .map(|r| r.descriptor)
    .collect())
}

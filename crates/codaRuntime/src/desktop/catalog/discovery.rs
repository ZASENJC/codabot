use super::*;
use crate::registry::discovery::{Discovered, Surface};
pub(super) struct Discovery {
    pub roots: Roots,
    pub profile: Profile,
    pub target: RunTarget,
    pub mediaFallback: bool,
    pub plugins: Option<Arc<PluginRuntime>>,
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
        }
        result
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
    _cancel: &CancellationToken,
) -> Result<Vec<ToolDescriptor>> {
    let roots = Roots {
        data: probe.data,
        bots: probe.bots,
        bundle: probe.bundleTools,
        protected: probe.protectedRoots,
    };
    let conf = roots.conf()?;
    let mode = roots.mode(&conf)?;
    let d = Discovery {
        roots,
        profile: probe.profile.clone(),
        target: probe.target,
        mediaFallback: false,
        plugins: probe.plugins,
    };
    let discovered = d.get(&conf, mode).await;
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

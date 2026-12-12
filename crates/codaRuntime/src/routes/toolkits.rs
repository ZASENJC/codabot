//! 同一宿主内的 ACP 注入和 MCP 授权共享工具包。回调只在实际调用时升级宿主或工具包。
use super::RemoteClient;
#[cfg(all(
    feature = "harness",
    any(target_os = "linux", target_os = "macos", windows)
))]
use crate::browserToolkit::BrowserToolkit;
#[cfg(feature = "harness")]
use crate::harnessToolkit::{CombinedInjector, Toolkit};
#[cfg(feature = "work")]
use crate::workspaceToolkit::WorkspaceToolkit;
use crate::{desktop::DesktopHost, mcpServer::access::Access};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock, Weak},
};

pub(super) struct Toolkits {
    data: PathBuf,
    host: Weak<DesktopHost>,
    #[cfg(feature = "harness")]
    harness: OnceLock<Arc<Toolkit>>,
    #[cfg(all(
        feature = "harness",
        any(target_os = "linux", target_os = "macos", windows)
    ))]
    browser: OnceLock<Arc<BrowserToolkit>>,
    #[cfg(feature = "work")]
    workspace: OnceLock<Arc<WorkspaceToolkit>>,
}

impl Toolkits {
    pub(super) fn new(data: PathBuf, host: &Arc<DesktopHost>) -> Self {
        Self {
            data,
            host: Arc::downgrade(host),
            #[cfg(feature = "harness")]
            harness: OnceLock::new(),
            #[cfg(all(
                feature = "harness",
                any(target_os = "linux", target_os = "macos", windows)
            ))]
            browser: OnceLock::new(),
            #[cfg(feature = "work")]
            workspace: OnceLock::new(),
        }
    }

    // 客户端可能迟于工具包就绪，每次都通过本宿主的停服准入重新取端口。
    #[cfg(feature = "harness")]
    fn port(&self) -> impl Fn() -> Option<u16> + Send + Sync + 'static {
        let host = self.host.clone();
        move || host.upgrade()?.activeToolkit().ok()?.target.port()
    }

    #[cfg(feature = "harness")]
    pub(super) fn harness(&self) -> &Arc<Toolkit> {
        self.harness.get_or_init(|| {
            let host = self.host.clone();
            Toolkit::new(
                self.data.clone(),
                move || Some(host.upgrade()?.activeToolkit().ok()?.target.hub()),
                self.port(),
            )
        })
    }

    #[cfg(all(
        feature = "harness",
        any(target_os = "linux", target_os = "macos", windows)
    ))]
    fn browser(&self) -> &Arc<BrowserToolkit> {
        self.browser.get_or_init(|| {
            let host = self.host.clone();
            let owner = host.clone();
            let data = self.data.clone();
            BrowserToolkit::new(
                move || host.upgrade()?.activeToolkit().ok()?.target.browser(),
                move || {
                    owner.upgrade().is_some_and(|host| !host.isMobile())
                        && crate::builtinTools::isEnabled(&data, "browser")
                },
                self.port(),
            )
        })
    }

    #[cfg(feature = "work")]
    pub(super) fn workspace(&self) -> &Arc<WorkspaceToolkit> {
        self.workspace.get_or_init(|| {
            let host = self.host.clone();
            WorkspaceToolkit::new(self.data.clone(), move || {
                let host = host.upgrade()?;
                if host.isMobile() || host.workbench().ok()? == crate::profile::Workbench::Missing {
                    return None;
                }
                host.workspaceHub().ok()
            })
        })
    }

    /// 每个内核独立记录自己签发的组合授权，同一宿主复用底层工具包。
    #[cfg(feature = "harness")]
    pub(super) fn injector(&self) -> Arc<CombinedInjector> {
        CombinedInjector::new(
            self.harness().clone(),
            #[cfg(feature = "work")]
            self.workspace().clone(),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            self.browser().clone(),
        )
    }

    pub(super) fn register(&self, access: &Access) {
        #[cfg(feature = "harness")]
        if let Some(host) = self.host.upgrade() {
            access.addGrantAuthority(crate::desktop::recall::prefix, host.recall.clone());
        }
        #[cfg(feature = "harness")]
        access.addGrantAuthority(crate::harnessAccess::tokenPrefix, self.harness().clone());
        #[cfg(all(
            feature = "harness",
            any(target_os = "linux", target_os = "macos", windows)
        ))]
        access.addGrantAuthority(crate::browserToolkit::tokenPrefix, self.browser().clone());
        #[cfg(feature = "work")]
        access.addGrantAuthority(
            crate::workspaceToolkit::grants::tokenPrefix,
            self.workspace().clone(),
        );
    }

    pub(super) fn listen(&self, client: &RemoteClient) {
        #[cfg(feature = "harness")]
        let harness = Arc::downgrade(self.harness());
        #[cfg(feature = "work")]
        let workspace = Arc::downgrade(self.workspace());
        client.onLocalGatewayPort(Box::new(move |port| {
            #[cfg(feature = "harness")]
            if let Some(toolkit) = harness.upgrade() {
                toolkit.publishEndpoint(port);
            }
            #[cfg(feature = "work")]
            if let Some(toolkit) = workspace.upgrade() {
                toolkit.publishEndpoint(port);
            }
        }));
    }

    /// 调用方先清空端口监听器、关闭内核，最后才撤销授权并移除运行文件。
    pub(super) fn shutdown(&self) {
        #[cfg(feature = "harness")]
        if let Some(toolkit) = self.harness.get() {
            toolkit.shutdown();
        }
        #[cfg(all(
            feature = "harness",
            any(target_os = "linux", target_os = "macos", windows)
        ))]
        if let Some(toolkit) = self.browser.get() {
            toolkit.shutdown();
        }
        #[cfg(feature = "work")]
        if let Some(toolkit) = self.workspace.get() {
            toolkit.shutdown();
        }
    }
}

//! 设置路由与节点卸载共用的菜单适配。底层存储只负责文件事务。
pub use crate::settings::{SettingsStore, StoreError};
pub(super) use crate::settings::{removeLegacyProvidersDir, stripLegacyKeys};
use serde_json::Value;

impl SettingsStore {
    /// 保留原有的独立菜单清理入口。
    pub fn cleanNodeMenu(&self) -> Result<(), StoreError> {
        self.updateNodeMenu(None)
    }

    #[cfg(feature = "work")]
    pub(in crate::routes) fn removeNodeSettings(&self, name: &str) -> Result<(), StoreError> {
        self.updateNodeMenu(Some(name))
    }

    fn updateNodeMenu(&self, removed: Option<&str>) -> Result<(), StoreError> {
        self.updateIf(|map| {
            let menuChanged = match map.get_mut("settings").and_then(Value::as_object_mut) {
                Some(settings) => super::restricted::cleanNodeMenu(settings, self.dataDir())?,
                None => false,
            };
            let configChanged = removed.is_some_and(|name| {
                map.get_mut("nodeConfigs")
                    .and_then(Value::as_object_mut)
                    .is_some_and(|configs| configs.remove(name).is_some())
            });
            Ok(((), menuChanged || configChanged))
        })
    }
}

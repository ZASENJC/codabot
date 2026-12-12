//! 每个产品先按照构建档和本机包状态判断是否可用，再读取启停设置。
//! 装配回合或目录时借用本次快照，执行前单独复核时读取最新配置。
use super::DesktopHost;
use crate::profile::{ScienceState, Workbench};
use anyhow::Result;
use serde_json::Value;

#[cfg(any(feature = "work", feature = "science"))]
fn available(name: &str, build: Option<&str>, installed: impl FnOnce() -> bool) -> bool {
    let runtime = cfg!(debug_assertions)
        .then(|| std::env::var(name).ok())
        .flatten();
    let mode = runtime
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| build.map(str::trim).filter(|s| !s.is_empty()));
    match mode {
        Some("disabled") => false,
        Some("bundled") => true,
        Some("installed") => installed(),
        _ => cfg!(debug_assertions) || installed(),
    }
}

#[cfg(any(feature = "work", feature = "science"))]
fn enabled(host: &DesktopHost, snapshot: Option<&Value>, path: &str) -> Result<bool> {
    let latest;
    let settings = match snapshot {
        Some(settings) => settings,
        None => {
            latest = host.settings()?;
            &latest
        }
    };
    Ok(settings.pointer(path) != Some(&Value::Bool(false)))
}

impl DesktopHost {
    pub(crate) fn workbench(&self) -> Result<Workbench> {
        self.workbenchState(None)
    }

    pub(crate) fn science(&self) -> Result<ScienceState> {
        self.scienceState(None)
    }

    pub(super) fn moduleStates(&self, conf: &Value) -> Result<(Workbench, ScienceState)> {
        Ok((
            self.workbenchState(Some(conf))?,
            self.scienceState(Some(conf))?,
        ))
    }

    fn workbenchState(
        &self,
        #[cfg_attr(not(feature = "work"), allow(unused_variables))] conf: Option<&Value>,
    ) -> Result<Workbench> {
        #[cfg(feature = "work")]
        if !self.isMobile()
            && available(
                "CODA_WEB_WORKBENCH",
                option_env!("CODA_WEB_WORKBENCH"),
                || crate::productState::bundle::isWorkbenchInstalled(&self.data, &self.appVersion),
            )
        {
            return Ok(if enabled(self, conf, "/settings/workbench/enabled")? {
                Workbench::Enabled
            } else {
                Workbench::Background
            });
        }
        Ok(Workbench::Missing)
    }

    pub(super) fn scienceState(
        &self,
        #[cfg_attr(not(feature = "science"), allow(unused_variables))] conf: Option<&Value>,
    ) -> Result<ScienceState> {
        #[cfg(feature = "science")]
        if !self.isMobile()
            && available("CODA_WEB_SCIENCE", option_env!("CODA_WEB_SCIENCE"), || {
                crate::productState::bundle::isScienceInstalled(&self.data, &self.appVersion)
            })
        {
            return Ok(if enabled(self, conf, "/settings/science/enabled")? {
                ScienceState::Enabled
            } else {
                ScienceState::Installed
            });
        }
        Ok(ScienceState::Missing)
    }
}

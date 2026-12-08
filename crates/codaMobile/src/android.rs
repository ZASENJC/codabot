//! Tauri Android plugin bridge for the foreground Rust host service and native hooks.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::protocol::{
    HapticArgs, HapticKind, HostSnapshot, HostStateEvent, MobileError, SaveExportRequest,
    SaveExportResult, SystemBarsArgs, androidClass, androidPackage, pluginName, probeUrl,
    validateLoopbackOrigin, validateSaveExport, validateSnapshot,
};
use serde::Serialize;
use tauri::{
    Manager, Runtime,
    ipc::{Channel, InvokeResponseBody},
    plugin::{Builder, PluginHandle, TauriPlugin},
};
use url::Url;

#[derive(Serialize)]
struct RegisterListenerArgs {
    event: &'static str,
    handler: Channel,
}

pub struct MobileHandle<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> MobileHandle<R> {
    pub fn listenHostState<F>(&self, onEvent: F) -> Result<(), MobileError>
    where
        F: Fn(HostStateEvent) + Send + Sync + 'static,
    {
        let channel = Channel::new(move |body: InvokeResponseBody| {
            let parsed = match body {
                InvokeResponseBody::Json(raw) => serde_json::from_str::<HostStateEvent>(&raw).ok(),
                InvokeResponseBody::Raw(bytes) => {
                    serde_json::from_slice::<HostStateEvent>(&bytes).ok()
                }
            };
            if let Some(event) = parsed {
                onEvent(event);
            }
            Ok(())
        });
        self.0
            .run_mobile_plugin::<serde_json::Value>(
                "registerListener",
                RegisterListenerArgs {
                    event: "hostState",
                    handler: channel,
                },
            )
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub fn snapshot(&self) -> Result<HostSnapshot, MobileError> {
        let raw: HostSnapshot = self
            .0
            .run_mobile_plugin("snapshot", ())
            .map_err(|error| MobileError::Plugin(error.to_string()))?;
        validateSnapshot(raw)
    }

    pub async fn snapshotAsync(&self) -> Result<HostSnapshot, MobileError> {
        let raw: HostSnapshot = self
            .0
            .run_mobile_plugin_async("snapshot", ())
            .await
            .map_err(|error| MobileError::Plugin(error.to_string()))?;
        validateSnapshot(raw)
    }

    pub fn probeUrl(&self) -> Result<Option<Url>, MobileError> {
        let snapshot = self.snapshot()?;
        match snapshot.origin {
            Some(raw) => {
                let origin = validateLoopbackOrigin(&raw)?;
                Ok(Some(probeUrl(&origin)?))
            }
            None => Ok(None),
        }
    }

    pub async fn probeUrlAsync(&self) -> Result<Option<Url>, MobileError> {
        let snapshot = self.snapshotAsync().await?;
        match snapshot.origin {
            Some(raw) => {
                let origin = validateLoopbackOrigin(&raw)?;
                Ok(Some(probeUrl(&origin)?))
            }
            None => Ok(None),
        }
    }

    pub fn restart(&self) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("restart", ())
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub async fn restartAsync(&self) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin_async::<serde_json::Value>("restart", ())
            .await
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub fn ensureService(&self) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("ensureService", ())
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub fn haptic(&self, kind: HapticKind) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("haptic", HapticArgs { kind })
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub async fn hapticAsync(&self, kind: HapticKind) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin_async::<serde_json::Value>("haptic", HapticArgs { kind })
            .await
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub fn systemBars(&self, dark: bool) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("systemBars", SystemBarsArgs { dark })
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub async fn systemBarsAsync(&self, dark: bool) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin_async::<serde_json::Value>("systemBars", SystemBarsArgs { dark })
            .await
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub fn exit(&self) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("exit", ())
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub async fn exitAsync(&self) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin_async::<serde_json::Value>("exit", ())
            .await
            .map(|_| ())
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }

    pub async fn saveExport(
        &self,
        request: &SaveExportRequest,
    ) -> Result<SaveExportResult, MobileError> {
        let snapshot = self.snapshotAsync().await?;
        let rawOrigin = snapshot
            .origin
            .as_deref()
            .ok_or(MobileError::InvalidArgument("本地服务尚未就绪"))?;
        let origin = validateLoopbackOrigin(rawOrigin)?;
        validateSaveExport(request, &origin)?;
        self.0
            .run_mobile_plugin_async("saveExport", request)
            .await
            .map_err(|error| MobileError::Plugin(error.to_string()))
    }
}

/// Registers the Android Kotlin plugin (`com.coda.mobile.tauri.mobilePlugin`) and manages
/// [`MobileHandle`] in Tauri state. Exposes no arbitrary Rust invoke commands to WebView JS.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new(pluginName)
        .setup(|app, api| {
            let handle = api.register_android_plugin(androidPackage, androidClass)?;
            app.manage(MobileHandle(handle));
            Ok(())
        })
        .build()
}

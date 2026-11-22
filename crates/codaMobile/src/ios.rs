//! Tauri iOS plugin bridge for presenting `SFSafariViewController` during loopback OIDC login.
//! Exposes no general WebView invoke commands; only trusted Rust shell code uses `IosHandle`.
#![allow(non_snake_case, non_upper_case_globals)]

use crate::protocol::MobileError;
use serde::Serialize;
use tauri::{
    Manager, Runtime,
    ipc::{Channel, InvokeResponseBody},
    plugin::{Builder, PluginHandle, TauriPlugin},
};
use url::Url;

pub const iosPluginName: &str = "codaIosAuth";

tauri::ios_plugin_binding!(init_plugin_coda_ios_auth);

#[derive(Serialize)]
struct OpenAuthArgs<'a> {
    url: &'a str,
}

#[derive(Serialize)]
struct RegisterListenerArgs {
    event: &'static str,
    handler: Channel,
}

/// Trusted Rust handle to the native Swift `SFSafariViewController` OIDC helper plugin.
pub struct IosHandle<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> IosHandle<R> {
    /// Opens an OIDC authorization URL inside an in-app `SFSafariViewController`.
    /// Rejects non-HTTP(S) URLs and credentials in URLs before crossing into Swift.
    pub fn openAuthSession(&self, rawUrl: &str) -> Result<(), MobileError> {
        let parsed =
            Url::parse(rawUrl).map_err(|_| MobileError::InvalidArgument("登录地址格式无效"))?;
        if !matches!(parsed.scheme(), "https" | "http")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(MobileError::InvalidArgument("仅允许打开有效的登录地址"));
        }
        #[cfg(not(debug_assertions))]
        if parsed.scheme() != "https" {
            return Err(MobileError::InvalidArgument(
                "正式构建仅允许 HTTPS 登录地址",
            ));
        }

        self.0
            .run_mobile_plugin::<serde_json::Value>(
                "openAuth",
                OpenAuthArgs {
                    url: parsed.as_str(),
                },
            )
            .map(|_| ())
            .map_err(|err| MobileError::Plugin(err.to_string()))
    }

    /// Dismisses the currently presented `SFSafariViewController` (idempotent if already closed).
    pub fn dismissAuthSession(&self) -> Result<(), MobileError> {
        self.0
            .run_mobile_plugin::<serde_json::Value>("dismissAuth", ())
            .map(|_| ())
            .map_err(|err| MobileError::Plugin(err.to_string()))
    }

    /// Subscribes to user-initiated `SFSafariViewController` dismissal (`safariViewControllerDidFinish`).
    pub fn listenAuthDismissed<F>(&self, onDismissed: F) -> Result<(), MobileError>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let channel = Channel::new(move |_body: InvokeResponseBody| {
            onDismissed();
            Ok(())
        });
        self.0
            .run_mobile_plugin::<serde_json::Value>(
                "registerListener",
                RegisterListenerArgs {
                    event: "authDismissed",
                    handler: channel,
                },
            )
            .map(|_| ())
            .map_err(|err| MobileError::Plugin(err.to_string()))
    }
}

/// Registers the `codaIosAuth` native iOS plugin without exposing any WebView commands.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new(iosPluginName)
        .setup(|app, api| {
            let handle = api.register_ios_plugin(init_plugin_coda_ios_auth)?;
            app.manage(IosHandle(handle));
            Ok(())
        })
        .build()
}

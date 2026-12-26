//! 桌宠悬浮窗口：由 Tauri 按实例标签隔离管理，只加载宿主刚在 127.0.0.1 上起的悬浮页。
//! 窗口没有任何 IPC 权限，导航被限制在同一个源内。
#![allow(non_upper_case_globals)] // 沿用项目的小驼峰命名。
use coda_runtime::plugins::OverlayWindows;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};

const width: f64 = 280.0;
const height: f64 = 376.0;
const margin: f64 = 24.0;

pub struct TauriOverlay {
    app: AppHandle,
}

impl TauriOverlay {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }

    /// 返回逻辑坐标（`WebviewWindowBuilder::position` 接收逻辑像素）。
    /// Linux Wayland 协议不允许客户端设置全局坐标，直接返回 `None` 交由合成器摆放。
    #[cfg(target_os = "linux")]
    fn corner(&self) -> Option<(f64, f64)> {
        if crate::window::isWayland() {
            return None;
        }
        let monitor = self
            .app
            .primary_monitor()
            .ok()
            .flatten()
            .or_else(|| self.app.available_monitors().ok()?.into_iter().next())?;
        let scale = monitor.scale_factor().max(1.0);
        let size = monitor.size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        let origin = monitor.position();
        Some((
            f64::from(origin.x) / scale + f64::from(size.width) / scale - (width + margin),
            f64::from(origin.y) / scale + f64::from(size.height) / scale - (height + margin * 2.0),
        ))
    }

    #[cfg(not(target_os = "linux"))]
    fn corner(&self) -> Option<(f64, f64)> {
        let monitor = self.app.primary_monitor().ok().flatten()?;
        let scale = monitor.scale_factor().max(1.0);
        let size = monitor.size();
        let origin = monitor.position();
        Some((
            f64::from(origin.x) / scale + f64::from(size.width) / scale - (width + margin),
            f64::from(origin.y) / scale + f64::from(size.height) / scale - (height + margin * 2.0),
        ))
    }
}

impl OverlayWindows for TauriOverlay {
    fn open(&self, label: &str, url: &str, title: &str) -> Result<(), String> {
        let target: Url = url.parse().map_err(|_| "悬浮页地址无效".to_owned())?;
        if let Some(window) = self.app.get_webview_window(label) {
            window.set_title(title).map_err(|e| e.to_string())?;
            window.show().map_err(|e| e.to_string())?;
            if window.url().map_err(|e| e.to_string())? != target {
                window.navigate(target).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        let origin = target.origin();
        #[cfg(target_os = "linux")]
        {
            let wayland = crate::window::isWayland();
            let mut builder =
                WebviewWindowBuilder::new(&self.app, label, WebviewUrl::External(target))
                    .title(title)
                    .inner_size(width, height)
                    .decorations(false)
                    .transparent(true)
                    .shadow(false)
                    .resizable(false)
                    .focused(false)
                    .on_navigation(move |next| next.origin() == origin)
                    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
            if !wayland {
                builder = builder.always_on_top(true).skip_taskbar(true);
                if let Some((x, y)) = self.corner() {
                    builder = builder.position(x, y);
                }
            }
            let window = builder.build().map_err(|e| e.to_string())?;
            if wayland {
                // Wayland 合成器普遍忽略置顶/隐藏任务栏提示，建窗后最佳努力设置，不阻断悬浮窗显示。
                if let Err(err) = window.set_always_on_top(true) {
                    tracing::debug!(label, "Wayland 悬浮窗设置置顶失败（已忽略）：{err}");
                }
                if let Err(err) = window.set_skip_taskbar(true) {
                    tracing::debug!(label, "Wayland 悬浮窗隐藏任务栏失败（已忽略）：{err}");
                }
            }
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let mut builder =
                WebviewWindowBuilder::new(&self.app, label, WebviewUrl::External(target))
                    .title(title)
                    .inner_size(width, height)
                    .decorations(false)
                    .transparent(true)
                    .shadow(false)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .resizable(false)
                    .focused(false)
                    .on_navigation(move |next| next.origin() == origin)
                    .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny);
            if let Some((x, y)) = self.corner() {
                builder = builder.position(x, y);
            }
            builder.build().map(|_| ()).map_err(|e| e.to_string())
        }
    }

    fn close(&self, label: &str) -> Result<(), String> {
        match self.app.get_webview_window(label) {
            Some(window) => window.destroy().map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
}

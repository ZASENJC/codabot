pub mod navigation;

#[cfg(desktop)]
mod child;
#[cfg(desktop)]
mod clipboard;
#[cfg(desktop)]
mod desktop;
#[cfg(all(desktop, any(target_os = "macos", windows)))]
mod fileDrag;
#[cfg(desktop)]
mod handoff;
#[cfg(desktop)]
mod layout;
#[cfg(desktop)]
mod native;
#[cfg(desktop)]
mod overlay;
#[cfg(desktop)]
mod page;
#[cfg(desktop)]
mod update;
#[cfg(desktop)]
mod window;

#[cfg(mobile)]
mod mobile;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(not(target_os = "ios"))]
    coda_runtime::ensureCryptoProvider();
    #[cfg(desktop)]
    desktop::run();
    #[cfg(mobile)]
    mobile::run();
}

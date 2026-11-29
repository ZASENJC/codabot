pub mod navigation;

#[cfg(desktop)]
mod child;
#[cfg(desktop)]
mod clipboard;
#[cfg(desktop)]
mod desktop;
#[cfg(desktop)]
#[path = "processGroup.rs"]
mod group;
#[cfg(desktop)]
mod handoff;
#[cfg(desktop)]
mod kernel;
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
    #[cfg(desktop)]
    desktop::run();
    #[cfg(mobile)]
    mobile::run();
}

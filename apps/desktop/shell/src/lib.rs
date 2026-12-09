#![allow(non_snake_case)]
pub mod navigation;

#[cfg(desktop)]
mod autoStart;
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

#[cfg(desktop)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub startHidden: bool,
}

#[cfg(desktop)]
impl LaunchOptions {
    pub fn fromArgs<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let startHidden = args
            .into_iter()
            .any(|arg| arg.as_ref().to_str() == Some("--start-hidden"));
        Self { startHidden }
    }

    pub fn fromCurrentArgs() -> Self {
        Self::fromArgs(std::env::args_os().skip(1))
    }
}

#[cfg(desktop)]
pub fn runDesktop(options: LaunchOptions) {
    coda_runtime::ensureCryptoProvider();
    desktop::run(options);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(desktop)]
    runDesktop(LaunchOptions::fromCurrentArgs());
    #[cfg(all(mobile, not(target_os = "ios")))]
    coda_runtime::ensureCryptoProvider();
    #[cfg(mobile)]
    mobile::run();
}

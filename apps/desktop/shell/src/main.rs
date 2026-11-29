#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Some(code) = coda_runtime::plugins::tryRunCompilerWorker() {
        std::process::exit(code);
    }
    coda_desktop_lib::run();
}

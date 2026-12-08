#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[allow(non_upper_case_globals)]
#[global_allocator]
static workerAlloc: coda_runtime::docExtract::BoundedWorkerAlloc =
    coda_runtime::docExtract::BoundedWorkerAlloc::new();

fn main() {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Some(code) = coda_runtime::plugins::tryRunCompilerWorker() {
        std::process::exit(code);
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Some(code) = coda_runtime::docExtract::tryRunDocExtractWorker() {
        std::process::exit(code);
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Some(code) = coda_runtime::mcpServer::tryRunStdioWorker() {
        std::process::exit(code);
    }
    #[cfg(all(feature = "product-bot", not(any(target_os = "android", target_os = "ios"))))]
    if let Some(code) = coda_remote_desktop::tryRunWorker() {
        std::process::exit(code);
    }
    #[cfg(desktop)]
    coda_desktop_lib::runDesktop(coda_desktop_lib::LaunchOptions::fromCurrentArgs());
    #[cfg(not(desktop))]
    coda_desktop_lib::run();
}

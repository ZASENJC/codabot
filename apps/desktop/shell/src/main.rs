#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[allow(non_upper_case_globals)]
#[global_allocator]
static workerAlloc: coda_docs::extract::BoundedWorkerAlloc =
    coda_docs::extract::BoundedWorkerAlloc::new();

fn main() {
    // worker 子进程（参数均以 `--coda-` 开头）只把日志写到 stderr，由父进程并入主日志。
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg.to_str().is_some_and(|arg| arg.starts_with("--coda-")))
    {
        coda_core::diagnostics::initStderr();
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Some(code) = coda_runtime::plugins::tryRunCompilerWorker() {
        std::process::exit(code);
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Some(code) = coda_docs::extract::tryRunDocExtractWorker() {
        std::process::exit(code);
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Some(code) = coda_docs::sandbox::tryRunDocSessionWorker() {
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
    #[cfg(all(feature = "product-bot", not(any(target_os = "android", target_os = "ios"))))]
    if let Some(code) = coda_device_screen::tryRunWorker() {
        std::process::exit(code);
    }
    #[cfg(desktop)]
    coda_desktop_lib::runDesktop(coda_desktop_lib::LaunchOptions::fromCurrentArgs());
    #[cfg(not(desktop))]
    coda_desktop_lib::run();
}

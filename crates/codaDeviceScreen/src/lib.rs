//! 设备屏幕工作进程：为 UU 远程的控制设备建立合身的虚拟屏，并把窗口铺满。
//!
//! 仅由桌面 Coda Bot 链接，以隐藏命令行参数作为受管子进程运行。宿主只引用 `protocol`。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod protocol;

#[cfg(target_os = "macos")]
mod display;
#[cfg(target_os = "macos")]
mod gesture;
#[cfg(target_os = "macos")]
mod mainLoop;
#[cfg(target_os = "macos")]
mod session;
#[cfg(target_os = "macos")]
mod size;
#[cfg(target_os = "macos")]
mod uu;
#[cfg(target_os = "macos")]
mod window;
#[cfg(target_os = "macos")]
mod worker;

/// 启动工作进程的隐藏命令行参数，后接数据目录。
pub const workerArg: &str = "--coda-device-screen-worker";

/// 短生命周期屏幕布局子进程的隐藏命令行参数，后接布局 JSON。
#[cfg(target_os = "macos")]
const layoutArg: &str = "--coda-device-screen-layout";

/// 当前平台是否提供设备屏幕。
pub const supported: bool = cfg!(target_os = "macos");

/// 当前进程以本 crate 的隐藏参数启动时接管进程并返回退出码。
pub fn tryRunWorker() -> Option<i32> {
    #[cfg(target_os = "macos")]
    {
        let mut args = std::env::args_os().skip(1);
        let mode = args.next()?;
        if mode == workerArg {
            return Some(args.next().map_or(2, |dir| worker::run(dir.into())));
        }
        if mode == layoutArg {
            let layout = args.next().and_then(|v| v.into_string().ok());
            return Some(layout.map_or(2, |layout| display::runLayoutHelper(&layout)));
        }
    }
    None
}

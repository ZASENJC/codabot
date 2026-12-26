//! Coda Bot 宿主机桌面远程控制的媒体面工作进程入口（采集、编码、WebRTC 与控制通道）。
//!
//! 仅由桌面 Coda Bot 构建档（`product-bot`，排除 Android / iOS）链接；
//! 无会话时不启动，以隐藏命令行参数作为受管子进程按需运行。
#![allow(non_snake_case, non_upper_case_globals)]
// 采集编码循环曾因 `Duration` 相减下溢 panic 而永久冻结画面（ac0987ae），时间相减一律用饱和或 checked 写法。
#![warn(clippy::unchecked_time_subtraction)]

pub mod capture;
pub mod cursor;
pub mod encode;
pub mod input;
pub mod protocol;
mod quality;
mod resolution;
#[cfg(target_os = "macos")]
mod virtualDisplay;
pub mod stun;
pub mod webrtc;
pub mod worker;
#[cfg(target_os = "linux")]
mod wayland;

/// 远控独立子进程无 tracing 订阅器，统一经 stderr 写入脱敏诊断行。
#[cfg(target_os = "linux")]
pub(crate) fn diagStderr(args: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "{args}");
}

/// 启动媒体工作进程的隐藏命令行参数。
pub const workerArg: &str = "--coda-remote-desktop-worker";

/// 短生命周期硬件编码能力探测子进程的隐藏命令行参数。
pub const probeArg: &str = "--coda-remote-desktop-probe";

/// 检测当前进程是否以远控工作进程或能力探测参数启动；若是则接管进程并返回退出码。
pub fn tryRunWorker() -> Option<i32> {
    for arg in std::env::args().skip(1) {
        if arg == workerArg {
            return Some(worker::runSessionWorker());
        }
        if arg == probeArg {
            return Some(worker::runProbeWorker());
        }
    }
    None
}

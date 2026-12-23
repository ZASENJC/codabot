//! 自带的 Windows 虚拟显示驱动：建屏、撤屏的请求，以及安装与卸载。
mod client;
mod install;
/// 与驱动共用同一份源码，其中部分常量只有驱动用到。
#[allow(dead_code)]
#[path = "../../driver/src/protocol.rs"]
mod wire;

pub use client::{plug, unplug};
pub use install::{change, runHelper, status};
pub use wire::{Mode, Plugged, maxModes};

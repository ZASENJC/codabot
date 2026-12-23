//! 工作进程与驱动之间的控制码和数据结构。两边各自编译同一份文件。

/// 协议版本。结构或含义变化时加一，工作进程据此判断驱动是否需要更新。
pub const version: u32 = 1;

/// 驱动设备接口。
pub const interfaceId: u128 = 0x6f0c1f0e_2b0a_4b57_9d0b_5d2f1c6a7e41;

pub const ioctlPing: u32 = code(0x901);
pub const ioctlPlug: u32 = code(0x902);
pub const ioctlUnplug: u32 = code(0x903);

/// 自定义设备类型、缓冲方式传输、需要读写权限。
const fn code(function: u32) -> u32 {
    0x8000 << 16 | 0x3 << 14 | function << 2
}

/// 一块屏最多登记的模式数。
pub const maxModes: usize = 160;
pub const nameLength: usize = 13;

/// 这么多秒没有收到占用者的 `ioctlPing`，就撤掉全部屏幕。
pub const watchdogSeconds: u32 = 5;

/// 输入，输出为 `u32` 版本号。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Ping {
    pub owner: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
}

/// 输入，输出为 `Plugged`。同一时刻只有一个占用者，首个建屏的即是。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Plug {
    pub owner: u64,
    /// 屏幕身份，系统按它记住设置
    pub serial: u32,
    pub widthMillimeters: u32,
    pub heightMillimeters: u32,
    pub modeCount: u32,
    /// 第一档为首选
    pub modes: [Mode; maxModes],
    /// 可打印 ASCII，不足处补 0
    pub name: [u8; nameLength],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Plugged {
    pub adapterLow: u32,
    pub adapterHigh: i32,
    pub target: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Unplug {
    pub owner: u64,
    pub serial: u32,
}

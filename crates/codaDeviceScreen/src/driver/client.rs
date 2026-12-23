use super::wire::{self, Mode, Ping, Plug, Plugged, Unplug};
use crate::mainLoop::waitUntil;
use std::{
    ffi::c_void,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::{ERROR_BUSY, ERROR_NOT_READY, GENERIC_READ, GENERIC_WRITE, HANDLE},
        Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
        System::IO::DeviceIoControl,
    },
    core::{GUID, HRESULT, PCWSTR},
};

struct Device {
    handle: OwnedHandle,
    owner: u64,
}

/// 打开的驱动与在线屏幕数。屏幕全部撤掉后关闭，心跳随之停止，驱动即可更新或卸载。
static current: Mutex<Option<(Arc<Device>, u32)>> = Mutex::new(None);

/// 接入一块屏。`name` 中只有可打印的 ASCII 字符会显示。
pub fn plug(serial: u32, name: &str, millimeters: (u32, u32), modes: &[Mode]) -> Result<Plugged, String> {
    let mut input = Plug {
        owner: 0,
        serial,
        widthMillimeters: millimeters.0,
        heightMillimeters: millimeters.1,
        modeCount: modes.len() as u32,
        modes: [Mode::default(); wire::maxModes],
        name: [0; wire::nameLength],
    };
    input.modes.get_mut(..modes.len()).ok_or("分辨率过多")?.copy_from_slice(modes);
    let letters = name.bytes().filter(|byte| (b' '..=b'~').contains(byte));
    input.name.iter_mut().zip(letters).for_each(|(slot, byte)| *slot = byte);

    let mut slot = current.lock().unwrap_or_else(|e| e.into_inner());
    let (opened, count) = match slot.take() {
        Some(entry) => entry,
        None => (connect()?, 0),
    };
    input.owner = opened.owner;
    // 驱动刚装好时还在初始化，上个工作进程崩溃后要等看门狗撤屏，都只需稍等。
    let mut result = opened.call(wire::ioctlPlug, &input);
    waitUntil(Duration::from_secs(8), || {
        let waiting = [ERROR_BUSY, ERROR_NOT_READY].map(|code| code.to_hresult());
        if !result.as_ref().is_err_and(|error: &windows::core::Error| waiting.contains(&error.code())) {
            return true;
        }
        result = opened.call(wire::ioctlPlug, &input);
        false
    });
    let result = result.map_err(|error| match error.code() {
        code if code == HRESULT::from_win32(ERROR_BUSY.0) => "另一个程序正在使用虚拟显示驱动".to_owned(),
        code if code == HRESULT::from_win32(ERROR_NOT_READY.0) => "虚拟显示驱动没有就绪，请稍后重试".to_owned(),
        _ => format!("无法接入虚拟屏：{}", error.message()),
    });
    let count = count + u32::from(result.is_ok());
    *slot = (count > 0).then_some((opened, count));
    result
}

/// 撤掉一块屏。
pub fn unplug(serial: u32) {
    let mut slot = current.lock().unwrap_or_else(|e| e.into_inner());
    let Some((opened, count)) = slot.take() else { return };
    if let Err(error) = opened.call::<_, ()>(wire::ioctlUnplug, &Unplug { owner: opened.owner, serial }) {
        tracing::warn!("撤掉虚拟屏失败：{}", error.message());
    }
    *slot = (count > 1).then_some((opened, count - 1));
}

/// 已安装驱动的协议版本，没有安装或无法访问时为空。
pub fn version() -> Option<u32> {
    open().ok()?.call(wire::ioctlPing, &Ping { owner: 0 }).ok()
}

fn connect() -> Result<Arc<Device>, String> {
    let opened = Arc::new(open().map_err(|_| "没有安装虚拟显示驱动，请在设置中安装")?);
    let installed: Option<u32> = opened.call(wire::ioctlPing, &Ping { owner: 0 }).ok();
    if installed != Some(wire::version) {
        return Err("虚拟显示驱动需要更新，请在设置中更新".into());
    }
    let watched = Arc::downgrade(&opened);
    std::thread::spawn(move || heartbeat(&watched));
    Ok(opened)
}

/// 主线程忙于建屏或搬窗口时也不能中断，因此单独一条线程。
fn heartbeat(watched: &Weak<Device>) {
    while let Some(opened) = watched.upgrade() {
        let _: Result<u32, _> = opened.call(wire::ioctlPing, &Ping { owner: opened.owner });
        drop(opened);
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn open() -> windows::core::Result<Device> {
    let path = interfacePath()?;
    // SAFETY: 路径以 0 结尾，成功时返回独占的句柄。
    let handle = unsafe {
        let handle = CreateFileW(
            PCWSTR(path.as_ptr()),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )?;
        OwnedHandle::from_raw_handle(handle.0)
    };
    // 每次打开取一个随机标识，驱动据此区分占用者。
    let owner = GUID::new()?.to_u128() as u64;
    Ok(Device { handle, owner })
}

fn interfacePath() -> windows::core::Result<Vec<u16>> {
    let class = GUID::from_u128(wire::interfaceId);
    let mut length = 0;
    unsafe {
        let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
        let check = |result: CONFIGRET| {
            HRESULT::from_win32(CM_MapCrToWin32Err(result, windows::Win32::Foundation::ERROR_NOT_FOUND.0)).ok()
        };
        check(CM_Get_Device_Interface_List_SizeW(&mut length, &class, None, flags))?;
        let mut paths = vec![0u16; length as usize];
        check(CM_Get_Device_Interface_ListW(&class, None, &mut paths, flags))?;
        // 没有设备时是一个空串。
        if paths.first().is_none_or(|&first| first == 0) {
            return Err(windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.into());
        }
        Ok(paths)
    }
}

impl Device {
    /// `In`、`Out` 须是协议中对应控制码的定长结构。
    fn call<In: Copy, Out: Copy>(&self, code: u32, input: &In) -> windows::core::Result<Out> {
        let mut output = std::mem::MaybeUninit::<Out>::zeroed();
        let mut returned = 0;
        // SAFETY: 缓冲大小与类型一致，驱动写满后才读取。
        unsafe {
            DeviceIoControl(
                HANDLE(self.handle.as_raw_handle()),
                code,
                Some((&raw const *input).cast::<c_void>()),
                size_of::<In>() as u32,
                Some(output.as_mut_ptr().cast()),
                size_of::<Out>() as u32,
                Some(&mut returned),
                None,
            )?;
            if returned as usize != size_of::<Out>() {
                return Err(windows::Win32::Foundation::ERROR_INVALID_DATA.into());
            }
            Ok(output.assume_init())
        }
    }
}

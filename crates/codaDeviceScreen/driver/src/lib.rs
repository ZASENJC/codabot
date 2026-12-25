//! 设备屏幕的虚拟显示驱动（UMDF + IddCx）：按请求接入、撤掉显示器，不处理画面内容。
//!
//! 系统只为它建一个设备实例，状态因此放在静态变量里。
#![cfg(windows)]
#![allow(non_snake_case, non_upper_case_globals)]

mod edid;
mod ffi;
mod protocol;
mod swapChain;

use ffi::*;
use protocol::{Mode, Ping, Plug, Plugged, Unplug};
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{Mutex, MutexGuard},
    time::Duration,
};
use swapChain::Drain;
use windows::{
    Win32::Foundation::*,
    core::{GUID, w},
};

/// 分辨率以外的显示时序固定按 60 Hz。
const refreshRate: u32 = 60;
const maxMonitors: u32 = 8;

#[derive(Default)]
struct State {
    adapter: usize,
    owner: u64,
    /// 以屏幕身份为键
    monitors: HashMap<u32, Monitor>,
    /// 距自动撤屏的剩余秒数
    countdown: u32,
    watching: bool,
}

struct Monitor {
    handle: usize,
    /// 接口编号，在线的屏各不相同
    connector: u32,
    modes: Vec<Mode>,
}

static state: Mutex<Option<State>> = Mutex::new(None);
/// 接入和撤掉显示器逐个进行。框架会在其中回调，此时不能持有 `state`。
static changing: Mutex<()> = Mutex::new(());
static drains: Mutex<Option<HashMap<usize, Drain>>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn withState<T>(work: impl FnOnce(&mut State) -> T) -> T {
    work(lock(&state).get_or_insert_default())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn DriverEntry(object: Handle, registry: Handle) -> NTSTATUS {
    let config = DriverConfig { deviceAdd: Some(deviceAdd), ..DriverConfig::new() };
    let mut driver = std::ptr::null_mut();
    unsafe { createDriver(object, registry, std::ptr::null(), &config, &mut driver) }
}

unsafe extern "C" fn deviceAdd(_driver: Handle, mut init: Handle) -> NTSTATUS {
    let power = PowerCallbacks { d0Entry: Some(powerUp), ..PowerCallbacks::new() };
    let config = ClientConfig {
        ioControl: Some(control),
        parseDescription: Some(parseDescription),
        initFinished: Some(initFinished),
        commitModes: Some(commitModes),
        defaultModes: Some(defaultModes),
        targetModes: Some(targetModes),
        assignSwapChain: Some(assignSwapChain),
        unassignSwapChain: Some(unassignSwapChain),
        ..ClientConfig::new()
    };
    let attributes = ObjectAttributes::inherited();
    let interface = GUID::from_u128(protocol::interfaceId);
    let mut device = std::ptr::null_mut();
    let mut run = || unsafe {
        setPowerCallbacks(init, &power);
        configureDevice(init, &config).ok()?;
        createDevice(&mut init, &attributes, &mut device).ok()?;
        createInterface(device, &interface, std::ptr::null()).ok()?;
        initializeDevice(device).ok()
    };
    status(run())
}

fn status(result: windows::core::Result<()>) -> NTSTATUS {
    match result {
        Ok(()) => STATUS_SUCCESS,
        // `NTSTATUS::ok` 把状态码并入 HRESULT，去掉标记位即还原。
        Err(error) => NTSTATUS(error.code().0 & !0x1000_0000),
    }
}

/// 启动和睡眠唤醒时都会进入，显示适配器只建一次。
unsafe extern "C" fn powerUp(device: Handle, _previous: i32) -> NTSTATUS {
    if withState(|s| s.adapter != 0) {
        return STATUS_SUCCESS;
    }
    let hardware = EndpointVersion { major: 1, ..EndpointVersion::new() };
    let mut caps = AdapterCaps { maxMonitors, ..AdapterCaps::new() };
    caps.endpoint = EndpointInfo {
        // 有线、不支持伽马调节。
        transmission: 3,
        gammaSupport: 1,
        friendlyName: w!("Coda Device Screen"),
        modelName: w!("Coda Device Screen"),
        manufacturerName: w!("Coda"),
        hardwareVersion: &hardware,
        firmwareVersion: &hardware,
        ..EndpointInfo::new()
    };
    let attributes = ObjectAttributes::inherited();
    let input = AdapterInitIn { device, caps: &caps, attributes: &attributes };
    let mut adapter = std::ptr::null_mut();
    unsafe { initializeAdapter(&input, &mut adapter) }
}

unsafe extern "C" fn initFinished(adapter: Handle, result: *const NTSTATUS) -> NTSTATUS {
    if unsafe { *result }.is_ok() {
        withState(|s| s.adapter = adapter as usize);
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn control(_device: Handle, request: Handle, _output: usize, _input: usize, code: u32) {
    let result = unsafe {
        match code {
            protocol::ioctlPing => answer(request, |input: &Ping| Ok(ping(input))),
            protocol::ioctlPlug => answer(request, plug),
            protocol::ioctlUnplug => answer(request, |input: &Unplug| unplug(input)),
            _ => Err(STATUS_INVALID_DEVICE_REQUEST),
        }
    };
    let (status, length) = match result {
        Ok(length) => (STATUS_SUCCESS, length),
        Err(status) => (status, 0),
    };
    unsafe { completeRequest(request, status, length) };
}

/// 读出请求内容，处理后写回结果，返回结果长度。
///
/// `In` 只能是任意字节均有效的定长结构。
unsafe fn answer<In: Copy, Out>(
    request: Handle,
    work: impl FnOnce(&In) -> Result<Out, NTSTATUS>,
) -> Result<usize, NTSTATUS> {
    let check = |status: NTSTATUS| if status.is_ok() { Ok(()) } else { Err(status) };
    let mut buffer = std::ptr::null_mut();
    unsafe {
        check(inputBuffer(request, size_of::<In>(), &mut buffer, std::ptr::null_mut()))?;
        // 输入输出共用一块缓冲，先取出再写。
        let input: In = buffer.cast::<In>().read_unaligned();
        if size_of::<Out>() > 0 {
            check(outputBuffer(request, size_of::<Out>(), &mut buffer, std::ptr::null_mut()))?;
        }
        let output = work(&input)?;
        if size_of::<Out>() > 0 {
            buffer.cast::<Out>().write_unaligned(output);
        }
    }
    Ok(size_of::<Out>())
}

fn ping(input: &Ping) -> u32 {
    withState(|s| {
        if s.owner == input.owner {
            s.countdown = protocol::watchdogSeconds;
        }
    });
    protocol::version
}

fn plug(input: &Plug) -> Result<Plugged, NTSTATUS> {
    let _changing = lock(&changing);
    let modes = input.modes.get(..input.modeCount as usize).ok_or(STATUS_INVALID_PARAMETER)?;
    let valid = |mode: &Mode| (200..=8192).contains(&mode.width) && (200..=8192).contains(&mode.height);
    if modes.is_empty() || !modes.iter().all(valid) {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let (adapter, connector) = withState(|s| {
        if s.adapter == 0 {
            return Err(STATUS_DEVICE_NOT_READY);
        }
        if !s.monitors.is_empty() && s.owner != input.owner {
            return Err(STATUS_DEVICE_BUSY);
        }
        if s.monitors.contains_key(&input.serial) {
            return Err(STATUS_OBJECT_NAME_COLLISION);
        }
        s.owner = input.owner;
        s.countdown = protocol::watchdogSeconds;
        let free = |connector: &u32| s.monitors.values().all(|m| m.connector != *connector);
        let connector = (0..maxMonitors).find(free).ok_or(STATUS_INSUFFICIENT_RESOURCES)?;
        // 接入过程中系统就会来查询模式，先登记。
        s.monitors.insert(input.serial, Monitor { handle: 0, connector, modes: modes.to_vec() });
        Ok((s.adapter as Handle, connector))
    })?;
    let result = unsafe { connect(adapter, connector, input) };
    match result {
        Ok((handle, arrival)) => {
            withState(|s| {
                if let Some(monitor) = s.monitors.get_mut(&input.serial) {
                    monitor.handle = handle as usize;
                }
                if !std::mem::replace(&mut s.watching, true) {
                    std::thread::spawn(watch);
                }
            });
            Ok(Plugged {
                adapterLow: arrival.adapter.LowPart,
                adapterHigh: arrival.adapter.HighPart,
                target: arrival.target,
            })
        }
        Err(status) => {
            withState(|s| s.monitors.remove(&input.serial));
            Err(status)
        }
    }
}

unsafe fn connect(
    adapter: Handle,
    connector: u32,
    input: &Plug,
) -> Result<(Handle, ArrivalOut), NTSTATUS> {
    let data = edid::build(input);
    let info = MonitorInfo {
        // HDMI
        technology: 5,
        connector,
        description: MonitorDescription {
            kind: 1,
            length: data.len() as u32,
            data: data.as_ptr().cast(),
            ..MonitorDescription::new()
        },
        // 同一块屏的容器编号固定。
        container: GUID::from_u128(protocol::interfaceId ^ u128::from(input.serial)),
        ..MonitorInfo::new()
    };
    let attributes = ObjectAttributes::inherited();
    let create = MonitorCreateIn { attributes: &attributes, info: &info };
    let mut monitor = std::ptr::null_mut();
    let mut arrival = ArrivalOut::default();
    unsafe {
        let created = createMonitor(adapter, &create, &mut monitor);
        if created.is_err() {
            return Err(created);
        }
        let arrived = monitorArrival(monitor, &mut arrival);
        if arrived.is_err() {
            deleteObject(monitor);
            return Err(arrived);
        }
    }
    Ok((monitor, arrival))
}

fn unplug(input: &Unplug) -> Result<(), NTSTATUS> {
    let _changing = lock(&changing);
    let monitor = withState(|s| {
        if s.owner == input.owner { s.monitors.remove(&input.serial) } else { None }
    });
    disconnect(monitor.ok_or(STATUS_NOT_FOUND)?);
    Ok(())
}

fn disconnect(monitor: Monitor) {
    // 对象随之由框架删除。撤屏失败说明已经不在，无需处理。
    let _ = unsafe { monitorDeparture(monitor.handle as Handle) };
}

/// 占用者异常退出时收回屏幕。按秒数倒数，睡眠期间不计。
fn watch() {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let _changing = lock(&changing);
        let (done, abandoned) = withState(|s| {
            s.countdown = s.countdown.saturating_sub(1);
            let expired = if s.countdown == 0 { std::mem::take(&mut s.monitors) } else { HashMap::new() };
            let done = s.monitors.is_empty();
            s.watching = !done;
            (done, expired)
        });
        abandoned.into_values().for_each(disconnect);
        if done {
            return;
        }
    }
}

fn signal(mode: Mode, divider: u32) -> SignalInfo {
    let size = Region { width: mode.width, height: mode.height };
    SignalInfo {
        pixelRate: u64::from(refreshRate) * u64::from(mode.width) * u64::from(mode.height),
        horizontal: Rational { numerator: refreshRate * mode.height, denominator: 1 },
        vertical: Rational { numerator: refreshRate, denominator: 1 },
        active: size,
        total: size,
        // 视频标准「其他」。
        standard: 255 | divider << 16,
        // 逐行扫描
        scanline: 1,
    }
}

/// 按描述里的屏幕身份取出登记的模式。
unsafe fn modesOf(description: &MonitorDescription) -> Option<Vec<Mode>> {
    if description.data.is_null() || (description.length as usize) < edid::length {
        return None;
    }
    let data = unsafe {
        std::slice::from_raw_parts(description.data.cast::<u8>(), description.length as usize)
    };
    let serial = edid::serial(data)?;
    withState(|s| s.monitors.get(&serial).map(|monitor| monitor.modes.clone()))
}

/// 系统先以容量 0 询问数量，再带缓冲取内容。
unsafe fn fill<T>(items: impl ExactSizeIterator<Item = T>, buffer: *mut T, capacity: u32) -> NTSTATUS {
    if capacity == 0 {
        return STATUS_SUCCESS;
    }
    if (capacity as usize) < items.len() || buffer.is_null() {
        return STATUS_BUFFER_TOO_SMALL;
    }
    for (index, item) in items.enumerate() {
        unsafe { buffer.add(index).write(item) };
    }
    STATUS_SUCCESS
}

unsafe extern "C" fn parseDescription(input: *const ParseIn, output: *mut ParseOut) -> NTSTATUS {
    let input = unsafe { &*input };
    let Some(modes) = (unsafe { modesOf(&input.description) }) else {
        return STATUS_INVALID_PARAMETER;
    };
    unsafe { output.write(ParseOut { count: modes.len() as u32, preferred: 0 }) };
    // 来源：显示器描述。
    let items = modes
        .iter()
        .map(|&mode| MonitorMode { origin: 1, signal: signal(mode, 0), ..MonitorMode::new() });
    unsafe { fill(items, input.modes, input.capacity) }
}

unsafe extern "C" fn targetModes(_monitor: Handle, input: *const TargetsIn, count: *mut u32) -> NTSTATUS {
    let input = unsafe { &*input };
    let Some(modes) = (unsafe { modesOf(&input.description) }) else {
        return STATUS_INVALID_PARAMETER;
    };
    unsafe { count.write(modes.len() as u32) };
    let items = modes.iter().map(|&mode| TargetMode { signal: signal(mode, 1), ..TargetMode::new() });
    unsafe { fill(items, input.modes, input.capacity) }
}

/// 只用于没有 EDID 的显示器，这里不会出现。
unsafe extern "C" fn defaultModes(_monitor: Handle, _input: *const c_void, _output: *mut ParseOut) -> NTSTATUS {
    STATUS_NOT_IMPLEMENTED
}

unsafe extern "C" fn commitModes(_adapter: Handle, _input: *const c_void) -> NTSTATUS {
    STATUS_SUCCESS
}

unsafe extern "C" fn assignSwapChain(monitor: Handle, input: *const SwapChainIn) -> NTSTATUS {
    let input = unsafe { &*input };
    // 先停掉旧的，再接新的。
    let previous = lock(&drains).get_or_insert_default().remove(&(monitor as usize));
    drop(previous);
    match Drain::start(input.swapChain, input.frameReady, input.adapter) {
        Ok(drain) => {
            lock(&drains).get_or_insert_default().insert(monitor as usize, drain);
            STATUS_SUCCESS
        }
        Err(_) => STATUS_INSUFFICIENT_RESOURCES,
    }
}

unsafe extern "C" fn unassignSwapChain(monitor: Handle) -> NTSTATUS {
    let drain = lock(&drains).get_or_insert_default().remove(&(monitor as usize));
    drop(drain);
    STATUS_SUCCESS
}

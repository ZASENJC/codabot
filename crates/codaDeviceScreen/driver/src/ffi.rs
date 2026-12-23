//! UMDF 2.31 与 IddCx 1.4 中用到的那部分接口，字段与 WDK 头文件一致。
//!
//! 框架函数经函数表调用，下标取自 `WdfFuncEnum.h` 与 `IddCxFuncEnum.h`。
use std::ffi::c_void;
use windows::{
    Win32::Foundation::{HANDLE, LUID, NTSTATUS},
    core::{GUID, HRESULT, PCWSTR},
};

/// 框架对象句柄。
pub type Handle = *mut c_void;

/// 按 C 结构体大小填好 `Size` 的零值。只用于全零有效的接口结构体。
macro_rules! sized {
    ($($name:ident),+) => {$(
        impl $name {
            pub fn new() -> Self {
                // SAFETY: 整数、裸指针和可空回调的全零值均有效。
                let mut value: Self = unsafe { std::mem::zeroed() };
                value.size = size_of::<Self>() as u32;
                value
            }
        }
    )+};
}

sized!(
    DriverConfig, PowerCallbacks, ObjectAttributes, ClientConfig, EndpointVersion, EndpointInfo,
    AdapterCaps, MonitorDescription, MonitorInfo, MonitorMode, TargetMode
);

#[repr(C)]
pub struct DriverConfig {
    pub size: u32,
    pub deviceAdd: Option<unsafe extern "C" fn(Handle, Handle) -> NTSTATUS>,
    pub unload: Option<unsafe extern "C" fn(Handle)>,
    pub flags: u32,
    pub poolTag: u32,
}

#[repr(C)]
pub struct PowerCallbacks {
    pub size: u32,
    pub d0Entry: Option<unsafe extern "C" fn(Handle, i32) -> NTSTATUS>,
    pub others: [usize; 16],
}

#[repr(C)]
pub struct ObjectAttributes {
    pub size: u32,
    cleanup: usize,
    destroy: usize,
    pub executionLevel: i32,
    pub synchronizationScope: i32,
    parent: usize,
    contextSize: usize,
    contextType: usize,
}

impl ObjectAttributes {
    /// 执行级别与同步范围继承自父对象。
    pub fn inherited() -> Self {
        Self { executionLevel: 1, synchronizationScope: 1, ..Self::new() }
    }
}

#[repr(C)]
pub struct ClientConfig {
    pub size: u32,
    pub ioControl: Option<unsafe extern "C" fn(Handle, Handle, usize, usize, u32)>,
    pub parseDescription:
        Option<unsafe extern "C" fn(*const ParseIn, *mut ParseOut) -> NTSTATUS>,
    pub initFinished: Option<unsafe extern "C" fn(Handle, *const NTSTATUS) -> NTSTATUS>,
    pub commitModes: Option<unsafe extern "C" fn(Handle, *const c_void) -> NTSTATUS>,
    pub defaultModes: Option<unsafe extern "C" fn(Handle, *const c_void, *mut ParseOut) -> NTSTATUS>,
    pub targetModes: Option<unsafe extern "C" fn(Handle, *const TargetsIn, *mut u32) -> NTSTATUS>,
    pub assignSwapChain: Option<unsafe extern "C" fn(Handle, *const SwapChainIn) -> NTSTATUS>,
    pub unassignSwapChain: Option<unsafe extern "C" fn(Handle) -> NTSTATUS>,
    pub others: [usize; 12],
}

#[repr(C)]
pub struct EndpointVersion {
    pub size: u32,
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub sku: u64,
}

#[repr(C)]
pub struct EndpointInfo {
    pub size: u32,
    pub transmission: u32,
    pub friendlyName: PCWSTR,
    pub modelName: PCWSTR,
    pub manufacturerName: PCWSTR,
    pub hardwareVersion: *const EndpointVersion,
    pub firmwareVersion: *const EndpointVersion,
    pub gammaSupport: u32,
}

#[repr(C)]
pub struct AdapterCaps {
    pub size: u32,
    pub flags: u32,
    pub maxPipelineRate: u64,
    pub maxMonitors: u32,
    pub endpoint: EndpointInfo,
    pub staticReencodeFrames: u32,
}

#[repr(C)]
pub struct AdapterInitIn {
    pub device: Handle,
    pub caps: *const AdapterCaps,
    pub attributes: *const ObjectAttributes,
}

#[repr(C)]
pub struct MonitorDescription {
    pub size: u32,
    /// 1 表示 EDID
    pub kind: u32,
    pub length: u32,
    pub data: *const c_void,
}

#[repr(C)]
pub struct MonitorInfo {
    pub size: u32,
    pub technology: i32,
    pub connector: u32,
    pub description: MonitorDescription,
    pub container: GUID,
}

#[repr(C)]
pub struct MonitorCreateIn {
    pub attributes: *const ObjectAttributes,
    pub info: *const MonitorInfo,
}

#[repr(C)]
#[derive(Default)]
pub struct ArrivalOut {
    pub adapter: LUID,
    pub target: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rational {
    pub numerator: u32,
    pub denominator: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Region {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SignalInfo {
    pub pixelRate: u64,
    pub horizontal: Rational,
    pub vertical: Rational,
    pub active: Region,
    pub total: Region,
    /// 低 16 位为视频标准，其后 6 位为刷新率除数
    pub standard: u32,
    pub scanline: i32,
}

#[repr(C)]
pub struct MonitorMode {
    pub size: u32,
    pub origin: u32,
    pub signal: SignalInfo,
}

#[repr(C)]
pub struct TargetMode {
    pub size: u32,
    pub signal: SignalInfo,
    pub bandwidth: u64,
}

#[repr(C)]
pub struct ParseIn {
    pub description: MonitorDescription,
    pub capacity: u32,
    pub modes: *mut MonitorMode,
}

#[repr(C)]
pub struct ParseOut {
    pub count: u32,
    pub preferred: u32,
}

#[repr(C)]
pub struct TargetsIn {
    pub description: MonitorDescription,
    pub capacity: u32,
    pub modes: *mut TargetMode,
}

#[repr(C)]
pub struct SwapChainIn {
    pub swapChain: Handle,
    pub frameReady: HANDLE,
    pub adapter: LUID,
}

#[repr(C)]
pub struct Buffer {
    size: u32,
    frame: u32,
    dirtyRects: u32,
    moveRegions: u32,
    protected: i32,
    presentTime: u64,
    /// 调用方持有的画面，用完须释放
    pub surface: *mut c_void,
}

type Function = unsafe extern "C" fn();

unsafe extern "C" {
    static WdfFunctions_02031: *const Function;
    static WdfDriverGlobals: Handle;
    static IddFunctions: [Function; 24];
    static IddDriverGlobals: Handle;
}

/// 绑定框架时读取：运行所需的最低次版本。UMDF 的同名变量由 `iddcxstub` 提供。
#[unsafe(no_mangle)]
static IddMinimumVersionRequired: u32 = 4;

/// 为函数表中的一项生成同签名的包装，首个参数固定为框架全局数据。
macro_rules! imports {
    ($table:expr, $globals:expr; $($index:literal $name:ident($($arg:ident: $kind:ty),*) $(-> $out:ty)?;)+) => {$(
        pub unsafe fn $name($($arg: $kind),*) $(-> $out)? {
            // SAFETY: 框架在 `DriverEntry` 之前填好函数表，签名与下标取自 WDK 头文件。
            unsafe {
                let function: unsafe extern "C" fn(Handle, $($kind),*) $(-> $out)? =
                    std::mem::transmute(*$table.add($index));
                function($globals, $($arg),*)
            }
        }
    )+};
}

imports! { WdfFunctions_02031, WdfDriverGlobals;
    19 setPowerCallbacks(init: Handle, callbacks: *const PowerCallbacks);
    25 createDevice(init: *mut Handle, attributes: *const ObjectAttributes, device: *mut Handle) -> NTSTATUS;
    27 createInterface(device: Handle, class: *const GUID, reference: *const c_void) -> NTSTATUS;
    57 createDriver(object: Handle, registry: Handle, attributes: *const ObjectAttributes, config: *const DriverConfig, driver: *mut Handle) -> NTSTATUS;
    129 deleteObject(object: Handle);
    164 completeRequest(request: Handle, status: NTSTATUS, length: usize);
    168 inputBuffer(request: Handle, minimum: usize, buffer: *mut *mut c_void, length: *mut usize) -> NTSTATUS;
    169 outputBuffer(request: Handle, minimum: usize, buffer: *mut *mut c_void, length: *mut usize) -> NTSTATUS;
}

imports! { (&raw const IddFunctions).cast::<Function>(), IddDriverGlobals;
    0 configureDevice(init: Handle, config: *const ClientConfig) -> NTSTATUS;
    1 initializeDevice(device: Handle) -> NTSTATUS;
    2 initializeAdapter(input: *const AdapterInitIn, adapter: *mut Handle) -> NTSTATUS;
    3 createMonitor(adapter: Handle, input: *const MonitorCreateIn, monitor: *mut Handle) -> NTSTATUS;
    4 monitorArrival(monitor: Handle, output: *mut ArrivalOut) -> NTSTATUS;
    5 monitorDeparture(monitor: Handle) -> NTSTATUS;
    10 setSwapChainDevice(swapChain: Handle, device: *const *mut c_void) -> HRESULT;
    11 acquireBuffer(swapChain: Handle, output: *mut Buffer) -> HRESULT;
    14 finishFrame(swapChain: Handle) -> HRESULT;
}

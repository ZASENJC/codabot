//! 取走系统送来的画面并立即归还。画面由远控软件自行截取，这里不使用，但不取走系统会停止刷新。
use crate::ffi::{self, Buffer, Handle};
use std::{ffi::c_void, thread::JoinHandle};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HMODULE, LUID, WAIT_OBJECT_0},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device},
            Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory4},
        },
        System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects},
    },
    core::{HRESULT, IUnknown, Interface, Result},
};

/// `E_PENDING`：还没有新画面。
const pending: HRESULT = HRESULT(0x8000_000a_u32 as i32);

pub struct Drain {
    stop: HANDLE,
    thread: Option<JoinHandle<()>>,
}

// SAFETY: 事件句柄可跨线程使用。
unsafe impl Send for Drain {}

struct Job {
    swapChain: Handle,
    frameReady: HANDLE,
    stop: HANDLE,
    adapter: LUID,
}

// SAFETY: 交换链与事件句柄由框架保证可跨线程使用。
unsafe impl Send for Job {}

impl Drain {
    pub fn start(swapChain: Handle, frameReady: HANDLE, adapter: LUID) -> Result<Self> {
        let stop = unsafe { CreateEventW(None, true, false, None)? };
        let job = Job { swapChain, frameReady, stop, adapter };
        let thread = std::thread::spawn(move || {
            let job = job;
            // 失败时删除交换链，系统会重新分配一条。
            let _ = unsafe { run(&job) };
            unsafe { ffi::deleteObject(job.swapChain) };
        });
        Ok(Self { stop, thread: Some(thread) })
    }
}

impl Drop for Drain {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            let _ = CloseHandle(self.stop);
        }
    }
}

unsafe fn run(job: &Job) -> Result<()> {
    unsafe {
        let device = createDevice(job.adapter)?;
        let raw: *mut c_void = device.as_raw();
        ffi::setSwapChainDevice(job.swapChain, &raw).ok()?;
        loop {
            let mut buffer: Buffer = std::mem::zeroed();
            let result = ffi::acquireBuffer(job.swapChain, &mut buffer);
            let timeout = if result == pending {
                16
            } else {
                result.ok()?;
                if !buffer.surface.is_null() {
                    drop(IUnknown::from_raw(buffer.surface));
                }
                ffi::finishFrame(job.swapChain).ok()?;
                0
            };
            // 停止信号排在前面：画面连续到来时也要能及时退出。
            if WaitForMultipleObjects(&[job.stop, job.frameReady], false, timeout) == WAIT_OBJECT_0 {
                return Ok(());
            }
        }
    }
}

unsafe fn createDevice(adapter: LUID) -> Result<IDXGIDevice> {
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
        let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(adapter)?;
        let mut device: Option<ID3D11Device> = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        device.ok_or_else(windows::core::Error::empty)?.cast()
    }
}

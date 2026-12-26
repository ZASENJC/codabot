//! 运行时加载 libpipewire-0.3 的稳定 C ABI。工作进程不连接默认服务器，
//! 仅消费 Portal 返回的 FD 与单个共享源。监听器与回调数据存活到事件循环停止。
use super::{CapturePoll, CapturedFrame, revoked};
use libloading::Library;
use std::{
    cell::UnsafeCell,
    ffi::{CStr, CString, c_char, c_void},
    os::fd::{IntoRawFd, OwnedFd},
    ptr::{null, null_mut},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicPtr, Ordering},
    },
    time::{Duration, Instant},
};

const missing: &str = "Wayland 共享需要系统提供 libpipewire-0.3.so.0。";
const invalidFormat: &str = "PipeWire 未协商到受支持的 CPU 可读 RGB 画面。";
const invalidBuffer: &str = "PipeWire 返回的画面缓冲区无效。";
const pwStateUnconnected: i32 = 0;
const unconnectedGrace: Duration = Duration::from_secs(1);
type Handle = *mut c_void;
type Params = *const *const u32;

macro_rules! pipewireApi {
    ($($symbol:ident: $sig:ty),+ $(,)?) => {
        struct Api {
            _library: Library,
            $($symbol: $sig),+
        }

        impl Api {
            unsafe fn load() -> Result<Self, libloading::Error> {
                // 仅加载系统管线库，符号签名以 PipeWire 0.3 公开头文件为准。
                let library = unsafe { Library::new("libpipewire-0.3.so.0")? };
                Ok(Self {
                    $($symbol: unsafe { *library.get::<$sig>(stringify!($symbol).as_bytes())? },)+
                    _library: library,
                })
            }
        }
    };
}

pipewireApi! {
    pw_init: unsafe extern "C" fn(*mut i32, *mut *mut *mut c_char),
    pw_thread_loop_new: unsafe extern "C" fn(*const c_char, *const c_void) -> Handle,
    pw_thread_loop_get_loop: unsafe extern "C" fn(Handle) -> Handle,
    pw_thread_loop_start: unsafe extern "C" fn(Handle) -> i32,
    pw_thread_loop_stop: unsafe extern "C" fn(Handle),
    pw_thread_loop_destroy: unsafe extern "C" fn(Handle),
    pw_context_new: unsafe extern "C" fn(Handle, Handle, usize) -> Handle,
    pw_context_destroy: unsafe extern "C" fn(Handle),
    pw_context_connect_fd: unsafe extern "C" fn(Handle, i32, Handle, usize) -> Handle,
    pw_core_disconnect: unsafe extern "C" fn(Handle) -> i32,
    pw_properties_new_string: unsafe extern "C" fn(*const c_char) -> Handle,
    pw_stream_new: unsafe extern "C" fn(Handle, *const c_char, Handle) -> Handle,
    pw_stream_destroy: unsafe extern "C" fn(Handle),
    pw_stream_add_listener: unsafe extern "C" fn(Handle, Handle, *const StreamEvents, Handle),
    pw_stream_connect: unsafe extern "C" fn(Handle, i32, u32, u32, Params, u32) -> i32,
    pw_stream_update_params: unsafe extern "C" fn(Handle, Params, u32) -> i32,
    pw_stream_dequeue_buffer: unsafe extern "C" fn(Handle) -> *mut PwBuffer,
    pw_stream_queue_buffer: unsafe extern "C" fn(Handle, *mut PwBuffer) -> i32,
}

fn api() -> Result<&'static Api, String> {
    static library: OnceLock<Option<Api>> = OnceLock::new();
    library
        .get_or_init(|| unsafe { Api::load().ok() })
        .as_ref()
        .ok_or_else(|| missing.into())
}

pub(super) fn probe() -> Result<(), String> {
    api().map(|_| ())
}

// pw_stream_events v0。未订阅的回调只占对应的空函数指针槽。
type Empty = Option<unsafe extern "C" fn()>;
#[repr(C)]
struct StreamEvents {
    version: u32,
    destroy: Empty,
    state: unsafe extern "C" fn(Handle, i32, i32, *const c_char),
    controlInfo: Empty,
    ioChanged: Empty,
    param: unsafe extern "C" fn(Handle, u32, *const u32),
    addBuffer: Empty,
    removeBuffer: Empty,
    process: unsafe extern "C" fn(Handle),
    drained: Empty,
    command: Empty,
    triggerDone: Empty,
}

static events: StreamEvents = StreamEvents {
    version: 0,
    destroy: None,
    state: stateChanged,
    controlInfo: None,
    ioChanged: None,
    param: paramChanged,
    addBuffer: None,
    removeBuffer: None,
    process,
    drained: None,
    command: None,
    triggerDone: None,
};

// 只读取 pw_buffer 的首个字段，嵌套结构为 spa/buffer/buffer.h 定义的固定布局。
#[repr(C)]
struct PwBuffer {
    buffer: *const SpaBuffer,
}
#[repr(C)]
struct SpaBuffer {
    metaCount: u32,
    dataCount: u32,
    metas: Handle,
    data: *const SpaData,
}
#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapOffset: u32,
    maxSize: u32,
    data: *const u8,
    chunk: *const SpaChunk,
}
#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

// SPA POD 按本机字节序编码。对象头、属性和基础类型均以 8 字节为边界。
#[repr(align(8))]
struct Pod<const N: usize>([u32; N]);
const spaObject: u32 = 15;
const spaFormat: u32 = 0x40003;
const videoFormat: u32 = 0x20001;
const videoSize: u32 = 0x20003;
const rgbx: u32 = 7;
const bgrx: u32 = 8;
const rgba: u32 = 11;
const bgra: u32 = 12;

#[rustfmt::skip]
fn rawVideo(color: u32) -> Pod<50> {
    Pod([
        192, spaObject, spaFormat, 3, // EnumFormat
        1, 0, 4, 3, 2, 0, // mediaType: video
        2, 0, 4, 3, 1, 0, // mediaSubtype: raw
        videoFormat, 0, 4, 3, color, 0,
        videoSize, 0, 40, 19, 1, 0, 8, 10, 1920, 1080, 64, 64, 16384, 16384,
        0x20004, 0, 40, 19, 1, 0, 8, 11, 30, 1, 0, 1, 240, 1, // framerate
    ])
}

#[derive(Clone, Copy)]
struct Format {
    width: u32,
    height: u32,
    swap: bool,
}

impl Format {
    // PipeWire 在 param_changed 回调期间保证传入完整 POD，按其声明的长度读属性。
    unsafe fn fromPod(pod: *const u32) -> Option<Self> {
        let bytes = unsafe { *pod } as usize;
        if !(8..=65536).contains(&bytes) || !bytes.is_multiple_of(4) {
            return None;
        }
        let values = unsafe { std::slice::from_raw_parts(pod, bytes / 4 + 2) };
        if values[1] != spaObject || values[2] != spaFormat {
            return None;
        }
        let mut fields = &values[4..];
        let mut color = None;
        let mut size = None;
        while !fields.is_empty() {
            if fields.len() < 4 {
                return None;
            }
            let len = fields[2] as usize;
            let body = fields.get(4..4 + len / 4)?;
            // spa_pod_object_fixate 可能保留 Choice 包装，None 表示首值已确定。
            let (kind, value) = match (fields[3], body) {
                (19, &[0, _, bytes, kind, ref values @ ..]) if bytes.is_multiple_of(4) => {
                    (kind, values.get(..bytes as usize / 4)?)
                }
                (kind, value) => (kind, value),
            };
            match (fields[0], kind, value) {
                (videoFormat, 3, &[v]) => color = Some(v),
                (videoSize, 10, &[w, h]) => size = Some((w, h)),
                _ => {}
            }
            fields = fields.get(4 + len.div_ceil(8) * 2..)?;
        }
        let (width, height) = size?;
        if !(64..=16384).contains(&width)
            || !(64..=16384).contains(&height)
            || u64::from(width) * u64::from(height) > 33_554_432
        {
            return None;
        }
        let swap = match color? {
            rgbx | rgba => true,
            bgrx | bgra => false,
            _ => return None,
        };
        Some(Self {
            width,
            height,
            swap,
        })
    }

    // 只在 dequeue 到 queue 之间读取已映射的有效行，跳过行间填充，绝不映射 DMA-BUF。
    unsafe fn copy(&self, buffer: &PwBuffer) -> Result<Option<Vec<u8>>, &'static str> {
        let spa = unsafe { buffer.buffer.as_ref() }.ok_or(invalidBuffer)?;
        if spa.dataCount != 1 {
            return Err(invalidBuffer);
        }
        let plane = unsafe { spa.data.as_ref() }.ok_or(invalidBuffer)?;
        let chunk = unsafe { plane.chunk.as_ref() }.ok_or(invalidBuffer)?;
        if chunk.flags & 1 != 0 {
            return Ok(None);
        }
        if chunk.flags & 2 != 0 {
            // SPA_CHUNK_FLAG_EMPTY 表示空白画面，不允许继续显示缓存的旧画面。
            return Ok(Some(vec![
                0;
                self.width as usize * self.height as usize * 4
            ]));
        }
        if chunk.size == 0 {
            return Ok(None);
        }
        if !matches!(plane.kind, 1 | 2) || plane.data.is_null() || plane.maxSize == 0 {
            return Err(invalidFormat);
        }
        let offset = (chunk.offset % plane.maxSize) as usize;
        let row = self.width as usize * 4;
        let rows = self.height as usize;
        let stride = usize::try_from(chunk.stride).map_err(|_| invalidBuffer)?;
        let span = (rows - 1)
            .checked_mul(stride)
            .and_then(|v| v.checked_add(row))
            .ok_or(invalidBuffer)?;
        if stride < row || span > chunk.size as usize || span > plane.maxSize as usize - offset {
            return Err(invalidBuffer);
        }
        let mut pixels = Vec::with_capacity(row * rows);
        for y in 0..rows {
            let data =
                unsafe { std::slice::from_raw_parts(plane.data.add(offset + y * stride), row) };
            pixels.extend_from_slice(data);
        }
        if self.swap {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        Ok(Some(pixels))
    }
}

#[derive(Default)]
struct Pending {
    format: Option<Format>,
    lastSize: Option<(u32, u32)>,
    modeChanged: Option<(u32, u32)>,
    unconnectedSince: Option<Instant>,
    frame: Option<CapturedFrame>,
    error: Option<&'static str>,
    sequence: u64,
}

struct Source {
    api: &'static Api,
    stream: AtomicPtr<c_void>,
    live: Arc<AtomicBool>,
    pending: Mutex<Pending>,
    ready: Condvar,
}

impl Source {
    fn fail(&self, cause: &'static str) {
        self.live.store(false, Ordering::Release);
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.frame = None;
        pending.modeChanged = None;
        pending.error.get_or_insert(cause);
        self.ready.notify_one();
    }
}

// 所有回调均在 PipeWire 事件线程上执行，未开启 RT_PROCESS。
unsafe extern "C" fn stateChanged(data: Handle, old: i32, state: i32, error: *const c_char) {
    let source = unsafe { &*data.cast::<Source>() };
    if state < 0 {
        let detail = if error.is_null() {
            ""
        } else {
            unsafe { CStr::from_ptr(error) }.to_str().unwrap_or("")
        };
        if detail.is_empty() {
            crate::diagStderr(format_args!("[codaRemoteDesktop] PipeWire 流进入错误状态 (old={old}, state={state})"));
        } else {
            crate::diagStderr(format_args!(
                "[codaRemoteDesktop] PipeWire 流进入错误状态 (old={old}, state={state}): {detail}"
            ));
        }
        source.fail(revoked);
        return;
    }
    if state == pwStateUnconnected {
        if old != pwStateUnconnected {
            if !source.live.load(Ordering::Acquire) {
                source.fail(revoked);
            } else {
                let mut pending = source.pending.lock().unwrap_or_else(|e| e.into_inner());
                pending.unconnectedSince.get_or_insert_with(Instant::now);
                source.ready.notify_one();
            }
        }
        return;
    }
    // CONNECTING(1)、PAUSED(2)（含 STREAMING(3) -> PAUSED(2) 瞬态暂停）与 STREAMING(3) 均等待恢复或继续推流，不判定为吊销。
    source
        .pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .unconnectedSince = None;
}

unsafe extern "C" fn paramChanged(data: Handle, id: u32, pod: *const u32) {
    if id != 4 {
        return;
    }
    let source = unsafe { &*data.cast::<Source>() };
    if pod.is_null() {
        // PipeWire 格式重协商的标准前导通知：清空当前格式，等待下一次有效格式通知，不判定为吊销。
        let mut pending = source.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.format = None;
        pending.frame = None;
        return;
    }
    let Some(format) = (unsafe { Format::fromPod(pod) }) else {
        return source.fail(invalidFormat);
    };
    let mut pending = source.pending.lock().unwrap_or_else(|e| e.into_inner());
    let sizeChanged = pending
        .lastSize
        .is_some_and(|(w, h)| w != format.width || h != format.height);
    if sizeChanged {
        crate::diagStderr(format_args!(
            "[codaRemoteDesktop] PipeWire 画面尺寸重协商为 {}x{}，通知重建编码管线",
            format.width, format.height
        ));
        pending.modeChanged = Some((format.width, format.height));
        pending.frame = None;
    }
    pending.lastSize = Some((format.width, format.height));
    pending.format = Some(format);
    drop(pending);
    // SPA_PARAM_Buffers.dataType 为 Flags(Int)，只接受 MemPtr 或 MemFd。
    let buffers = Pod([
        48,
        spaObject,
        0x40004,
        5,
        6,
        0,
        20,
        19,
        4,
        0,
        4,
        4,
        (1 << 1) | (1 << 2),
        0,
    ]);
    let params = buffers.0.as_ptr();
    if unsafe {
        (source.api.pw_stream_update_params)(source.stream.load(Ordering::Acquire), &params, 1)
    } < 0
    {
        source.fail(invalidFormat);
        return;
    }
    if sizeChanged {
        source.ready.notify_one();
    }
}

unsafe extern "C" fn process(data: Handle) {
    let source = unsafe { &*data.cast::<Source>() };
    let stream = source.stream.load(Ordering::Acquire);
    let buffer = unsafe { (source.api.pw_stream_dequeue_buffer)(stream) };
    let Some(current) = (unsafe { buffer.as_ref() }) else {
        return;
    };
    let capturedAt = Instant::now();
    let format = source
        .pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .format;
    let copied = if source.live.load(Ordering::Acquire) {
        format.map(|f| (f, unsafe { f.copy(current) }))
    } else {
        None
    };
    if unsafe { (source.api.pw_stream_queue_buffer)(stream, buffer) } < 0 {
        return source.fail(revoked);
    }
    match copied {
        Some((f, Ok(Some(pixels)))) => {
            let mut pending = source.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending
                .format
                .is_some_and(|cur| cur.width == f.width && cur.height == f.height)
            {
                pending.sequence = pending.sequence.wrapping_add(1);
                pending.frame = Some(CapturedFrame {
                    width: f.width,
                    height: f.height,
                    stride: f.width * 4,
                    bgra: pixels,
                    capturedAt,
                    seq: pending.sequence,
                    isDxgi: false,
                });
                source.ready.notify_one();
            }
        }
        Some((_, Err(cause))) => source.fail(cause),
        _ => {}
    }
}

pub(super) struct Stream {
    eventLoop: Handle,
    running: bool,
    context: Handle,
    core: Handle,
    stream: Handle,
    // spa_hook 依次存放 link 双指针、callbacks 双指针、removed 和 priv。
    hook: Box<UnsafeCell<[usize; 6]>>,
    source: Arc<Source>,
}

impl Stream {
    pub(super) fn open(
        fd: OwnedFd,
        node: u32,
        serial: Option<u64>,
        live: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let api = api()?;
        let mut properties = "media.type=Video media.category=Capture media.role=Screen".to_owned();
        if let Some(serial) = serial {
            properties.push_str(&format!(" target.object={serial}"));
        }
        let properties = CString::new(properties).map_err(|_| invalidFormat)?;
        let name = c"Coda Bot";
        let mut owner = Self {
            eventLoop: null_mut(),
            running: false,
            context: null_mut(),
            core: null_mut(),
            stream: null_mut(),
            hook: Box::new(UnsafeCell::new([0; 6])),
            source: Arc::new(Source {
                api,
                stream: AtomicPtr::new(null_mut()),
                live,
                pending: Mutex::new(Pending::default()),
                ready: Condvar::new(),
            }),
        };
        // 启动线程前完成构造。connect_fd 接管受限 FD，失败或断开都会关闭，
        // stream_new 接管 properties，销毁时不可再次释放任一资源。
        unsafe {
            (api.pw_init)(null_mut(), null_mut());
            owner.eventLoop = (api.pw_thread_loop_new)(name.as_ptr(), null());
            if owner.eventLoop.is_null() {
                return Err("无法创建 PipeWire 事件循环。".into());
            }
            let eventLoop = (api.pw_thread_loop_get_loop)(owner.eventLoop);
            owner.context = (api.pw_context_new)(eventLoop, null_mut(), 0);
            if owner.context.is_null() {
                return Err("无法创建 PipeWire 上下文。".into());
            }
            owner.core =
                (api.pw_context_connect_fd)(owner.context, fd.into_raw_fd(), null_mut(), 0);
            if owner.core.is_null() {
                return Err("无法连接门户授权的 PipeWire 服务。".into());
            }
            let props = (api.pw_properties_new_string)(properties.as_ptr());
            if props.is_null() {
                return Err(invalidFormat.into());
            }
            owner.stream = (api.pw_stream_new)(owner.core, name.as_ptr(), props);
            if owner.stream.is_null() {
                return Err("无法创建 PipeWire 共享流。".into());
            }
            owner.source.stream.store(owner.stream, Ordering::Release);
            (api.pw_stream_add_listener)(
                owner.stream,
                owner.hook.get().cast(),
                &events,
                Arc::as_ptr(&owner.source).cast_mut().cast(),
            );
            let formats = [bgrx, bgra, rgbx, rgba].map(rawVideo);
            let params = formats.each_ref().map(|pod| pod.0.as_ptr());
            // INPUT | AUTOCONNECT | MAP_BUFFERS | DONT_RECONNECT。新版门户优先使用不可复用的 serial。
            let target = if serial.is_some() { u32::MAX } else { node };
            if (api.pw_stream_connect)(
                owner.stream,
                0,
                target,
                1 | 4 | 128,
                params.as_ptr(),
                params.len() as u32,
            ) < 0
            {
                return Err("无法订阅指定的 PipeWire 共享流。".into());
            }
            if (api.pw_thread_loop_start)(owner.eventLoop) < 0 {
                return Err("无法启动 PipeWire 事件循环。".into());
            }
            owner.running = true;
        }
        Ok(owner)
    }

    pub(super) fn next(&mut self, timeout: Duration) -> Result<CapturePoll, String> {
        let pending = self
            .source
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (mut pending, _) = self
            .source
            .ready
            .wait_timeout_while(pending, timeout, |p| {
                p.frame.is_none()
                    && p.modeChanged.is_none()
                    && p.error.is_none()
                    && !p
                        .unconnectedSince
                        .is_some_and(|since| since.elapsed() >= unconnectedGrace)
                    && self.source.live.load(Ordering::Acquire)
            })
            .unwrap_or_else(|e| e.into_inner());
        if let Some(error) = pending.error {
            return Err(error.into());
        }
        if !self.source.live.load(Ordering::Acquire) {
            return Err(revoked.into());
        }
        if let Some(since) = pending.unconnectedSince
            && since.elapsed() >= unconnectedGrace
        {
            self.source.live.store(false, Ordering::Release);
            pending.error.get_or_insert(revoked);
            return Err(revoked.into());
        }
        if let Some((width, height)) = pending.modeChanged.take() {
            if pending
                .frame
                .as_ref()
                .is_some_and(|f| f.width != width || f.height != height)
            {
                pending.frame = None;
            }
            return Ok(CapturePoll::ModeChanged { width, height });
        }
        Ok(pending
            .frame
            .take()
            .map_or(CapturePoll::Unchanged, CapturePoll::Frame))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.source.live.store(false, Ordering::Release);
        let api = self.source.api;
        // 停止并等待回调返回，再按引用顺序销毁对象，最后释放监听器内存。
        unsafe {
            if self.running {
                (api.pw_thread_loop_stop)(self.eventLoop);
            }
            if !self.stream.is_null() {
                (api.pw_stream_destroy)(self.stream);
            }
            if !self.core.is_null() {
                (api.pw_core_disconnect)(self.core);
            }
            if !self.context.is_null() {
                (api.pw_context_destroy)(self.context);
            }
            if !self.eventLoop.is_null() {
                (api.pw_thread_loop_destroy)(self.eventLoop);
            }
        }
    }
}

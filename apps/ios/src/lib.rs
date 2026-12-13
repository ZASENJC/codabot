//! UIKit 和手机 Rust 宿主之间的进程内桥。请求和响应只在调用期间借用对方的内存。
#![allow(non_snake_case, non_upper_case_globals)]

use axum::{
    body::{Body, Bytes},
    http::{Method, Request, Uri, header},
};
use coda_core::storage::{DataRoots, TrustedLayout};
use coda_runtime::mobile::{MobileHost, MobileHostConfig, MobilePlatformBridge};
use http_body_util::BodyExt;
use serde::Deserialize;
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::{runtime::Runtime, sync::mpsc};
use tokio_util::sync::CancellationToken;

struct Application {
    runtime: Runtime,
    host: Arc<MobileHost>,
}
static application: OnceLock<Application> = OnceLock::new();
static starting: Mutex<()> = Mutex::new(());

struct Platform;
impl MobilePlatformBridge for Platform {
    fn prepareForeground(&self) -> Result<bool, String> {
        Ok(true)
    }

    fn reportActivityCount(&self, _: i32, _: i64, _: bool) {}
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Startup {
    directory: PathBuf,
    version: String,
    device: String,
    name: String,
}

fn start(config: Startup) -> Result<(), String> {
    let _guard = starting.lock().map_err(|_| "初始化已中断")?;
    if application.get().is_some() {
        return Ok(());
    }
    let roots = DataRoots::resolve(TrustedLayout {
        install: &config.directory,
        home: &config.directory,
        dataOverride: None,
        botOverride: None,
        xdgDataHome: None,
        tauriDev: false,
    })
    .map_err(|_| "应用数据目录不可用")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()
        .map_err(|_| "无法初始化异步运行环境")?;
    let host = runtime
        .block_on(MobileHost::startNative(MobileHostConfig {
            dataDir: roots.data,
            botHome: roots.bots,
            webRoot: config.directory.join("static"),
            exportDir: config.directory.join("exports"),
            deviceName: config.name,
            deviceUniqueId: Some(config.device),
            appVersion: config.version,
            initialLifecycleRevision: 0,
            initialAttached: true,
            bridge: Arc::new(Platform),
        }))
        .map_err(|e| e.to_string())?;
    application
        .set(Application { runtime, host })
        .map_err(|_| "宿主已启动".to_owned())
}

type Receive = extern "C" fn(*mut c_void, *const u8, usize);

/// # Safety
/// UIKit 提供有效的 UTF-8 JSON 和同步错误接收器，调用方在后台队列等待启动。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosStart(
    bytes: *const u8,
    count: usize,
    context: *mut c_void,
    receive: Receive,
) -> bool {
    let result = catch_unwind(|| {
        let config = unsafe { read(bytes, count, 16384) }
            .and_then(|data| serde_json::from_slice(data).ok())
            .ok_or_else(|| "启动配置无效".to_owned())?;
        start(config)
    })
    .unwrap_or_else(|_| Err("启动本机服务失败".into()));
    if let Err(e) = result {
        receive(context, e.as_ptr(), e.len());
        return false;
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn codaIosLifecycle(revision: i64, active: bool) {
    let _ = catch_unwind(|| {
        if let Some(app) = application.get() {
            let _scope = app.runtime.enter();
            app.host.setLifecycle(revision, active);
        }
    });
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    method: String,
    path: String,
    device: Option<String>,
    lease: Option<String>,
}

enum Part {
    Headers(u16),
    Data(Bytes),
    End,
}
pub struct Call {
    cancel: CancellationToken,
    receiver: Mutex<mpsc::Receiver<Part>>,
}

unsafe fn read<'a>(data: *const u8, size: usize, limit: usize) -> Option<&'a [u8]> {
    if size == 0 {
        return Some(&[]);
    }
    if data.is_null() || size > limit {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data, size) })
}

fn open(envelope: Envelope, payload: &[u8]) -> Option<Call> {
    let app = application.get()?;
    let uri: Uri = envelope.path.parse().ok()?;
    if uri.scheme().is_some() || uri.authority().is_some() || !uri.path().starts_with("/api/") {
        return None;
    }
    let method = Method::from_bytes(envelope.method.as_bytes()).ok()?;
    if !matches!(
        method,
        Method::GET | Method::POST | Method::PATCH | Method::PUT | Method::DELETE
    ) {
        return None;
    }
    let contentType = if uri.path() == "/api/workspaces/files/write" {
        "application/octet-stream"
    } else {
        "application/json"
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-coda-workspace", "1")
        .header("x-coda-desktop", "1")
        .header(header::CONTENT_TYPE, contentType)
        .header(header::CONTENT_LENGTH, payload.len());
    if let Some(lease) = envelope.lease {
        builder = builder.header("x-coda-lease", lease);
    }
    let request = builder.body(Body::from(payload.to_vec())).ok()?;
    let (tx, rx) = mpsc::channel(8);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    app.runtime.spawn(async move {
        let send = async {
            let response = app
                .host
                .requestNative(request, envelope.device.as_deref())
                .await;
            if tx
                .send(Part::Headers(response.status().as_u16()))
                .await
                .is_err()
            {
                return;
            }
            let mut body = response.into_body();
            while let Some(frame) = body.frame().await {
                let Ok(frame) = frame else { return };
                if let Ok(data) = frame.into_data()
                    && !data.is_empty()
                    && tx.send(Part::Data(data)).await.is_err()
                {
                    return;
                }
            }
            let _ = tx.send(Part::End).await;
        };
        tokio::select! { biased; _ = stop.cancelled() => (), _ = send => () }
    });
    Some(Call {
        cancel,
        receiver: Mutex::new(rx),
    })
}

/// # Safety
/// 两个输入缓冲区在本次调用期间有效。返回的非空指针必须由调用者交给 codaIosClose 一次。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosOpen(
    meta: *const u8,
    size: usize,
    bytes: *const u8,
    count: usize,
) -> *mut Call {
    catch_unwind(|| {
        let envelope = serde_json::from_slice(unsafe { read(meta, size, 65536) }?).ok()?;
        let call = open(envelope, unsafe { read(bytes, count, 100 * 1024 * 1024) }?)?;
        Some(Box::into_raw(Box::new(call)))
    })
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// 指针在读操作完成前保持有效。只在后台调用，receive 必须同步复制数据。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosRead(
    call: *const Call,
    context: *mut c_void,
    receive: Receive,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(call) = (unsafe { call.as_ref() }) else {
            return -1;
        };
        let Ok(mut reader) = call.receiver.lock() else {
            return -1;
        };
        match reader.blocking_recv() {
            Some(Part::Headers(status)) => i32::from(status),
            Some(Part::Data(bytes)) => {
                receive(context, bytes.as_ptr(), bytes.len());
                1
            }
            Some(Part::End) => 0,
            None => -1,
        }
    }))
    .unwrap_or(-1)
}

/// # Safety
/// 调用方在取消期间持有有效引用。取消可以与读操作并发。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosCancel(call: *const Call) {
    if let Some(call) = unsafe { call.as_ref() } {
        call.cancel.cancel();
    }
}

/// # Safety
/// 只在最后一份 Swift 强引用释放、所有读取和取消调用返回后释放一次。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosClose(call: *mut Call) {
    if !call.is_null() {
        let call = unsafe { Box::from_raw(call) };
        call.cancel.cancel();
    }
}

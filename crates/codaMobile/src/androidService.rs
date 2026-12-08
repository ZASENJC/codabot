//! Android 前台服务（`mobileService.kt`）与原生 Rust 宿主生命周期双向 JNI 桥接。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::androidVault::withAndroidRuntime;
use jni::{
    EnvUnowned,
    errors::{Error as JniError, ThrowRuntimeExAndDefault},
    jni_sig, jni_str,
    objects::{JClass, JString, JValue},
    sys::{JNI_FALSE, JNI_TRUE, jboolean, jint, jlong},
};
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

#[derive(Debug, Clone)]
pub struct AndroidHostStartConfig {
    pub runId: i64,
    pub dataDir: PathBuf,
    pub botHome: PathBuf,
    pub exportDir: PathBuf,
    pub webRoot: PathBuf,
    pub deviceName: String,
    pub deviceUniqueId: Option<String>,
    pub appVersion: String,
}

pub trait AndroidHostHandler: Send + Sync + 'static {
    fn startHost(&self, config: AndroidHostStartConfig);
    fn stopHost(&self, runId: i64);
    fn setLifecycle(&self, revision: i64, attached: bool);
    fn onActivityCreated(&self, _activityId: i32) {}
    fn onActivityWebViewReady(&self, _activityId: i32) {}
    fn onActivityDestroyed(&self, _activityId: i32, _changingConfigurations: bool) {}
}

static hostSlot: Mutex<Option<Arc<dyn AndroidHostHandler>>> = Mutex::new(None);
static hostReadySignal: Condvar = Condvar::new();

pub fn registerHostHandler(handler: Arc<dyn AndroidHostHandler>) {
    let mut guard = hostSlot.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(handler);
    hostReadySignal.notify_all();
}

fn waitForHostHandler() -> Option<Arc<dyn AndroidHostHandler>> {
    let mut guard = hostSlot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(handler) = guard.as_ref() {
        return Some(handler.clone());
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while guard.is_none() {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        let (next, timeout) = hostReadySignal
            .wait_timeout(guard, deadline - now)
            .unwrap_or_else(|e| e.into_inner());
        guard = next;
        if timeout.timed_out() {
            break;
        }
    }
    guard.clone()
}

pub fn notifyHostReady(runId: i64, bootstrapUrl: &str) -> Result<(), String> {
    withAndroidRuntime(|env, state| {
        let urlStr = env.new_string(bootstrapUrl)?;
        env.call_static_method(
            &state.serviceClass,
            jni_str!("onHostReady"),
            jni_sig!("(JLjava/lang/String;)V"),
            &[JValue::Long(runId), JValue::from(&urlStr)],
        )?
        .v()
    })
}

pub fn notifyHostError(runId: i64, message: &str) -> Result<(), String> {
    withAndroidRuntime(|env, state| {
        let msgStr = env.new_string(message)?;
        env.call_static_method(
            &state.serviceClass,
            jni_str!("onHostError"),
            jni_sig!("(JLjava/lang/String;)V"),
            &[JValue::Long(runId), JValue::from(&msgStr)],
        )?
        .v()
    })
}

pub fn prepareForeground(runId: i64) -> Result<bool, String> {
    withAndroidRuntime(|env, state| {
        env.call_static_method(
            &state.serviceClass,
            jni_str!("prepareForeground"),
            jni_sig!("(J)Z"),
            &[JValue::Long(runId)],
        )?
        .z()
    })
}

pub fn reportActivityCount(runId: i64, count: i32, revision: i64, acceptingWork: bool) {
    let _ = withAndroidRuntime(|env, state| {
        env.call_static_method(
            &state.serviceClass,
            jni_str!("reportActivityCount"),
            jni_sig!("(JIJZ)V"),
            &[
                JValue::Long(runId),
                JValue::Int(count),
                JValue::Long(revision),
                JValue::Bool(if acceptingWork { JNI_TRUE } else { JNI_FALSE }),
            ],
        )?
        .v()
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_coda_mobile_tauri_mobileService_nativeStartHost<'caller>(
    mut unownedEnv: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    runId: jlong,
    dataDir: JString<'caller>,
    botHome: JString<'caller>,
    exportDir: JString<'caller>,
    webRoot: JString<'caller>,
    deviceName: JString<'caller>,
    deviceUniqueId: JString<'caller>,
    appVersion: JString<'caller>,
) {
    let parsed: Option<AndroidHostStartConfig> = unownedEnv
        .with_env(|env| -> Result<Option<AndroidHostStartConfig>, JniError> {
            let uniqueId = if deviceUniqueId.is_null() {
                None
            } else {
                let raw = deviceUniqueId.try_to_string(env)?;
                let trimmed = raw.trim().to_owned();
                (!trimmed.is_empty()).then_some(trimmed)
            };
            Ok(Some(AndroidHostStartConfig {
                runId,
                dataDir: PathBuf::from(dataDir.try_to_string(env)?),
                botHome: PathBuf::from(botHome.try_to_string(env)?),
                exportDir: PathBuf::from(exportDir.try_to_string(env)?),
                webRoot: PathBuf::from(webRoot.try_to_string(env)?),
                deviceName: deviceName.try_to_string(env)?,
                deviceUniqueId: uniqueId,
                appVersion: appVersion.try_to_string(env)?,
            }))
        })
        .resolve::<ThrowRuntimeExAndDefault>();

    match parsed {
        Some(config) => {
            if let Some(handler) = waitForHostHandler() {
                let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handler.startHost(config);
                }));
                if started.is_err() {
                    let _ = notifyHostError(runId, "本地服务启动异常");
                }
            } else {
                let _ = notifyHostError(runId, "原生宿主尚未就绪");
            }
        }
        None => {
            let _ = notifyHostError(runId, "解析启动参数失败");
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_coda_mobile_tauri_mobileService_nativeStopHost<'caller>(
    _unownedEnv: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    runId: jlong,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handler = hostSlot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(handler) = handler {
            handler.stopHost(runId);
        }
    }));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_coda_mobile_tauri_mobileService_nativeSetLifecycle<'caller>(
    _unownedEnv: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    revision: jlong,
    attached: jboolean,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handler = hostSlot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(handler) = handler {
            handler.setLifecycle(revision, attached != JNI_FALSE);
        }
    }));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_coda_mobile_tauri_mobileService_nativeOnActivityCreated<'caller>(
    _unownedEnv: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    activityId: jint,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handler = hostSlot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(handler) = handler {
            handler.onActivityCreated(activityId);
        }
    }));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_coda_mobile_tauri_mobileService_nativeOnActivityWebViewReady<
    'caller,
>(
    _unownedEnv: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    activityId: jint,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handler = hostSlot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(handler) = handler {
            handler.onActivityWebViewReady(activityId);
        }
    }));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_coda_mobile_tauri_mobileService_nativeOnActivityDestroyed<
    'caller,
>(
    _unownedEnv: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    activityId: jint,
    changingConfigurations: jboolean,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handler = hostSlot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(handler) = handler {
            handler.onActivityDestroyed(activityId, changingConfigurations != JNI_FALSE);
        }
    }));
}

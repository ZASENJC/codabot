//! Android Keystore 凭据存储与 `rustls-platform-verifier` 运行时 JNI 初始化。
//!
//! 明文凭据仅在调用方作用域内短暂存在；任何 JNI / Keystore 异常一律映射为
//! `keyring_core::Error::NoStorageAccess`（对应 `VaultError::Unavailable` -> HTTP 503），
//! 绝不静默降级为明文文件。
#![allow(non_snake_case, non_upper_case_globals)]

use jni::{
    Env, EnvUnowned, JavaVM,
    errors::{Error as JniError, ThrowRuntimeExAndDefault},
    jni_sig, jni_str,
    objects::{Global, JByteArray, JClass, JClassLoader, JObject, JValue},
};
use keyring_core::{
    Entry, Error as KeyringError, Result as KeyringResult,
    api::{Credential, CredentialApi, CredentialPersistence, CredentialStoreApi},
};
use std::{
    any::Any,
    collections::HashMap,
    fmt,
    sync::{Arc, OnceLock},
};

pub(crate) struct AndroidRuntimeState {
    pub(crate) vm: JavaVM,
    pub(crate) appContext: Global<JObject<'static>>,
    pub(crate) vaultClass: Global<JClass<'static>>,
    pub(crate) serviceClass: Global<JClass<'static>>,
}

static runtimeState: OnceLock<AndroidRuntimeState> = OnceLock::new();
static defaultStoreRegistered: OnceLock<()> = OnceLock::new();

#[derive(Debug)]
struct VaultJniError(String);

impl fmt::Display for VaultJniError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VaultJniError {}

fn jniStorageError(detail: impl Into<String>) -> KeyringError {
    KeyringError::NoStorageAccess(Box::new(VaultJniError(detail.into())))
}

enum AttachedError {
    Jni(JniError),
    Message(String),
}

impl From<JniError> for AttachedError {
    fn from(err: JniError) -> Self {
        Self::Jni(err)
    }
}

pub(crate) fn withAndroidRuntime<T, F>(f: F) -> Result<T, String>
where
    F: FnOnce(&mut Env<'_>, &AndroidRuntimeState) -> Result<T, JniError>,
{
    let Some(state) = runtimeState.get() else {
        return Err("Android 运行时尚未初始化".to_owned());
    };
    state
        .vm
        .attach_current_thread_for_scope(|env| -> Result<T, AttachedError> {
            match f(env, state) {
                Ok(value) => Ok(value),
                Err(err) => {
                    let message = if matches!(err, JniError::JavaException) || env.exception_check()
                    {
                        let desc = extractJavaExceptionMessage(env);
                        env.exception_describe();
                        env.exception_clear();
                        desc.unwrap_or_else(|| "Android JNI 调用抛出异常".to_owned())
                    } else {
                        err.to_string()
                    };
                    Err(AttachedError::Message(message))
                }
            }
        })
        .map_err(|err| match err {
            AttachedError::Jni(inner) => inner.to_string(),
            AttachedError::Message(msg) => msg,
        })
}

fn extractJavaExceptionMessage(env: &mut Env<'_>) -> Option<String> {
    let throwable = env.exception_occurred()?;
    env.exception_clear();
    let result = env
        .call_method(
            &throwable,
            jni_str!("toString"),
            jni_sig!(() -> java.lang.String),
            &[],
        )
        .and_then(|val| val.l())
        .and_then(|obj| env.cast_local::<jni::objects::JString>(obj))
        .and_then(|jstr| jstr.try_to_string(env))
        .ok();
    if env.exception_check() {
        env.exception_clear();
    }
    result
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_coda_mobile_tauri_mobileVault_nativeInitAndroidRuntime<'caller>(
    mut unownedEnv: EnvUnowned<'caller>,
    vaultClass: JClass<'caller>,
    context: JObject<'caller>,
) {
    unownedEnv
        .with_env(|env| -> Result<(), JniError> {
            if runtimeState.get().is_none() {
                let globalContext = env.new_global_ref(&context)?;
                let globalVaultClass = env.new_global_ref(&vaultClass)?;
                let loaderObj = env
                    .call_method(
                        &context,
                        jni_str!("getClassLoader"),
                        jni_sig!(() -> java.lang.ClassLoader),
                        &[],
                    )?
                    .l()?;
                let loader = env.cast_local::<JClassLoader>(loaderObj)?;
                let serviceName = env.new_string("com.coda.mobile.tauri.mobileService")?;
                let serviceClass = loader.load_class(env, serviceName)?;
                let globalServiceClass = env.new_global_ref(&serviceClass)?;
                let vm = env.get_java_vm()?;
                rustls_platform_verifier::android::init_with_env(env, context)?;
                let _ = runtimeState.set(AndroidRuntimeState {
                    vm,
                    appContext: globalContext,
                    vaultClass: globalVaultClass,
                    serviceClass: globalServiceClass,
                });
            }
            defaultStoreRegistered.get_or_init(|| {
                keyring_core::set_default_store(Arc::new(AndroidVaultStore));
            });
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>();
}

#[derive(Debug)]
struct AndroidVaultStore;

impl CredentialStoreApi for AndroidVaultStore {
    fn vendor(&self) -> String {
        "com.coda.mobile.androidKeystore".to_owned()
    }

    fn id(&self) -> String {
        "app.codabot.vault.master.v1".to_owned()
    }

    fn persistence(&self) -> CredentialPersistence {
        CredentialPersistence::UntilDelete
    }

    fn build(
        &self,
        service: &str,
        user: &str,
        modifiers: Option<&HashMap<&str, &str>>,
    ) -> KeyringResult<Entry> {
        if modifiers.is_some_and(|map| !map.is_empty()) {
            return Err(KeyringError::NotSupportedByStore(
                "Android Keystore store does not support entry modifiers".to_owned(),
            ));
        }
        if service.is_empty() {
            return Err(KeyringError::Invalid(
                "service".to_owned(),
                "cannot be empty".to_owned(),
            ));
        }
        if user.is_empty() {
            return Err(KeyringError::Invalid(
                "user".to_owned(),
                "cannot be empty".to_owned(),
            ));
        }
        Ok(Entry::new_with_credential(Arc::new(AndroidVaultCredential {
            service: service.to_owned(),
            account: user.to_owned(),
        })))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug)]
struct AndroidVaultCredential {
    service: String,
    account: String,
}

impl CredentialApi for AndroidVaultCredential {
    fn set_secret(&self, secret: &[u8]) -> KeyringResult<()> {
        withAndroidRuntime(|env, state| {
            let serviceStr = env.new_string(&self.service)?;
            let accountStr = env.new_string(&self.account)?;
            let secretArray = env.byte_array_from_slice(secret)?;
            env.call_static_method(
                &state.vaultClass,
                jni_str!("setSecret"),
                jni_sig!((android.content.Context, java.lang.String, java.lang.String, byte[]) -> void),
                &[
                    JValue::from(state.appContext.as_ref()),
                    JValue::from(&serviceStr),
                    JValue::from(&accountStr),
                    JValue::from(&secretArray),
                ],
            )?
            .v()
        })
        .map_err(jniStorageError)
    }

    fn get_secret(&self) -> KeyringResult<Vec<u8>> {
        let maybeBytes = withAndroidRuntime(|env, state| {
            let serviceStr = env.new_string(&self.service)?;
            let accountStr = env.new_string(&self.account)?;
            let result = env
                .call_static_method(
                    &state.vaultClass,
                    jni_str!("getSecret"),
                    jni_sig!((android.content.Context, java.lang.String, java.lang.String) -> byte[]),
                    &[
                        JValue::from(state.appContext.as_ref()),
                        JValue::from(&serviceStr),
                        JValue::from(&accountStr),
                    ],
                )?
                .l()?;
            if result.is_null() {
                return Ok(None);
            }
            let array = env.cast_local::<JByteArray>(result)?;
            let bytes = env.convert_byte_array(&array)?;
            Ok(Some(bytes))
        })
        .map_err(jniStorageError)?;
        maybeBytes.ok_or(KeyringError::NoEntry)
    }

    fn delete_credential(&self) -> KeyringResult<()> {
        let deleted = withAndroidRuntime(|env, state| {
            let serviceStr = env.new_string(&self.service)?;
            let accountStr = env.new_string(&self.account)?;
            env.call_static_method(
                &state.vaultClass,
                jni_str!("deleteSecret"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Z"),
                &[
                    JValue::from(state.appContext.as_ref()),
                    JValue::from(&serviceStr),
                    JValue::from(&accountStr),
                ],
            )?
            .z()
        })
        .map_err(jniStorageError)?;
        if deleted {
            Ok(())
        } else {
            Err(KeyringError::NoEntry)
        }
    }

    fn get_credential(&self) -> KeyringResult<Option<Arc<Credential>>> {
        let _ = self.get_secret()?;
        Ok(None)
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        Some((self.service.clone(), self.account.clone()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

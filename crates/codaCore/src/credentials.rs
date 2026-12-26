//! OS-backed credentials. No public API returns a secret, header or request builder.
#![allow(non_snake_case, non_upper_case_globals)]
use crate::origin;
#[cfg(feature = "desktopAccount")]
pub mod harnessDevice;
#[cfg(target_os = "ios")]
use apple_native_keyring_store::protected::{AccessPolicy, Cred};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use keyring::Entry;
#[cfg(any(target_os = "ios", target_os = "android"))]
use keyring_core::Entry;
use reqwest::header::{AUTHORIZATION, HeaderValue};
use ring::{
    digest::{self, Context, SHA256},
    rand::{SecureRandom, SystemRandom},
};
use std::{fmt, time::Duration};
use tokio::{sync::Semaphore, time::timeout};
use url::Url;
use zeroize::Zeroizing;

const service: &str = "app.codabot.scopedCredential.v1";
const secretLimit: usize = 2500; // Fits the Windows 2560-byte credential blob with the binding prefix.
#[cfg(target_os = "linux")]
const linuxB64SecretPrefix: &str = "CODA_B64_V1:";
#[cfg(any(
    feature = "offlineProviders",
    feature = "desktopAccount",
    feature = "lanTls",
    feature = "harnessSsh",
    all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    )
))]
const maxChunkParts: u8 = 8;
#[cfg(any(
    feature = "offlineProviders",
    feature = "desktopAccount",
    feature = "lanTls",
    feature = "harnessSsh",
    all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    )
))]
const chunkPayloadLimit: usize = 2048;
#[cfg(any(
    feature = "offlineProviders",
    feature = "desktopAccount",
    feature = "lanTls",
    feature = "harnessSsh",
    all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    )
))]
const chunkedSecretLimit: usize = 16384; // 8 * 2048 B
#[cfg(any(
    feature = "offlineProviders",
    feature = "desktopAccount",
    feature = "lanTls",
    feature = "harnessSsh",
    all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    )
))]
const chunkedManifestMagic: &[u8; 16] = b"\x00CODA_CHUNKED_V1";
#[cfg(feature = "harnessSsh")]
const harnessSshBinding: &str = "harnessSsh";
#[cfg(all(
    feature = "remoteDesktop",
    not(any(target_os = "android", target_os = "ios"))
))]
const remoteDesktopDtlsBinding: &str = "remoteDesktopDtls";
#[cfg(all(
    feature = "remoteDesktop",
    not(any(target_os = "android", target_os = "ios"))
))]
const remoteDesktopTurnBinding: &str = "remoteDesktopTurn";
#[cfg(all(
    feature = "remoteDesktop",
    not(any(target_os = "android", target_os = "ios"))
))]
const remoteDesktopPinBinding: &str = "remoteDesktopPin";
const bodyLimit: usize = 2 * 1024 * 1024;
static lookups: Semaphore = Semaphore::const_new(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultError {
    Invalid,
    Forbidden,
    Missing,
    Unavailable,
    Busy,
    Timeout,
    TooLarge,
}

impl VaultError {
    pub fn status(self) -> u16 {
        match self {
            Self::Invalid => 400,
            Self::Forbidden => 403,
            Self::Missing => 404,
            Self::Unavailable => 503,
            Self::Busy => 429,
            Self::Timeout => 504,
            Self::TooLarge => 413,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "INVALID_INPUT",
            Self::Forbidden => "FORBIDDEN",
            Self::Missing => "CREDENTIAL_NOT_FOUND",
            Self::Unavailable => "UNAVAILABLE",
            Self::Busy => "BUSY",
            Self::Timeout => "TIMEOUT",
            Self::TooLarge => "SIZE_LIMIT",
        }
    }
}
impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for VaultError {}

#[cfg(target_os = "linux")]
fn sanitizeKeyringDetail(raw: &str) -> String {
    let redacted = crate::diagnostics::redactLine(raw);
    let cleaned: String = redacted
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(160)
        .collect();
    cleaned.trim().to_owned()
}

#[cfg(target_os = "linux")]
fn describeKeyringError(err: &keyring::Error, inspectInit: bool) -> String {
    match err {
        keyring::Error::PlatformFailure(inner) => {
            format!("PlatformFailure({})", sanitizeKeyringDetail(&inner.to_string()))
        }
        keyring::Error::NoStorageAccess(inner) => {
            format!("NoStorageAccess({})", sanitizeKeyringDetail(&inner.to_string()))
        }
        keyring::Error::NoEntry => "NoEntry".to_owned(),
        keyring::Error::BadEncoding(_) => "BadEncoding".to_owned(),
        keyring::Error::BadDataFormat(_, inner) => {
            format!("BadDataFormat({})", sanitizeKeyringDetail(&inner.to_string()))
        }
        keyring::Error::BadStoreFormat(reason) => {
            format!("BadStoreFormat({})", sanitizeKeyringDetail(reason))
        }
        keyring::Error::TooLong(_, limit) => format!("TooLong(limit={limit})"),
        keyring::Error::Invalid(_, reason) => {
            format!("Invalid({})", sanitizeKeyringDetail(reason))
        }
        keyring::Error::Ambiguous(items) => format!("Ambiguous(count={})", items.len()),
        keyring::Error::NoDefaultStore => {
            if inspectInit && let Err(initErr) = Entry::store_status() {
                format!("NoDefaultStore({})", describeKeyringError(initErr, false))
            } else {
                "NoDefaultStore".to_owned()
            }
        }
        keyring::Error::NotSupportedByStore(reason) => {
            format!("NotSupportedByStore({})", sanitizeKeyringDetail(reason))
        }
        _ => "Other".to_owned(),
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl From<keyring::Error> for VaultError {
    fn from(e: keyring::Error) -> Self {
        match e {
            keyring::Error::NoEntry => Self::Missing,
            keyring::Error::TooLong(..) => Self::TooLarge,
            #[cfg(target_os = "linux")]
            other => {
                let detail = describeKeyringError(&other, true);
                tracing::warn!(target: "coda_core::credentials", "系统钥匙串不可用：{detail}");
                Self::Unavailable
            }
            #[cfg(not(target_os = "linux"))]
            _ => Self::Unavailable,
        }
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
impl From<keyring_core::Error> for VaultError {
    fn from(e: keyring_core::Error) -> Self {
        match e {
            keyring_core::Error::NoEntry => Self::Missing,
            keyring_core::Error::TooLong(..) => Self::TooLarge,
            _ => Self::Unavailable,
        }
    }
}

/// Linux 下统一以 ASCII/UTF-8 安全的 `CODA_B64_V1:` + URL-safe Base64 写入系统钥匙串，
/// 兼容仅支持 UTF-8 的旧版 KWallet；其他平台直接写入原始字节。
fn writeEntrySecret(entry: &Entry, raw: &[u8]) -> Result<(), VaultError> {
    #[cfg(target_os = "linux")]
    {
        let capacity = linuxB64SecretPrefix.len() + raw.len().div_ceil(3) * 4;
        let mut encoded = Zeroizing::new(String::with_capacity(capacity));
        encoded.push_str(linuxB64SecretPrefix);
        URL_SAFE_NO_PAD.encode_string(raw, &mut encoded);
        entry.set_secret(encoded.as_bytes())?;
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        entry.set_secret(raw)?;
        Ok(())
    }
}

/// Linux 读取时兼容新编码格式（`CODA_B64_V1:` 前缀解码）与既有原始二进制字节；其他平台直接读取。
fn readEntrySecret(entry: &Entry) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let raw = Zeroizing::new(entry.get_secret()?);
    #[cfg(target_os = "linux")]
    if let Some(rest) = raw.strip_prefix(linuxB64SecretPrefix.as_bytes()) {
        let decoded = URL_SAFE_NO_PAD.decode(rest).map_err(|_| {
            tracing::warn!(
                target: "coda_core::credentials",
                "系统钥匙串条目 Base64 解码失败，数据格式异常"
            );
            VaultError::Unavailable
        })?;
        return Ok(Zeroizing::new(decoded));
    }
    Ok(raw)
}

#[cfg(not(target_os = "ios"))]
fn openEntry(account: &str) -> Result<Entry, VaultError> {
    Ok(Entry::new(service, account)?)
}

/// iOS Data Protection Keychain entry: device-local (`cloud_synchronize = false`) and
/// accessible only while the device is unlocked (`WhenUnlockedThisDeviceOnly`), matching
/// the thin-client foreground-only lifecycle without background polling or iCloud sync.
#[cfg(target_os = "ios")]
fn openEntry(account: &str) -> Result<Entry, VaultError> {
    Ok(Cred::build(
        service,
        account,
        AccessPolicy::WhenUnlockedThisDeviceOnly,
        None,
        false,
    )?)
}

#[derive(Clone)]
pub struct CredentialHandle([u8; 32]);

impl CredentialHandle {
    pub fn fromWire(s: &str) -> Result<Self, VaultError> {
        if s.len() != 43 {
            return Err(VaultError::Invalid);
        }
        let bytes = URL_SAFE_NO_PAD.decode(s).map_err(|_| VaultError::Invalid)?;
        Ok(Self(bytes.try_into().map_err(|_| VaultError::Invalid)?))
    }
    pub fn toWire(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0)
    }
}

/// The host derives all four identities from authenticated, local state. The C1
/// account selector alone is not authority to open another account's namespace.
#[derive(Clone)]
pub struct Vault {
    scope: [u8; 32],
}

fn scopeId(parts: &[&str]) -> Result<[u8; 32], VaultError> {
    let mut hash = Context::new(&SHA256);
    for s in parts {
        if s.is_empty() || s.len() > 2048 {
            return Err(VaultError::Invalid);
        }
        hash.update(&(s.len() as u32).to_be_bytes());
        hash.update(s.as_bytes());
    }
    Ok(hash.finish().as_ref().try_into().expect("SHA256"))
}

#[cfg(any(
    feature = "offlineProviders",
    feature = "desktopAccount",
    feature = "lanTls",
    feature = "harnessSsh",
    all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    )
))]
fn chunkedManifestPartCount(data: &[u8]) -> Option<u8> {
    if data.len() == 32 + 19
        && &data[32..48] == chunkedManifestMagic
        && data[48] > 0
        && data[48] <= maxChunkParts
    {
        Some(data[48])
    } else {
        None
    }
}

impl Vault {
    #[cfg(feature = "model")]
    pub(crate) fn model(scope: &[&str]) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(scope)?,
        })
    }
    #[cfg(feature = "oidc")]
    pub(crate) fn oidc(scope: &[&str]) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(scope)?,
        })
    }
    #[cfg(feature = "offlineProviders")]
    pub(crate) fn offlineProvider(profile: &str, providerId: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["offlineProvider", profile, providerId])?,
        })
    }
    #[cfg(feature = "desktopAccount")]
    pub(crate) fn desktopAccount(profile: &str, issuerHash: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["desktopAccount", profile, issuerHash])?,
        })
    }
    #[cfg(feature = "lanTls")]
    pub(crate) fn lanTls(profile: &str, kind: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["lanTls", profile, kind])?,
        })
    }
    /// 桌面作为客户端保存的配对直连设备令牌（`directConnection.json` / `mobileConnection.json`）。
    /// 明文令牌仅存于 OS 钥匙串，磁盘文件只保存 43 字符不透明句柄。
    #[cfg(feature = "lanTls")]
    pub fn directConnection(profile: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["directConnection", profile])?,
        })
    }
    #[cfg(feature = "lanTls")]
    pub fn bindDirectToken(
        &self,
        binding: &str,
        secret: &str,
    ) -> Result<CredentialHandle, VaultError> {
        self.bindRecord(binding, secret)
    }
    #[cfg(feature = "lanTls")]
    pub fn loadDirectToken(
        &self,
        handle: &CredentialHandle,
        binding: &str,
    ) -> Result<Zeroizing<String>, VaultError> {
        let raw = self.load(handle, binding)?;
        let text = String::from_utf8(raw.to_vec()).map_err(|_| VaultError::Unavailable)?;
        Ok(Zeroizing::new(text))
    }
    #[cfg(feature = "lanTls")]
    pub fn removeDirectToken(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        self.remove(handle)
    }
    pub fn plugin(
        profile: &str,
        principal: &str,
        instance: &str,
        account: &str,
    ) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["plugin", profile, principal, instance, account])?,
        })
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub fn a2a(profile: &str, name: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["a2a", profile, name])?,
        })
    }
    /// 写入 A2A 服务或远端团队凭据（透明分片，永不对外返回明文）。
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub fn bindA2aSecret(
        &self,
        binding: &str,
        secret: &str,
    ) -> Result<CredentialHandle, VaultError> {
        self.bindRecordChunked(binding, secret)
    }
    /// 检查指定 A2A 凭据句柄是否存在且绑定一致，不返回明文。
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub fn hasA2aSecret(
        &self,
        handle: &CredentialHandle,
        binding: &str,
    ) -> Result<bool, VaultError> {
        match self.authorizeRecordChunked(handle, binding) {
            Ok(()) => Ok(true),
            Err(VaultError::Missing) => Ok(false),
            Err(err) => Err(err),
        }
    }
    /// 恒定时间比对入站 A2A Bearer 令牌，不向外暴露明文。
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub fn verifyA2aSecret(
        &self,
        handle: &CredentialHandle,
        binding: &str,
        candidate: &str,
    ) -> Result<bool, VaultError> {
        match self.loadChunked(handle, binding) {
            Ok(stored) => {
                let expected = digest::digest(&SHA256, &stored);
                let actual = digest::digest(&SHA256, candidate.as_bytes());
                let diff = expected
                    .as_ref()
                    .iter()
                    .zip(actual.as_ref().iter())
                    .fold(0u8, |acc, (&a, &b)| acc | (a ^ b));
                Ok(diff == 0 && stored.len() == candidate.len())
            }
            Err(VaultError::Missing | VaultError::Forbidden) => Ok(false),
            Err(err) => Err(err),
        }
    }
    /// 仅在 Rust 进程内短暂解封 A2A 远端团队凭据用于出站请求，严禁透传到 Bun 或写入日志。
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub fn loadA2aSecret(
        &self,
        handle: &CredentialHandle,
        binding: &str,
    ) -> Result<Zeroizing<String>, VaultError> {
        let raw = self.loadChunked(handle, binding)?;
        let text = String::from_utf8(raw.to_vec()).map_err(|_| VaultError::Unavailable)?;
        Ok(Zeroizing::new(text))
    }
    /// 删除 A2A 凭据句柄及其分片。
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub fn removeA2aSecret(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        self.removeChunked(handle)
    }
    /// Harness 远程 SSH 凭据（导入私钥正文、登录密码、密钥口令）专用作用域。
    #[cfg(feature = "harnessSsh")]
    pub fn harnessSsh(profile: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["harnessSsh", profile])?,
        })
    }
    /// 存入一条 SSH 凭据（透明分片，上限 16 KiB），返回 43 字符随机句柄；明文只存于系统钥匙串。
    #[cfg(feature = "harnessSsh")]
    pub fn bindHarnessSecret(&self, secret: &str) -> Result<CredentialHandle, VaultError> {
        self.bindRecordChunked(harnessSshBinding, secret)
    }
    /// 仅在 Rust 进程内短暂解封 SSH 凭据用于认证，严禁写入日志或回传前端。
    #[cfg(feature = "harnessSsh")]
    pub fn loadHarnessSecret(
        &self,
        handle: &CredentialHandle,
    ) -> Result<Zeroizing<String>, VaultError> {
        let raw = self.loadChunked(handle, harnessSshBinding)?;
        let text = String::from_utf8(raw.to_vec()).map_err(|_| VaultError::Unavailable)?;
        Ok(Zeroizing::new(text))
    }
    /// 删除 SSH 凭据句柄及其分片。
    #[cfg(feature = "harnessSsh")]
    pub fn removeHarnessSecret(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        self.removeChunked(handle)
    }
    /// 远程桌面宿主机持久 DTLS 证书私钥专用作用域。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn remoteDesktopDtls(profile: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["remoteDesktopDtls", profile])?,
        })
    }
    /// 将宿主机 DTLS 证书私钥（PKCS#8 DER 的 Base64）写入系统钥匙串，返回不透明句柄。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn bindRemoteDesktopDtlsKey(
        &self,
        keyDerBase64: &str,
    ) -> Result<CredentialHandle, VaultError> {
        self.bindRecordChunked(remoteDesktopDtlsBinding, keyDerBase64)
    }
    /// 仅在 Rust 进程内短暂解封宿主机 DTLS 证书私钥，严禁写入日志、磁盘或回传前端。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn loadRemoteDesktopDtlsKey(
        &self,
        handle: &CredentialHandle,
    ) -> Result<Zeroizing<String>, VaultError> {
        let raw = self.loadChunked(handle, remoteDesktopDtlsBinding)?;
        let text = std::str::from_utf8(&raw)
            .map_err(|_| VaultError::Unavailable)?
            .to_owned();
        Ok(Zeroizing::new(text))
    }
    /// 删除宿主机 DTLS 证书私钥句柄及其分片。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn removeRemoteDesktopDtlsKey(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        self.removeChunked(handle)
    }
    /// 远程桌面自建 TURN 共享密钥专用作用域。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn remoteDesktopTurn(profile: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["remoteDesktopTurn", profile])?,
        })
    }
    /// 写入自建 TURN 服务器共享密钥句柄，密钥本体留存在系统钥匙串内。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn bindRemoteDesktopTurnSecret(&self, secret: &str) -> Result<CredentialHandle, VaultError> {
        self.bindRecord(remoteDesktopTurnBinding, secret)
    }
    /// 仅在 Rust 进程内短暂解封自建 TURN 共享密钥用于签发短期凭据，严禁写入日志、磁盘或回传前端。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn loadRemoteDesktopTurnSecret(
        &self,
        handle: &CredentialHandle,
    ) -> Result<Zeroizing<String>, VaultError> {
        let raw = self.load(handle, remoteDesktopTurnBinding)?;
        let text = std::str::from_utf8(&raw)
            .map_err(|_| VaultError::Unavailable)?
            .to_owned();
        Ok(Zeroizing::new(text))
    }
    /// 删除自建 TURN 共享密钥句柄。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn removeRemoteDesktopTurnSecret(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        self.remove(handle)
    }
    /// 远程桌面无人值守 PIN 校验器专用作用域。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn remoteDesktopPin(profile: &str) -> Result<Self, VaultError> {
        Ok(Self {
            scope: scopeId(&["remoteDesktopPin", profile])?,
        })
    }
    /// 写入无人值守 PIN 校验器句柄（仅含随机盐与 PBKDF2 派生键）。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn bindRemoteDesktopPinVerifier(
        &self,
        verifierJson: &str,
    ) -> Result<CredentialHandle, VaultError> {
        self.bindRecord(remoteDesktopPinBinding, verifierJson)
    }
    /// 仅在 Rust 进程内解封无人值守 PIN 校验器用于校验挑战应答。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn loadRemoteDesktopPinVerifier(
        &self,
        handle: &CredentialHandle,
    ) -> Result<Zeroizing<String>, VaultError> {
        let raw = self.load(handle, remoteDesktopPinBinding)?;
        let text = std::str::from_utf8(&raw)
            .map_err(|_| VaultError::Unavailable)?
            .to_owned();
        Ok(Zeroizing::new(text))
    }
    /// 删除无人值守 PIN 校验器句柄。
    #[cfg(all(
        feature = "remoteDesktop",
        not(any(target_os = "android", target_os = "ios"))
    ))]
    pub fn removeRemoteDesktopPinVerifier(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        self.remove(handle)
    }
    fn entry(&self, handle: &CredentialHandle) -> Result<Entry, VaultError> {
        let mut hash = Context::new(&SHA256);
        hash.update(&self.scope);
        hash.update(&handle.0);
        openEntry(&URL_SAFE_NO_PAD.encode(hash.finish().as_ref()))
    }
    #[cfg(feature = "oidc")]
    fn slotEntry(&self, slotKey: &str) -> Result<Entry, VaultError> {
        if slotKey.is_empty() || slotKey.len() > 256 {
            return Err(VaultError::Invalid);
        }
        let mut hash = Context::new(&SHA256);
        hash.update(b"slot\0");
        hash.update(&self.scope);
        hash.update(slotKey.as_bytes());
        openEntry(&URL_SAFE_NO_PAD.encode(hash.finish().as_ref()))
    }
    /// Blocking OS operation. `origin` must also be covered by the trusted caller's grant.
    pub fn bind(&self, origin: &str, secret: &str) -> Result<CredentialHandle, VaultError> {
        if !origin::publicOrigin(origin) {
            return Err(VaultError::Forbidden);
        }
        self.bindRecord(origin, secret)
    }
    pub(crate) fn bindRecord(
        &self,
        origin: &str,
        secret: &str,
    ) -> Result<CredentialHandle, VaultError> {
        if secret.is_empty() {
            return Err(VaultError::Invalid);
        }
        if secret.len() > secretLimit {
            return Err(VaultError::TooLarge);
        }
        let mut handle = CredentialHandle([0; 32]);
        SystemRandom::new()
            .fill(&mut handle.0)
            .map_err(|_| VaultError::Unavailable)?;
        let mut data = Zeroizing::new(Vec::with_capacity(32 + secret.len()));
        data.extend_from_slice(digest::digest(&SHA256, origin.as_bytes()).as_ref());
        data.extend_from_slice(secret.as_bytes());
        writeEntrySecret(&self.entry(&handle)?, &data)?;
        Ok(handle)
    }
    pub fn remove(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        Ok(self.entry(handle)?.delete_credential()?)
    }
    fn load(
        &self,
        handle: &CredentialHandle,
        origin: &str,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let data = readEntrySecret(&self.entry(handle)?)?;
        if data.len() <= 32 || data.len() > 32 + secretLimit {
            return Err(VaultError::Unavailable);
        }
        if &data[..32] != digest::digest(&SHA256, origin.as_bytes()).as_ref() {
            return Err(VaultError::Forbidden);
        }
        Ok(Zeroizing::new(data[32..].to_vec()))
    }
    /// Validate stored scope and exact origin, without releasing or caching the secret.
    pub fn authorize(&self, handle: &CredentialHandle, origin: &str) -> Result<(), VaultError> {
        if !origin::publicOrigin(origin) {
            return Err(VaultError::Forbidden);
        }
        self.load(handle, origin).map(drop)
    }

    /// Compares a candidate secret against the keyring entry in constant time without returning plaintext.
    pub fn verifySecret(
        &self,
        handle: &CredentialHandle,
        origin: &str,
        candidate: &str,
    ) -> Result<bool, VaultError> {
        if !origin::publicOrigin(origin) || candidate.is_empty() {
            return Err(VaultError::Invalid);
        }
        let stored = self.load(handle, origin)?;
        let a = stored.as_slice();
        let b = candidate.as_bytes();
        if a.len() != b.len() {
            return Ok(false);
        }
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        Ok(diff == 0)
    }
    /// For a *trusted, approved* plugin-account GET/HEAD endpoint only. No caller
    /// headers, redirects, raw response headers, SSO token, or custom HTTP client.
    pub async fn fetch(
        &self,
        handle: &CredentialHandle,
        grantedOrigin: &str,
        approvedUrl: &str,
        method: ReadMethod,
    ) -> Result<FetchResult, VaultError> {
        let url = Url::parse(approvedUrl).map_err(|_| VaultError::Invalid)?;
        if approvedUrl.len() > 8192
            || !origin::publicOrigin(grantedOrigin)
            || url.origin().ascii_serialization() != grantedOrigin
        {
            return Err(VaultError::Forbidden);
        }
        timeout(Duration::from_secs(20), async {
            let secret = self.loadAsync(handle, grantedOrigin).await?;
            let dest = origin::connect(&url).await?;
            let request = dest.client.request(
                match method {
                    ReadMethod::Get => reqwest::Method::GET,
                    ReadMethod::Head => reqwest::Method::HEAD,
                },
                url,
            );
            let mut reply = request
                .header("accept-encoding", "identity")
                .header(AUTHORIZATION, bearer(&secret)?)
                .send()
                .await
                .map_err(|_| VaultError::Unavailable)?;
            if !reply
                .remote_addr()
                .is_some_and(|peer| dest.addresses.contains(&peer))
                || reply.status().is_redirection()
            {
                return Err(VaultError::Forbidden);
            }
            let status = reply.status().as_u16();
            // Neither error documents nor headers are a credential-safe error contract.
            if !(200..300).contains(&status) || matches!(method, ReadMethod::Head) {
                return Ok(FetchResult {
                    status,
                    body: Vec::new(),
                });
            }
            if reply.content_length().is_some_and(|n| n > bodyLimit as u64) {
                return Err(VaultError::TooLarge);
            }
            let mut body = Vec::new();
            while let Some(chunk) = reply.chunk().await.map_err(|_| VaultError::Unavailable)? {
                if chunk.len() > bodyLimit - body.len() {
                    return Err(VaultError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            if memchr::memmem::find(&body, &secret).is_some() {
                return Err(VaultError::Forbidden);
            }
            Ok(FetchResult { status, body })
        })
        .await
        .map_err(|_| VaultError::Timeout)?
    }
    pub(crate) async fn loadAsync(
        &self,
        handle: &CredentialHandle,
        origin: &str,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, h, o) = (self.clone(), handle.clone(), origin.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.load(&h, &o)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(feature = "oidc")]
    pub(crate) async fn bindAsync(
        &self,
        binding: &str,
        secret: Zeroizing<String>,
    ) -> Result<CredentialHandle, VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, b) = (self.clone(), binding.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.bindRecord(&b, &secret)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(feature = "oidc")]
    pub(crate) async fn removeAsync(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, h) = (self.clone(), handle.clone());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.remove(&h)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(feature = "oidc")]
    pub(crate) async fn authorizeRecordAsync(
        &self,
        handle: &CredentialHandle,
        binding: &str,
    ) -> Result<(), VaultError> {
        self.loadAsync(handle, binding).await.map(drop)
    }
    #[cfg(feature = "oidc")]
    pub(crate) async fn storeSlotAsync(
        &self,
        slotKey: &str,
        binding: &str,
        payload: Vec<u8>,
    ) -> Result<(), VaultError> {
        if slotKey.is_empty() || slotKey.len() > 256 || payload.is_empty() {
            return Err(VaultError::Invalid);
        }
        if payload.len() > secretLimit {
            return Err(VaultError::TooLarge);
        }
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, k, b) = (self.clone(), slotKey.to_owned(), binding.to_owned());
        let payload = Zeroizing::new(payload);
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let mut data = Zeroizing::new(Vec::with_capacity(32 + payload.len()));
            data.extend_from_slice(digest::digest(&SHA256, b.as_bytes()).as_ref());
            data.extend_from_slice(&payload);
            writeEntrySecret(&vault.slotEntry(&k)?, &data)?;
            Ok(())
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(feature = "oidc")]
    pub(crate) async fn loadSlotAsync(
        &self,
        slotKey: &str,
        binding: &str,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        if slotKey.is_empty() || slotKey.len() > 256 {
            return Err(VaultError::Invalid);
        }
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, k, b) = (self.clone(), slotKey.to_owned(), binding.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let data = readEntrySecret(&vault.slotEntry(&k)?)?;
            if data.len() <= 32 || data.len() > 32 + secretLimit {
                return Err(VaultError::Unavailable);
            }
            if &data[..32] != digest::digest(&SHA256, b.as_bytes()).as_ref() {
                return Err(VaultError::Forbidden);
            }
            Ok(Zeroizing::new(data[32..].to_vec()))
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(feature = "oidc")]
    pub(crate) async fn removeSlotAsync(&self, slotKey: &str) -> Result<(), VaultError> {
        if slotKey.is_empty() || slotKey.len() > 256 {
            return Err(VaultError::Invalid);
        }
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, k) = (self.clone(), slotKey.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            Ok(vault.slotEntry(&k)?.delete_credential()?)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh",
        all(
            feature = "remoteDesktop",
            not(any(target_os = "android", target_os = "ios"))
        )
    ))]
    fn entryPart(&self, handle: &CredentialHandle, index: u8) -> Result<Entry, VaultError> {
        let mut hash = Context::new(&SHA256);
        hash.update(&self.scope);
        hash.update(&handle.0);
        hash.update(b"\x00part\x00");
        hash.update(&[index]);
        openEntry(&URL_SAFE_NO_PAD.encode(hash.finish().as_ref()))
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh",
        all(
            feature = "remoteDesktop",
            not(any(target_os = "android", target_os = "ios"))
        )
    ))]
    pub(crate) fn bindRecordChunked(
        &self,
        origin: &str,
        secret: &str,
    ) -> Result<CredentialHandle, VaultError> {
        if secret.is_empty() || secret.as_bytes().contains(&0) {
            return Err(VaultError::Invalid);
        }
        if secret.len() > chunkedSecretLimit {
            return Err(VaultError::TooLarge);
        }
        if secret.len() <= secretLimit {
            return self.bindRecord(origin, secret);
        }
        let mut handle = CredentialHandle([0; 32]);
        SystemRandom::new()
            .fill(&mut handle.0)
            .map_err(|_| VaultError::Unavailable)?;
        let originHash = digest::digest(&SHA256, origin.as_bytes());
        let chunks: Vec<&[u8]> = secret.as_bytes().chunks(chunkPayloadLimit).collect();
        let partCount = u8::try_from(chunks.len()).map_err(|_| VaultError::TooLarge)?;
        if partCount == 0 || partCount > maxChunkParts {
            return Err(VaultError::TooLarge);
        }
        let mut written: u8 = 0;
        for (idx, chunk) in chunks.iter().enumerate() {
            let mut data = Zeroizing::new(Vec::with_capacity(32 + chunk.len()));
            data.extend_from_slice(originHash.as_ref());
            data.extend_from_slice(chunk);
            if let Err(err) = self
                .entryPart(&handle, idx as u8)
                .and_then(|e| writeEntrySecret(&e, &data))
            {
                for cleanup in (0..written).rev() {
                    if let Ok(entry) = self.entryPart(&handle, cleanup) {
                        let _ = entry.delete_credential();
                    }
                }
                return Err(err);
            }
            written += 1;
        }
        let totalLen = u16::try_from(secret.len()).map_err(|_| VaultError::TooLarge)?;
        let mut manifest = Zeroizing::new(Vec::with_capacity(32 + 19));
        manifest.extend_from_slice(originHash.as_ref());
        manifest.extend_from_slice(chunkedManifestMagic);
        manifest.push(partCount);
        manifest.extend_from_slice(&totalLen.to_be_bytes());
        if let Err(err) = self
            .entry(&handle)
            .and_then(|e| writeEntrySecret(&e, &manifest))
        {
            for cleanup in (0..written).rev() {
                if let Ok(entry) = self.entryPart(&handle, cleanup) {
                    let _ = entry.delete_credential();
                }
            }
            return Err(err);
        }
        Ok(handle)
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh",
        all(
            feature = "remoteDesktop",
            not(any(target_os = "android", target_os = "ios"))
        )
    ))]
    pub(crate) fn loadChunked(
        &self,
        handle: &CredentialHandle,
        origin: &str,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let data = readEntrySecret(&self.entry(handle)?)?;
        if data.len() <= 32 {
            return Err(VaultError::Unavailable);
        }
        let expectedOrigin = digest::digest(&SHA256, origin.as_bytes());
        if &data[..32] != expectedOrigin.as_ref() {
            return Err(VaultError::Forbidden);
        }
        let payload = &data[32..];
        if payload.len() == 19 && &payload[..16] == chunkedManifestMagic {
            let partCount = payload[16];
            let totalLen = u16::from_be_bytes([payload[17], payload[18]]) as usize;
            if partCount == 0
                || partCount > maxChunkParts
                || totalLen <= secretLimit
                || totalLen > chunkedSecretLimit
            {
                return Err(VaultError::Unavailable);
            }
            let mut assembled = Zeroizing::new(Vec::with_capacity(totalLen));
            for idx in 0..partCount {
                let part = readEntrySecret(&self.entryPart(handle, idx)?)?;
                if part.len() <= 32 || part.len() > 32 + chunkPayloadLimit {
                    return Err(VaultError::Unavailable);
                }
                if &part[..32] != expectedOrigin.as_ref() {
                    return Err(VaultError::Forbidden);
                }
                assembled.extend_from_slice(&part[32..]);
            }
            if assembled.len() != totalLen {
                return Err(VaultError::Unavailable);
            }
            return Ok(assembled);
        }
        if payload.len() > secretLimit {
            return Err(VaultError::Unavailable);
        }
        Ok(Zeroizing::new(payload.to_vec()))
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub(crate) fn authorizeRecordChunked(
        &self,
        handle: &CredentialHandle,
        origin: &str,
    ) -> Result<(), VaultError> {
        self.loadChunked(handle, origin).map(drop)
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh",
        all(
            feature = "remoteDesktop",
            not(any(target_os = "android", target_os = "ios"))
        )
    ))]
    pub(crate) fn removeChunked(&self, handle: &CredentialHandle) -> Result<(), VaultError> {
        let mut firstErr: Option<VaultError> = None;
        let mainEntry = self.entry(handle)?;
        let partsToClean = match readEntrySecret(&mainEntry) {
            Ok(data) => chunkedManifestPartCount(&data).unwrap_or(0),
            Err(_) => maxChunkParts,
        };
        match mainEntry.delete_credential().map_err(VaultError::from) {
            Ok(()) | Err(VaultError::Missing) => {}
            Err(err) => firstErr = Some(err),
        }
        for idx in 0..partsToClean {
            match self.entryPart(handle, idx) {
                Ok(entry) => match entry.delete_credential().map_err(VaultError::from) {
                    Ok(()) | Err(VaultError::Missing) => {}
                    Err(err) => {
                        if firstErr.is_none() {
                            firstErr = Some(err);
                        }
                    }
                },
                Err(err) => {
                    if firstErr.is_none() {
                        firstErr = Some(err);
                    }
                }
            }
        }
        if let Some(err) = firstErr {
            return Err(err);
        }
        Ok(())
    }
    /// 非分片密钥（`<= secretLimit`）在存在旧句柄时原地覆写，避免每次刷新轮换触发系统钥匙串
    /// 新建与删除带来的整库重写；无旧句柄或超出单条上限时回退为新建分片句柄，保证旧分片不被写坏。
    #[cfg(feature = "desktopAccount")]
    pub(crate) fn replaceRecordChunked(
        &self,
        existing: Option<&CredentialHandle>,
        origin: &str,
        secret: &str,
    ) -> Result<CredentialHandle, VaultError> {
        if secret.is_empty() || secret.as_bytes().contains(&0) {
            return Err(VaultError::Invalid);
        }
        if secret.len() > chunkedSecretLimit {
            return Err(VaultError::TooLarge);
        }
        if let Some(handle) = existing
            && secret.len() <= secretLimit
        {
            let mainEntry = self.entry(handle)?;
            let oldParts = match readEntrySecret(&mainEntry) {
                Ok(data) => chunkedManifestPartCount(&data).unwrap_or(0),
                Err(VaultError::Missing) => 0,
                Err(other) => return Err(other),
            };
            let mut data = Zeroizing::new(Vec::with_capacity(32 + secret.len()));
            data.extend_from_slice(digest::digest(&SHA256, origin.as_bytes()).as_ref());
            data.extend_from_slice(secret.as_bytes());
            writeEntrySecret(&mainEntry, &data)?;
            for idx in 0..oldParts {
                if let Ok(entry) = self.entryPart(handle, idx) {
                    let _ = entry.delete_credential();
                }
            }
            return Ok(handle.clone());
        }
        self.bindRecordChunked(origin, secret)
    }
    #[cfg(feature = "desktopAccount")]
    pub(crate) async fn replaceRecordChunkedAsync(
        &self,
        existing: Option<&CredentialHandle>,
        origin: &str,
        secret: Zeroizing<String>,
    ) -> Result<CredentialHandle, VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, h, o) = (self.clone(), existing.cloned(), origin.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.replaceRecordChunked(h.as_ref(), &o, &secret)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub(crate) async fn bindRecordChunkedAsync(
        &self,
        origin: &str,
        secret: Zeroizing<String>,
    ) -> Result<CredentialHandle, VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, o) = (self.clone(), origin.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.bindRecordChunked(&o, &secret)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub(crate) async fn loadChunkedAsync(
        &self,
        handle: &CredentialHandle,
        origin: &str,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, h, o) = (self.clone(), handle.clone(), origin.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.loadChunked(&h, &o)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub(crate) async fn authorizeRecordChunkedAsync(
        &self,
        handle: &CredentialHandle,
        origin: &str,
    ) -> Result<(), VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, h, o) = (self.clone(), handle.clone(), origin.to_owned());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.authorizeRecordChunked(&h, &o)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
    #[cfg(any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh"
    ))]
    pub(crate) async fn removeChunkedAsync(
        &self,
        handle: &CredentialHandle,
    ) -> Result<(), VaultError> {
        let slot = lookups.try_acquire().map_err(|_| VaultError::Busy)?;
        let (vault, h) = (self.clone(), handle.clone());
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            vault.removeChunked(&h)
        })
        .await
        .map_err(|_| VaultError::Unavailable)?
    }
}

pub struct OauthRefreshOutcome {
    pub accessHandle: Option<CredentialHandle>,
    pub rotatedRefreshHandle: Option<CredentialHandle>,
    pub invalidGrant: bool,
    pub status: u16,
}

impl Vault {
    /// 仅限 `mailbox` 后台刷新：在 `Vault` 内用已绑定的 `refresh_token` 换取新的 `access_token`
    /// 句柄并绑定到 `apiOrigin`；明文令牌永不离开 `Vault`。
    pub async fn exchangeOauthRefresh(
        &self,
        refreshHandle: &CredentialHandle,
        tokenUrl: &str,
        clientId: &str,
        clientSecret: Option<&str>,
        apiOrigin: &str,
    ) -> Result<OauthRefreshOutcome, VaultError> {
        const allowedTokenUrls: &[&str] = &[
            "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            "https://oauth2.googleapis.com/token",
        ];
        const allowedApiOrigins: &[&str] = &[
            "https://graph.microsoft.com",
            "https://gmail.googleapis.com",
        ];
        if !allowedTokenUrls.contains(&tokenUrl)
            || !allowedApiOrigins.contains(&apiOrigin)
            || clientId.trim().is_empty()
        {
            return Err(VaultError::Forbidden);
        }
        let parsed = Url::parse(tokenUrl).map_err(|_| VaultError::Invalid)?;
        let tokenOrigin = parsed.origin().ascii_serialization();
        let refreshBytes = self.loadAsync(refreshHandle, &tokenOrigin).await?;
        let refreshStr =
            Zeroizing::new(String::from_utf8(refreshBytes.to_vec()).map_err(|_| VaultError::Invalid)?);
        let mut form: Vec<(&str, String)> = vec![
            ("client_id", clientId.trim().to_owned()),
            ("grant_type", "refresh_token".to_owned()),
            ("refresh_token", (*refreshStr).clone()),
        ];
        if let Some(secret) = clientSecret.map(str::trim).filter(|s| !s.is_empty()) {
            form.push(("client_secret", secret.to_owned()));
        }
        let encoded = Zeroizing::new(
            url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(form.iter().map(|(k, v)| (*k, v.as_str())))
                .finish(),
        );
        drop(form);
        let dest = origin::connect(&parsed).await?;
        let reply = timeout(
            Duration::from_secs(20),
            dest.client
                .post(parsed)
                .header("content-type", "application/x-www-form-urlencoded")
                .header("accept", "application/json")
                .body(encoded.as_bytes().to_vec())
                .send(),
        )
        .await
        .map_err(|_| VaultError::Timeout)?
        .map_err(|_| VaultError::Unavailable)?;
        if !reply
            .remote_addr()
            .is_some_and(|peer| dest.addresses.contains(&peer))
            || reply.status().is_redirection()
        {
            return Err(VaultError::Forbidden);
        }
        let status = reply.status().as_u16();
        let raw = timeout(Duration::from_secs(20), reply.bytes())
            .await
            .map_err(|_| VaultError::Timeout)?
            .map_err(|_| VaultError::Unavailable)?;
        let body: serde_json::Value =
            serde_json::from_slice(&raw).unwrap_or(serde_json::Value::Null);
        if !(200..300).contains(&status) {
            let invalidGrant =
                status == 401 || body["error"].as_str() == Some("invalid_grant");
            return Ok(OauthRefreshOutcome {
                accessHandle: None,
                rotatedRefreshHandle: None,
                invalidGrant,
                status,
            });
        }
        let accessToken = Zeroizing::new(
            body["access_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(VaultError::Unavailable)?
                .to_owned(),
        );
        let rotatedRefresh = body["refresh_token"]
            .as_str()
            .filter(|s| !s.is_empty() && *s != refreshStr.as_str())
            .map(|s| Zeroizing::new(s.to_owned()));
        let vaultClone = self.clone();
        let apiOriginOwned = apiOrigin.to_owned();
        let tokenOriginOwned = tokenOrigin.clone();
        let (accessHandle, rotatedRefreshHandle) = tokio::task::spawn_blocking(move || {
            let access = vaultClone.bind(&apiOriginOwned, &accessToken)?;
            let rotated = match rotatedRefresh {
                Some(next) => Some(vaultClone.bind(&tokenOriginOwned, &next)?),
                None => None,
            };
            Ok::<_, VaultError>((access, rotated))
        })
        .await
        .map_err(|_| VaultError::Unavailable)??;
        Ok(OauthRefreshOutcome {
            accessHandle: Some(accessHandle),
            rotatedRefreshHandle,
            invalidGrant: false,
            status,
        })
    }
}

pub struct QqTokenExchangeOutcome {
    pub accessHandle: Option<CredentialHandle>,
    pub expiresIn: u64,
    pub httpStatus: u16,
    pub upstreamCode: Option<i64>,
    pub upstreamMessage: Option<String>,
}

fn sanitizeQqUpstreamMessage(raw: Option<&str>, secret: &str) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    if !secret.is_empty() && memchr::memmem::find(text.as_bytes(), secret.as_bytes()).is_some() {
        return None;
    }
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

impl Vault {
    /// 仅限 `qqOfficial` 后台鉴权：在 `Vault` 内用已绑定的 `appSecret` 向 `bots.qq.com` 换取
    /// `QQBot <access_token>` 句柄并绑定到 `apiOrigin`；明文密钥与令牌永不离开 `Vault`。
    pub async fn exchangeQqAppToken(
        &self,
        secretHandle: &CredentialHandle,
        appId: &str,
        apiOrigin: &str,
    ) -> Result<QqTokenExchangeOutcome, VaultError> {
        const tokenEndpoint: &str = "https://bots.qq.com/app/getAppAccessToken";
        const allowedApiOrigins: &[&str] = &[
            "https://api.sgroup.qq.com",
            "https://sandbox.api.sgroup.qq.com",
        ];
        const maxTokenBodyBytes: usize = 64 * 1024;
        if !allowedApiOrigins.contains(&apiOrigin) || appId.trim().is_empty() {
            return Err(VaultError::Forbidden);
        }
        let secretBytes = self.loadAsync(secretHandle, "https://bots.qq.com").await?;
        let clientSecret =
            Zeroizing::new(String::from_utf8(secretBytes.to_vec()).map_err(|_| VaultError::Invalid)?);
        let payload = Zeroizing::new(
            serde_json::to_vec(&serde_json::json!({
                "appId": appId.trim(),
                "clientSecret": clientSecret.as_str(),
            }))
            .map_err(|_| VaultError::Invalid)?,
        );
        let parsed = Url::parse(tokenEndpoint).map_err(|_| VaultError::Invalid)?;
        let dest = origin::connect(&parsed).await?;
        let mut reply = timeout(
            Duration::from_secs(15),
            dest.client
                .post(parsed)
                .header("content-type", "application/json")
                .header("accept", "application/json")
                .body(payload.to_vec())
                .send(),
        )
        .await
        .map_err(|_| VaultError::Timeout)?
        .map_err(|_| VaultError::Unavailable)?;
        if !reply
            .remote_addr()
            .is_some_and(|peer| dest.addresses.contains(&peer))
            || reply.status().is_redirection()
        {
            return Err(VaultError::Forbidden);
        }
        let httpStatus = reply.status().as_u16();
        let mut raw = Zeroizing::new(Vec::new());
        while let Some(chunk) = timeout(Duration::from_secs(15), reply.chunk())
            .await
            .map_err(|_| VaultError::Timeout)?
            .map_err(|_| VaultError::Unavailable)?
        {
            if raw.len().saturating_add(chunk.len()) > maxTokenBodyBytes {
                return Err(VaultError::TooLarge);
            }
            raw.extend_from_slice(&chunk);
        }
        let body: serde_json::Value =
            serde_json::from_slice(&raw).unwrap_or(serde_json::Value::Null);
        let upstreamCode = body["code"]
            .as_i64()
            .or_else(|| body["code"].as_str().and_then(|s| s.parse().ok()))
            .or_else(|| body["ret"].as_i64());
        let upstreamMessage = sanitizeQqUpstreamMessage(
            body["message"].as_str().or_else(|| body["msg"].as_str()),
            clientSecret.as_str(),
        );
        if !(200..300).contains(&httpStatus) {
            return Ok(QqTokenExchangeOutcome {
                accessHandle: None,
                expiresIn: 0,
                httpStatus,
                upstreamCode,
                upstreamMessage,
            });
        }
        let Some(accessTokenStr) = body["access_token"].as_str().filter(|s| !s.is_empty()) else {
            return Ok(QqTokenExchangeOutcome {
                accessHandle: None,
                expiresIn: 0,
                httpStatus,
                upstreamCode,
                upstreamMessage,
            });
        };
        let accessToken = Zeroizing::new(accessTokenStr.to_owned());
        let expiresIn = body["expires_in"]
            .as_u64()
            .or_else(|| body["expires_in"].as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(7200)
            .max(60);
        let prefixed = Zeroizing::new(format!("QQBot {}", accessToken.as_str()));
        let vaultClone = self.clone();
        let apiOriginOwned = apiOrigin.to_owned();
        let handle = tokio::task::spawn_blocking(move || vaultClone.bind(&apiOriginOwned, &prefixed))
            .await
            .map_err(|_| VaultError::Unavailable)??;
        Ok(QqTokenExchangeOutcome {
            accessHandle: Some(handle),
            expiresIn,
            httpStatus,
            upstreamCode: None,
            upstreamMessage: None,
        })
    }
}

pub(crate) fn bearer(secret: &[u8]) -> Result<HeaderValue, VaultError> {
    if secret.len() > secretLimit {
        return Err(VaultError::TooLarge);
    }
    if secret.is_empty() || !secret.iter().all(|b| b.is_ascii_graphic()) {
        return Err(VaultError::Invalid);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(7 + secret.len()));
    bytes.extend_from_slice(b"Bearer ");
    bytes.extend_from_slice(secret);
    let mut h = HeaderValue::from_bytes(&bytes).map_err(|_| VaultError::Invalid)?;
    h.set_sensitive(true);
    Ok(h)
}

pub(crate) fn pluginAuthHeader(secret: &[u8]) -> Result<HeaderValue, VaultError> {
    if let Some(rest) = secret.strip_prefix(b"QQBot ") {
        if rest.is_empty()
            || secret.len() > secretLimit
            || !rest.iter().all(|b| b.is_ascii_graphic())
        {
            return Err(VaultError::Invalid);
        }
        let mut h = HeaderValue::from_bytes(secret).map_err(|_| VaultError::Invalid)?;
        h.set_sensitive(true);
        return Ok(h);
    }
    bearer(secret)
}

#[derive(Clone, Copy)]
pub enum ReadMethod {
    Get,
    Head,
}
pub struct FetchResult {
    pub status: u16,
    pub body: Vec<u8>,
}

/// 远程桌面宿主机自签持久 ECDSA P-256 DTLS 证书与 PKCS#8 私钥。
#[cfg(all(
    feature = "remoteDesktop",
    not(any(target_os = "android", target_os = "ios"))
))]
pub struct GeneratedDtlsCert {
    pub certDer: Vec<u8>,
    pub keyDer: Zeroizing<Vec<u8>>,
    pub fingerprint: String,
    pub notAfterMs: i64,
}

/// 生成用于远程桌面双向指纹固定的自签 ECDSA P-256 DTLS 证书。
/// 私钥以标准 PKCS#8 DER 包裹在 `Zeroizing` 中返回，不记录日志、不拼入错误信息。
#[cfg(all(
    feature = "remoteDesktop",
    not(any(target_os = "android", target_os = "ios"))
))]
pub fn generateRemoteDesktopDtlsCert() -> Result<GeneratedDtlsCert, VaultError> {
    let keyPair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .map_err(|_| VaultError::Unavailable)?;
    let mut params = rcgen::CertificateParams::new(vec!["coda-remote-desktop.local".to_owned()])
        .map_err(|_| VaultError::Unavailable)?;
    let mut dn = rcgen::DistinguishedName::new();
    dn.push(rcgen::DnType::CommonName, "coda-remote-desktop.local");
    dn.push(rcgen::DnType::OrganizationName, "Coda Bot");
    params.distinguished_name = dn;
    params.is_ca = rcgen::IsCa::ExplicitNoCa;
    params.key_usages = vec![
        rcgen::KeyUsagePurpose::DigitalSignature,
        rcgen::KeyUsagePurpose::KeyAgreement,
    ];
    let now = time::OffsetDateTime::now_utc();
    let notAfter = now + time::Duration::days(365);
    params.not_before = now - time::Duration::minutes(5);
    params.not_after = notAfter;
    let notAfterMs = notAfter.unix_timestamp().saturating_mul(1000);

    let cert = params
        .self_signed(&keyPair)
        .map_err(|_| VaultError::Unavailable)?;
    let certDer = cert.der().as_ref().to_vec();
    let keyDer = Zeroizing::new(keyPair.serialize_der());

    let digestBytes = digest::digest(&SHA256, &certDer);
    let mut fingerprint = String::with_capacity("sha-256 ".len() + 32 * 3 - 1);
    fingerprint.push_str("sha-256 ");
    for (idx, byte) in digestBytes.as_ref().iter().enumerate() {
        if idx > 0 {
            fingerprint.push(':');
        }
        use std::fmt::Write as _;
        let _ = write!(&mut fingerprint, "{byte:02X}");
    }

    Ok(GeneratedDtlsCert {
        certDer,
        keyDer,
        fingerprint,
        notAfterMs,
    })
}

mod pluginStream;
pub use pluginStream::{
    PluginFetchResult, PluginHttpMethod, SocketAuthExchange, SocketAuthFrame, VaultStream,
};

#[cfg(all(
    test,
    any(
        feature = "offlineProviders",
        feature = "desktopAccount",
        feature = "lanTls",
        feature = "harnessSsh",
        all(
            feature = "remoteDesktop",
            not(any(target_os = "android", target_os = "ios"))
        )
    )
))]
mod tests {
    use super::*;

    #[test]
    fn chunkedManifestPartCountIgnoresNormalSecrets() {
        let mut normal = vec![0x11u8; 32];
        normal.extend_from_slice(b"normal-refresh-token-payload");
        assert_eq!(chunkedManifestPartCount(&normal), None);
    }

    #[test]
    fn chunkedManifestPartCountParsesValidManifestAndRejectsInvalid() {
        let mut manifest = vec![0x22u8; 32];
        manifest.extend_from_slice(chunkedManifestMagic);
        manifest.push(3);
        manifest.extend_from_slice(&4096u16.to_be_bytes());
        assert_eq!(chunkedManifestPartCount(&manifest), Some(3));

        manifest[48] = 0;
        assert_eq!(chunkedManifestPartCount(&manifest), None);

        manifest[48] = maxChunkParts + 1;
        assert_eq!(chunkedManifestPartCount(&manifest), None);

        manifest[48] = 2;
        manifest.push(0);
        assert_eq!(chunkedManifestPartCount(&manifest), None);
    }
}

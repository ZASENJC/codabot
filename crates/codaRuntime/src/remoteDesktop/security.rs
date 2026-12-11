//! 宿主机远程桌面安全、凭据、双向指纹固定、短码、设备信任与会话审计。
//!
//! - 宿主机持久 ECDSA P-256 DTLS 证书私钥只存于系统钥匙串（`coda_core::credentials::Vault`），
//!   `hostIdentity.json` 只保存证书 DER Base64、指纹、创建时间与不透明凭据句柄，绝不落盘明文私钥。
//! - 信任列表绑定「账号 + 查看端 SHA-256 DTLS 指纹」，不依赖可伪造的自报请求头。
//! - 核对短码由两端 DTLS 证书指纹共同派生（与前端 `viewerIdentity.ts` 完全一致）。
//! - 会话审计只记录账号、指纹、自报设备名、时间、路径、时长与结果，绝不记录画面、剪贴板或键入内容。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::remoteDesktop::{MediaPath, SessionMode};
use base64::{Engine, engine::general_purpose::STANDARD as base64Std};
use coda_core::credentials::{
    CredentialHandle, Vault, VaultError, generateRemoteDesktopDtlsCert,
};
use parking_lot::Mutex;
use ring::digest::{self, SHA256};
use ring::hmac;
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write as _,
    fs,
    io::Write,
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tempfile::NamedTempFile;
use uuid::Uuid;
use zeroize::Zeroizing;

pub const defaultTrustDays: u32 = 30;
pub const maxTrustDays: u32 = 365;
pub const maxAuditEntries: usize = 500;
pub const unattendedPinIterations: u32 = 210_000;
pub const pinMaxConsecutiveFailures: u32 = 5;
pub const pinMaxCumulativeFailures: u32 = 10;
const pinSoftLockDurationMs: i64 = 15 * 60 * 1000;

const maxDeviceNameChars: usize = 120;
const defaultDeviceName: &str = "未命名设备";
const maxOutcomeChars: usize = 160;
const hostDtlsLifetimeMs: i64 = 365 * 86_400_000;
const hostDtlsExpiredMessage: &str = "宿主机远程控制证书已过期，请在宿主机设置 → 设备互联 → 远程控制中重置宿主机证书并重新核对短码";
const keychainUnavailableMessage: &str = "系统钥匙串不可用，无法安全保存宿主机远程控制证书私钥";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedDevice {
    pub id: String,
    pub accountKey: String,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostFingerprint: Option<String>,
    pub selfReportedName: String,
    pub createdAt: i64,
    pub expiresAt: i64,
    pub lastUsedAt: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: String,
    pub accountKey: String,
    pub viewerFingerprint: String,
    pub selfReportedDeviceName: String,
    pub startedAt: i64,
    pub endedAt: Option<i64>,
    pub durationMs: Option<u64>,
    pub mediaPath: Option<MediaPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relayBytes: Option<u64>,
    pub mode: SessionMode,
    pub outcome: String,
}

pub struct HostDtlsMaterial {
    pub certDerBase64: String,
    pub keyDerBase64: Zeroizing<String>,
    pub fingerprint: String,
    pub createdAt: i64,
    pub notAfterMs: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredHostIdentity {
    certDerBase64: String,
    fingerprint: String,
    keyHandle: String,
    createdAt: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notAfterMs: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredTurnSecretMeta {
    keyHandle: String,
    updatedAt: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredUnattendedPinMeta {
    keyHandle: String,
    saltHex: String,
    iterations: u32,
    #[serde(default)]
    consecutiveFailures: u32,
    #[serde(default)]
    cumulativeFailures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lockedUntil: Option<i64>,
    #[serde(default)]
    hardLocked: bool,
    updatedAt: i64,
}

/// 无人值守访问密码状态（仅公开元数据与锁定计数，绝不含校验器或盐密文以外密钥）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnattendedPinStatus {
    pub configured: bool,
    pub locked: bool,
    pub hardLocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lockedUntil: Option<i64>,
    pub consecutiveFailures: u32,
    pub cumulativeFailures: u32,
    pub remainingUntilSoftLock: u32,
    pub remainingUntilHardLock: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updatedAt: Option<i64>,
}

/// 创建无人值守会话前的 PIN 门禁状态。
#[derive(Clone, Debug)]
pub enum UnattendedGateState {
    NotConfigured,
    Ready {
        challenge: String,
        saltHex: String,
        iterations: u32,
    },
    SoftLocked {
        retryAfterSecs: u64,
    },
    HardLocked,
}

/// 无人值守 PIN 挑战应答验证结果。
#[derive(Clone, Debug)]
pub enum PinVerifyOutcome {
    Verified,
    NotConfigured,
    SoftLocked {
        retryAfterSecs: u64,
    },
    HardLocked,
    Mismatch {
        remainingAttempts: u32,
        softLocked: bool,
        hardLocked: bool,
        retryAfterSecs: Option<u64>,
    },
}

pub struct SecurityStore {
    rootDir: PathBuf,
    vaultProfile: String,
    identityLock: Mutex<()>,
    trustedLock: Mutex<()>,
    auditLock: Mutex<()>,
    turnLock: Mutex<()>,
    pinLock: Mutex<()>,
}

impl SecurityStore {
    pub fn new(dataDir: PathBuf, vaultProfile: String) -> Self {
        Self {
            rootDir: dataDir.join("remoteDesktop"),
            vaultProfile,
            identityLock: Mutex::new(()),
            trustedLock: Mutex::new(()),
            auditLock: Mutex::new(()),
            turnLock: Mutex::new(()),
            pinLock: Mutex::new(()),
        }
    }

    fn hostIdentityPath(&self) -> PathBuf {
        self.rootDir.join("hostIdentity.json")
    }

    fn trustedDevicesPath(&self) -> PathBuf {
        self.rootDir.join("trustedDevices.json")
    }

    fn auditPath(&self) -> PathBuf {
        self.rootDir.join("audit.json")
    }

    fn turnSecretPath(&self) -> PathBuf {
        self.rootDir.join("selfHostedTurn.json")
    }

    fn unattendedPinPath(&self) -> PathBuf {
        self.rootDir.join("unattendedPin.json")
    }

    pub fn ensureHostDtls(&self) -> Result<HostDtlsMaterial, String> {
        let mut regeneratedOnMissingKey = false;
        let result = (|| -> Result<HostDtlsMaterial, String> {
            let _guard = self.identityLock.lock();
            let vault = Vault::remoteDesktopDtls(&self.vaultProfile).map_err(mapVaultError)?;
            let path = self.hostIdentityPath();

            if let Some(raw) = readRegularFile(&path)? {
                let meta: StoredHostIdentity = serde_json::from_slice(&raw)
                    .map_err(|_| "宿主机远程控制证书元数据已损坏".to_owned())?;
                let certBase64 = meta.certDerBase64.trim();
                let certDer = base64Std
                    .decode(certBase64)
                    .map_err(|_| "宿主机远程控制证书编码无效".to_owned())?;
                if certDer.is_empty() {
                    return Err("宿主机远程控制证书内容为空".to_owned());
                }
                let (actualBytes, actualFingerprint) = sha256FingerprintOfBytes(&certDer);
                let storedBytes = parseFingerprintBytes(&meta.fingerprint)
                    .map_err(|_| "宿主机远程控制证书指纹格式无效".to_owned())?;
                if !bool::from(actualBytes.ct_eq(&storedBytes)) {
                    return Err("宿主机远程控制证书指纹与本地元数据不一致".to_owned());
                }
                let effectiveNotAfterMs = meta
                    .notAfterMs
                    .unwrap_or_else(|| meta.createdAt.saturating_add(hostDtlsLifetimeMs));
                if nowMillis() >= effectiveNotAfterMs {
                    return Err(hostDtlsExpiredMessage.to_owned());
                }

                let handle = CredentialHandle::fromWire(&meta.keyHandle)
                    .map_err(|_| "宿主机远程控制证书凭据句柄无效".to_owned())?;
                match vault.loadRemoteDesktopDtlsKey(&handle) {
                    Ok(keyDerBase64) => {
                        let decodedKey = Zeroizing::new(
                            base64Std
                                .decode(keyDerBase64.trim())
                                .map_err(|_| "系统钥匙串中的宿主机远程控制证书私钥格式无效".to_owned())?,
                        );
                        if decodedKey.is_empty() {
                            return Err("系统钥匙串中的宿主机远程控制证书私钥为空".to_owned());
                        }
                        drop(decodedKey);
                        return Ok(HostDtlsMaterial {
                            certDerBase64: certBase64.to_owned(),
                            keyDerBase64,
                            fingerprint: actualFingerprint,
                            createdAt: meta.createdAt,
                            notAfterMs: effectiveNotAfterMs,
                        });
                    }
                    Err(VaultError::Missing) => {
                        regeneratedOnMissingKey = true;
                        return self.generateAndStoreHostDtls(&vault);
                    }
                    Err(err) => return Err(mapVaultError(err)),
                }
            }

            self.generateAndStoreHostDtls(&vault)
        })();
        if regeneratedOnMissingKey && result.is_ok() {
            let _ = self.clearAllTrusted();
        }
        result
    }

    pub fn hostFingerprint(&self) -> Result<String, String> {
        self.ensureHostDtls().map(|material| material.fingerprint)
    }

    pub fn rotateHostDtls(&self) -> Result<String, String> {
        let material = {
            let _guard = self.identityLock.lock();
            let vault = Vault::remoteDesktopDtls(&self.vaultProfile).map_err(mapVaultError)?;
            let oldHandle = readRegularFile(&self.hostIdentityPath())
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_slice::<StoredHostIdentity>(&raw).ok())
                .and_then(|meta| CredentialHandle::fromWire(&meta.keyHandle).ok());

            let material = self.generateAndStoreHostDtls(&vault)?;
            if let Some(previous) = oldHandle {
                let _ = vault.removeRemoteDesktopDtlsKey(&previous);
            }
            material
        };
        let _ = self.clearAllTrusted();
        Ok(material.fingerprint)
    }

    fn generateAndStoreHostDtls(&self, vault: &Vault) -> Result<HostDtlsMaterial, String> {
        let generated = generateRemoteDesktopDtlsCert().map_err(mapVaultError)?;
        let certDerBase64 = base64Std.encode(&generated.certDer);
        let keyDerBase64 = Zeroizing::new(base64Std.encode(generated.keyDer.as_slice()));
        let createdAt = nowMillis();
        let notAfterMs = generated.notAfterMs;

        let handle = vault
            .bindRemoteDesktopDtlsKey(&keyDerBase64)
            .map_err(mapVaultError)?;
        let meta = StoredHostIdentity {
            certDerBase64: certDerBase64.clone(),
            fingerprint: generated.fingerprint.clone(),
            keyHandle: handle.toWire(),
            createdAt,
            notAfterMs: Some(notAfterMs),
        };
        let payload = match serde_json::to_vec_pretty(&meta) {
            Ok(bytes) => bytes,
            Err(_) => {
                let _ = vault.removeRemoteDesktopDtlsKey(&handle);
                return Err("序列化宿主机远程控制证书元数据失败".to_owned());
            }
        };
        if let Err(err) = writeAtomicPrivate(&self.hostIdentityPath(), &payload) {
            let _ = vault.removeRemoteDesktopDtlsKey(&handle);
            return Err(err);
        }

        Ok(HostDtlsMaterial {
            certDerBase64,
            keyDerBase64,
            fingerprint: generated.fingerprint,
            createdAt,
            notAfterMs,
        })
    }

    pub fn isTrusted(
        &self,
        accountKey: &str,
        viewerFingerprint: &str,
        hostFingerprint: &str,
    ) -> bool {
        let accountKey = accountKey.trim();
        if accountKey.is_empty()
            || parseFingerprintBytes(viewerFingerprint).is_err()
            || parseFingerprintBytes(hostFingerprint).is_err()
        {
            return false;
        }
        let _guard = self.trustedLock.lock();
        let Ok(mut list) = self.loadTrustedList() else {
            return false;
        };
        let now = nowMillis();
        let beforeLen = list.len();
        list.retain(|entry| now < entry.expiresAt);
        let matched = list.iter().any(|entry| {
            entry.accountKey == accountKey
                && fingerprintsMatch(&entry.fingerprint, viewerFingerprint)
                && entry
                    .hostFingerprint
                    .as_deref()
                    .is_some_and(|fp| fingerprintsMatch(fp, hostFingerprint))
        });
        if list.len() != beforeLen {
            let _ = self.saveTrustedList(&list);
        }
        matched
    }

    pub fn touchTrusted(
        &self,
        accountKey: &str,
        viewerFingerprint: &str,
        hostFingerprint: &str,
    ) {
        let accountKey = accountKey.trim();
        if accountKey.is_empty()
            || parseFingerprintBytes(viewerFingerprint).is_err()
            || parseFingerprintBytes(hostFingerprint).is_err()
        {
            return;
        }
        let _guard = self.trustedLock.lock();
        let Ok(mut list) = self.loadTrustedList() else {
            return;
        };
        let now = nowMillis();
        let beforeLen = list.len();
        list.retain(|entry| now < entry.expiresAt);
        let mut changed = list.len() != beforeLen;
        for entry in &mut list {
            if entry.accountKey == accountKey
                && fingerprintsMatch(&entry.fingerprint, viewerFingerprint)
                && entry
                    .hostFingerprint
                    .as_deref()
                    .is_some_and(|fp| fingerprintsMatch(fp, hostFingerprint))
            {
                entry.lastUsedAt = Some(now);
                changed = true;
            }
        }
        if changed {
            let _ = self.saveTrustedList(&list);
        }
    }

    pub fn trustDevice(
        &self,
        accountKey: &str,
        viewerFingerprint: &str,
        hostFingerprint: &str,
        selfReportedName: &str,
        trustDays: u32,
    ) -> Result<TrustedDevice, String> {
        let accountKey = accountKey.trim();
        if accountKey.is_empty() {
            return Err("账号标识不能为空".to_owned());
        }
        let fingerprint = normalizeFingerprint(viewerFingerprint)?;
        let hostFp = normalizeFingerprint(hostFingerprint)?;
        let cleanName = sanitizeDeviceName(selfReportedName);
        let days = if trustDays == 0 {
            defaultTrustDays
        } else {
            trustDays.clamp(1, maxTrustDays)
        };
        let now = nowMillis();
        let expiresAt = now.saturating_add(i64::from(days) * 86_400_000);

        let _guard = self.trustedLock.lock();
        let mut list = self.loadTrustedList()?;
        list.retain(|entry| now < entry.expiresAt);

        let record = if let Some(existing) = list.iter_mut().find(|entry| {
            entry.accountKey == accountKey && fingerprintsMatch(&entry.fingerprint, &fingerprint)
        }) {
            existing.fingerprint = fingerprint;
            existing.hostFingerprint = Some(hostFp);
            existing.selfReportedName = cleanName;
            existing.createdAt = now;
            existing.expiresAt = expiresAt;
            existing.clone()
        } else {
            let created = TrustedDevice {
                id: Uuid::new_v4().to_string(),
                accountKey: accountKey.to_owned(),
                fingerprint,
                hostFingerprint: Some(hostFp),
                selfReportedName: cleanName,
                createdAt: now,
                expiresAt,
                lastUsedAt: None,
            };
            list.insert(0, created.clone());
            created
        };

        self.saveTrustedList(&list)?;
        Ok(record)
    }

    pub fn clearAllTrusted(&self) -> Result<(), String> {
        let _guard = self.trustedLock.lock();
        self.saveTrustedList(&[])
    }

    pub fn listTrusted(&self) -> Vec<TrustedDevice> {
        let _guard = self.trustedLock.lock();
        let Ok(mut list) = self.loadTrustedList() else {
            return Vec::new();
        };
        let now = nowMillis();
        let beforeLen = list.len();
        list.retain(|entry| now < entry.expiresAt);
        if list.len() != beforeLen {
            let _ = self.saveTrustedList(&list);
        }
        list.sort_by_key(|a| std::cmp::Reverse(a.createdAt));
        list
    }

    pub fn revokeTrusted(&self, id: &str) -> Result<bool, String> {
        let targetId = id.trim();
        if targetId.is_empty() {
            return Ok(false);
        }
        let _guard = self.trustedLock.lock();
        let mut list = self.loadTrustedList()?;
        let now = nowMillis();
        let beforeLen = list.len();
        let mut removed = false;
        list.retain(|entry| {
            if entry.id == targetId {
                removed = true;
                return false;
            }
            now < entry.expiresAt
        });
        if removed || list.len() != beforeLen {
            self.saveTrustedList(&list)?;
        }
        Ok(removed)
    }

    pub fn recordAudit(&self, mut entry: AuditEntry) -> Result<(), String> {
        entry.id = sanitizeText(&entry.id, 128);
        if entry.id.is_empty() {
            entry.id = Uuid::new_v4().to_string();
        }
        entry.accountKey = sanitizeText(&entry.accountKey, 256);
        entry.viewerFingerprint = normalizeFingerprint(&entry.viewerFingerprint)
            .unwrap_or_else(|_| sanitizeText(&entry.viewerFingerprint, 128));
        entry.selfReportedDeviceName = sanitizeDeviceName(&entry.selfReportedDeviceName);
        entry.outcome = sanitizeText(&entry.outcome, maxOutcomeChars);

        let _guard = self.auditLock.lock();
        let mut list = self.loadAuditList()?;
        list.retain(|existing| existing.id != entry.id);
        list.insert(0, entry);
        list.truncate(maxAuditEntries);
        self.saveAuditList(&list)
    }

    pub fn updateAudit(
        &self,
        id: &str,
        updater: impl FnOnce(&mut AuditEntry),
    ) -> Result<(), String> {
        let targetId = id.trim();
        if targetId.is_empty() {
            return Ok(());
        }
        let _guard = self.auditLock.lock();
        let mut list = self.loadAuditList()?;
        let Some(item) = list.iter_mut().find(|entry| entry.id == targetId) else {
            return Ok(());
        };
        updater(item);
        item.selfReportedDeviceName = sanitizeDeviceName(&item.selfReportedDeviceName);
        item.outcome = sanitizeText(&item.outcome, maxOutcomeChars);
        item.viewerFingerprint = normalizeFingerprint(&item.viewerFingerprint)
            .unwrap_or_else(|_| sanitizeText(&item.viewerFingerprint, 128));
        self.saveAuditList(&list)
    }

    pub fn listAudit(&self) -> Vec<AuditEntry> {
        let _guard = self.auditLock.lock();
        let Ok(mut list) = self.loadAuditList() else {
            return Vec::new();
        };
        list.truncate(maxAuditEntries);
        list
    }

    pub fn clearAudit(&self) -> Result<(), String> {
        let _guard = self.auditLock.lock();
        self.saveAuditList(&[])
    }

    fn loadTrustedList(&self) -> Result<Vec<TrustedDevice>, String> {
        let Some(raw) = readRegularFile(&self.trustedDevicesPath())? else {
            return Ok(Vec::new());
        };
        if raw.iter().all(u8::is_ascii_whitespace) {
            return Ok(Vec::new());
        }
        serde_json::from_slice::<Vec<TrustedDevice>>(&raw)
            .map_err(|_| "已信任设备列表数据已损坏".to_owned())
    }

    fn saveTrustedList(&self, list: &[TrustedDevice]) -> Result<(), String> {
        let payload = serde_json::to_vec_pretty(list)
            .map_err(|_| "序列化已信任设备列表失败".to_owned())?;
        writeAtomicPrivate(&self.trustedDevicesPath(), &payload)
    }

    fn loadAuditList(&self) -> Result<Vec<AuditEntry>, String> {
        let Some(raw) = readRegularFile(&self.auditPath())? else {
            return Ok(Vec::new());
        };
        if raw.iter().all(u8::is_ascii_whitespace) {
            return Ok(Vec::new());
        }
        serde_json::from_slice::<Vec<AuditEntry>>(&raw)
            .map_err(|_| "远程控制审计记录数据已损坏".to_owned())
    }

    fn saveAuditList(&self, list: &[AuditEntry]) -> Result<(), String> {
        let payload = serde_json::to_vec_pretty(list)
            .map_err(|_| "序列化远程控制审计记录失败".to_owned())?;
        writeAtomicPrivate(&self.auditPath(), &payload)
    }

    pub fn hasTurnSecret(&self) -> bool {
        let _guard = self.turnLock.lock();
        let Ok(Some(raw)) = readRegularFile(&self.turnSecretPath()) else {
            return false;
        };
        let Ok(meta) = serde_json::from_slice::<StoredTurnSecretMeta>(&raw) else {
            return false;
        };
        CredentialHandle::fromWire(&meta.keyHandle).is_ok()
    }

    pub fn bindTurnSecret(&self, secret: &str) -> Result<(), String> {
        let _guard = self.turnLock.lock();
        let vault = Vault::remoteDesktopTurn(&self.vaultProfile).map_err(mapTurnVaultError)?;
        let path = self.turnSecretPath();
        let oldHandle = readRegularFile(&path)?
            .and_then(|raw| serde_json::from_slice::<StoredTurnSecretMeta>(&raw).ok())
            .and_then(|meta| CredentialHandle::fromWire(&meta.keyHandle).ok());

        let newHandle = vault
            .bindRemoteDesktopTurnSecret(secret)
            .map_err(mapTurnVaultError)?;
        let meta = StoredTurnSecretMeta {
            keyHandle: newHandle.toWire(),
            updatedAt: nowMillis(),
        };
        let payload = serde_json::to_vec_pretty(&meta)
            .map_err(|_| "序列化自建 TURN 凭据元数据失败".to_owned())?;
        if let Err(err) = writeAtomicPrivate(&path, &payload) {
            let _ = vault.removeRemoteDesktopTurnSecret(&newHandle);
            return Err(err);
        }
        if let Some(old) = oldHandle {
            let _ = vault.removeRemoteDesktopTurnSecret(&old);
        }
        Ok(())
    }

    pub fn loadTurnSecret(&self) -> Result<Option<Zeroizing<String>>, String> {
        let _guard = self.turnLock.lock();
        let Some(raw) = readRegularFile(&self.turnSecretPath())? else {
            return Ok(None);
        };
        let meta: StoredTurnSecretMeta = serde_json::from_slice(&raw)
            .map_err(|_| "自建 TURN 凭据元数据已损坏，请重新保存".to_owned())?;
        let handle = CredentialHandle::fromWire(&meta.keyHandle)
            .map_err(|_| "自建 TURN 凭据句柄无效，请重新保存".to_owned())?;
        let vault = Vault::remoteDesktopTurn(&self.vaultProfile).map_err(mapTurnVaultError)?;
        vault
            .loadRemoteDesktopTurnSecret(&handle)
            .map(Some)
            .map_err(mapTurnVaultError)
    }

    pub fn removeTurnSecret(&self) -> Result<(), String> {
        let _guard = self.turnLock.lock();
        let path = self.turnSecretPath();
        let oldHandle = readRegularFile(&path)?
            .and_then(|raw| serde_json::from_slice::<StoredTurnSecretMeta>(&raw).ok())
            .and_then(|meta| CredentialHandle::fromWire(&meta.keyHandle).ok());
        if path.exists() {
            fs::remove_file(&path).map_err(|_| "删除自建 TURN 凭据元数据失败".to_owned())?;
        }
        if let Some(old) = oldHandle
            && let Ok(vault) = Vault::remoteDesktopTurn(&self.vaultProfile)
        {
            let _ = vault.removeRemoteDesktopTurnSecret(&old);
        }
        Ok(())
    }

    pub fn getUnattendedPinStatus(&self) -> UnattendedPinStatus {
        let _guard = self.pinLock.lock();
        let Ok(Some(raw)) = readRegularFile(&self.unattendedPinPath()) else {
            return UnattendedPinStatus::default();
        };
        let Ok(meta) = serde_json::from_slice::<StoredUnattendedPinMeta>(&raw) else {
            return UnattendedPinStatus::default();
        };
        if CredentialHandle::fromWire(&meta.keyHandle).is_err() {
            return UnattendedPinStatus::default();
        }
        pinStatusFromMeta(&meta, nowMillis())
    }

    pub fn checkUnattendedPinGate(&self) -> Result<UnattendedGateState, String> {
        let _guard = self.pinLock.lock();
        let Some(raw) = readRegularFile(&self.unattendedPinPath())? else {
            return Ok(UnattendedGateState::NotConfigured);
        };
        let meta: StoredUnattendedPinMeta = serde_json::from_slice(&raw)
            .map_err(|_| "无人值守密码元数据已损坏，请在本机重新设置".to_owned())?;
        if meta.hardLocked {
            return Ok(UnattendedGateState::HardLocked);
        }
        let now = nowMillis();
        if let Some(until) = meta.lockedUntil
            && until > now
        {
            let retryAfterSecs = u64::try_from(until.saturating_sub(now))
                .unwrap_or(0)
                .div_ceil(1000)
                .max(1);
            return Ok(UnattendedGateState::SoftLocked { retryAfterSecs });
        }
        let handle = CredentialHandle::fromWire(&meta.keyHandle)
            .map_err(|_| "无人值守密码凭据句柄无效，请在本机重新设置".to_owned())?;
        let vault = Vault::remoteDesktopPin(&self.vaultProfile).map_err(mapPinVaultError)?;
        let _ = vault
            .loadRemoteDesktopPinVerifier(&handle)
            .map_err(mapPinVaultError)?;
        let challenge = generateRandomHex32()?;
        Ok(UnattendedGateState::Ready {
            challenge,
            saltHex: meta.saltHex,
            iterations: meta.iterations,
        })
    }

    pub fn setUnattendedPin(&self, pin: &str) -> Result<UnattendedPinStatus, String> {
        if !(6..=8).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err("无人值守密码须为 6 到 8 位数字".to_owned());
        }

        let mut saltBytes = [0u8; 16];
        SystemRandom::new()
            .fill(&mut saltBytes)
            .map_err(|_| "生成无人值守密码随机盐失败".to_owned())?;
        let saltHex = encodeHexLower(&saltBytes);

        let mut verifierBytes = Zeroizing::new([0u8; 32]);
        let iter = NonZeroU32::new(unattendedPinIterations).expect("non-zero pbkdf2 iterations");
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            iter,
            &saltBytes,
            pin.as_bytes(),
            &mut *verifierBytes,
        );
        let verifierHex = Zeroizing::new(encodeHexLower(&*verifierBytes));

        let _guard = self.pinLock.lock();
        let vault = Vault::remoteDesktopPin(&self.vaultProfile).map_err(mapPinVaultError)?;
        let path = self.unattendedPinPath();
        let oldHandle = readRegularFile(&path)?
            .and_then(|raw| serde_json::from_slice::<StoredUnattendedPinMeta>(&raw).ok())
            .and_then(|meta| CredentialHandle::fromWire(&meta.keyHandle).ok());

        let newHandle = vault
            .bindRemoteDesktopPinVerifier(&verifierHex)
            .map_err(mapPinVaultError)?;

        let meta = StoredUnattendedPinMeta {
            keyHandle: newHandle.toWire(),
            saltHex,
            iterations: unattendedPinIterations,
            consecutiveFailures: 0,
            cumulativeFailures: 0,
            lockedUntil: None,
            hardLocked: false,
            updatedAt: nowMillis(),
        };
        let payload = serde_json::to_vec_pretty(&meta)
            .map_err(|_| "序列化无人值守密码元数据失败".to_owned())?;
        if let Err(err) = writeAtomicPrivate(&path, &payload) {
            let _ = vault.removeRemoteDesktopPinVerifier(&newHandle);
            return Err(err);
        }
        if let Some(old) = oldHandle {
            let _ = vault.removeRemoteDesktopPinVerifier(&old);
        }
        Ok(pinStatusFromMeta(&meta, nowMillis()))
    }

    pub fn clearUnattendedPin(&self) -> Result<UnattendedPinStatus, String> {
        let _guard = self.pinLock.lock();
        let path = self.unattendedPinPath();
        let oldHandle = readRegularFile(&path)?
            .and_then(|raw| serde_json::from_slice::<StoredUnattendedPinMeta>(&raw).ok())
            .and_then(|meta| CredentialHandle::fromWire(&meta.keyHandle).ok());
        if path.exists() {
            fs::remove_file(&path).map_err(|_| "删除无人值守密码元数据失败".to_owned())?;
        }
        if let Some(old) = oldHandle
            && let Ok(vault) = Vault::remoteDesktopPin(&self.vaultProfile)
        {
            let _ = vault.removeRemoteDesktopPinVerifier(&old);
        }
        Ok(UnattendedPinStatus::default())
    }

    pub fn unlockUnattendedPin(&self) -> Result<UnattendedPinStatus, String> {
        let _guard = self.pinLock.lock();
        let path = self.unattendedPinPath();
        let Some(raw) = readRegularFile(&path)? else {
            return Err("尚未设置无人值守访问密码".to_owned());
        };
        let mut meta: StoredUnattendedPinMeta = serde_json::from_slice(&raw)
            .map_err(|_| "无人值守密码元数据已损坏，请重新设置密码".to_owned())?;
        meta.consecutiveFailures = 0;
        meta.cumulativeFailures = 0;
        meta.lockedUntil = None;
        meta.hardLocked = false;
        meta.updatedAt = nowMillis();
        let payload = serde_json::to_vec_pretty(&meta)
            .map_err(|_| "保存无人值守密码解锁状态失败".to_owned())?;
        writeAtomicPrivate(&path, &payload)?;
        Ok(pinStatusFromMeta(&meta, nowMillis()))
    }

    pub fn verifyUnattendedPinProof(
        &self,
        challenge: &str,
        viewerFingerprint: &str,
        hostFingerprint: &str,
        proofHex: &str,
    ) -> Result<PinVerifyOutcome, String> {
        let viewerNorm = normalizeFingerprint(viewerFingerprint)?;
        let hostNorm = normalizeFingerprint(hostFingerprint)?;

        let _guard = self.pinLock.lock();
        let path = self.unattendedPinPath();
        let Some(raw) = readRegularFile(&path)? else {
            return Ok(PinVerifyOutcome::NotConfigured);
        };
        let mut meta: StoredUnattendedPinMeta = serde_json::from_slice(&raw)
            .map_err(|_| "无人值守密码元数据已损坏，请在本机重新设置".to_owned())?;
        if meta.hardLocked {
            return Ok(PinVerifyOutcome::HardLocked);
        }
        let now = nowMillis();
        if let Some(until) = meta.lockedUntil
            && until > now
        {
            let retryAfterSecs = u64::try_from(until.saturating_sub(now))
                .unwrap_or(0)
                .div_ceil(1000)
                .max(1);
            return Ok(PinVerifyOutcome::SoftLocked { retryAfterSecs });
        }

        let handle = CredentialHandle::fromWire(&meta.keyHandle)
            .map_err(|_| "无人值守密码凭据句柄无效，请在本机重新设置".to_owned())?;
        let vault = Vault::remoteDesktopPin(&self.vaultProfile).map_err(mapPinVaultError)?;
        let verifierHex = match vault.loadRemoteDesktopPinVerifier(&handle) {
            Ok(val) => val,
            Err(VaultError::Missing) => return Ok(PinVerifyOutcome::NotConfigured),
            Err(err) => return Err(mapPinVaultError(err)),
        };
        let verifierBytes = Zeroizing::new(parseHex32(verifierHex.trim())?);

        let canonical = format!("coda-rd-pin-v1\n{challenge}\n{viewerNorm}\n{hostNorm}");
        let key = hmac::Key::new(hmac::HMAC_SHA256, &*verifierBytes);
        let expectedTag = hmac::sign(&key, canonical.as_bytes());
        let matched = parseHex32(proofHex.trim())
            .map(|provided| bool::from(expectedTag.as_ref().ct_eq(&provided)))
            .unwrap_or(false);

        if matched {
            meta.consecutiveFailures = 0;
            meta.cumulativeFailures = 0;
            meta.lockedUntil = None;
            meta.hardLocked = false;
            let payload = serde_json::to_vec_pretty(&meta)
                .map_err(|_| "保存无人值守密码状态失败".to_owned())?;
            writeAtomicPrivate(&path, &payload)?;
            return Ok(PinVerifyOutcome::Verified);
        }

        meta.consecutiveFailures = meta.consecutiveFailures.saturating_add(1);
        meta.cumulativeFailures = meta.cumulativeFailures.saturating_add(1);

        let mut hardLocked = false;
        let mut softLocked = false;
        let mut retryAfterSecs = None;

        if meta.cumulativeFailures >= pinMaxCumulativeFailures {
            meta.hardLocked = true;
            meta.lockedUntil = None;
            hardLocked = true;
        } else if meta.consecutiveFailures >= pinMaxConsecutiveFailures {
            let until = now.saturating_add(pinSoftLockDurationMs);
            meta.lockedUntil = Some(until);
            meta.consecutiveFailures = 0;
            softLocked = true;
            retryAfterSecs = Some((pinSoftLockDurationMs / 1000) as u64);
        }

        let payload = serde_json::to_vec_pretty(&meta)
            .map_err(|_| "保存无人值守密码失败计数失败".to_owned())?;
        writeAtomicPrivate(&path, &payload)?;

        if hardLocked {
            return Ok(PinVerifyOutcome::Mismatch {
                remainingAttempts: 0,
                softLocked: false,
                hardLocked: true,
                retryAfterSecs: None,
            });
        }
        if softLocked {
            return Ok(PinVerifyOutcome::Mismatch {
                remainingAttempts: 0,
                softLocked: true,
                hardLocked: false,
                retryAfterSecs,
            });
        }

        let remSoft = pinMaxConsecutiveFailures.saturating_sub(meta.consecutiveFailures);
        let remHard = pinMaxCumulativeFailures.saturating_sub(meta.cumulativeFailures);
        Ok(PinVerifyOutcome::Mismatch {
            remainingAttempts: remSoft.min(remHard),
            softLocked: false,
            hardLocked: false,
            retryAfterSecs: None,
        })
    }
}

fn pinStatusFromMeta(meta: &StoredUnattendedPinMeta, now: i64) -> UnattendedPinStatus {
    let activeLockedUntil = meta.lockedUntil.filter(|&until| until > now);
    let locked = meta.hardLocked || activeLockedUntil.is_some();
    UnattendedPinStatus {
        configured: true,
        locked,
        hardLocked: meta.hardLocked,
        lockedUntil: activeLockedUntil,
        consecutiveFailures: meta.consecutiveFailures,
        cumulativeFailures: meta.cumulativeFailures,
        remainingUntilSoftLock: pinMaxConsecutiveFailures.saturating_sub(meta.consecutiveFailures),
        remainingUntilHardLock: pinMaxCumulativeFailures.saturating_sub(meta.cumulativeFailures),
        updatedAt: Some(meta.updatedAt),
    }
}

fn mapPinVaultError(err: VaultError) -> String {
    match err {
        VaultError::Unavailable | VaultError::Timeout | VaultError::Busy => {
            "系统钥匙串不可用，无法安全保存或读取无人值守访问密码".to_owned()
        }
        VaultError::Forbidden => "系统钥匙串拒绝访问无人值守访问密码".to_owned(),
        VaultError::Missing => "系统钥匙串中缺少无人值守访问密码校验器，请重新设置".to_owned(),
        VaultError::Invalid => "无人值守访问密码参数无效".to_owned(),
        VaultError::TooLarge => "无人值守访问密码数据超出钥匙串大小限制".to_owned(),
    }
}

pub fn generateRandomHex32() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "生成密码学随机挑战失败".to_owned())?;
    Ok(encodeHexLower(&bytes))
}

fn encodeHexLower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn mapTurnVaultError(err: VaultError) -> String {
    match err {
        VaultError::Unavailable | VaultError::Timeout | VaultError::Busy => {
            "系统钥匙串不可用，无法安全保存自建 TURN 共享密钥".to_owned()
        }
        VaultError::Forbidden => "系统钥匙串拒绝访问自建 TURN 共享密钥".to_owned(),
        VaultError::Missing => "系统钥匙串中缺少自建 TURN 共享密钥，请重新保存配置".to_owned(),
        VaultError::Invalid => "自建 TURN 共享密钥参数无效".to_owned(),
        VaultError::TooLarge => "自建 TURN 共享密钥超出钥匙串大小限制".to_owned(),
    }
}

/// 生成 16 字节（32 位小写十六进制）密码学安全随机标签，用于 TURN 短期用户名。
pub fn generateRandomHex16() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "生成随机中转凭据标签失败".to_owned())?;
    let mut out = String::with_capacity(32);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

/// 归一化指纹为 `"sha-256 AA:BB:..."`（32 字节大写十六进制）；非法格式返回 Err。
pub fn normalizeFingerprint(raw: &str) -> Result<String, String> {
    let bytes = parseFingerprintBytes(raw)?;
    Ok(formatFingerprint(&bytes))
}

/// 从 SDP 中提取 `a=fingerprint:sha-256 ...`。
/// 安全要求：若出现多条 `a=fingerprint` 行，必须全部归一化后完全一致，否则拒绝（防止 SDP 注入）；
/// 不接受非 sha-256 算法（如 sha-1）。
pub fn extractSdpFingerprint(sdp: &str) -> Result<String, String> {
    if sdp.as_bytes().contains(&0) {
        return Err("SDP 内容无效".to_owned());
    }
    const prefix: &str = "a=fingerprint:";
    let mut found: Option<([u8; 32], String)> = None;
    for rawLine in sdp.split(['\r', '\n']) {
        let line = rawLine.trim();
        let Some(head) = line.get(..prefix.len()) else {
            continue;
        };
        if !head.eq_ignore_ascii_case(prefix) {
            continue;
        }
        let value = line[prefix.len()..].trim();
        let mut parts = value.split_whitespace();
        let algo = parts
            .next()
            .ok_or_else(|| "SDP 证书指纹行格式无效".to_owned())?;
        let hexPart = parts
            .next()
            .ok_or_else(|| "SDP 证书指纹缺少算法或摘要".to_owned())?;
        if parts.next().is_some() {
            return Err("SDP 证书指纹行包含多余内容".to_owned());
        }
        if !algo.eq_ignore_ascii_case("sha-256") {
            return Err("SDP 仅接受 sha-256 证书指纹".to_owned());
        }
        let bytes = parseHex32(hexPart)?;
        let normalized = formatFingerprint(&bytes);
        if let Some((prevBytes, _)) = &found {
            if !bool::from(prevBytes.ct_eq(&bytes)) {
                return Err("SDP 包含不一致的多条证书指纹".to_owned());
            }
        } else {
            found = Some((bytes, normalized));
        }
    }
    found
        .map(|(_, normalized)| normalized)
        .ok_or_else(|| "SDP 中缺少 sha-256 证书指纹".to_owned())
}

/// 归一化后使用 `subtle::ConstantTimeEq` 恒定时间比对两个指纹。
pub fn fingerprintsMatch(a: &str, b: &str) -> bool {
    let (Ok(bytesA), Ok(bytesB)) = (parseFingerprintBytes(a), parseFingerprintBytes(b)) else {
        return false;
    };
    bool::from(bytesA.ct_eq(&bytesB))
}

/// 由宿主机指纹与查看端指纹共同派生 6 位核对短码（格式 `"XXX-XXX"`）。
/// 精确算法（与前端 `viewerIdentity.ts` 完全一致）：
/// - 分别调用 `normalizeFingerprint`；
/// - 拼接 UTF-8 字符串 `format!("coda-rd-v1|host:{hostNorm}|viewer:{viewerNorm}")`；
/// - 计算 SHA-256 摘要，取前 4 字节大端 `u32` 对 `1_000_000` 取模；
/// - 格式化为 `format!("{:03}-{:03}", code / 1000, code % 1000)`。
pub fn deriveShortCode(hostFingerprint: &str, viewerFingerprint: &str) -> Result<String, String> {
    let hostNorm = normalizeFingerprint(hostFingerprint)?;
    let viewerNorm = normalizeFingerprint(viewerFingerprint)?;
    let input = format!("coda-rd-v1|host:{hostNorm}|viewer:{viewerNorm}");
    let sum = digest::digest(&SHA256, input.as_bytes());
    let bytes = sum.as_ref();
    let num = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let code = num % 1_000_000;
    Ok(format!("{:03}-{:03}", code / 1000, code % 1000))
}

fn nowMillis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn mapVaultError(err: VaultError) -> String {
    match err {
        VaultError::Unavailable | VaultError::Timeout | VaultError::Busy => {
            keychainUnavailableMessage.to_owned()
        }
        VaultError::Forbidden => "系统钥匙串拒绝访问宿主机远程控制证书私钥".to_owned(),
        VaultError::Missing => "系统钥匙串中缺少宿主机远程控制证书私钥".to_owned(),
        VaultError::Invalid => "宿主机远程控制证书凭据参数无效".to_owned(),
        VaultError::TooLarge => "宿主机远程控制证书私钥超出钥匙串大小限制".to_owned(),
    }
}

fn isBidiControl(c: char) -> bool {
    matches!(
        c,
        '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn sanitizeText(raw: &str, maxChars: usize) -> String {
    let mut out = String::new();
    let mut prevSpace = false;
    let mut count = 0usize;
    for c in raw.chars() {
        if count >= maxChars {
            break;
        }
        if isBidiControl(c) {
            continue;
        }
        if c.is_control() {
            if matches!(c, '\t' | '\n' | '\r') && !out.is_empty() && !prevSpace {
                out.push(' ');
                prevSpace = true;
                count += 1;
            }
            continue;
        }
        if c.is_whitespace() {
            if !out.is_empty() && !prevSpace {
                out.push(' ');
                prevSpace = true;
                count += 1;
            }
            continue;
        }
        out.push(c);
        prevSpace = false;
        count += 1;
    }
    out.trim().to_owned()
}

fn sanitizeDeviceName(raw: &str) -> String {
    let cleaned = sanitizeText(raw, maxDeviceNameChars);
    if cleaned.is_empty() {
        defaultDeviceName.to_owned()
    } else {
        cleaned
    }
}

fn decodeHexNibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parseHex32(hexBody: &str) -> Result<[u8; 32], String> {
    let bytes = hexBody.as_bytes();
    let mut out = [0u8; 32];
    if bytes.len() == 95 {
        for (i, slot) in out.iter_mut().enumerate() {
            let offset = i * 3;
            let hi = decodeHexNibble(bytes[offset])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            let lo = decodeHexNibble(bytes[offset + 1])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            if i < 31 && bytes[offset + 2] != b':' {
                return Err("证书指纹分隔符格式无效".to_owned());
            }
            *slot = (hi << 4) | lo;
        }
        return Ok(out);
    }
    if bytes.len() == 64 {
        for (i, slot) in out.iter_mut().enumerate() {
            let offset = i * 2;
            let hi = decodeHexNibble(bytes[offset])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            let lo = decodeHexNibble(bytes[offset + 1])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            *slot = (hi << 4) | lo;
        }
        return Ok(out);
    }
    Err("证书指纹长度无效（须为 32 字节 SHA-256 指纹）".to_owned())
}

fn parseFingerprintBytes(raw: &str) -> Result<[u8; 32], String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("证书指纹不能为空".to_owned());
    }
    let mut parts = trimmed.split_whitespace();
    let first = parts
        .next()
        .ok_or_else(|| "证书指纹不能为空".to_owned())?;
    if let Some(second) = parts.next() {
        if parts.next().is_some() {
            return Err("证书指纹格式无效（包含多余片段）".to_owned());
        }
        if !first.eq_ignore_ascii_case("sha-256") {
            return Err("仅支持 sha-256 证书指纹".to_owned());
        }
        return parseHex32(second);
    }
    parseHex32(first)
}

fn formatFingerprint(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity("sha-256 ".len() + 32 * 3 - 1);
    out.push_str("sha-256 ");
    for (idx, byte) in bytes.iter().enumerate() {
        if idx > 0 {
            out.push(':');
        }
        let _ = write!(&mut out, "{byte:02X}");
    }
    out
}

fn sha256FingerprintOfBytes(data: &[u8]) -> ([u8; 32], String) {
    let actual = digest::digest(&SHA256, data);
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(actual.as_ref());
    let formatted = formatFingerprint(&bytes);
    (bytes, formatted)
}

fn ensureSafeDir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir).map_err(|_| "创建远程控制数据目录失败".to_owned())?;
    }
    let meta = fs::symlink_metadata(dir).map_err(|_| "读取远程控制数据目录状态失败".to_owned())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("远程控制数据目录不安全".to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn readRegularFile(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("读取远程控制数据文件状态失败".to_owned()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("远程控制数据文件不安全".to_owned());
    }
    fs::read(path)
        .map(Some)
        .map_err(|_| "读取远程控制数据文件失败".to_owned())
}

fn writeAtomicPrivate(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "远程控制数据文件路径无效".to_owned())?;
    ensureSafeDir(dir)?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err("远程控制数据文件不安全".to_owned());
    }
    let mut temp =
        NamedTempFile::new_in(dir).map_err(|_| "创建远程控制临时数据文件失败".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = temp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    temp.write_all(bytes)
        .map_err(|_| "写入远程控制数据文件失败".to_owned())?;
    temp.as_file()
        .sync_all()
        .map_err(|_| "刷盘远程控制数据文件失败".to_owned())?;
    temp.persist(path)
        .map_err(|_| "原子替换远程控制数据文件失败".to_owned())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

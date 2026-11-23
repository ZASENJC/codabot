//! Keychain-backed LAN TLS credential persistence and atomic legacy migration.
//! Legacy files (`lanTls.json` / `mobileLinkTls.json`) are backed up and left untouched;
//! `*Vault.json` stores only non-secret metadata and a 43-char opaque keychain handle.
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    LanTlsError, LanTlsProfile, LanTlsPublicCert,
    cert::{
        generateLanCert, isCertExpiringSoon, sha256Hex, validateDeviceId, verifyCertAndKeyPair,
    },
    nowMillis,
};
use crate::credentials::{CredentialHandle, Vault};
use rustls::sign::CertifiedKey;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::NamedTempFile;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

pub(crate) const storedStateVersion: u32 = 1;
const legacyStateVersion: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoredLanTlsVaultState {
    pub storedStateVersion: u32,
    pub profile: LanTlsProfile,
    pub deviceId: String,
    pub cert: String,
    pub fingerprint: String,
    pub shortFingerprint: String,
    pub createdAt: u64,
    pub notBefore: u64,
    pub notAfter: u64,
    pub keyHandle: String,
}

#[derive(Debug, Deserialize)]
struct LegacyLanTlsRecord {
    version: u32,
    deviceId: String,
    cert: String,
    key: String,
    #[serde(default)]
    createdAt: Option<u64>,
}

impl Drop for LegacyLanTlsRecord {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyBackupManifest {
    profile: LanTlsProfile,
    timestamp: u64,
    legacyFileName: String,
    legacySha256: String,
    backupFileName: String,
}

pub(crate) struct LoadedLanTlsMaterial {
    pub publicCert: LanTlsPublicCert,
    pub certifiedKey: Arc<CertifiedKey>,
}

/// Derive a stable keychain profile namespace from the effective data directory,
/// matching `desktopAccount::migration::deriveVaultProfile`.
pub fn deriveVaultProfile(dataDir: &Path, isolated: bool) -> Result<String, LanTlsError> {
    if !isolated {
        return Ok("desktop".to_owned());
    }
    fs::create_dir_all(dataDir).map_err(|_| LanTlsError::unavailable("DATA_DIR_UNAVAILABLE"))?;
    let canonical =
        fs::canonicalize(dataDir).map_err(|_| LanTlsError::unavailable("DATA_DIR_UNAVAILABLE"))?;
    let mut normalized = canonical.to_string_lossy().into_owned();
    #[cfg(target_os = "windows")]
    {
        if let Some(rest) = normalized.strip_prefix(r"\\?\UNC\") {
            normalized = format!(r"\\{rest}");
        } else if let Some(rest) = normalized.strip_prefix(r"\\?\") {
            normalized = rest.to_owned();
        }
        normalized = normalized.to_lowercase();
    }
    #[cfg(target_os = "macos")]
    {
        normalized = normalized.to_lowercase();
    }
    let hash = sha256Hex(normalized.as_bytes());
    Ok(format!("desktop-dir:{}", &hash[..16]))
}

fn legacyFileName(profile: LanTlsProfile) -> &'static str {
    match profile {
        LanTlsProfile::Relay => "lanTls.json",
        LanTlsProfile::Direct => "mobileLinkTls.json",
    }
}

fn vaultFileName(profile: LanTlsProfile) -> &'static str {
    match profile {
        LanTlsProfile::Relay => "lanTlsVault.json",
        LanTlsProfile::Direct => "mobileLinkTlsVault.json",
    }
}

fn legacyPath(dataDir: &Path, profile: LanTlsProfile) -> PathBuf {
    dataDir.join(legacyFileName(profile))
}

fn vaultPath(dataDir: &Path, profile: LanTlsProfile) -> PathBuf {
    dataDir.join(vaultFileName(profile))
}

fn keyBinding(profile: LanTlsProfile, deviceId: &str) -> String {
    format!("lanTls:{}:{deviceId}", profile.asStr())
}

fn ensureSafeDirectory(dir: &Path) -> Result<(), LanTlsError> {
    if !dir.exists() {
        fs::create_dir_all(dir).map_err(|_| LanTlsError::unavailable("STORAGE_UNAVAILABLE"))?;
    }
    let meta =
        fs::symlink_metadata(dir).map_err(|_| LanTlsError::unavailable("STORAGE_UNAVAILABLE"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(LanTlsError::unavailable("UNSAFE_STORAGE_DIR"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn readRegularBytes(path: &Path) -> Result<Option<Vec<u8>>, LanTlsError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(LanTlsError::unavailable("STORAGE_READ_ERROR")),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(LanTlsError::unavailable("UNSAFE_STORAGE_FILE"));
    }
    fs::read(path)
        .map(Some)
        .map_err(|_| LanTlsError::unavailable("STORAGE_READ_ERROR"))
}

fn writePrivateAtomic(path: &Path, bytes: &[u8]) -> Result<(), LanTlsError> {
    let dir = path
        .parent()
        .ok_or_else(|| LanTlsError::unavailable("STORAGE_UNAVAILABLE"))?;
    ensureSafeDirectory(dir)?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(LanTlsError::unavailable("UNSAFE_STORAGE_FILE"));
    }
    let mut temp =
        NamedTempFile::new_in(dir).map_err(|_| LanTlsError::unavailable("STORAGE_WRITE_ERROR"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = temp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    temp.write_all(bytes)
        .map_err(|_| LanTlsError::unavailable("STORAGE_WRITE_ERROR"))?;
    temp.as_file()
        .sync_all()
        .map_err(|_| LanTlsError::unavailable("STORAGE_WRITE_ERROR"))?;
    temp.persist(path)
        .map_err(|_| LanTlsError::unavailable("STORAGE_WRITE_ERROR"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn findReusableBackup(
    dataDir: &Path,
    profile: LanTlsProfile,
    legacyName: &str,
    legacySha256: &str,
) -> bool {
    let Ok(entries) = fs::read_dir(dataDir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(nameStr) = name.to_str() else {
            continue;
        };
        if !nameStr.starts_with("migrationBackup.") || !nameStr.ends_with(".sha256.json") {
            continue;
        }
        let Ok(Some(bytes)) = readRegularBytes(&entry.path()) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_slice::<LegacyBackupManifest>(&bytes) else {
            continue;
        };
        if manifest.profile != profile
            || manifest.legacyFileName != legacyName
            || manifest.legacySha256 != legacySha256
        {
            continue;
        }
        let backupOk = readRegularBytes(&dataDir.join(&manifest.backupFileName))
            .ok()
            .flatten()
            .is_some_and(|b| sha256Hex(&b) == legacySha256);
        if backupOk {
            return true;
        }
    }
    false
}

fn ensureLegacyBackup(
    dataDir: &Path,
    profile: LanTlsProfile,
    rawLegacy: &[u8],
) -> Result<(), LanTlsError> {
    let legacyName = legacyFileName(profile);
    let legacySha256 = sha256Hex(rawLegacy);
    if findReusableBackup(dataDir, profile, legacyName, &legacySha256) {
        return Ok(());
    }
    let mut ts = nowMillis();
    while dataDir
        .join(format!("migrationBackup.{ts}.sha256.json"))
        .exists()
        || dataDir
            .join(format!("{legacyName}.preVaultBackup.{ts}"))
            .exists()
    {
        ts = ts.saturating_add(1);
    }
    let backupFileName = format!("{legacyName}.preVaultBackup.{ts}");
    let manifestFileName = format!("migrationBackup.{ts}.sha256.json");

    writePrivateAtomic(&dataDir.join(&backupFileName), rawLegacy)?;

    let manifest = LegacyBackupManifest {
        profile,
        timestamp: ts,
        legacyFileName: legacyName.to_owned(),
        legacySha256,
        backupFileName,
    };
    let manifestBytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|_| LanTlsError::unavailable("SERIALIZE_ERROR"))?;
    writePrivateAtomic(&dataDir.join(&manifestFileName), &manifestBytes)?;
    Ok(())
}

async fn rollbackJournal(vault: &Vault, journal: Vec<CredentialHandle>) {
    for handle in journal.into_iter().rev() {
        let _ = vault.removeChunkedAsync(&handle).await;
    }
}

async fn bindAndVerifyKey(
    vault: &Vault,
    binding: &str,
    keyPem: Zeroizing<String>,
    journal: &mut Vec<CredentialHandle>,
) -> Result<String, LanTlsError> {
    let handle = vault
        .bindRecordChunkedAsync(binding, keyPem)
        .await
        .map_err(LanTlsError::fromVault)?;
    journal.push(handle.clone());
    vault
        .authorizeRecordChunkedAsync(&handle, binding)
        .await
        .map_err(LanTlsError::fromVault)?;
    Ok(handle.toWire())
}

fn toPublicCert(state: &StoredLanTlsVaultState) -> LanTlsPublicCert {
    LanTlsPublicCert {
        profile: state.profile,
        deviceId: state.deviceId.clone(),
        serverName: format!("{}.coda.local", state.deviceId),
        cert: state.cert.clone(),
        fingerprint: state.fingerprint.clone(),
        shortFingerprint: state.shortFingerprint.clone(),
        createdAt: state.createdAt,
        notBefore: state.notBefore,
        notAfter: state.notAfter,
    }
}

fn serializeVaultState(state: &StoredLanTlsVaultState) -> Result<Vec<u8>, LanTlsError> {
    serde_json::to_vec_pretty(state).map_err(|_| LanTlsError::unavailable("SERIALIZE_ERROR"))
}

async fn generateAndPersist(
    dataDir: &Path,
    vault: &Vault,
    profile: LanTlsProfile,
    deviceId: &str,
) -> Result<LoadedLanTlsMaterial, LanTlsError> {
    let generated = generateLanCert(deviceId, profile.validityDays()).map_err(|err| {
        LanTlsError::unavailableWithMessage("CERT_GENERATE_FAILED", err.message())
    })?;

    let now = nowMillis();
    let notBefore = generated
        .parsed
        .notBeforeMs
        .unwrap_or_else(|| now.saturating_sub(5 * 60 * 1000));
    let notAfter = generated
        .parsed
        .notAfterMs
        .unwrap_or_else(|| now.saturating_add((profile.validityDays() as u64) * 86_400_000));

    let binding = keyBinding(profile, &generated.deviceId);
    let mut journal: Vec<CredentialHandle> = Vec::new();
    let keyHandle = match bindAndVerifyKey(vault, &binding, generated.keyPem, &mut journal).await {
        Ok(h) => h,
        Err(err) => {
            rollbackJournal(vault, journal).await;
            return Err(err);
        }
    };

    let state = StoredLanTlsVaultState {
        storedStateVersion,
        profile,
        deviceId: generated.deviceId,
        cert: generated.certPem,
        fingerprint: generated.parsed.fingerprint,
        shortFingerprint: generated.parsed.shortFingerprint,
        createdAt: now,
        notBefore,
        notAfter,
        keyHandle,
    };

    let bytes = match serializeVaultState(&state) {
        Ok(b) => b,
        Err(err) => {
            rollbackJournal(vault, journal).await;
            return Err(err);
        }
    };
    if let Err(err) = writePrivateAtomic(&vaultPath(dataDir, profile), &bytes) {
        rollbackJournal(vault, journal).await;
        return Err(err);
    }

    Ok(LoadedLanTlsMaterial {
        publicCert: toPublicCert(&state),
        certifiedKey: generated.certifiedKey,
    })
}

/// Ensure valid LAN TLS credentials exist in the OS keychain and `*Vault.json`.
/// - If `*Vault.json` exists, loads private key from keychain and verifies pairing + expiry.
/// - If `*Vault.json` does not exist and legacy `lanTls.json` / `mobileLinkTls.json` exists,
///   backs up the legacy file first, migrates it as-is if valid and not expiring soon (preserving
///   fingerprint), or regenerates if corrupt/expired/expiring/mismatched.
/// - Never deletes legacy files or downgrades on keychain/storage error (returns 503).
pub(crate) async fn ensureProfileMaterial(
    dataDir: &Path,
    vaultProfile: &str,
    profile: LanTlsProfile,
    requestedDeviceId: Option<&str>,
    forceRotate: bool,
) -> Result<LoadedLanTlsMaterial, LanTlsError> {
    ensureSafeDirectory(dataDir)?;

    let normalizedRequested = match requestedDeviceId {
        Some(raw) => {
            Some(validateDeviceId(raw).map_err(|err| LanTlsError::badRequest(err.message()))?)
        }
        None => None,
    };

    if matches!(profile, LanTlsProfile::Relay) && normalizedRequested.is_none() {
        return Err(LanTlsError::badRequest("局域网接力需要有效的设备标识"));
    }

    let vault = Vault::lanTls(vaultProfile, profile.asStr()).map_err(LanTlsError::fromVault)?;
    let vPath = vaultPath(dataDir, profile);

    // Case 1: `*Vault.json` already exists — keychain is the sole authority; never fall back to legacy.
    if let Some(rawVault) = readRegularBytes(&vPath)? {
        let state: StoredLanTlsVaultState = serde_json::from_slice(&rawVault)
            .map_err(|_| LanTlsError::unavailable("VAULT_STATE_INVALID"))?;
        if state.storedStateVersion != storedStateVersion || state.profile != profile {
            return Err(LanTlsError::unavailable("VAULT_STATE_INVALID"));
        }
        let storedDeviceId = validateDeviceId(&state.deviceId)
            .map_err(|_| LanTlsError::unavailable("VAULT_STATE_INVALID"))?;
        let oldHandle = CredentialHandle::fromWire(&state.keyHandle)
            .map_err(|_| LanTlsError::unavailable("VAULT_HANDLE_INVALID"))?;

        let targetDeviceId = normalizedRequested
            .clone()
            .unwrap_or_else(|| storedDeviceId.clone());

        let binding = keyBinding(profile, &storedDeviceId);
        let keyBytes = vault
            .loadChunkedAsync(&oldHandle, &binding)
            .await
            .map_err(LanTlsError::fromVault)?;
        let keyPem = Zeroizing::new(
            std::str::from_utf8(&keyBytes)
                .map_err(|_| LanTlsError::unavailable("VAULT_KEY_CORRUPT"))?
                .to_owned(),
        );

        let verified = verifyCertAndKeyPair(&state.cert, &keyPem, &storedDeviceId).ok();
        let canReuse = !forceRotate
            && storedDeviceId == targetDeviceId
            && verified.as_ref().is_some_and(|v| {
                v.parsed.fingerprint == state.fingerprint
                    && !isCertExpiringSoon(&v.parsed.der, profile.rotateWindowSecs())
            });

        if canReuse && let Some(v) = verified {
            return Ok(LoadedLanTlsMaterial {
                publicCert: toPublicCert(&state),
                certifiedKey: v.certifiedKey,
            });
        }

        // Rotate: generate + persist new cert/key, then best-effort remove old keychain handle.
        let rotated = generateAndPersist(dataDir, &vault, profile, &targetDeviceId).await?;
        let _ = vault.removeChunkedAsync(&oldHandle).await;
        return Ok(rotated);
    }

    // Case 2: First-time migration from legacy `lanTls.json` / `mobileLinkTls.json` if present.
    let lPath = legacyPath(dataDir, profile);
    if let Some(rawLegacy) = readRegularBytes(&lPath)? {
        let rawLegacy = Zeroizing::new(rawLegacy);
        // Always back up legacy file before touching keychain or generating new state.
        ensureLegacyBackup(dataDir, profile, &rawLegacy)?;

        let legacyParsed = serde_json::from_slice::<LegacyLanTlsRecord>(&rawLegacy)
            .ok()
            .filter(|rec| rec.version == legacyStateVersion);

        let legacyDeviceId = legacyParsed
            .as_ref()
            .and_then(|rec| validateDeviceId(&rec.deviceId).ok());

        let targetDeviceId = normalizedRequested
            .clone()
            .or_else(|| legacyDeviceId.clone())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        if !forceRotate
            && let Some(mut rec) = legacyParsed
            && let Some(legDev) = legacyDeviceId
            && legDev == targetDeviceId
            && let Ok(verified) = verifyCertAndKeyPair(&rec.cert, &rec.key, &legDev)
            && !isCertExpiringSoon(&verified.parsed.der, profile.rotateWindowSecs())
        {
            let now = nowMillis();
            let createdAt = rec.createdAt.unwrap_or(now);
            let notBefore = verified.parsed.notBeforeMs.unwrap_or(createdAt);
            let notAfter = verified.parsed.notAfterMs.unwrap_or_else(|| {
                createdAt.saturating_add((profile.validityDays() as u64) * 86_400_000)
            });

            let binding = keyBinding(profile, &verified.deviceId);
            let mut journal: Vec<CredentialHandle> = Vec::new();
            let keyHandle = match bindAndVerifyKey(
                &vault,
                &binding,
                Zeroizing::new(std::mem::take(&mut rec.key)),
                &mut journal,
            )
            .await
            {
                Ok(h) => h,
                Err(err) => {
                    rollbackJournal(&vault, journal).await;
                    return Err(err);
                }
            };

            let state = StoredLanTlsVaultState {
                storedStateVersion,
                profile,
                deviceId: verified.deviceId,
                cert: std::mem::take(&mut rec.cert),
                fingerprint: verified.parsed.fingerprint,
                shortFingerprint: verified.parsed.shortFingerprint,
                createdAt,
                notBefore,
                notAfter,
                keyHandle,
            };

            let bytes = match serializeVaultState(&state) {
                Ok(b) => b,
                Err(err) => {
                    rollbackJournal(&vault, journal).await;
                    return Err(err);
                }
            };
            if let Err(err) = writePrivateAtomic(&vPath, &bytes) {
                rollbackJournal(&vault, journal).await;
                return Err(err);
            }

            return Ok(LoadedLanTlsMaterial {
                publicCert: toPublicCert(&state),
                certifiedKey: verified.certifiedKey,
            });
        }

        // Legacy file was corrupt, expired, expiring soon, mismatched, or forceRotate requested.
        // Backup is already persisted and original legacy file remains untouched.
        return generateAndPersist(dataDir, &vault, profile, &targetDeviceId).await;
    }

    // Case 3: Fresh bootstrap (no vault state, no legacy file).
    let targetDeviceId = normalizedRequested.unwrap_or_else(|| Uuid::new_v4().to_string());
    generateAndPersist(dataDir, &vault, profile, &targetDeviceId).await
}

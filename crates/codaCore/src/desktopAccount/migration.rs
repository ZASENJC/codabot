//! Atomic migration from legacy AES-256-GCM account files into OS keychain via `Vault`,
//! plus R2 legacy active state reset (`{"version":1}`) on first refresh rotation / logout / login.
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    DesktopAccountError, GatewayAccessClaims, IdTokenClaims, PendingRevocationMeta,
    StoredAccountMetadata, VaultAccessEntry, VaultStateFile, WorkbenchAccessClaims,
    bindingForAccess, bindingForIdToken, bindingForPendingRevocation, bindingForRefreshToken,
    bindingForRevocationToken, clientId, isValidRefreshToken, nowMillis,
    validateStoredAccountMetaConsistency, vaultStateVersion,
};
use crate::{
    credentials::{CredentialHandle, Vault},
    oidc::Tenant,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    digest::{self, SHA256},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

const legacyStateVersion: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyBackupManifest {
    pub(crate) issuerHash: String,
    pub(crate) timestamp: u64,
    pub(crate) keySha256: String,
    pub(crate) stateSha256: String,
    pub(crate) keyBackupName: String,
    pub(crate) stateBackupName: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LegacyBackupRecord {
    pub(crate) timestamp: u64,
    pub(crate) keySha256: String,
    pub(crate) stateSha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyGatewayAccessEntry {
    token: String,
    claims: GatewayAccessClaims,
    expiresAt: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyWorkbenchAccessEntry {
    token: String,
    claims: WorkbenchAccessClaims,
    expiresAt: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyAccessTokens {
    #[serde(default)]
    codaGateway: Option<LegacyGatewayAccessEntry>,
    #[serde(default)]
    codaWorkbench: Option<LegacyWorkbenchAccessEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyStoredAccount {
    issuer: String,
    clientId: String,
    userId: String,
    tenant: Tenant,
    sid: String,
    idToken: String,
    idClaims: IdTokenClaims,
    nonce: String,
    accessTokens: LegacyAccessTokens,
    #[serde(default)]
    refreshToken: Option<String>,
    #[serde(default)]
    revocationToken: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyPendingRevocation {
    issuer: String,
    #[serde(default)]
    userId: Option<String>,
    #[serde(default)]
    tenant: Option<Tenant>,
    #[serde(default)]
    sid: Option<String>,
    token: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyAccountState {
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    account: Option<LegacyStoredAccount>,
    #[serde(default)]
    pendingRevocations: Option<Vec<LegacyPendingRevocation>>,
    #[serde(default)]
    uncertainExchanges: Option<Vec<String>>,
}

pub(crate) fn sha256Hex(bytes: &[u8]) -> String {
    let digest = digest::digest(&SHA256, bytes);
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Derive a stable keychain profile namespace from the effective data directory.
/// Matches `offlineProviders::deriveVaultProfile` so isolated `CODA_DATA_DIR` runs never
/// collide with default desktop keychain entries.
pub fn deriveVaultProfile(dataDir: &Path, isolated: bool) -> Result<String, DesktopAccountError> {
    if !isolated {
        return Ok("desktop".to_owned());
    }
    fs::create_dir_all(dataDir).map_err(|_| {
        DesktopAccountError::unavailable("DATA_DIR_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    })?;
    let canonical = fs::canonicalize(dataDir).map_err(|_| {
        DesktopAccountError::unavailable("DATA_DIR_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    })?;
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

pub(crate) fn accountDirPath(dataDir: &Path) -> PathBuf {
    dataDir.join("account")
}

pub(crate) fn legacyKeyPath(accountDir: &Path) -> PathBuf {
    accountDir.join("key")
}

pub(crate) fn legacyStatePath(accountDir: &Path, issuerHash: &str) -> PathBuf {
    accountDir.join(format!("state{issuerHash}.json"))
}

pub(crate) fn vaultStatePath(accountDir: &Path, issuerHash: &str) -> PathBuf {
    accountDir.join(format!("vaultState{issuerHash}.json"))
}

pub(crate) fn ensureSafeDirectory(dir: &Path) -> Result<(), DesktopAccountError> {
    if !dir.exists() {
        fs::create_dir_all(dir).map_err(|_| {
            DesktopAccountError::unavailable("STORAGE_UNAVAILABLE", "服务暂时不可用，请稍后再试")
        })?;
    }
    let meta = fs::symlink_metadata(dir).map_err(|_| {
        DesktopAccountError::unavailable("STORAGE_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(DesktopAccountError::unavailable(
            "UNSAFE_STORAGE_DIR",
            "服务暂时不可用，请稍后再试",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub(crate) fn readRegularBytes(path: &Path) -> Result<Option<Vec<u8>>, DesktopAccountError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => {
            return Err(DesktopAccountError::unavailable(
                "STORAGE_READ_ERROR",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(DesktopAccountError::unavailable(
            "UNSAFE_STORAGE_FILE",
            "服务暂时不可用，请稍后再试",
        ));
    }
    fs::read(path).map(Some).map_err(|_| {
        DesktopAccountError::unavailable("STORAGE_READ_ERROR", "服务暂时不可用，请稍后再试")
    })
}

pub(crate) fn writePrivateAtomic(path: &Path, bytes: &[u8]) -> Result<(), DesktopAccountError> {
    let dir = path.parent().ok_or_else(|| {
        DesktopAccountError::unavailable("STORAGE_UNAVAILABLE", "服务暂时不可用，请稍后再试")
    })?;
    ensureSafeDirectory(dir)?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(DesktopAccountError::unavailable(
            "UNSAFE_STORAGE_FILE",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let mut temp = NamedTempFile::new_in(dir).map_err(|_| {
        DesktopAccountError::unavailable("STORAGE_WRITE_ERROR", "服务暂时不可用，请稍后再试")
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = temp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    temp.write_all(bytes).map_err(|_| {
        DesktopAccountError::unavailable("STORAGE_WRITE_ERROR", "服务暂时不可用，请稍后再试")
    })?;
    temp.as_file().sync_all().map_err(|_| {
        DesktopAccountError::unavailable("STORAGE_WRITE_ERROR", "服务暂时不可用，请稍后再试")
    })?;
    temp.persist(path).map_err(|_| {
        DesktopAccountError::unavailable("STORAGE_WRITE_ERROR", "服务暂时不可用，请稍后再试")
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn decryptLegacyRaw(
    keyBytes: &[u8],
    encryptedJson: &[u8],
    issuer: &str,
) -> Result<Zeroizing<Vec<u8>>, DesktopAccountError> {
    if keyBytes.len() != 32 {
        return Err(DesktopAccountError::unavailable(
            "LEGACY_KEY_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let parts: Vec<String> = serde_json::from_slice(encryptedJson).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    if parts.len() != 3 {
        return Err(DesktopAccountError::unavailable(
            "LEGACY_DECRYPT_FAILED",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let nonceBytes = STANDARD.decode(&parts[0]).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    let tagBytes = STANDARD.decode(&parts[1]).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    let cipherBytes = STANDARD.decode(&parts[2]).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    if nonceBytes.len() != 12 || tagBytes.len() != 16 {
        return Err(DesktopAccountError::unavailable(
            "LEGACY_DECRYPT_FAILED",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let unbound = UnboundKey::new(&AES_256_GCM, keyBytes).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::try_assume_unique_for_key(&nonceBytes).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    let aadStr = format!("desktopAccount:{issuer}");
    let mut inOut = Zeroizing::new(Vec::with_capacity(cipherBytes.len() + tagBytes.len()));
    inOut.extend_from_slice(&cipherBytes);
    inOut.extend_from_slice(&tagBytes);
    let plainLen = key
        .open_in_place(nonce, Aad::from(aadStr.as_bytes()), &mut inOut)
        .map_err(|_| {
            DesktopAccountError::unavailable("LEGACY_DECRYPT_FAILED", "服务暂时不可用，请稍后再试")
        })?
        .len();
    inOut.truncate(plainLen);
    Ok(inOut)
}

fn encryptLegacyRaw(
    keyBytes: &[u8],
    plaintext: &[u8],
    issuer: &str,
) -> Result<Vec<u8>, DesktopAccountError> {
    if keyBytes.len() != 32 {
        return Err(DesktopAccountError::unavailable(
            "LEGACY_KEY_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }
    let unbound = UnboundKey::new(&AES_256_GCM, keyBytes).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_ENCRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    let key = LessSafeKey::new(unbound);
    let mut nonceBytes = [0u8; 12];
    SystemRandom::new().fill(&mut nonceBytes).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_ENCRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })?;
    let nonce = Nonce::assume_unique_for_key(nonceBytes);
    let aadStr = format!("desktopAccount:{issuer}");
    let mut inOut = Zeroizing::new(plaintext.to_vec());
    let tag = key
        .seal_in_place_separate_tag(nonce, Aad::from(aadStr.as_bytes()), &mut inOut)
        .map_err(|_| {
            DesktopAccountError::unavailable("LEGACY_ENCRYPT_FAILED", "服务暂时不可用，请稍后再试")
        })?;
    let parts = [
        STANDARD.encode(nonceBytes),
        STANDARD.encode(tag.as_ref()),
        STANDARD.encode(&*inOut),
    ];
    serde_json::to_vec(&parts).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_ENCRYPT_FAILED", "服务暂时不可用，请稍后再试")
    })
}

fn findReusableBackup(
    accountDir: &Path,
    issuerHash: &str,
    keySha256: &str,
    stateSha256: &str,
) -> Option<LegacyBackupRecord> {
    let entries = fs::read_dir(accountDir).ok()?;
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
        if manifest.issuerHash != issuerHash
            || manifest.keySha256 != keySha256
            || manifest.stateSha256 != stateSha256
        {
            continue;
        }
        let keyOk = readRegularBytes(&accountDir.join(&manifest.keyBackupName))
            .ok()
            .flatten()
            .is_some_and(|b| sha256Hex(&b) == keySha256);
        let stateOk = readRegularBytes(&accountDir.join(&manifest.stateBackupName))
            .ok()
            .flatten()
            .is_some_and(|b| sha256Hex(&b) == stateSha256);
        if keyOk && stateOk {
            return Some(LegacyBackupRecord {
                timestamp: manifest.timestamp,
                keySha256: manifest.keySha256,
                stateSha256: manifest.stateSha256,
            });
        }
    }
    None
}

fn ensureLegacyBackup(
    accountDir: &Path,
    issuerHash: &str,
    rawKey: &[u8],
    rawState: &[u8],
) -> Result<LegacyBackupRecord, DesktopAccountError> {
    let keySha256 = sha256Hex(rawKey);
    let stateSha256 = sha256Hex(rawState);
    if let Some(existing) = findReusableBackup(accountDir, issuerHash, &keySha256, &stateSha256) {
        return Ok(existing);
    }
    let ts = nowMillis();
    let keyBackupName = format!("key.preVaultBackup.{ts}");
    let stateBackupName = format!("state{issuerHash}.json.preVaultBackup.{ts}");
    let manifestName = format!("migrationBackup.{ts}.sha256.json");

    writePrivateAtomic(&accountDir.join(&keyBackupName), rawKey)?;
    writePrivateAtomic(&accountDir.join(&stateBackupName), rawState)?;

    let manifest = LegacyBackupManifest {
        issuerHash: issuerHash.to_owned(),
        timestamp: ts,
        keySha256: keySha256.clone(),
        stateSha256: stateSha256.clone(),
        keyBackupName,
        stateBackupName,
    };
    let manifestBytes = serde_json::to_vec_pretty(&manifest).map_err(|_| {
        DesktopAccountError::unavailable("SERIALIZE_ERROR", "服务暂时不可用，请稍后再试")
    })?;
    writePrivateAtomic(&accountDir.join(&manifestName), &manifestBytes)?;

    Ok(LegacyBackupRecord {
        timestamp: ts,
        keySha256,
        stateSha256,
    })
}

async fn rollbackJournal(vault: &Vault, journal: Vec<CredentialHandle>) {
    for handle in journal.into_iter().rev() {
        let _ = vault.removeChunkedAsync(&handle).await;
    }
}

async fn bindAndVerify(
    vault: &Vault,
    binding: &str,
    secret: String,
    journal: &mut Vec<CredentialHandle>,
) -> Result<String, DesktopAccountError> {
    let handle = vault
        .bindRecordChunkedAsync(binding, Zeroizing::new(secret))
        .await
        .map_err(DesktopAccountError::fromVault)?;
    journal.push(handle.clone());
    vault
        .authorizeRecordChunkedAsync(&handle, binding)
        .await
        .map_err(DesktopAccountError::fromVault)?;
    Ok(handle.toWire())
}

/// Migrate legacy `account/{key,state<hash>.json}` atomically into OS keychain + `vaultState<hash>.json`.
/// Retains legacy files untouched so pre-rotation rollback remains possible.
pub(crate) async fn migrateFromLegacy(
    accountDir: &Path,
    profile: &str,
    issuer: &str,
    issuerHash: &str,
) -> Result<VaultStateFile, DesktopAccountError> {
    ensureSafeDirectory(accountDir)?;
    let keyPath = legacyKeyPath(accountDir);
    let statePath = legacyStatePath(accountDir, issuerHash);
    let vaultPath = vaultStatePath(accountDir, issuerHash);

    let rawKey = match readRegularBytes(&keyPath)? {
        Some(bytes) => Zeroizing::new(bytes),
        None => {
            return Err(DesktopAccountError::unavailable(
                "LEGACY_KEY_MISSING",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };
    let rawState = match readRegularBytes(&statePath)? {
        Some(bytes) => bytes,
        None => {
            return Err(DesktopAccountError::unavailable(
                "LEGACY_STATE_MISSING",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };

    // Step 1: Create or reuse SHA-256 verified pre-migration backups.
    let backup = ensureLegacyBackup(accountDir, issuerHash, &rawKey, &rawState)?;

    // Step 2: Decrypt and strictly validate legacy `{ version: 1 }` state.
    let plaintext = decryptLegacyRaw(&rawKey, &rawState, issuer)?;
    let legacy: LegacyAccountState = serde_json::from_slice(&plaintext).map_err(|_| {
        DesktopAccountError::unavailable("LEGACY_SCHEMA_INVALID", "服务暂时不可用，请稍后再试")
    })?;
    if let Some(ver) = legacy.version
        && ver != legacyStateVersion
    {
        return Err(DesktopAccountError::unavailable(
            "LEGACY_VERSION_UNSUPPORTED",
            "服务暂时不可用，请稍后再试",
        ));
    }

    let vault =
        Vault::desktopAccount(profile, issuerHash).map_err(DesktopAccountError::fromVault)?;
    let mut journal: Vec<CredentialHandle> = Vec::new();

    // Step 3: Bind & authorize every secret token into OS keychain with full rollback journal.
    let migratedAccount = if let Some(acc) = legacy.account {
        if acc.issuer != issuer || acc.clientId != clientId {
            return Err(DesktopAccountError::unavailable(
                "LEGACY_SCHEMA_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        }
        if uuid::Uuid::parse_str(&acc.userId).is_err()
            || acc.sid.is_empty()
            || acc.sid.len() > 256
            || acc.nonce.is_empty()
            || acc.nonce.len() > 256
            || acc.idToken.is_empty()
            || acc.idToken.len() > 16384
        {
            return Err(DesktopAccountError::unavailable(
                "LEGACY_SCHEMA_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        }
        if let Some(rt) = &acc.refreshToken
            && !isValidRefreshToken(rt)
        {
            return Err(DesktopAccountError::unavailable(
                "LEGACY_SCHEMA_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        }
        if let Some(rev) = &acc.revocationToken
            && !isValidRefreshToken(rev)
        {
            return Err(DesktopAccountError::unavailable(
                "LEGACY_SCHEMA_INVALID",
                "服务暂时不可用，请稍后再试",
            ));
        }

        let idTokenHandle = match bindAndVerify(
            &vault,
            &bindingForIdToken(issuer),
            acc.idToken,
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

        let gatewayEntry = if let Some(gw) = acc.accessTokens.codaGateway {
            if gw.token.is_empty() || gw.token.len() > 16384 || gw.expiresAt == 0 {
                rollbackJournal(&vault, journal).await;
                return Err(DesktopAccountError::unavailable(
                    "LEGACY_SCHEMA_INVALID",
                    "服务暂时不可用，请稍后再试",
                ));
            }
            let handle = match bindAndVerify(
                &vault,
                &bindingForAccess(issuer, "codaGateway"),
                gw.token,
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
            Some(VaultAccessEntry {
                tokenHandle: handle,
                claims: gw.claims,
                expiresAt: gw.expiresAt,
            })
        } else {
            None
        };

        let workbenchEntry = if let Some(wb) = acc.accessTokens.codaWorkbench {
            if wb.token.is_empty() || wb.token.len() > 16384 || wb.expiresAt == 0 {
                rollbackJournal(&vault, journal).await;
                return Err(DesktopAccountError::unavailable(
                    "LEGACY_SCHEMA_INVALID",
                    "服务暂时不可用，请稍后再试",
                ));
            }
            let handle = match bindAndVerify(
                &vault,
                &bindingForAccess(issuer, "codaWorkbench"),
                wb.token,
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
            Some(VaultAccessEntry {
                tokenHandle: handle,
                claims: wb.claims,
                expiresAt: wb.expiresAt,
            })
        } else {
            None
        };

        let refreshTokenHandle = if let Some(rt) = acc.refreshToken {
            match bindAndVerify(&vault, &bindingForRefreshToken(issuer), rt, &mut journal).await {
                Ok(h) => Some(h),
                Err(err) => {
                    rollbackJournal(&vault, journal).await;
                    return Err(err);
                }
            }
        } else {
            None
        };

        let revocationTokenHandle = if let Some(rev) = acc.revocationToken {
            match bindAndVerify(
                &vault,
                &bindingForRevocationToken(issuer),
                rev,
                &mut journal,
            )
            .await
            {
                Ok(h) => Some(h),
                Err(err) => {
                    rollbackJournal(&vault, journal).await;
                    return Err(err);
                }
            }
        } else {
            None
        };

        let meta = StoredAccountMetadata {
            issuer: acc.issuer,
            clientId: acc.clientId,
            userId: acc.userId,
            tenant: acc.tenant,
            sid: acc.sid,
            idTokenHandle,
            idClaims: acc.idClaims,
            nonce: acc.nonce,
            accessTokens: super::VaultAccessTokens {
                codaGateway: gatewayEntry,
                codaWorkbench: workbenchEntry,
            },
            refreshTokenHandle,
            revocationTokenHandle,
        };
        if let Err(err) = validateStoredAccountMetaConsistency(issuer, &meta) {
            rollbackJournal(&vault, journal).await;
            return Err(err);
        }
        Some(meta)
    } else {
        None
    };

    let mut migratedPending = Vec::new();
    if let Some(list) = legacy.pendingRevocations {
        for item in list {
            if item.issuer != issuer || !isValidRefreshToken(&item.token) {
                rollbackJournal(&vault, journal).await;
                return Err(DesktopAccountError::unavailable(
                    "LEGACY_SCHEMA_INVALID",
                    "服务暂时不可用，请稍后再试",
                ));
            }
            let handle = match bindAndVerify(
                &vault,
                &bindingForPendingRevocation(issuer),
                item.token,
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
            migratedPending.push(PendingRevocationMeta {
                issuer: item.issuer,
                userId: item.userId,
                tenant: item.tenant,
                sid: item.sid,
                tokenHandle: handle,
            });
        }
    }

    let uncertainExchanges = legacy.uncertainExchanges.unwrap_or_default();
    if uncertainExchanges
        .iter()
        .any(|id| id.is_empty() || id.len() > 128)
    {
        rollbackJournal(&vault, journal).await;
        return Err(DesktopAccountError::unavailable(
            "LEGACY_SCHEMA_INVALID",
            "服务暂时不可用，请稍后再试",
        ));
    }

    // Verify original legacy files were not modified concurrently during migration.
    let verifyKey = readRegularBytes(&keyPath)?.unwrap_or_default();
    let verifyState = readRegularBytes(&statePath)?.unwrap_or_default();
    if sha256Hex(&verifyKey) != backup.keySha256 || sha256Hex(&verifyState) != backup.stateSha256 {
        rollbackJournal(&vault, journal).await;
        return Err(DesktopAccountError::unavailable(
            "LEGACY_MODIFIED_DURING_MIGRATION",
            "服务暂时不可用，请稍后再试",
        ));
    }

    // Step 4: Atomically commit independent vaultState<hash>.json; keep legacy active file intact
    // until first rotation / logout / login overwrite.
    let migrated = VaultStateFile {
        version: vaultStateVersion,
        profile: profile.to_owned(),
        issuer: issuer.to_owned(),
        authEpoch: 0,
        legacyResetPending: false,
        migratedAt: Some(nowMillis()),
        legacyBackup: Some(backup),
        account: migratedAccount,
        pendingRevocations: migratedPending,
        uncertainExchanges,
    };
    let bytes = match serde_json::to_vec_pretty(&migrated) {
        Ok(b) => b,
        Err(_) => {
            rollbackJournal(&vault, journal).await;
            return Err(DesktopAccountError::unavailable(
                "SERIALIZE_ERROR",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };
    if let Err(err) = writePrivateAtomic(&vaultPath, &bytes) {
        rollbackJournal(&vault, journal).await;
        return Err(err);
    }

    Ok(migrated)
}

/// Check if the legacy active `state<hash>.json` exists and is non-empty (i.e. contains more than `{"version":1}`).
pub(crate) fn legacyActiveStateNeedsReset(
    accountDir: &Path,
    issuer: &str,
    issuerHash: &str,
) -> bool {
    let keyPath = legacyKeyPath(accountDir);
    let statePath = legacyStatePath(accountDir, issuerHash);
    let Ok(Some(rawState)) = readRegularBytes(&statePath) else {
        return false;
    };
    let Ok(Some(rawKey)) = readRegularBytes(&keyPath) else {
        // Key is missing while state exists — still mark reset needed so it can be retried/reported.
        return true;
    };
    let rawKey = Zeroizing::new(rawKey);
    let Ok(plain) = decryptLegacyRaw(&rawKey, &rawState, issuer) else {
        return true;
    };
    let Ok(parsed) = serde_json::from_slice::<LegacyAccountState>(&plain) else {
        return true;
    };
    parsed.account.is_some()
        || parsed
            .pendingRevocations
            .as_ref()
            .is_some_and(|v| !v.is_empty())
        || parsed
            .uncertainExchanges
            .as_ref()
            .is_some_and(|v| !v.is_empty())
}

/// R2 active file reset: overwrite `state<hash>.json` with AES-256-GCM encrypted `{"version":1}`
/// using the original `account/key` and AAD `desktopAccount:${issuer}`.
/// Never touches `.preVaultBackup.*` files.
pub(crate) fn resetLegacyActiveState(
    accountDir: &Path,
    issuer: &str,
    issuerHash: &str,
) -> Result<(), DesktopAccountError> {
    let statePath = legacyStatePath(accountDir, issuerHash);
    if !statePath.exists() {
        return Ok(());
    }
    let keyPath = legacyKeyPath(accountDir);
    let rawKey = match readRegularBytes(&keyPath)? {
        Some(bytes) => Zeroizing::new(bytes),
        None => {
            return Err(DesktopAccountError::unavailable(
                "LEGACY_KEY_MISSING",
                "服务暂时不可用，请稍后再试",
            ));
        }
    };
    let encrypted = encryptLegacyRaw(&rawKey, br#"{"version":1}"#, issuer)?;
    writePrivateAtomic(&statePath, &encrypted)?;
    Ok(())
}

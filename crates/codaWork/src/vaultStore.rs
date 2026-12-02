use crate::{
    error::{WorkError, WorkResult},
    localStore::{nowIsoUtc, requireAbsoluteDataRoot},
    types::WorkspaceRole,
};
#[cfg(target_os = "ios")]
use apple_native_keyring_store::protected::{AccessPolicy, Cred};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use coda_core::{
    credentials::{CredentialHandle, Vault, VaultError},
    origin::{publicIp, publicName},
    storage::{LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue},
};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use keyring::Entry;
#[cfg(any(target_os = "ios", target_os = "android"))]
use keyring_core::Entry;
use ring::{
    digest::{self, Context, SHA256},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    net::IpAddr,
    path::{Path, PathBuf},
};
use subtle::ConstantTimeEq;
use url::{Host, Url};
use uuid::Uuid;
use zeroize::Zeroizing;

const vaultService: &str = "app.codabot.codaWork.v1";
const maxTokenBytes: usize = 8192;
const maxVaultFileBytes: usize = 4 * 1024 * 1024;
const vaultStateVersion: u32 = 1;
const redactedSentinel: &str = "[REDACTED]";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultWorkspaceRecord {
    pub workspaceId: String,
    pub name: String,
    pub workerOrigin: String,
    pub role: WorkspaceRole,
    pub r2Enabled: bool,
    pub handleWire: String,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VaultStateFile {
    schemaVersion: u32,
    #[serde(default)]
    workspaces: Vec<VaultWorkspaceRecord>,
}

#[derive(Debug, Clone)]
pub struct SaveRemoteWorkspaceInput {
    pub workspaceId: String,
    pub name: String,
    pub workerOrigin: String,
    pub role: WorkspaceRole,
    pub r2Enabled: bool,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn mapKeyringError(err: keyring::Error) -> VaultError {
    match err {
        keyring::Error::NoEntry => VaultError::Missing,
        keyring::Error::TooLong(..) => VaultError::TooLarge,
        _ => VaultError::Unavailable,
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
fn mapKeyringError(err: keyring_core::Error) -> VaultError {
    match err {
        keyring_core::Error::NoEntry => VaultError::Missing,
        keyring_core::Error::TooLong(..) => VaultError::TooLarge,
        _ => VaultError::Unavailable,
    }
}

#[cfg(not(target_os = "ios"))]
fn openKeyringEntry(account: &str) -> Result<Entry, VaultError> {
    Entry::new(vaultService, account).map_err(mapKeyringError)
}

#[cfg(target_os = "ios")]
fn openKeyringEntry(account: &str) -> Result<Entry, VaultError> {
    Cred::build(
        vaultService,
        account,
        AccessPolicy::WhenUnlockedThisDeviceOnly,
        None,
        false,
    )
    .map_err(mapKeyringError)
}

fn keyringAccountKey(profile: &str, workspaceId: &str, handleWire: &str) -> WorkResult<String> {
    let handle = CredentialHandle::fromWire(handleWire).map_err(WorkError::fromVault)?;
    let _ = Vault::plugin(profile, "localWorkspace", "codaWork", workspaceId)
        .map_err(WorkError::fromVault)?;
    let mut ctx = Context::new(&SHA256);
    ctx.update(b"codaWork\0");
    ctx.update(&(profile.len() as u32).to_be_bytes());
    ctx.update(profile.as_bytes());
    ctx.update(&(workspaceId.len() as u32).to_be_bytes());
    ctx.update(workspaceId.as_bytes());
    ctx.update(handle.toWire().as_bytes());
    Ok(URL_SAFE_NO_PAD.encode(ctx.finish().as_ref()))
}

pub fn normalizeAndValidateWorkerOrigin(raw: &str) -> WorkResult<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err(WorkError::bad("Worker Origin 长度无效"));
    }
    let url = Url::parse(trimmed)?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(WorkError::forbidden("Worker Origin 不允许包含账号密码或片段"));
    }
    let serializedOrigin = url.origin().ascii_serialization();
    if serializedOrigin != trimmed {
        return Err(WorkError::bad("Worker Origin 必须是纯 origin（不含路径或查询串）"));
    }
    if cfg!(debug_assertions)
        && url.scheme() == "http"
        && url.host() == Some(Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
        && url.port().is_some_and(|p| p >= 1024)
    {
        return Ok(serializedOrigin);
    }
    if url.scheme() != "https" || url.port() == Some(0) {
        return Err(WorkError::forbidden("生产环境 Worker 必须使用 https:// 协议"));
    }
    let validHost = match url.host() {
        Some(Host::Domain(domain)) => publicName(domain),
        Some(Host::Ipv4(ip)) => publicIp(IpAddr::V4(ip)),
        Some(Host::Ipv6(ip)) => publicIp(IpAddr::V6(ip)),
        None => false,
    };
    if !validHost {
        return Err(WorkError::forbidden("Worker 主机名或地址不是合法公网地址"));
    }
    Ok(serializedOrigin)
}

fn rejectRedactedOrInvalidToken(token: &str) -> WorkResult<()> {
    let trimmed = token.trim();
    if trimmed == redactedSentinel {
        return Err(WorkError::bad("凭据不能为脱敏占位符 [REDACTED]"));
    }
    if trimmed.is_empty() || token.len() > maxTokenBytes || token.bytes().any(|b| b == 0) {
        return Err(WorkError::bad("成员令牌格式无效或长度超限"));
    }
    Ok(())
}

fn sealTokenInKeychain(
    profile: &str,
    workspaceId: &str,
    origin: &str,
    secret: &str,
) -> WorkResult<String> {
    rejectRedactedOrInvalidToken(secret)?;
    let mut handleBytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut handleBytes)
        .map_err(|_| WorkError::fromVault(VaultError::Unavailable))?;
    let handleWire = URL_SAFE_NO_PAD.encode(handleBytes);
    let _ = CredentialHandle::fromWire(&handleWire).map_err(WorkError::fromVault)?;
    let account = keyringAccountKey(profile, workspaceId, &handleWire)?;

    let mut payload = Zeroizing::new(Vec::with_capacity(32 + secret.len()));
    payload.extend_from_slice(digest::digest(&SHA256, origin.as_bytes()).as_ref());
    payload.extend_from_slice(secret.as_bytes());

    let entry = openKeyringEntry(&account).map_err(WorkError::fromVault)?;
    entry
        .set_secret(&payload)
        .map_err(mapKeyringError)
        .map_err(WorkError::fromVault)?;
    Ok(handleWire)
}

fn loadTokenFromKeychain(
    profile: &str,
    workspaceId: &str,
    handleWire: &str,
    expectedOrigin: &str,
) -> WorkResult<Zeroizing<String>> {
    let account = keyringAccountKey(profile, workspaceId, handleWire)?;
    let entry = openKeyringEntry(&account).map_err(WorkError::fromVault)?;
    let data = Zeroizing::new(
        entry
            .get_secret()
            .map_err(mapKeyringError)
            .map_err(WorkError::fromVault)?,
    );
    if data.len() <= 32 || data.len() > 32 + maxTokenBytes {
        return Err(WorkError::fromVault(VaultError::Unavailable));
    }
    let expectedDigest = digest::digest(&SHA256, expectedOrigin.as_bytes());
    if !bool::from(data[..32].ct_eq(expectedDigest.as_ref())) {
        return Err(WorkError::fromVault(VaultError::Forbidden));
    }
    let text = String::from_utf8(data[32..].to_vec())
        .map_err(|_| WorkError::fromVault(VaultError::Unavailable))?;
    Ok(Zeroizing::new(text))
}

fn deleteTokenFromKeychain(profile: &str, workspaceId: &str, handleWire: &str) -> WorkResult<()> {
    let account = keyringAccountKey(profile, workspaceId, handleWire)?;
    let entry = openKeyringEntry(&account).map_err(WorkError::fromVault)?;
    match entry.delete_credential().map_err(mapKeyringError) {
        Ok(()) | Err(VaultError::Missing) => Ok(()),
        Err(err) => Err(WorkError::fromVault(err)),
    }
}

fn ensureVaultDir(dataRoot: &Path) -> WorkResult<PathBuf> {
    let root = requireAbsoluteDataRoot(dataRoot)?;
    let dir = root.join("workspaces");
    match fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(WorkError::forbidden("拒绝访问符号链接目录"));
            }
            if !meta.is_dir() {
                return Err(WorkError::bad("workspaces 路径不是目录"));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(&dir)?;
        }
        Err(err) => return Err(err.into()),
    }
    Ok(dunce::canonicalize(dir)?)
}

/// 在线协作空间凭据与元数据仓库：
/// 成员 Token 仅密封保存于 OS 钥匙串，`vaultState.json` 只存非机密元数据与 43 字符 opaque handle；
/// 任何公共方法绝不返回明文 Token，钥匙串不可用时直接返回硬错误，绝不降级回明文或磁盘。
#[derive(Debug, Clone)]
pub struct WorkspaceVaultStore {
    dataRoot: PathBuf,
    vaultProfile: String,
}

impl WorkspaceVaultStore {
    pub fn new(dataRoot: PathBuf, vaultProfile: impl Into<String>) -> WorkResult<Self> {
        let root = requireAbsoluteDataRoot(&dataRoot)?;
        let profile = vaultProfile.into();
        if profile.trim().is_empty() {
            return Err(WorkError::bad("vaultProfile 不能为空"));
        }
        Ok(Self {
            dataRoot: root,
            vaultProfile: profile,
        })
    }

    fn readState(&self) -> WorkResult<VaultStateFile> {
        let dir = ensureVaultDir(&self.dataRoot)?;
        let scoped = ScopedFiles::openUnleased(&dir)?;
        match scoped.read("vaultState.json", maxVaultFileBytes) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(err) if err.code() == "ENOENT" => Ok(VaultStateFile {
                schemaVersion: vaultStateVersion,
                workspaces: Vec::new(),
            }),
            Err(err) => Err(err.into()),
        }
    }

    fn withLockedState<T>(
        &self,
        f: impl FnOnce(&mut VaultStateFile) -> WorkResult<T>,
    ) -> WorkResult<T> {
        let dir = ensureVaultDir(&self.dataRoot)?;
        let key = PathKey::resolve(&dir.join("vaultState.json"))?;
        let scopeId = format!("work-vault-{}", Uuid::new_v4().simple());
        let _guard = WriteQueue::global().acquireLocal(
            &[key],
            LockKind::Write,
            false,
            Some(&scopeId),
            None,
        )?;
        let scoped = ScopedFiles::openUnleasedScoped(&dir, &scopeId)?;
        let mut state = match scoped.read("vaultState.json", maxVaultFileBytes) {
            Ok(bytes) => serde_json::from_slice::<VaultStateFile>(&bytes)?,
            Err(err) if err.code() == "ENOENT" => VaultStateFile {
                schemaVersion: vaultStateVersion,
                workspaces: Vec::new(),
            },
            Err(err) => return Err(err.into()),
        };
        state.schemaVersion = vaultStateVersion;
        let result = f(&mut state)?;
        let bytes = serde_json::to_vec_pretty(&state)?;
        scoped.write("vaultState.json", &bytes, WriteMode::Atomic, None)?;
        Ok(result)
    }

    pub fn listRemoteWorkspaces(&self) -> WorkResult<Vec<VaultWorkspaceRecord>> {
        Ok(self.readState()?.workspaces)
    }

    pub fn getRemoteWorkspace(&self, workspaceId: &str) -> WorkResult<Option<VaultWorkspaceRecord>> {
        Ok(self
            .readState()?
            .workspaces
            .into_iter()
            .find(|w| w.workspaceId == workspaceId))
    }

    pub fn saveRemoteWorkspace(
        &self,
        input: SaveRemoteWorkspaceInput,
        memberToken: Zeroizing<String>,
    ) -> WorkResult<VaultWorkspaceRecord> {
        let cleanName = input.name.trim();
        if cleanName.is_empty() || cleanName.encode_utf16().count() > 120 {
            return Err(WorkError::bad("协作空间名称无效"));
        }
        let origin = normalizeAndValidateWorkerOrigin(&input.workerOrigin)?;
        let newHandle = sealTokenInKeychain(&self.vaultProfile, &input.workspaceId, &origin, &memberToken)?;

        let mut oldHandleToClean: Option<String> = None;
        let now = nowIsoUtc();
        let saveRes = self.withLockedState(|state| {
            let rec = if let Some(existing) = state
                .workspaces
                .iter_mut()
                .find(|w| w.workspaceId == input.workspaceId)
            {
                oldHandleToClean = Some(existing.handleWire.clone());
                existing.name = cleanName.to_owned();
                existing.workerOrigin = origin.clone();
                existing.role = input.role;
                existing.r2Enabled = input.r2Enabled;
                existing.handleWire = newHandle.clone();
                existing.updatedAt = now.clone();
                existing.clone()
            } else {
                let created = VaultWorkspaceRecord {
                    workspaceId: input.workspaceId.clone(),
                    name: cleanName.to_owned(),
                    workerOrigin: origin.clone(),
                    role: input.role,
                    r2Enabled: input.r2Enabled,
                    handleWire: newHandle.clone(),
                    createdAt: now.clone(),
                    updatedAt: now.clone(),
                };
                state.workspaces.push(created.clone());
                created
            };
            Ok(rec)
        });

        match saveRes {
            Ok(rec) => {
                if let Some(oldHandle) = oldHandleToClean
                    && oldHandle != rec.handleWire
                {
                    let _ = deleteTokenFromKeychain(&self.vaultProfile, &rec.workspaceId, &oldHandle);
                }
                Ok(rec)
            }
            Err(err) => {
                let _ = deleteTokenFromKeychain(&self.vaultProfile, &input.workspaceId, &newHandle);
                Err(err)
            }
        }
    }

    pub fn updateWorkerOrigin(
        &self,
        workspaceId: &str,
        newWorkerOrigin: &str,
    ) -> WorkResult<VaultWorkspaceRecord> {
        let nextOrigin = normalizeAndValidateWorkerOrigin(newWorkerOrigin)?;
        let current = self
            .getRemoteWorkspace(workspaceId)?
            .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
        let token = loadTokenFromKeychain(
            &self.vaultProfile,
            workspaceId,
            &current.handleWire,
            &current.workerOrigin,
        )?;
        let nextHandle =
            sealTokenInKeychain(&self.vaultProfile, workspaceId, &nextOrigin, &token)?;
        drop(token);

        let now = nowIsoUtc();
        let res = self.withLockedState(|state| {
            let rec = state
                .workspaces
                .iter_mut()
                .find(|w| w.workspaceId == workspaceId)
                .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
            rec.workerOrigin = nextOrigin.clone();
            rec.handleWire = nextHandle.clone();
            rec.updatedAt = now.clone();
            Ok(rec.clone())
        });
        match res {
            Ok(rec) => {
                let _ = deleteTokenFromKeychain(&self.vaultProfile, workspaceId, &current.handleWire);
                Ok(rec)
            }
            Err(err) => {
                let _ = deleteTokenFromKeychain(&self.vaultProfile, workspaceId, &nextHandle);
                Err(err)
            }
        }
    }

    pub fn updateMetadata(
        &self,
        workspaceId: &str,
        name: Option<&str>,
        role: Option<WorkspaceRole>,
        r2Enabled: Option<bool>,
    ) -> WorkResult<VaultWorkspaceRecord> {
        let now = nowIsoUtc();
        self.withLockedState(|state| {
            let rec = state
                .workspaces
                .iter_mut()
                .find(|w| w.workspaceId == workspaceId)
                .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
            if let Some(n) = name.map(str::trim).filter(|s| !s.is_empty()) {
                rec.name = n.to_owned();
            }
            if let Some(r) = role {
                rec.role = r;
            }
            if let Some(r2) = r2Enabled {
                rec.r2Enabled = r2;
            }
            rec.updatedAt = now.clone();
            Ok(rec.clone())
        })
    }

    pub fn removeRemoteWorkspace(&self, workspaceId: &str) -> WorkResult<bool> {
        let existing = self.getRemoteWorkspace(workspaceId)?;
        let Some(rec) = existing else {
            return Ok(false);
        };
        deleteTokenFromKeychain(&self.vaultProfile, workspaceId, &rec.handleWire)?;
        self.withLockedState(|state| {
            state.workspaces.retain(|w| w.workspaceId != workspaceId);
            Ok(true)
        })
    }

    pub fn verifyStoredCredential(&self, workspaceId: &str) -> WorkResult<()> {
        let rec = self
            .getRemoteWorkspace(workspaceId)?
            .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
        let token = loadTokenFromKeychain(
            &self.vaultProfile,
            workspaceId,
            &rec.handleWire,
            &rec.workerOrigin,
        )?;
        drop(token);
        Ok(())
    }

    /// 仅限 crate 内部 `remoteClient` 调用，绝不向外部调用方或前端返回明文 Token。
    pub(crate) fn loadBoundToken(
        &self,
        workspaceId: &str,
        expectedOrigin: &str,
    ) -> WorkResult<Zeroizing<String>> {
        let rec = self
            .getRemoteWorkspace(workspaceId)?
            .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
        if rec.workerOrigin != expectedOrigin {
            return Err(WorkError::forbidden("目标 Worker Origin 与钥匙串绑定记录不匹配"));
        }
        loadTokenFromKeychain(&self.vaultProfile, workspaceId, &rec.handleWire, expectedOrigin)
    }
}

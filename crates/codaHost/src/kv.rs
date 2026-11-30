//! Instance-scoped plugin key-value store (`kv.get`, `kv.set`, `kv.remove`).
//!
//! Files are stored strictly under `<root>/<sha256(profile, principal, instance)>/<sha256(key)>.json`,
//! completely isolated from any project/workspace directory (B2b boundary).
use crate::{failure, forbidden, service::sanitizeFailure};
use coda_contracts::{
    HostFailure, HostId, HostKvGetInput, HostKvGetOutput, HostKvRemoveInput, HostKvSetInput,
    JsonValue,
};
use ring::digest::{Context, SHA256};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
};
use tempfile::Builder;
use tokio::task::spawn_blocking;

const maxKeyBytes: usize = 128;
const maxValueBytes: usize = 256 * 1024;
const maxKeysPerInstance: usize = 256;
const maxTotalBytesPerInstance: u64 = 4 * 1024 * 1024;
const maxScopePartBytes: usize = 2048;

static scopeLocks: LazyLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> =
    LazyLock::new(Default::default);

/// Host-trusted isolation scope for a plugin instance's private KV directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KvScope {
    pub profile: String,
    pub principal: String,
    pub instance: String,
}

impl KvScope {
    fn validate(&self) -> Result<(), HostFailure> {
        for part in [&self.profile, &self.principal, &self.instance] {
            if part.trim().is_empty()
                || part.len() > maxScopePartBytes
                || part.chars().any(char::is_control)
            {
                return Err(failure(400, "INVALID_INPUT", "Invalid KV scope"));
            }
        }
        Ok(())
    }

    fn hashHex(&self) -> String {
        let mut ctx = Context::new(&SHA256);
        for part in ["kv", &self.profile, &self.principal, &self.instance] {
            ctx.update(&(part.len() as u32).to_be_bytes());
            ctx.update(part.as_bytes());
        }
        hexLower(ctx.finish().as_ref())
    }
}

/// File-backed KV store isolated to a single plugin instance directory.
#[derive(Clone)]
pub struct KvStore {
    dir: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
}

impl KvStore {
    /// Opens (creating if needed) `<root>/<scopeHash>/` with strict symlink and permission checks.
    /// `root` must be an absolute path dedicated to plugin-private KV data (never a project directory).
    pub fn open(root: PathBuf, scope: KvScope) -> Result<Self, HostFailure> {
        if !root.is_absolute() || root.as_os_str().is_empty() {
            return Err(failure(400, "INVALID_INPUT", "KV root must be absolute"));
        }
        scope.validate()?;
        ensureDirNoSymlink(&root, true)?;
        let scopeDir = root.join(scope.hashHex());
        ensureDirNoSymlink(&scopeDir, false)?;
        let lock = scopeLockFor(&scopeDir);
        Ok(Self {
            dir: Arc::new(scopeDir),
            lock,
        })
    }

    /// Reads a JSON value by key using the exact same path derivation and locking as `kv.get`.
    pub async fn getValue(&self, key: &str) -> Result<Option<Value>, HostFailure> {
        let hostKey = HostId::try_from(key)
            .map_err(|_| failure(400, "INVALID_INPUT", "Invalid KV key"))?;
        let raw = self.get(HostKvGetInput { key: hostKey }).await?;
        if raw.get("state").and_then(Value::as_str) == Some("found") {
            Ok(raw.get("value").cloned())
        } else {
            Ok(None)
        }
    }

    /// Atomically writes a JSON value by key using the exact same path derivation, quota and locking as `kv.set`.
    pub async fn setValue(&self, key: &str, value: Value) -> Result<(), HostFailure> {
        let hostKey = HostId::try_from(key)
            .map_err(|_| failure(400, "INVALID_INPUT", "Invalid KV key"))?;
        let _ = self
            .set(HostKvSetInput {
                key: hostKey,
                value: JsonValue(value),
            })
            .await?;
        Ok(())
    }

    /// Removes a key using the exact same path derivation and locking as `kv.remove`.
    pub async fn removeValue(&self, key: &str) -> Result<(), HostFailure> {
        let hostKey = HostId::try_from(key)
            .map_err(|_| failure(400, "INVALID_INPUT", "Invalid KV key"))?;
        let _ = self.remove(HostKvRemoveInput { key: hostKey }).await?;
        Ok(())
    }

    pub(crate) async fn get(&self, input: HostKvGetInput) -> Result<Value, HostFailure> {
        let fileName = keyFileName(&input.key)?;
        let dir = Arc::clone(&self.dir);
        let lock = Arc::clone(&self.lock);
        spawn_blocking(move || {
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            verifyDirNoSymlink(&dir)?;
            let target = dir.join(fileName);
            let meta = match fs::symlink_metadata(&target) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return serializeGetOutput(HostKvGetOutput::Missing);
                }
                Err(e) => return Err(ioFailure(e)),
            };
            if isLink(&meta) || !meta.is_file() {
                return Err(forbidden());
            }
            if meta.len() > maxValueBytes as u64 {
                return Err(failure(413, "BODY_LIMIT", "KV value exceeds limit"));
            }
            let file = File::open(&target).map_err(ioFailure)?;
            let openedMeta = file.metadata().map_err(ioFailure)?;
            if isLink(&openedMeta) || !openedMeta.is_file() {
                return Err(forbidden());
            }
            let mut bytes = Vec::new();
            file.take((maxValueBytes as u64) + 1)
                .read_to_end(&mut bytes)
                .map_err(ioFailure)?;
            if bytes.len() > maxValueBytes {
                return Err(failure(413, "BODY_LIMIT", "KV value exceeds limit"));
            }
            let parsed: Value = serde_json::from_slice(&bytes)
                .map_err(|_| failure(500, "INTERNAL_ERROR", "Stored KV value is corrupted"))?;
            serializeGetOutput(HostKvGetOutput::Found(JsonValue(parsed)))
        })
        .await
        .map_err(|_| failure(503, "UNAVAILABLE", "KV store unavailable"))?
    }

    pub(crate) async fn set(&self, input: HostKvSetInput) -> Result<Value, HostFailure> {
        let fileName = keyFileName(&input.key)?;
        let bytes = serde_json::to_vec(&input.value)
            .map_err(|_| failure(400, "INVALID_INPUT", "Invalid KV value"))?;
        if bytes.len() > maxValueBytes {
            return Err(failure(413, "BODY_LIMIT", "KV value exceeds limit"));
        }
        let dir = Arc::clone(&self.dir);
        let lock = Arc::clone(&self.lock);
        spawn_blocking(move || {
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            verifyDirNoSymlink(&dir)?;
            let target = dir.join(&fileName);
            match fs::symlink_metadata(&target) {
                Ok(meta) if isLink(&meta) || !meta.is_file() => return Err(forbidden()),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(ioFailure(e)),
            }

            let (count, totalBytes, existingSize) = measureUsage(&dir, &fileName)?;
            let nextCount = if existingSize.is_some() {
                count
            } else {
                count.saturating_add(1)
            };
            let nextTotal = totalBytes
                .saturating_sub(existingSize.unwrap_or(0))
                .saturating_add(bytes.len() as u64);
            if nextCount > maxKeysPerInstance || nextTotal > maxTotalBytesPerInstance {
                return Err(failure(413, "BODY_LIMIT", "KV store quota exceeded"));
            }

            let mut temp = Builder::new()
                .prefix(".kvTmp")
                .tempfile_in(dir.as_ref())
                .map_err(ioFailure)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                temp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o600))
                    .map_err(ioFailure)?;
            }
            temp.write_all(&bytes).map_err(ioFailure)?;
            temp.as_file().sync_all().map_err(ioFailure)?;
            temp.persist(&target).map_err(|e| ioFailure(e.error))?;
            Ok(Value::Null)
        })
        .await
        .map_err(|_| failure(503, "UNAVAILABLE", "KV store unavailable"))?
    }

    pub(crate) async fn remove(&self, input: HostKvRemoveInput) -> Result<Value, HostFailure> {
        let fileName = keyFileName(&input.key)?;
        let dir = Arc::clone(&self.dir);
        let lock = Arc::clone(&self.lock);
        spawn_blocking(move || {
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            verifyDirNoSymlink(&dir)?;
            let target = dir.join(fileName);
            match fs::symlink_metadata(&target) {
                Ok(meta) if isLink(&meta) || !meta.is_file() => return Err(forbidden()),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Value::Null),
                Err(e) => return Err(ioFailure(e)),
            }
            match fs::remove_file(&target) {
                Ok(()) => Ok(Value::Null),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Value::Null),
                Err(e) => Err(ioFailure(e)),
            }
        })
        .await
        .map_err(|_| failure(503, "UNAVAILABLE", "KV store unavailable"))?
    }
}

fn scopeLockFor(dir: &Path) -> Arc<Mutex<()>> {
    let mut table = scopeLocks.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = table.get(dir).and_then(Weak::upgrade) {
        return existing;
    }
    table.retain(|_, weak| weak.strong_count() != 0);
    let created = Arc::new(Mutex::new(()));
    table.insert(dir.to_path_buf(), Arc::downgrade(&created));
    created
}

fn hexLower(bytes: &[u8]) -> String {
    const digits: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(digits[(b >> 4) as usize] as char);
        out.push(digits[(b & 0x0f) as usize] as char);
    }
    out
}

fn keyFileName(key: &HostId) -> Result<String, HostFailure> {
    let raw = key.as_str();
    if raw.is_empty() || raw.len() > maxKeyBytes || raw.chars().any(char::is_control) {
        return Err(failure(400, "INVALID_INPUT", "Invalid KV key"));
    }
    let mut ctx = Context::new(&SHA256);
    ctx.update(raw.as_bytes());
    Ok(format!("{}.json", hexLower(ctx.finish().as_ref())))
}

fn isLink(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn ensureDirNoSymlink(path: &Path, recursive: bool) -> Result<(), HostFailure> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if isLink(&meta) || !meta.is_dir() {
                return Err(forbidden());
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if recursive {
                fs::create_dir_all(path).map_err(ioFailure)?;
            } else {
                fs::create_dir(path).map_err(ioFailure)?;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(ioFailure)?;
            }
        }
        Err(e) => return Err(ioFailure(e)),
    }
    verifyDirNoSymlink(path)
}

fn verifyDirNoSymlink(path: &Path) -> Result<(), HostFailure> {
    let meta = fs::symlink_metadata(path).map_err(ioFailure)?;
    if isLink(&meta) || !meta.is_dir() {
        return Err(forbidden());
    }
    Ok(())
}

fn measureUsage(dir: &Path, targetName: &str) -> Result<(usize, u64, Option<u64>), HostFailure> {
    let mut count: usize = 0;
    let mut totalBytes: u64 = 0;
    let mut existingSize: Option<u64> = None;
    for entry in fs::read_dir(dir).map_err(ioFailure)? {
        let entry = entry.map_err(ioFailure)?;
        let name = entry.file_name();
        let Some(nameStr) = name.to_str() else {
            continue;
        };
        if !nameStr.ends_with(".json") {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path()).map_err(ioFailure)?;
        if isLink(&meta) || !meta.is_file() {
            return Err(forbidden());
        }
        let len = meta.len();
        count = count.saturating_add(1);
        totalBytes = totalBytes.saturating_add(len);
        if nameStr == targetName {
            existingSize = Some(len);
        }
    }
    Ok((count, totalBytes, existingSize))
}

fn serializeGetOutput(output: HostKvGetOutput) -> Result<Value, HostFailure> {
    serde_json::to_value(output)
        .map_err(|_| failure(500, "INTERNAL_ERROR", "Failed to serialize KV output"))
}

fn ioFailure(err: io::Error) -> HostFailure {
    let (status, code, message) = match err.kind() {
        io::ErrorKind::PermissionDenied => (403, "FORBIDDEN", "KV access denied"),
        io::ErrorKind::NotFound => (404, "NOT_FOUND", "KV directory unavailable"),
        _ => (500, "INTERNAL_ERROR", "KV storage operation failed"),
    };
    sanitizeFailure(failure(status, code, message))
}

//! 主机档案与指纹存储：`<data>/harness/sshHosts.json`、`knownHosts.json`（经 `ScopedFiles` 与全局 `WriteQueue` 原子写），
//! 以及 `~/.ssh/config` 只读导入与 `~/.ssh/known_hosts` 只读参考（设计 §3.1）。
//! 凭据只经 [`SecretStore`] 存取，JSON 里只记不透明句柄（`vaultHandle`），绝不落明文。

use super::api::{AuthKind, HelperConsent, HostInput, HostPatch, HostView, PersistencePreference};
use super::{RemoteError, SecretStore};
use coda_core::storage::{ScopedFiles, WriteMode};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

const hostsFile: &str = "sshHosts.json";
const knownFile: &str = "knownHosts.json";
const localIdFile: &str = "localId.json";
/// 两个 JSON 文件的读取上限（正常只有几十 KiB）。
const fileLimit: usize = 4 * 1024 * 1024;

/// 磁盘上的主机档案（非机密字段；`extra` 保留后续阶段新增的字段，避免旧版本回写时丢失）。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HostRecord {
    pub hostId: String,
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub authKind: AuthKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vaultHandle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyPath: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaultRemoteDir: Option<String>,
    /// 单跳跳板主机（H1a-2）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jumpHostId: Option<String>,
    #[serde(default)]
    pub persistencePreference: PersistencePreference,
    /// 空闲自动结束终端的分钟数：`None` 用缺省值，`Some(0)` 不自动结束（见 [`super::idleClose`]）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idleCloseMinutes: Option<u32>,
    /// 可选远端助手的授权（H2b）；缺省为未设置。
    #[serde(default, skip_serializing_if = "HelperConsent::isUnset")]
    pub helperConsent: HelperConsent,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Default, Serialize, Deserialize)]
struct HostsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    hosts: Vec<HostRecord>,
}

/// 已确认的服务器公钥指纹（`host:port` → 记录）。
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KnownEntry {
    pub keyType: String,
    /// OpenSSH 格式：`SHA256:<base64>`。
    pub fingerprint: String,
    pub confirmedAt: u64,
    pub source: String,
}

#[derive(Default, Serialize, Deserialize)]
struct KnownFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    hosts: BTreeMap<String, KnownEntry>,
}

/// 本机短标识文件：每个安装固定一个 6 位十六进制 id，用于给受管 tmux 会话命名（设计 §4.4 第 3 点）。
#[derive(Default, Serialize, Deserialize)]
struct LocalIdFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    id: String,
}

/// 主机档案存储；可廉价克隆（断线重连任务需要独立持有）。
#[derive(Clone)]
pub(crate) struct HostStore {
    inner: Arc<StoreInner>,
}

struct StoreInner {
    dir: PathBuf,
    secrets: Arc<dyn SecretStore>,
    /// 串行化「读 - 改 - 写」；`ScopedFiles` 只保证单次读写的原子性。
    gate: Mutex<()>,
    /// 本机短标识（首次读取时从磁盘载入或生成）。
    localId: tokio::sync::OnceCell<String>,
}

impl HostStore {
    pub(crate) fn new(harnessDir: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        Self { inner: Arc::new(StoreInner { dir: harnessDir, secrets, gate: Mutex::new(()), localId: tokio::sync::OnceCell::new() }) }
    }

    /// 数据目录（`<data>/harness/`）。
    pub(crate) fn dataDir(&self) -> &std::path::Path {
        &self.inner.dir
    }

    /// 用本机设备标识定下本机短标识：同一台电脑上的各产品形态与数据目录得到同一个值，受管会话的「本机」判断才不会随入口变化。
    /// 须在首次读取 [`Self::localId`] 之前调用；未调用时退回数据目录里的 `localId.json`。
    pub(crate) fn seedLocalId(&self, machineId: &str) {
        let digest = Sha256::digest(format!("codaHarnessLocalId:v1:{machineId}").as_bytes());
        let id: String = digest[..3].iter().map(|b| format!("{b:02x}")).collect();
        let _ = self.inner.localId.set(id);
    }

    /// 本机短标识（6 位小写十六进制）：优先取 [`Self::seedLocalId`] 的设备派生值，否则读写数据目录里的 `localId.json`。
    pub(crate) async fn localId(&self) -> Result<String, RemoteError> {
        let id = self.inner.localId.get_or_try_init(|| async { self.loadOrCreateLocalId().await }).await?;
        Ok(id.clone())
    }

    async fn loadOrCreateLocalId(&self) -> Result<String, RemoteError> {
        let stored: LocalIdFile = self.read(localIdFile).await.unwrap_or_default();
        if validLocalId(&stored.id) {
            return Ok(stored.id);
        }
        let id = uuid::Uuid::new_v4().simple().to_string()[..6].to_owned();
        self.write(localIdFile, &LocalIdFile { version: 1, id: id.clone() }).await?;
        Ok(id)
    }

    /// 有其他主机把它用作跳板时拒绝（删除或改成带跳板的主机前调用）。
    pub(crate) async fn ensureNotJump(&self, hostId: &str) -> Result<(), RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let hosts: HostsFile = self.read(hostsFile).await?;
        ensureNotUsedAsJump(&hosts.hosts, hostId)
    }

    pub(crate) async fn views(&self) -> Result<Vec<HostView>, RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let hosts: HostsFile = self.read(hostsFile).await?;
        let known: KnownFile = self.read(knownFile).await?;
        Ok(hosts.hosts.iter().map(|r| viewOf(r, known.hosts.get(&knownKey(&r.host, r.port)))).collect())
    }

    /// 某主机的跳板链（由近及远）；档案已不一致时返回 `JUMP_HOST_INVALID`。
    pub(crate) async fn jumpChain(&self, record: &HostRecord) -> Result<Vec<HostRecord>, RemoteError> {
        let all = self.records().await?;
        jumpChainOf(&all, record)
    }

    pub(crate) async fn records(&self) -> Result<Vec<HostRecord>, RemoteError> {
        let _gate = self.inner.gate.lock().await;
        Ok(self.read::<HostsFile>(hostsFile).await?.hosts)
    }

    pub(crate) async fn get(&self, hostId: &str) -> Result<HostRecord, RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let hosts: HostsFile = self.read(hostsFile).await?;
        hosts.hosts.into_iter().find(|r| r.hostId == hostId).ok_or_else(notFound)
    }

    /// 记录主人对可选远端助手的选择。
    pub(crate) async fn setHelperConsent(&self, hostId: &str, consent: HelperConsent) -> Result<(), RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let mut file: HostsFile = self.read(hostsFile).await?;
        let record = file.hosts.iter_mut().find(|r| r.hostId == hostId).ok_or_else(notFound)?;
        record.helperConsent = consent;
        file.version = 1;
        self.write(hostsFile, &file).await
    }

    pub(crate) async fn create(&self, input: HostInput) -> Result<HostView, RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let mut input = input;
        let secret = input.secret.take().map(Zeroizing::new);
        let mut record = recordFromInput(input)?;
        let mut file: HostsFile = self.read(hostsFile).await?;
        ensureAliasFree(&file.hosts, &record.alias, None)?;
        let mut after = file.hosts.clone();
        after.push(record.clone());
        checkJump(&after, &record)?;
        checkSecret(record.authKind, secret.as_deref().map(String::as_str), true)?;
        if let Some(s) = &secret {
            record.vaultHandle = Some(self.storeSecret(s.clone()).await?);
        }
        file.version = 1;
        file.hosts.push(record.clone());
        if let Err(e) = self.write(hostsFile, &file).await {
            self.dropSecret(record.vaultHandle.as_deref()).await;
            return Err(e);
        }
        let known: KnownFile = self.read(knownFile).await?;
        Ok(viewOf(&record, known.hosts.get(&knownKey(&record.host, record.port))))
    }

    /// 返回更新后的视图，以及连接相关字段（地址、端口、用户、认证方式）是否发生变化。
    pub(crate) async fn update(&self, hostId: &str, patch: HostPatch) -> Result<(HostView, bool), RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let mut file: HostsFile = self.read(hostsFile).await?;
        let index = file.hosts.iter().position(|r| r.hostId == hostId).ok_or_else(notFound)?;
        let old = file.hosts[index].clone();
        let mut patch = patch;
        let secret = patch.secret.take().map(Zeroizing::new);
        let forget = patch.forgetFingerprint;
        let clear = patch.clearSecret;
        let mut next = applyPatch(&old, patch)?;
        ensureAliasFree(&file.hosts, &next.alias, Some(hostId))?;
        let mut after = file.hosts.clone();
        after[index] = next.clone();
        checkJump(&after, &next)?;
        let kindChanged = next.authKind != old.authKind;
        checkSecret(next.authKind, secret.as_deref().map(String::as_str), kindChanged)?;
        // 认证方式变化后旧凭据含义不同，一并作废。
        let dropOld = clear || kindChanged || secret.is_some() || next.authKind == AuthKind::Agent;
        if dropOld {
            next.vaultHandle = None;
        }
        if let Some(s) = &secret {
            next.vaultHandle = Some(self.storeSecret(s.clone()).await?);
        }
        file.hosts[index] = next.clone();
        if let Err(e) = self.write(hostsFile, &file).await {
            if secret.is_some() {
                self.dropSecret(next.vaultHandle.as_deref()).await;
            }
            return Err(e);
        }
        if dropOld {
            self.dropSecret(old.vaultHandle.as_deref()).await;
        }
        if forget {
            self.knownRemoveLocked(&old.host, old.port).await?;
            self.knownRemoveLocked(&next.host, next.port).await?;
        }
        let known: KnownFile = self.read(knownFile).await?;
        let changed = connectionChanged(&old, &next);
        Ok((viewOf(&next, known.hosts.get(&knownKey(&next.host, next.port))), changed))
    }

    /// 删除档案、钥匙串凭据与已确认指纹。先删凭据：钥匙串不可用时整体失败，不留下无句柄的孤儿凭据。
    pub(crate) async fn delete(&self, hostId: &str) -> Result<(), RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let mut file: HostsFile = self.read(hostsFile).await?;
        let index = file.hosts.iter().position(|r| r.hostId == hostId).ok_or_else(notFound)?;
        let record = file.hosts[index].clone();
        ensureNotUsedAsJump(&file.hosts, hostId)?;
        if let Some(handle) = &record.vaultHandle {
            self.removeSecret(handle.clone()).await?;
        }
        file.hosts.remove(index);
        self.write(hostsFile, &file).await?;
        let key = knownKey(&record.host, record.port);
        if !file.hosts.iter().any(|r| knownKey(&r.host, r.port) == key) {
            self.knownRemoveLocked(&record.host, record.port).await?;
        }
        Ok(())
    }

    pub(crate) async fn knownGet(&self, host: &str, port: u16) -> Result<Option<KnownEntry>, RemoteError> {
        let known: KnownFile = self.read(knownFile).await?;
        Ok(known.hosts.get(&knownKey(host, port)).cloned())
    }

    pub(crate) async fn knownPut(&self, host: &str, port: u16, keyType: &str, fingerprint: &str, source: &str) -> Result<(), RemoteError> {
        let _gate = self.inner.gate.lock().await;
        let mut known: KnownFile = self.read(knownFile).await?;
        known.version = 1;
        let entry = KnownEntry { keyType: keyType.to_owned(), fingerprint: fingerprint.to_owned(), confirmedAt: nowMs(), source: source.to_owned() };
        known.hosts.insert(knownKey(host, port), entry);
        self.write(knownFile, &known).await
    }

    async fn knownRemoveLocked(&self, host: &str, port: u16) -> Result<(), RemoteError> {
        let mut known: KnownFile = self.read(knownFile).await?;
        if known.hosts.remove(&knownKey(host, port)).is_some() {
            self.write(knownFile, &known).await?;
        }
        Ok(())
    }

    /// 读取凭据明文（调用方负责尽快用完；`Zeroizing` 在释放时清零）。
    pub(crate) async fn loadSecret(&self, handle: &str) -> Result<Zeroizing<String>, RemoteError> {
        let secrets = self.inner.secrets.clone();
        let handle = handle.to_owned();
        blocking(move || secrets.load(&handle).map_err(vaultError)).await
    }

    async fn storeSecret(&self, secret: Zeroizing<String>) -> Result<String, RemoteError> {
        let secrets = self.inner.secrets.clone();
        blocking(move || secrets.store(&secret).map_err(vaultError)).await
    }

    async fn removeSecret(&self, handle: String) -> Result<(), RemoteError> {
        let secrets = self.inner.secrets.clone();
        blocking(move || secrets.remove(&handle).map_err(vaultError)).await
    }

    /// 尽力清理（回滚或替换旧凭据时使用，失败不影响主流程）。
    async fn dropSecret(&self, handle: Option<&str>) {
        if let Some(h) = handle {
            let _ = self.removeSecret(h.to_owned()).await;
        }
    }

    pub(crate) async fn read<T: DeserializeOwned + Default + Send + 'static>(&self, name: &'static str) -> Result<T, RemoteError> {
        let dir = self.inner.dir.clone();
        blocking(move || readJson(&dir, name)).await
    }

    pub(crate) async fn write<T: Serialize + Send + Sync>(&self, name: &'static str, value: &T) -> Result<(), RemoteError> {
        let bytes = serde_json::to_vec_pretty(value).map_err(|_| storageFailure())?;
        let dir = self.inner.dir.clone();
        blocking(move || writeBytes(&dir, name, &bytes)).await
    }
}

/// 把阻塞的钥匙串或磁盘调用移出异步线程；钥匙串类错误统一为 503 `VAULT_UNAVAILABLE`。
async fn blocking<T: Send + 'static>(job: impl FnOnce() -> Result<T, RemoteError> + Send + 'static) -> Result<T, RemoteError> {
    match tokio::task::spawn_blocking(job).await {
        Ok(result) => result,
        Err(_) => Err(storageFailure()),
    }
}

/// 宿主钥匙串实现返回的任何失败都按「钥匙串不可用」处理（绝不降级为明文）。
fn vaultError(e: RemoteError) -> RemoteError {
    if e.code == Some("VAULT_UNAVAILABLE") {
        return e;
    }
    RemoteError::unavailable("VAULT_UNAVAILABLE", "系统钥匙串不可用，凭据未保存或无法读取")
}

pub(crate) fn readJson<T: DeserializeOwned + Default>(dir: &Path, name: &str) -> Result<T, RemoteError> {
    let files = match ScopedFiles::openUnleased(dir) {
        Ok(f) => f,
        Err(e) if e.code() == "ENOENT" => return Ok(T::default()),
        Err(_) => return Err(storageFailure()),
    };
    match files.read(name, fileLimit) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| RemoteError::new(500, None, format!("主机配置文件 {name} 已损坏，请先备份并修复后重试"))),
        Err(e) if e.code() == "ENOENT" => Ok(T::default()),
        Err(_) => Err(storageFailure()),
    }
}

pub(crate) fn writeBytes(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), RemoteError> {
    std::fs::create_dir_all(dir).map_err(|_| storageFailure())?;
    let files = ScopedFiles::openUnleased(dir).map_err(|_| storageFailure())?;
    files.write(name, bytes, WriteMode::Atomic, None).map_err(|_| storageFailure())
}

fn storageFailure() -> RemoteError {
    RemoteError::new(500, None, "读写主机配置失败")
}

fn notFound() -> RemoteError {
    RemoteError::notFound("HOST_NOT_FOUND", "主机不存在")
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// `knownHosts.json` 的键：`host:port`（主机名小写；IPv6 字面量加方括号）。
pub(crate) fn knownKey(host: &str, port: u16) -> String {
    let h = host.to_ascii_lowercase();
    if h.contains(':') { format!("[{h}]:{port}") } else { format!("{h}:{port}") }
}

fn viewOf(r: &HostRecord, known: Option<&KnownEntry>) -> HostView {
    HostView {
        hostId: r.hostId.clone(),
        alias: r.alias.clone(),
        host: r.host.clone(),
        port: r.port,
        username: r.username.clone(),
        authKind: r.authKind,
        keyPath: r.keyPath.clone(),
        hasSecret: r.vaultHandle.is_some(),
        defaultRemoteDir: r.defaultRemoteDir.clone(),
        fingerprint: known.map(|k| k.fingerprint.clone()),
        jumpHostId: r.jumpHostId.clone(),
        persistencePreference: r.persistencePreference,
        idleCloseMinutes: super::idleClose::effectiveMinutes(r.idleCloseMinutes),
    }
}

fn connectionChanged(a: &HostRecord, b: &HostRecord) -> bool {
    a.host != b.host || a.port != b.port || a.username != b.username || a.authKind != b.authKind || a.keyPath != b.keyPath || a.vaultHandle != b.vaultHandle || a.jumpHostId != b.jumpHostId
}

fn newHostId() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_owned()
}

fn recordFromInput(input: HostInput) -> Result<HostRecord, RemoteError> {
    let keyPath = normalizeKeyPath(input.authKind, input.keyPath)?;
    Ok(HostRecord {
        hostId: newHostId(),
        alias: validAlias(&input.alias)?,
        host: validHost(&input.host)?,
        port: validPort(input.port)?,
        username: validUsername(&input.username)?,
        authKind: input.authKind,
        vaultHandle: None,
        keyPath,
        defaultRemoteDir: validRemoteDir(input.defaultRemoteDir)?,
        jumpHostId: input.jumpHostId,
        persistencePreference: input.persistencePreference.unwrap_or_default(),
        idleCloseMinutes: input.idleCloseMinutes.map(validIdleMinutes).transpose()?,
        helperConsent: HelperConsent::Unset,
        extra: Map::new(),
    })
}

fn applyPatch(old: &HostRecord, patch: HostPatch) -> Result<HostRecord, RemoteError> {
    let authKind = patch.authKind.unwrap_or(old.authKind);
    let keyPath = patch.keyPath.or_else(|| old.keyPath.clone());
    let remoteDir = match patch.defaultRemoteDir {
        Some(d) => validRemoteDir(Some(d))?,
        None => old.defaultRemoteDir.clone(),
    };
    Ok(HostRecord {
        hostId: old.hostId.clone(),
        alias: patch.alias.map(|a| validAlias(&a)).transpose()?.unwrap_or_else(|| old.alias.clone()),
        host: patch.host.map(|h| validHost(&h)).transpose()?.unwrap_or_else(|| old.host.clone()),
        port: patch.port.map(validPort).transpose()?.unwrap_or(old.port),
        username: patch.username.map(|u| validUsername(&u)).transpose()?.unwrap_or_else(|| old.username.clone()),
        authKind,
        vaultHandle: old.vaultHandle.clone(),
        keyPath: normalizeKeyPath(authKind, keyPath)?,
        defaultRemoteDir: remoteDir,
        jumpHostId: if patch.clearJumpHost { None } else { patch.jumpHostId.or_else(|| old.jumpHostId.clone()) },
        persistencePreference: patch.persistencePreference.unwrap_or(old.persistencePreference),
        idleCloseMinutes: match patch.idleCloseMinutes {
            Some(m) => Some(validIdleMinutes(m)?),
            None => old.idleCloseMinutes,
        },
        helperConsent: old.helperConsent,
        extra: old.extra.clone(),
    })
}

fn validAlias(raw: &str) -> Result<String, RemoteError> {
    let alias = raw.trim();
    let n = alias.chars().count();
    if n == 0 || n > 64 || alias.chars().any(char::is_control) {
        return Err(RemoteError::bad("别名需为 1–64 个字符，且不含控制字符"));
    }
    Ok(alias.to_owned())
}

fn validHost(raw: &str) -> Result<String, RemoteError> {
    let host = raw.trim();
    if host.is_empty() || host.len() > 255 || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(RemoteError::bad("主机地址不能为空，长度不超过 255，且不能含空白字符"));
    }
    Ok(host.to_owned())
}

fn validPort(port: u16) -> Result<u16, RemoteError> {
    if port == 0 {
        return Err(RemoteError::bad("端口需在 1–65535 之间"));
    }
    Ok(port)
}

fn validUsername(raw: &str) -> Result<String, RemoteError> {
    let n = raw.chars().count();
    if n == 0 || n > 64 || raw.chars().any(char::is_control) {
        return Err(RemoteError::bad("用户名需为 1–64 个字符，且不含控制字符"));
    }
    Ok(raw.to_owned())
}

fn validIdleMinutes(minutes: u32) -> Result<u32, RemoteError> {
    if minutes == 0 || (super::idleClose::minMinutes..=super::idleClose::maxMinutes).contains(&minutes) {
        Ok(minutes)
    } else {
        Err(RemoteError::bad("空闲自动结束的时长须为 0（不自动结束）或 10 分钟到 7 天"))
    }
}

fn validRemoteDir(raw: Option<String>) -> Result<Option<String>, RemoteError> {
    let Some(dir) = raw else { return Ok(None) };
    let dir = dir.trim();
    if dir.len() > 1024 || dir.chars().any(char::is_control) {
        return Err(RemoteError::bad("默认远端目录无效"));
    }
    Ok((!dir.is_empty()).then(|| dir.to_owned()))
}

/// `keyFile` 必须有 `keyPath`（展开开头的 `~`）；其他认证方式不保留 `keyPath`。
fn normalizeKeyPath(kind: AuthKind, raw: Option<String>) -> Result<Option<String>, RemoteError> {
    if kind != AuthKind::KeyFile {
        return Ok(None);
    }
    let path = raw.as_deref().map(str::trim).filter(|p| !p.is_empty());
    let Some(path) = path else {
        return Err(RemoteError::bad("「私钥文件」认证需要填写私钥路径"));
    };
    if path.chars().any(char::is_control) {
        return Err(RemoteError::bad("私钥路径无效"));
    }
    expandHome(path).map(Some).ok_or_else(|| RemoteError::bad("无法确定本机主目录，请填写绝对路径"))
}

/// 展开开头的 `~` / `~/`；其他路径原样返回。
pub(crate) fn expandHome(path: &str) -> Option<String> {
    let rest = match path {
        "~" => "",
        p if p.starts_with("~/") || p.starts_with("~\\") => &p[2..],
        _ => return Some(path.to_owned()),
    };
    let home = std::env::home_dir()?;
    Some(if rest.is_empty() { home } else { home.join(rest) }.to_string_lossy().into_owned())
}

fn validLocalId(id: &str) -> bool {
    id.len() == 6 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn jumpInvalid(message: &str) -> RemoteError {
    RemoteError::new(400, Some("JUMP_HOST_INVALID"), message)
}

/// 跳板链最多 4 跳（含目标共 5 段 SSH 连接）。
pub(crate) const maxJumpHops: usize = 4;

enum JumpFault {
    Cycle,
    Missing,
    TooLong,
}

/// 自 `start` 沿 `jumpHostId` 上溯，返回由近及远的跳板记录；成环、缺失或超出上限时给出故障类型。
fn walkJumps<'a>(hosts: &'a [HostRecord], start: &'a HostRecord) -> Result<Vec<&'a HostRecord>, JumpFault> {
    let mut chain: Vec<&HostRecord> = Vec::new();
    let mut current = start;
    while let Some(next) = current.jumpHostId.as_deref() {
        if next == start.hostId || chain.iter().any(|r| r.hostId == next) {
            return Err(JumpFault::Cycle);
        }
        let record = hosts.iter().find(|r| r.hostId == next).ok_or(JumpFault::Missing)?;
        if chain.len() >= maxJumpHops {
            return Err(JumpFault::TooLong);
        }
        chain.push(record);
        current = record;
    }
    Ok(chain)
}

fn faultMessage(fault: &JumpFault, owner: &HostRecord, isTarget: bool) -> String {
    match (fault, isTarget) {
        (JumpFault::Cycle, true) => "跳板链出现环路（含把自己设为跳板），请换一个跳板主机".to_owned(),
        (JumpFault::Cycle, false) => format!("「{}」的跳板链会出现环路", owner.alias),
        (JumpFault::Missing, _) => "跳板链中有主机已不存在".to_owned(),
        (JumpFault::TooLong, true) => format!("跳板链最多 {maxJumpHops} 跳（共 {} 段连接），该设置会超出上限", maxJumpHops + 1),
        (JumpFault::TooLong, false) => format!("该设置会让「{}」的跳板链超出 {maxJumpHops} 跳上限，请先缩短那条链", owner.alias),
    }
}

/// 跳板链校验：以 `after`（改动后的全部档案）为准，检查 `target` 自身以及经过它的所有主机（改动可能拉长它们的链）。
fn checkJump(after: &[HostRecord], target: &HostRecord) -> Result<(), RemoteError> {
    for record in after {
        let isTarget = record.hostId == target.hostId;
        if !isTarget && !followsTo(after, record, &target.hostId) {
            continue;
        }
        if let Err(fault) = walkJumps(after, record) {
            return Err(jumpInvalid(&faultMessage(&fault, record, isTarget)));
        }
    }
    Ok(())
}

/// 朴素上溯（最多 `hosts.len()` 步，天然防环）：`start` 的跳板链是否经过 `target`。
fn followsTo(hosts: &[HostRecord], start: &HostRecord, target: &str) -> bool {
    let mut current = start;
    for _ in 0..hosts.len() {
        let Some(next) = current.jumpHostId.as_deref() else { return false };
        if next == target {
            return true;
        }
        let Some(record) = hosts.iter().find(|r| r.hostId == next) else { return false };
        current = record;
    }
    false
}

/// 取某主机完整的跳板链（由近及远），故障时返回 `JUMP_HOST_INVALID`。
pub(crate) fn jumpChainOf(hosts: &[HostRecord], record: &HostRecord) -> Result<Vec<HostRecord>, RemoteError> {
    walkJumps(hosts, record).map(|c| c.into_iter().cloned().collect()).map_err(|f| jumpInvalid(&faultMessage(&f, record, true)))
}

fn ensureNotUsedAsJump(hosts: &[HostRecord], hostId: &str) -> Result<(), RemoteError> {
    if hosts.iter().any(|r| r.hostId != hostId && r.jumpHostId.as_deref() == Some(hostId)) {
        return Err(RemoteError::conflict("JUMP_HOST_INVALID", "该主机正被其他主机用作跳板，请先解除那些主机的跳板设置"));
    }
    Ok(())
}

fn ensureAliasFree(hosts: &[HostRecord], alias: &str, except: Option<&str>) -> Result<(), RemoteError> {
    let clash = hosts.iter().any(|r| Some(r.hostId.as_str()) != except && r.alias.eq_ignore_ascii_case(alias));
    if clash {
        return Err(RemoteError::conflict("HOST_ALIAS_EXISTS", "已存在同名别名"));
    }
    Ok(())
}

/// 校验凭据与认证方式匹配：`vaultKey` 创建时必填且须为无口令私钥；`agent` 不接受凭据。
fn checkSecret(kind: AuthKind, secret: Option<&str>, required: bool) -> Result<(), RemoteError> {
    match (kind, secret) {
        (AuthKind::Agent, Some(_)) => Err(RemoteError::bad("ssh-agent 认证不需要保存凭据")),
        (_, Some("")) => Err(RemoteError::bad("凭据不能为空")),
        (AuthKind::VaultKey, None) if required => Err(RemoteError::bad("「导入私钥」认证需要提供私钥内容")),
        (AuthKind::VaultKey, Some(key)) => checkVaultKey(key),
        _ => Ok(()),
    }
}

fn checkVaultKey(key: &str) -> Result<(), RemoteError> {
    use russh::keys::{Error, decode_secret_key};
    match decode_secret_key(key, None) {
        Ok(_) => Ok(()),
        Err(Error::KeyIsEncrypted) => Err(RemoteError::bad("带口令的私钥不能导入钥匙串；请改用「私钥文件」认证并保存口令")),
        Err(_) => Err(RemoteError::bad("无法解析私钥，请确认是 OpenSSH 或 PEM 格式的无口令私钥")),
    }
}

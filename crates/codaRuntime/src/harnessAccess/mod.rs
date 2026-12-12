//! 远程工具包的作用域授权（设计 harnessRemoteToolkitDesign §5、`T-D7`）：外部来源一律凭 `coda_hrt_` 授权令牌访问。
//! - ACP 授权随 agy 会话签发、会话结束吊销，只在内存；
//! - 对外 MCP 授权由主人在 Harness 里按客户端签发、可吊销，存 `<data>/harness/toolkitGrants.json`，只存令牌 SHA-256 摘要。
//!
//! 令牌明文只在签发时出现一次（ACP 授权直接经 agy 子进程环境变量交给 stdio 桥），不落盘、不进日志。
#![allow(non_snake_case, non_upper_case_globals)]

mod secrets;
pub(crate) use secrets::secretHits;

use base64::Engine;
use parking_lot::Mutex;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub(crate) const tokenPrefix: &str = "coda_hrt_";
const storeFile: &str = "toolkitGrants.json";
/// 最近使用时间写回磁盘的最小间隔（毫秒），避免每次调用都写盘。
const touchPersistMs: u64 = 10 * 60 * 1000;
/// 对外 MCP 授权数上限。
const maxClientGrants: usize = 32;

/// 工具子集（§5.2）；`vpsListSessions` 始终包含。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Subset {
    Terminal,
    Files,
    Ports,
    Git,
    Sync,
}

pub(crate) const allSubsets: [Subset; 5] = [Subset::Terminal, Subset::Files, Subset::Ports, Subset::Git, Subset::Sync];

/// 工具所属子集；`vpsListSessions` 与非远程工具包工具返回 `None`。
pub(crate) fn subsetOf(tool: &str) -> Option<Subset> {
    Some(match tool {
        "vpsHostConnect" | "vpsTerminalOpen" | "vpsTerminalTakeover" | "vpsTerminalSnapshot" | "vpsTerminalSend" | "vpsTerminalWait"
        | "vpsAgentTranscript" | "vpsExec" => Subset::Terminal,
        "vpsFilesList" | "vpsFileRead" | "vpsFilesTransfer" | "vpsFilesMkdir" | "vpsFilesDelete" => Subset::Files,
        "vpsPortsList" | "vpsPortForward" => Subset::Ports,
        "vpsGitReview" => Subset::Git,
        "vpsSyncStatus" | "vpsSyncDetail" | "vpsSyncHandoff" | "vpsSyncControl" | "vpsSyncResolve" | "vpsWorktreeOpen"
        | "vpsWorktreeArchive" => Subset::Sync,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum GrantKind {
    /// agy 会话随会话签发（内存）。
    Acp,
    /// 主人签发给外部 MCP 客户端（持久化）。
    Client,
}

/// 一份授权。字段除 `revoked` / 污点 / 最近使用时间外签发后不变。
pub(crate) struct Grant {
    pub grantId: String,
    pub kind: GrantKind,
    /// ACP：会话目录名；对外 MCP：主人填写的授权名称。
    pub name: String,
    pub subsets: Vec<Subset>,
    /// 主机范围；`None` 为全部主机。
    pub hosts: Option<Vec<String>>,
    /// 本机路径范围（上传、附加文件与下载落点须在其内）。
    pub localRoot: PathBuf,
    pub createdAt: u64,
    tokenHash: String,
    /// 吊销时取消：在途调用中止、待批卡片撤下、该授权的 MCP 会话结束并交还接管。
    pub revoked: CancellationToken,
    tainted: AtomicBool,
    lastUsed: AtomicU64,
    persistedUse: AtomicU64,
}

impl Grant {
    /// 授权卡上的来源标签。
    pub fn sourceLabel(&self) -> String {
        match self.kind {
            GrantKind::Acp => format!("Antigravity 会话 · {}", self.name),
            GrantKind::Client => format!("外部 Agent · {}", self.name),
        }
    }

    /// 该授权能否调用这个工具（不属于远程工具包的工具一律不能）。
    pub fn allows(&self, tool: &str) -> bool {
        tool == "vpsListSessions" || subsetOf(tool).is_some_and(|s| self.subsets.contains(&s))
    }

    pub fn hostAllowed(&self, hostId: &str) -> bool {
        self.hosts.as_ref().is_none_or(|hosts| hosts.iter().any(|h| h == hostId))
    }

    pub fn markTainted(&self) {
        self.tainted.store(true, Ordering::Relaxed);
    }

    pub fn isTainted(&self) -> bool {
        self.tainted.load(Ordering::Relaxed)
    }

    pub fn lastUsed(&self) -> u64 {
        self.lastUsed.load(Ordering::Relaxed)
    }
}

/// 授权列表（返回给 Harness 页面，不含令牌与摘要）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GrantView {
    pub grantId: String,
    pub kind: GrantKind,
    pub name: String,
    pub subsets: Vec<Subset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<String>>,
    pub localRoot: String,
    pub createdAt: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastUsedAt: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredGrant {
    grantId: String,
    name: String,
    subsets: Vec<Subset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hosts: Option<Vec<String>>,
    localRoot: String,
    createdAt: u64,
    #[serde(default)]
    lastUsedAt: u64,
    tokenHash: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StoreFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    grants: Vec<StoredGrant>,
}

/// 签发对外 MCP 授权的请求（已由路由校验过字段）。
pub(crate) struct ClientGrantSpec {
    pub name: String,
    pub subsets: Vec<Subset>,
    pub hosts: Option<Vec<String>>,
    pub localRoot: PathBuf,
}

pub(crate) struct GrantBook {
    dir: PathBuf,
    grants: Mutex<HashMap<String, Arc<Grant>>>,
    /// 持久化写入串行化（读改写整份文件）。
    writing: Mutex<()>,
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub(crate) fn hashToken(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn newToken() -> Option<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(bytes.as_mut()).ok()?;
    let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes.as_ref());
    Some(Zeroizing::new(format!("{tokenPrefix}{body}")))
}

fn newGrantId() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// 摘要比较不提前退出。
fn sameHash(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

impl GrantBook {
    /// `dir` 为 `<data>/harness/`；启动时读入已持久化的对外 MCP 授权。
    pub fn open(dir: PathBuf) -> Self {
        let book = Self { dir, grants: Mutex::new(HashMap::new()), writing: Mutex::new(()) };
        let stored = book.readStore();
        let mut grants = book.grants.lock();
        for item in stored.grants {
            let grant = Grant {
                grantId: item.grantId.clone(),
                kind: GrantKind::Client,
                name: item.name,
                subsets: item.subsets,
                hosts: item.hosts,
                localRoot: PathBuf::from(item.localRoot),
                createdAt: item.createdAt,
                tokenHash: item.tokenHash,
                revoked: CancellationToken::new(),
                tainted: AtomicBool::new(false),
                lastUsed: AtomicU64::new(item.lastUsedAt),
                persistedUse: AtomicU64::new(item.lastUsedAt),
            };
            grants.insert(item.grantId, Arc::new(grant));
        }
        drop(grants);
        book
    }

    fn storePath(&self) -> PathBuf {
        self.dir.join(storeFile)
    }

    fn readStore(&self) -> StoreFile {
        std::fs::read(self.storePath())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// 把当前全部对外 MCP 授权写回磁盘（原子写，0600）。
    fn persist(&self) -> std::io::Result<()> {
        let _writing = self.writing.lock();
        let mut grants: Vec<StoredGrant> = self
            .grants
            .lock()
            .values()
            .filter(|g| g.kind == GrantKind::Client)
            .map(|g| StoredGrant {
                grantId: g.grantId.clone(),
                name: g.name.clone(),
                subsets: g.subsets.clone(),
                hosts: g.hosts.clone(),
                localRoot: g.localRoot.to_string_lossy().into_owned(),
                createdAt: g.createdAt,
                lastUsedAt: g.lastUsed(),
                tokenHash: g.tokenHash.clone(),
            })
            .collect();
        grants.sort_by_key(|g| g.createdAt);
        let bytes = serde_json::to_vec_pretty(&StoreFile { version: 1, grants }).map_err(std::io::Error::other)?;
        crate::privateFile::writeAtomicFile(&self.storePath(), &bytes)
    }

    fn insert(&self, kind: GrantKind, name: String, subsets: Vec<Subset>, hosts: Option<Vec<String>>, localRoot: PathBuf) -> Option<(Arc<Grant>, Zeroizing<String>)> {
        let token = newToken()?;
        let grant = Arc::new(Grant {
            grantId: newGrantId(),
            kind,
            name,
            subsets,
            hosts,
            localRoot,
            createdAt: nowMs(),
            tokenHash: hashToken(&token),
            revoked: CancellationToken::new(),
            tainted: AtomicBool::new(false),
            lastUsed: AtomicU64::new(0),
            persistedUse: AtomicU64::new(0),
        });
        self.grants.lock().insert(grant.grantId.clone(), grant.clone());
        Some((grant, token))
    }

    /// agy 会话的授权：全部子集、全部主机，本机路径范围为会话目录；只在内存。
    pub fn issueAcp(&self, cwd: &Path) -> Option<(Arc<Grant>, Zeroizing<String>)> {
        let name = cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| cwd.to_string_lossy().into_owned());
        self.insert(GrantKind::Acp, name, allSubsets.to_vec(), None, cwd.to_path_buf())
    }

    /// 主人签发的对外 MCP 授权（持久化，只存摘要）。
    pub fn issueClient(&self, spec: ClientGrantSpec) -> Result<(Arc<Grant>, Zeroizing<String>), String> {
        let count = self.grants.lock().values().filter(|g| g.kind == GrantKind::Client).count();
        if count >= maxClientGrants {
            return Err(format!("外部 Agent 授权最多 {maxClientGrants} 个，请先吊销不用的授权"));
        }
        let (grant, token) = self
            .insert(GrantKind::Client, spec.name, spec.subsets, spec.hosts, spec.localRoot)
            .ok_or_else(|| "无法生成安全访问令牌".to_owned())?;
        if let Err(error) = self.persist() {
            self.grants.lock().remove(&grant.grantId);
            return Err(format!("保存授权失败：{error}"));
        }
        Ok((grant, token))
    }

    /// 吊销：取消在途调用与会话，删除记录。返回是否存在。
    /// 落盘失败时把已取消的授权放回列表：本次运行里它已不可用（`resolve` 拒绝已取消的授权），
    /// 但文件里仍有它，必须让主人能看到并重试吊销，否则重启后令牌会复活。
    pub fn revoke(&self, grantId: &str) -> Result<bool, String> {
        let Some(grant) = self.grants.lock().remove(grantId) else {
            return Ok(false);
        };
        grant.revoked.cancel();
        if grant.kind == GrantKind::Client
            && let Err(error) = self.persist()
        {
            self.grants.lock().insert(grant.grantId.clone(), grant);
            return Err(format!("保存授权失败，授权已在本次运行中停用，但重启后会恢复，请重试吊销：{error}"));
        }
        Ok(true)
    }

    /// 凭令牌找授权；不认识的令牌返回 `None`。
    pub fn resolve(&self, token: &str) -> Option<Arc<Grant>> {
        if !token.starts_with(tokenPrefix) {
            return None;
        }
        let hash = hashToken(token);
        let grant = self.grants.lock().values().find(|g| sameHash(&g.tokenHash, &hash)).cloned()?;
        if grant.revoked.is_cancelled() {
            return None;
        }
        self.touch(&grant);
        Some(grant)
    }

    pub fn get(&self, grantId: &str) -> Option<Arc<Grant>> {
        self.grants.lock().get(grantId).cloned()
    }

    fn touch(&self, grant: &Grant) {
        let now = nowMs();
        grant.lastUsed.store(now, Ordering::Relaxed);
        if grant.kind == GrantKind::Client && now.saturating_sub(grant.persistedUse.load(Ordering::Relaxed)) > touchPersistMs {
            grant.persistedUse.store(now, Ordering::Relaxed);
            let _ = self.persist();
        }
    }

    /// 对外 MCP 授权列表（ACP 授权随会话，不列出）。
    pub fn listClients(&self) -> Vec<GrantView> {
        let mut items: Vec<GrantView> = self
            .grants
            .lock()
            .values()
            .filter(|g| g.kind == GrantKind::Client)
            .map(|g| GrantView {
                grantId: g.grantId.clone(),
                kind: g.kind,
                name: g.name.clone(),
                subsets: g.subsets.clone(),
                hosts: g.hosts.clone(),
                localRoot: g.localRoot.to_string_lossy().into_owned(),
                createdAt: g.createdAt,
                lastUsedAt: Some(g.lastUsed()).filter(|t| *t > 0),
            })
            .collect();
        items.sort_by_key(|g| g.createdAt);
        items
    }

    /// 停服或关闭 Harness 时吊销全部 ACP 授权（对外 MCP 授权保留在磁盘）。
    pub fn revokeAllAcp(&self) {
        let acp: Vec<Arc<Grant>> = {
            let mut grants = self.grants.lock();
            let ids: Vec<String> = grants.values().filter(|g| g.kind == GrantKind::Acp).map(|g| g.grantId.clone()).collect();
            ids.iter().filter_map(|id| grants.remove(id)).collect()
        };
        for grant in acp {
            grant.revoked.cancel();
        }
    }
}

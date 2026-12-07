//! 协作空间工具包的作用域授权（设计 workWorkspaceToolkitDesign §5）：外部来源凭 `coda_wst_` 授权令牌访问本机 `/mcp`。
//! - ACP 授权随 agy 会话签发、会话结束吊销，只在内存；
//! - 对外 MCP 授权由主人在 Work 设置里按客户端签发、可吊销，存 `<data>/workspace/toolkitGrants.json`，只存令牌 SHA-256 摘要。
//!
//! 令牌明文只在签发时出现一次（ACP 授权直接经 agy 子进程环境变量交给 stdio 桥），不落盘、不进日志。
#![allow(non_snake_case, non_upper_case_globals)]

use base64::Engine;
use coda_work::{WorkspaceToolSubset, workspaceToolSpec};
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

pub(crate) const tokenPrefix: &str = "coda_wst_";
const storeFile: &str = "toolkitGrants.json";
const touchPersistMs: u64 = 10 * 60 * 1000;
const maxClientGrants: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum GrantKind {
    Acp,
    Client,
}

pub(crate) struct Grant {
    pub grantId: String,
    pub kind: GrantKind,
    pub name: String,
    pub subsets: Vec<WorkspaceToolSubset>,
    /// 空间范围；`None` 为全部空间。
    pub workspaces: Option<Vec<String>>,
    /// 本机目录范围（附件上传、CSV 导入读文件须在其内）；`None` 时不能读本机文件。
    pub localRoot: Option<PathBuf>,
    pub createdAt: u64,
    tokenHash: String,
    pub revoked: CancellationToken,
    tainted: AtomicBool,
    lastUsed: AtomicU64,
    persistedUse: AtomicU64,
}

impl Grant {
    pub fn sourceLabel(&self) -> String {
        match self.kind {
            GrantKind::Acp => format!("agy 会话 · {}", self.name),
            GrantKind::Client => format!("外部 Agent · {}", self.name),
        }
    }

    /// 该授权能否调用这个工具：工具须登记在协作空间工具目录、开放给本机 MCP，且所属子集已勾选。
    pub fn allows(&self, tool: &str) -> bool {
        workspaceToolSpec(tool).is_some_and(|spec| {
            spec.openIn(coda_work::WorkspaceToolCatalogMode::LocalMcp) && self.subsets.contains(&spec.subset)
        })
    }

    pub fn workspaceAllowed(&self, workspaceId: &str) -> bool {
        self.workspaces.as_ref().is_none_or(|list| list.iter().any(|w| w == workspaceId))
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

/// 授权列表（返回给 Work 设置页，不含令牌与摘要）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GrantView {
    pub grantId: String,
    pub kind: GrantKind,
    pub name: String,
    pub subsets: Vec<WorkspaceToolSubset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspaces: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localRoot: Option<String>,
    pub createdAt: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastUsedAt: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredGrant {
    grantId: String,
    name: String,
    subsets: Vec<WorkspaceToolSubset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspaces: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    localRoot: Option<String>,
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

pub(crate) struct ClientGrantSpec {
    pub name: String,
    pub subsets: Vec<WorkspaceToolSubset>,
    pub workspaces: Option<Vec<String>>,
    pub localRoot: Option<PathBuf>,
}

pub(crate) struct GrantBook {
    dir: PathBuf,
    grants: Mutex<HashMap<String, Arc<Grant>>>,
    writing: Mutex<()>,
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn hashToken(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn newToken() -> Option<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    SystemRandom::new().fill(bytes.as_mut()).ok()?;
    let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes.as_ref());
    Some(Zeroizing::new(format!("{tokenPrefix}{body}")))
}

/// 授权 ID 带 `wsg_` 前缀，与 Harness 远程工具包授权在 `/mcp` 会话里互不混淆。
fn newGrantId() -> String {
    format!("wsg_{}", uuid::Uuid::new_v4().simple())
}

fn sameHash(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

impl GrantBook {
    /// `dir` 为 `<data>/workspace/`；启动时读入已持久化的对外 MCP 授权。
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
                workspaces: item.workspaces,
                localRoot: item.localRoot.map(PathBuf::from),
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
        std::fs::read(self.storePath()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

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
                workspaces: g.workspaces.clone(),
                localRoot: g.localRoot.as_ref().map(|p| p.to_string_lossy().into_owned()),
                createdAt: g.createdAt,
                lastUsedAt: g.lastUsed(),
                tokenHash: g.tokenHash.clone(),
            })
            .collect();
        grants.sort_by_key(|g| g.createdAt);
        let bytes = serde_json::to_vec_pretty(&StoreFile { version: 1, grants }).map_err(std::io::Error::other)?;
        std::fs::create_dir_all(&self.dir)?;
        crate::plugins::installer::writeAtomicFile(&self.storePath(), &bytes)
    }

    fn insert(
        &self,
        kind: GrantKind,
        name: String,
        subsets: Vec<WorkspaceToolSubset>,
        workspaces: Option<Vec<String>>,
        localRoot: Option<PathBuf>,
    ) -> Option<(Arc<Grant>, Zeroizing<String>)> {
        let token = newToken()?;
        let grant = Arc::new(Grant {
            grantId: newGrantId(),
            kind,
            name,
            subsets,
            workspaces,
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

    /// agy 会话的授权：全部可授权子集、全部空间，本机目录范围为会话目录；只在内存。
    pub fn issueAcp(&self, cwd: &Path) -> Option<(Arc<Grant>, Zeroizing<String>)> {
        let name = cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| cwd.to_string_lossy().into_owned());
        self.insert(GrantKind::Acp, name, WorkspaceToolSubset::grantable.to_vec(), None, Some(cwd.to_path_buf()))
    }

    pub fn issueClient(&self, spec: ClientGrantSpec) -> Result<(Arc<Grant>, Zeroizing<String>), String> {
        let count = self.grants.lock().values().filter(|g| g.kind == GrantKind::Client).count();
        if count >= maxClientGrants {
            return Err(format!("协作空间外部 Agent 授权最多 {maxClientGrants} 个，请先吊销不用的授权"));
        }
        let (grant, token) = self
            .insert(GrantKind::Client, spec.name, spec.subsets, spec.workspaces, spec.localRoot)
            .ok_or_else(|| "无法生成安全访问令牌".to_owned())?;
        if let Err(error) = self.persist() {
            self.grants.lock().remove(&grant.grantId);
            return Err(format!("保存授权失败：{error}"));
        }
        Ok((grant, token))
    }

    /// 吊销：取消在途调用与会话，删除记录；落盘失败时放回列表让主人重试（否则重启后令牌复活）。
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
                workspaces: g.workspaces.clone(),
                localRoot: g.localRoot.as_ref().map(|p| p.to_string_lossy().into_owned()),
                createdAt: g.createdAt,
                lastUsedAt: Some(g.lastUsed()).filter(|t| *t > 0),
            })
            .collect();
        items.sort_by_key(|g| g.createdAt);
        items
    }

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

//! 宿主对插件能力的授予与非内置包的安装时授权记录。
//! 清单只是申请，不因文件头或安装成功放行：
//! - 取得发行身份（随包同名文件字节完全一致）的内置插件授予其申请的全部能力；
//! - 非内置插件只有在 `<dataRoot>/toolsV2/grants.json` 中存在经主人逐次确认、且精确绑定当前
//!   产物 SHA-256 与版本号的授权记录时，才获得 `declared ∩ granted` 的能力交集；
//!   文件被篡改、版本变化或记录缺失一律退回空能力。
pub use crate::approval::OwnerApproval;
pub(crate) use crate::approval::capabilities::{
    intersectCapabilities, isEmptyCapabilities, summarizeCapabilities,
};
use coda_contracts::{
    HostCapabilities, HostCapabilitiesNetworkCredentialsItem, HostCapabilitiesServicesItem,
};
use coda_core::storage::{LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const grantsDir: &str = "toolsV2";
const grantsFile: &str = "grants.json";
const maxGrantsBytes: usize = 4 * 1024 * 1024;
const lockWait: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GrantRecord {
    pub artifactSha256: String,
    pub pluginVersion: String,
    pub granted: HostCapabilities,
    pub confirmedByOwner: bool,
    pub grantedAtMs: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GrantsDocument {
    #[serde(default = "defaultVersion")]
    version: u32,
    #[serde(default)]
    plugins: BTreeMap<String, GrantRecord>,
}

fn defaultVersion() -> u32 {
    1
}

fn nowMs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// 校验非内置插件通过 `pluginBuilder` 申请的能力：禁止宿主保留服务与外部进程能力。
pub(crate) fn validateUserCapabilities(requested: &HostCapabilities) -> Result<(), String> {
    if !requested.process.is_empty() {
        return Err("非内置插件不允许申请 process 外部程序能力".into());
    }
    if !requested.routes.is_empty() {
        return Err("非内置插件暂不允许通过构建器申请 routes 能力".into());
    }
    for service in &requested.services {
        if matches!(
            service,
            HostCapabilitiesServicesItem::PluginBuilder
                | HostCapabilitiesServicesItem::MailboxDelivery
        ) {
            return Err("非内置插件不允许申请宿主保留的 pluginBuilder 或 mailboxDelivery 服务".into());
        }
    }
    if let Some(network) = &requested.network {
        if network
            .credentials
            .contains(&HostCapabilitiesNetworkCredentialsItem::Gateway)
        {
            return Err("非内置插件不允许申请 gateway 账号凭据能力".into());
        }
        for origin in &network.origins {
            let parsed = url::Url::parse(origin.as_str())
                .map_err(|_| format!("网络白名单地址无效：{}", origin.as_str()))?;
            let host = parsed.host_str().unwrap_or("");
            if parsed.scheme() != "https" || !coda_host::publicName(host) {
                return Err(format!(
                    "网络白名单仅允许公开 HTTPS 源地址：{}",
                    origin.as_str()
                ));
            }
        }
    }
    Ok(())
}

fn readDocument(files: &ScopedFiles) -> GrantsDocument {
    let Ok(bytes) = files.read(grantsFile, maxGrantsBytes) else {
        return GrantsDocument {
            version: 1,
            plugins: BTreeMap::new(),
        };
    };
    serde_json::from_slice::<GrantsDocument>(&bytes)
        .ok()
        .filter(|doc| doc.version == 1)
        .unwrap_or(GrantsDocument {
            version: 1,
            plugins: BTreeMap::new(),
        })
}

/// 读取当前磁盘上的原始授权记录（用于升级事务日志备份）。
pub(crate) fn readGrantRaw(dataRoot: &Path, id: &str) -> Option<GrantRecord> {
    let dir = dataRoot.join(grantsDir);
    let files = ScopedFiles::openUnleased(&dir).ok()?;
    let doc = readDocument(&files);
    doc.plugins.get(id).cloned()
}

/// 读取并核对非内置插件的安装授权记录；文件哈希或版本号不符一律拒绝（返回 None）。
pub(crate) fn lookupGrant(
    dataRoot: &Path,
    id: &str,
    artifactSha256: &str,
    pluginVersion: &str,
) -> Option<GrantRecord> {
    let record = readGrantRaw(dataRoot, id)?;
    if !record.confirmedByOwner
        || record.artifactSha256 != artifactSha256
        || record.pluginVersion != pluginVersion
    {
        return None;
    }
    Some(record)
}

/// 在 `WriteQueue` 写锁内原子写入经主人确认的插件授权记录。
/// 若有效能力非空但 `approval` 未经主人逐次确认或不包含该能力，直接拒绝写入。
#[allow(clippy::too_many_arguments)]
pub(crate) fn recordGrant(
    dataRoot: &Path,
    id: &str,
    artifactSha256: &str,
    pluginVersion: &str,
    declared: &HostCapabilities,
    approved: &HostCapabilities,
    approval: OwnerApproval,
) -> Result<HostCapabilities, String> {
    let effective = intersectCapabilities(declared, approved);
    if !approval.permits(&effective) {
        return Err("安装带宿主能力的插件必须经主人逐次确认，未获授权".into());
    }
    let dir = dataRoot.join(grantsDir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建插件目录：{e}"))?;
    let canonical = dunce::canonicalize(&dir).map_err(|e| format!("无法解析插件目录：{e}"))?;
    let key = PathKey::resolve(&canonical)
        .map_err(|e| e.to_string())?
        .joinParts(&[grantsFile]);
    let scope = Uuid::new_v4().to_string();
    let _lock = WriteQueue::global()
        .acquireLocal(
            std::slice::from_ref(&key),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(|e| format!("授权记录正被占用：{e}"))?;
    let files =
        ScopedFiles::openUnleasedScoped(&canonical, &scope).map_err(|e| e.to_string())?;
    let mut doc = readDocument(&files);
    doc.version = 1;
    let hasGrant = !isEmptyCapabilities(&effective);
    doc.plugins.insert(
        id.to_owned(),
        GrantRecord {
            artifactSha256: artifactSha256.to_owned(),
            pluginVersion: pluginVersion.to_owned(),
            granted: effective.clone(),
            confirmedByOwner: hasGrant && approval.isConfirmed(),
            grantedAtMs: nowMs(),
        },
    );
    let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| format!("无法序列化授权记录：{e}"))?;
    files
        .write(grantsFile, &bytes, WriteMode::Atomic, None)
        .map_err(|e| format!("无法保存授权记录：{e}"))?;
    Ok(effective)
}

/// 升级回滚或中断恢复时还原旧版本的授权记录（无旧记录时清除新写入的条目）。
pub(crate) fn restoreGrant(
    dataRoot: &Path,
    id: &str,
    previous: Option<&GrantRecord>,
) -> Result<(), String> {
    match previous {
        Some(record) => {
            let dir = dataRoot.join(grantsDir);
            std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建插件目录：{e}"))?;
            let canonical =
                dunce::canonicalize(&dir).map_err(|e| format!("无法解析插件目录：{e}"))?;
            let key = PathKey::resolve(&canonical)
                .map_err(|e| e.to_string())?
                .joinParts(&[grantsFile]);
            let scope = Uuid::new_v4().to_string();
            let _lock = WriteQueue::global()
                .acquireLocal(
                    std::slice::from_ref(&key),
                    LockKind::Write,
                    false,
                    Some(&scope),
                    Some(lockWait),
                )
                .map_err(|e| format!("授权记录正被占用：{e}"))?;
            let files =
                ScopedFiles::openUnleasedScoped(&canonical, &scope).map_err(|e| e.to_string())?;
            let mut doc = readDocument(&files);
            doc.version = 1;
            doc.plugins.insert(id.to_owned(), record.clone());
            let bytes =
                serde_json::to_vec_pretty(&doc).map_err(|e| format!("无法序列化授权记录：{e}"))?;
            files
                .write(grantsFile, &bytes, WriteMode::Atomic, None)
                .map_err(|e| format!("无法恢复授权记录：{e}"))?;
            Ok(())
        }
        None => removeGrant(dataRoot, id),
    }
}

/// 卸载插件时清除其能力授权记录。
pub(crate) fn removeGrant(dataRoot: &Path, id: &str) -> Result<(), String> {
    let dir = dataRoot.join(grantsDir);
    if !dir.exists() {
        return Ok(());
    }
    let canonical = dunce::canonicalize(&dir).map_err(|e| format!("无法解析插件目录：{e}"))?;
    let key = PathKey::resolve(&canonical)
        .map_err(|e| e.to_string())?
        .joinParts(&[grantsFile]);
    let scope = Uuid::new_v4().to_string();
    let _lock = WriteQueue::global()
        .acquireLocal(
            std::slice::from_ref(&key),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(|e| format!("授权记录正被占用：{e}"))?;
    let files =
        ScopedFiles::openUnleasedScoped(&canonical, &scope).map_err(|e| e.to_string())?;
    let mut doc = readDocument(&files);
    if doc.plugins.remove(id).is_some() {
        let bytes =
            serde_json::to_vec_pretty(&doc).map_err(|e| format!("无法序列化授权记录：{e}"))?;
        files
            .write(grantsFile, &bytes, WriteMode::Atomic, None)
            .map_err(|e| format!("无法更新授权记录：{e}"))?;
    }
    Ok(())
}

/// 计算一次调用实际授予的能力：
/// - 发行内置包授予其申请的全部能力；
/// - 非内置包只授予 `grants.json` 中经主人确认、且与当前产物 SHA-256 及版本完全一致的能力交集。
pub(super) fn granted(
    dataRoot: &Path,
    id: &str,
    artifactSha256: &str,
    pluginVersion: &str,
    declared: &HostCapabilities,
    builtin: bool,
) -> HostCapabilities {
    if builtin {
        return declared.clone();
    }
    lookupGrant(dataRoot, id, artifactSha256, pluginVersion)
        .map(|record| intersectCapabilities(declared, &record.granted))
        .unwrap_or_default()
}

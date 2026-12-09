//! 权限连接器（`docs/imConnectorDesign.md` §4–§6）：所有 IM 平台与例行任务上的长期授权、
//! 群聊里的主人身份与待批请求。
//!
//! - 数据在 `<data>/toolData/permissionConnector/state.json`（`0o600`），整个目录在受保护路径里，
//!   Coda 的文件工具与 `bash` 都写不进去；只经宿主写入（审批层、本机主人与同账号接力的管理动作）。
//! - 长期授权只替代审查结果里「需要授权」这一档；匹配规则在 `packages/bot` 的 `matchStandingGrant()`。
//! - 插件停用或卸载后授权、待批与群聊主人身份都不生效，数据保留，重新启用后恢复。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    approval::{GrantCall, LoadedMemoryCard, StandingGrants, redactSecrets},
    desktop::DesktopHost,
    history::Selection,
    policy::{
        BotPolicy, GrantScope, PolicyInput, PolicyOutput, StandingGrantCall, StandingGrantRule,
        validReviewCode,
    },
};
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::Cancellation;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

pub const pluginId: &str = "permissionConnector";
const stateFormat: u32 = 1;
const maxPending: usize = 50;
const maxGrants: usize = 500;
const maxOwnerGroups: usize = 200;
const pendingTtlMs: i64 = 7 * 24 * 3600 * 1000;
const resolvedKeepMs: i64 = 3 * 24 * 3600 * 1000;
const permitTtlMs: i64 = 3600 * 1000;
const claimTtlMs: i64 = 5 * 60 * 1000;
/// 群里有人发对码后，留给主人到设置里确认的时间（从发码时起算）。
const candidateTtlMs: i64 = 10 * 60 * 1000;
/// 错码累计这么多次才作废，单个群友乱发不能随手打断认领。
const maxWrongClaims: u32 = 5;
const maxPreviewChars: usize = 2000;
const maxStateBytes: u64 = 8 * 1024 * 1024;

/// 已接入权限连接器的 IM 连接器（连接器 ID、平台名）。新的 IM 平台接入时在这里登记。
pub const connectors: &[(&str, &str)] = &[("qqOfficial", "QQ")];

static stateLock: Mutex<()> = Mutex::new(());

pub fn stateDir(data: &Path) -> PathBuf {
    data.join("toolData").join(pluginId)
}

fn statePath(data: &Path) -> PathBuf {
    stateDir(data).join("state.json")
}

pub fn isEnabled(data: &Path) -> bool {
    crate::builtinTools::isEnabled(data, pluginId)
}

fn nowMs() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn truncateChars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

// ---------------------------------------------------------------------------
// 数据结构
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub formatVersion: u32,
    #[serde(default)]
    pub grants: Vec<Grant>,
    #[serde(default)]
    pub owners: BTreeMap<String, ConnectorOwners>,
    #[serde(default)]
    pub pending: Vec<Pending>,
    #[serde(default)]
    pub permits: Vec<Permit>,
    #[serde(default)]
    pub claim: Option<Claim>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ConnectorOwners {
    /// 群 ID → 主人在该群里的发送者 ID（群认领码认领）。
    #[serde(default)]
    pub groups: BTreeMap<String, OwnerRecord>,
    /// 主人跨场景一致的统一 ID（平台提供时，从主人私聊里记下）。
    #[serde(default)]
    pub union: Option<String>,
    /// 记下统一 ID 时绑定的主人账号摘要；主人换绑后不再认。
    #[serde(default)]
    pub unionOwnerKey: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnerRecord {
    pub memberId: String,
    pub claimedAt: i64,
    /// 认领时绑定的主人账号摘要；主人换绑后这条认领不再认。
    #[serde(default)]
    pub ownerKey: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    pub scope: GrantScope,
    pub tool: String,
    /// 工具的显示名（批准时的标签）。
    #[serde(default)]
    pub label: String,
    /// 工具授权为 `["*"]`；任务卡授权为批准时的风险编码。
    pub codes: Vec<String>,
    /// 任务卡的显示名（例行任务标题、记忆卡标题）。
    #[serde(default)]
    pub title: String,
    pub createdAt: i64,
    /// `pending`（待批卡批准）、`conversation`（会话内授予）。
    pub createdVia: String,
    #[serde(default)]
    pub lastUsedAt: Option<i64>,
    #[serde(default)]
    pub useCount: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemoryCardRef {
    pub store: String,
    pub memoryId: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PendingSource {
    Connector {
        connector: String,
        chatType: String,
        targetId: String,
        senderId: String,
        senderName: String,
        #[serde(default)]
        messageId: String,
        /// 主人原话（截断），续跑时群聊原话检查仍按它判断。
        text: String,
        /// 发送者的统一 ID（平台提供时），续跑时重新确认主人身份用。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        senderUnion: Option<String>,
    },
    Routine {
        routineId: String,
        #[serde(default)]
        title: String,
    },
}

impl PendingSource {
    fn key(&self, coda: &str) -> String {
        match self {
            Self::Connector {
                connector,
                chatType,
                targetId,
                ..
            } => format!("connector:{connector}:{chatType}:{targetId}"),
            Self::Routine { routineId, .. } => format!("routine:{coda}:{routineId}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PendingStatus {
    Pending,
    Approved,
    Denied,
    Expired,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    pub id: String,
    pub createdAt: i64,
    pub status: PendingStatus,
    #[serde(default)]
    pub resolvedAt: Option<i64>,
    /// 批准方式：`tool`（工具授权）、`task`（任务卡授权）、`once`（只允许这一次）、`deny`。
    #[serde(default)]
    pub resolution: Option<String>,
    /// 续跑结果或失败原因，显示在待批卡上。
    #[serde(default)]
    pub note: Option<String>,
    pub source: PendingSource,
    /// 卡片写进的 Coda（专属文件夹名与会话文件）。
    pub coda: String,
    pub file: String,
    pub tool: String,
    #[serde(default)]
    pub label: String,
    /// 脱敏并截断后的参数，只供显示。
    pub preview: String,
    /// 原始参数的摘要，用于去重与一次性许可匹配。
    pub argsDigest: String,
    pub reason: String,
    pub codes: Vec<String>,
    #[serde(default)]
    pub memoryCards: Vec<MemoryCardRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Permit {
    pub id: String,
    pub pendingId: String,
    pub sourceKey: String,
    pub tool: String,
    pub argsDigest: String,
    pub expiresAt: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Claim {
    pub connector: String,
    pub codeDigest: String,
    pub expiresAt: i64,
    /// 在群里发对认领码的人：等主人在设置里确认后才记为该群主人。
    #[serde(default)]
    pub candidate: Option<ClaimCandidate>,
    /// 群里发来的错码次数，到 `maxWrongClaims` 作废。
    #[serde(default)]
    pub wrongAttempts: u32,
    /// 错码太多已作废（留到过期，让设置面板说明原因）。
    #[serde(default)]
    pub voided: bool,
    /// 收到过认领码但这个 IM 平台还没绑定主人，认领不会生效。
    #[serde(default)]
    pub ownerMissing: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClaimCandidate {
    pub groupId: String,
    pub memberId: String,
    #[serde(default)]
    pub senderName: String,
    pub at: i64,
    pub ownerKey: String,
}

/// 不能长期授权、只能逐次允许的风险编码：改 IM 连接，以及藏住路径的间接命令写法（与 `packages/bot` 的
/// `ungrantableRiskCodes` 一致）。
pub const onceOnlyCodes: &[&str] = &["connector.change", "shell.opaque"];

pub fn onceOnlyCode(code: &str) -> bool {
    onceOnlyCodes.contains(&code)
}

/// 群里发来 6 位数字时的核对结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimOutcome {
    /// 没有进行中的认领，或不是认领码的样子：当普通消息处理。
    NotClaim,
    /// 码对了，等主人在设置里确认。
    Candidate,
    /// 码不对（累计到上限即作废）或还没绑定主人：不回群里，只在设置面板显示，避免暴露认领状态。
    Ignored,
}

// ---------------------------------------------------------------------------
// 存储
// ---------------------------------------------------------------------------

fn load(data: &Path) -> Result<State> {
    let path = statePath(data);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(State {
                formatVersion: stateFormat,
                ..State::default()
            });
        }
        Err(err) => return Err(err).context("无法读取权限连接器数据"),
    };
    ensure!(meta.is_file(), "权限连接器数据文件无效");
    ensure!(meta.len() <= maxStateBytes, "权限连接器数据超过大小上限");
    let bytes = std::fs::read(&path).context("无法读取权限连接器数据")?;
    let mut state: State = serde_json::from_slice(&bytes).context("权限连接器数据已损坏")?;
    ensure!(
        state.formatVersion <= stateFormat,
        "权限连接器数据来自更新版本的 Coda"
    );
    state.formatVersion = stateFormat;
    Ok(state)
}

fn save(data: &Path, state: &State) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(state)?;
    crate::plugins::installer::writeAtomicFile(&statePath(data), &bytes)
        .context("无法保存权限连接器数据")
}

/// 过期清理：待批 7 天未处理即过期，已处理与过期的记录保留 3 天供卡片显示；一次性许可与认领码到期作废。
fn prune(state: &mut State, now: i64) {
    for item in &mut state.pending {
        if item.status == PendingStatus::Pending && now - item.createdAt > pendingTtlMs {
            item.status = PendingStatus::Expired;
            item.resolvedAt = Some(now);
        }
    }
    state.pending.retain(|item| {
        item.status == PendingStatus::Pending
            || item.resolvedAt.is_none_or(|at| now - at <= resolvedKeepMs)
    });
    state.permits.retain(|permit| permit.expiresAt > now);
    if state.claim.as_ref().is_some_and(|claim| claim.expiresAt <= now) {
        state.claim = None;
    }
}

fn read(data: &Path) -> Result<State> {
    let _guard = stateLock.lock();
    let mut state = load(data)?;
    prune(&mut state, nowMs());
    Ok(state)
}

/// 读改写；内容没变（含过期清理）时不写盘。
fn update<T>(data: &Path, change: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
    let _guard = stateLock.lock();
    let loaded = load(data)?;
    let before = serde_json::to_vec(&loaded)?;
    let mut state = loaded;
    prune(&mut state, nowMs());
    let out = change(&mut state)?;
    if serde_json::to_vec(&state)? != before {
        save(data, &state)?;
    }
    Ok(out)
}

async fn blocking<T: Send + 'static>(job: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(job)
        .await
        .context("权限连接器任务中断")?
}

// ---------------------------------------------------------------------------
// 群聊认出主人（§4.2）
// ---------------------------------------------------------------------------

/// 当前绑定的主人账号摘要（IM 插件里绑定的主人 ID）。主人换绑后，旧的群认领与统一 ID 不再认。
fn ownerKey(currentOwner: &str) -> Option<String> {
    let owner = currentOwner.trim();
    (!owner.is_empty()).then(|| digest(format!("owner:{owner}").as_bytes())[..32].to_owned())
}

/// 群里这位发送者是不是主人：平台给的统一 ID 与主人一致，或该群里认领过；两者都只在主人没换绑时有效。
/// 插件停用或没有绑定主人时一律否。
pub fn isGroupOwner(
    data: &Path,
    connector: &str,
    currentOwner: &str,
    groupId: &str,
    memberId: &str,
    unionId: Option<&str>,
) -> bool {
    let Some(key) = ownerKey(currentOwner) else {
        return false;
    };
    if memberId.is_empty() || !isEnabled(data) {
        return false;
    }
    let Ok(state) = read(data) else {
        return false;
    };
    let Some(owners) = state.owners.get(connector) else {
        return false;
    };
    if let (Some(known), Some(union)) = (owners.union.as_deref(), unionId)
        && !known.is_empty()
        && known == union
        && owners.unionOwnerKey == key
    {
        return true;
    }
    owners
        .groups
        .get(groupId)
        .is_some_and(|record| record.memberId == memberId && record.ownerKey == key)
}

/// 主人私聊时平台给出统一 ID 就记下（只在变化时写盘）。
pub fn recordOwnerUnion(data: &Path, connector: &str, currentOwner: &str, unionId: &str) {
    let unionId = unionId.trim();
    let Some(key) = ownerKey(currentOwner) else {
        return;
    };
    if unionId.is_empty() || unionId.len() > 256 || !isEnabled(data) {
        return;
    }
    if read(data).is_ok_and(|state| {
        state.owners.get(connector).is_some_and(|owners| {
            owners.union.as_deref() == Some(unionId) && owners.unionOwnerKey == key
        })
    }) {
        return;
    }
    let result = update(data, |state| {
        let owners = state.owners.entry(connector.to_owned()).or_default();
        owners.union = Some(unionId.to_owned());
        owners.unionOwnerKey = key;
        Ok(())
    });
    if let Err(err) = result {
        tracing::warn!("权限连接器记录主人统一 ID 失败：{err:#}");
    } else {
        tracing::info!(connector, "权限连接器记下主人统一 ID");
    }
}

/// 群认领码核对（§4.2）：认领进行中（未过期）时，群里 @ 机器人发来的 6 位数字一律不当普通消息处理。
/// 码对了且已绑定主人就记为候选，等主人在设置里确认；码对了但还没绑定主人只记下提示；码不对累计次数，到上限作废；
/// 已有候选或已作废时直接吞掉。都不在群里回复（候选除外），免得暴露认领状态。没有进行中的认领时不写盘。
pub fn tryClaim(
    data: &Path,
    connector: &str,
    currentOwner: &str,
    groupId: &str,
    memberId: &str,
    senderName: &str,
    text: &str,
) -> ClaimOutcome {
    let code = text.trim();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) || memberId.is_empty() {
        return ClaimOutcome::NotClaim;
    }
    if !isEnabled(data) {
        return ClaimOutcome::NotClaim;
    }
    let now = nowMs();
    let active = |state: &State| {
        state
            .claim
            .as_ref()
            .is_some_and(|claim| claim.connector == connector && claim.expiresAt > now)
    };
    if !read(data).is_ok_and(|state| active(&state)) {
        return ClaimOutcome::NotClaim;
    }
    let key = ownerKey(currentOwner);
    let result = update(data, |state| {
        if !active(state) {
            return Ok(ClaimOutcome::NotClaim);
        }
        let Some(claim) = state.claim.as_mut() else {
            return Ok(ClaimOutcome::NotClaim);
        };
        if claim.candidate.is_some() || claim.voided {
            return Ok(ClaimOutcome::Ignored);
        }
        if claim.codeDigest != digest(code.as_bytes()) {
            claim.wrongAttempts = claim.wrongAttempts.saturating_add(1);
            claim.voided = claim.wrongAttempts >= maxWrongClaims;
            return Ok(ClaimOutcome::Ignored);
        }
        let Some(key) = key else {
            claim.ownerMissing = true;
            return Ok(ClaimOutcome::Ignored);
        };
        claim.ownerMissing = false;
        claim.expiresAt = claim.expiresAt.max(now + candidateTtlMs);
        claim.candidate = Some(ClaimCandidate {
            groupId: groupId.to_owned(),
            memberId: memberId.to_owned(),
            senderName: truncateChars(senderName.trim(), 64),
            at: now,
            ownerKey: key,
        });
        Ok(ClaimOutcome::Candidate)
    });
    match result {
        Ok(outcome) => {
            if outcome != ClaimOutcome::NotClaim {
                tracing::info!(connector, ?outcome, "权限连接器群认领码核对");
            }
            outcome
        }
        Err(err) => {
            tracing::warn!("权限连接器群认领失败：{err:#}");
            ClaimOutcome::NotClaim
        }
    }
}

// ---------------------------------------------------------------------------
// 回合来源与审批接入（§5.7、§6.1）
// ---------------------------------------------------------------------------

/// 本回合的来源，由桌面回合装配按已验证的后台回合填写。
#[derive(Clone, Debug)]
pub enum GrantSource {
    Connector {
        connector: String,
        chatType: String,
        targetId: String,
        senderId: String,
        senderName: String,
        messageId: String,
        text: String,
        senderUnion: Option<String>,
    },
    Routine {
        routineId: String,
        title: String,
    },
}

pub struct DesktopStandingGrants {
    data: PathBuf,
    policy: Arc<BotPolicy>,
    host: DesktopHost,
    file: String,
    coda: String,
    source: GrantSource,
    /// 本轮已载入的流程类记忆卡（IC5 记下，任务卡授权按它匹配）。
    memoryCards: Mutex<Vec<MemoryCardRef>>,
}

impl DesktopStandingGrants {
    pub fn new(
        data: PathBuf,
        policy: Arc<BotPolicy>,
        host: DesktopHost,
        file: &str,
        source: GrantSource,
    ) -> Option<Arc<Self>> {
        if !isEnabled(&data) {
            return None;
        }
        Some(Arc::new(Self {
            data,
            policy,
            host,
            file: file.to_owned(),
            coda: crate::desktop::reads::storeId(file),
            source,
            memoryCards: Mutex::new(Vec::new()),
        }))
    }

    fn pendingSource(&self) -> PendingSource {
        match &self.source {
            GrantSource::Connector {
                connector,
                chatType,
                targetId,
                senderId,
                senderName,
                messageId,
                text,
                senderUnion,
            } => PendingSource::Connector {
                connector: connector.clone(),
                chatType: chatType.clone(),
                targetId: targetId.clone(),
                senderId: senderId.clone(),
                senderName: senderName.clone(),
                messageId: messageId.clone(),
                text: truncateChars(text, 500),
                senderUnion: senderUnion.clone(),
            },
            GrantSource::Routine { routineId, title } => PendingSource::Routine {
                routineId: routineId.clone(),
                title: title.clone(),
            },
        }
    }

    fn scopes(&self) -> Vec<String> {
        let mut scopes = match &self.source {
            GrantSource::Connector { connector, .. } => vec![
                GrantScope::Connector {
                    connector: connector.clone(),
                }
                .key(),
            ],
            GrantSource::Routine { routineId, .. } => vec![
                GrantScope::Routine {
                    coda: self.coda.clone(),
                    routineId: routineId.clone(),
                }
                .key(),
            ],
        };
        scopes.extend(self.memoryCards.lock().iter().map(|card| {
            GrantScope::Memory {
                store: card.store.clone(),
                memoryId: card.memoryId.clone(),
            }
            .key()
        }));
        scopes
    }
}

fn argsDigest(params: &Value) -> String {
    digest(&serde_json::to_vec(params).unwrap_or_default())
}

fn preview(tool: &str, params: &Value) -> String {
    let redacted = redactSecrets(params);
    let text = if tool == "bash" {
        redacted["command"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| redacted.to_string())
    } else {
        serde_json::to_string_pretty(&redacted).unwrap_or_default()
    };
    truncateChars(&text, maxPreviewChars)
}

#[async_trait]
impl StandingGrants for DesktopStandingGrants {
    async fn lookup(&self, call: &GrantCall<'_>, cancel: &CancellationToken) -> bool {
        if cancel.is_cancelled() {
            return false;
        }
        let sourceKey = self.pendingSource().key(&self.coda);
        let tool = call.tool.to_owned();
        let digestValue = argsDigest(call.params);
        // 一次性许可：同来源、同工具、参数完全一致，用过即作废（没有命中时不写盘）。
        let data = self.data.clone();
        let permit = blocking(move || {
            if !isEnabled(&data) {
                bail!("权限连接器已停用");
            }
            update(&data, |state| {
                let found = state.permits.iter().position(|permit| {
                    permit.sourceKey == sourceKey
                        && permit.tool == tool
                        && permit.argsDigest == digestValue
                });
                Ok(found.map(|index| state.permits.remove(index).pendingId))
            })
        })
        .await;
        match permit {
            Ok(Some(pendingId)) => {
                tracing::info!(pending = %pendingId, tool = call.tool, "权限连接器使用一次性许可");
                return true;
            }
            Ok(None) => {}
            Err(err) => {
                tracing::debug!("权限连接器没有查一次性许可：{err:#}");
                return false;
            }
        }
        let data = self.data.clone();
        let memory = self.host.memory().clone();
        let loaded: Vec<String> = self
            .memoryCards
            .lock()
            .iter()
            .map(|card| card.memoryId.clone())
            .collect();
        let followed = blocking(move || {
            if loaded.is_empty() {
                return Ok((read(&data)?, Vec::new()));
            }
            // 本回合载入的卡若已被更新（例如这一轮刚用 memory 工具改过），按最新编号匹配，与迁移后的授权对上。
            let current: Vec<(String, String)> = loaded
                .into_iter()
                .filter_map(|id| match memory.currentEntryId(&id) {
                    Ok(Some(next)) if next != id => Some((id, next)),
                    _ => None,
                })
                .collect();
            Ok((followMemoryCards(&data, &memory)?, current))
        })
        .await;
        let followed = followed.map(|(state, current)| {
            if !current.is_empty() {
                let mut cards = self.memoryCards.lock();
                for (old, next) in current {
                    if let Some(card) = cards.iter_mut().find(|card| card.memoryId == old) {
                        card.memoryId = next;
                    }
                }
            }
            state
        });
        let grants = match followed {
            Ok(state) => state
                .grants
                .into_iter()
                .map(|grant| StandingGrantRule {
                    id: grant.id,
                    scope: grant.scope,
                    tool: grant.tool,
                    codes: grant.codes,
                })
                .filter(|grant| grant.tool == call.tool)
                .collect::<Vec<_>>(),
            Err(err) => {
                tracing::warn!("权限连接器读取授权失败：{err:#}");
                return false;
            }
        };
        if grants.is_empty() {
            return false;
        }
        let input = PolicyInput::MatchStandingGrant {
            grants,
            call: StandingGrantCall {
                tool: call.tool.to_owned(),
                codes: call.codes.to_vec(),
            },
            scopes: self.scopes(),
        };
        let policy = self.policy.clone();
        let flag = Cancellation::new();
        let matched = tokio::task::spawn_blocking(move || policy.callBot(input, flag)).await;
        let Ok(Ok(PolicyOutput::MatchStandingGrant(Some(id)))) = matched else {
            return false;
        };
        let data = self.data.clone();
        let usedId = id.clone();
        let recorded = blocking(move || {
            update(&data, |state| {
                let grant = state
                    .grants
                    .iter_mut()
                    .find(|grant| grant.id == usedId)
                    .context("授权已撤销")?;
                grant.lastUsedAt = Some(nowMs());
                grant.useCount = grant.useCount.saturating_add(1);
                Ok(())
            })
        })
        .await;
        if let Err(err) = recorded {
            tracing::warn!("权限连接器授权在使用前已失效：{err:#}");
            return false;
        }
        tracing::info!(grant = %id, tool = call.tool, "权限连接器按长期授权放行");
        true
    }

    /// 记下本轮载入的流程类记忆卡（去重，本轮最多 10 张）。记忆库按 Coda 分，卡片归属当前 Coda。
    fn noteMemoryCards(&self, cards: Vec<LoadedMemoryCard>) {
        let mut known = self.memoryCards.lock();
        for card in cards {
            if known.len() >= 10 {
                break;
            }
            if !known.iter().any(|item| item.memoryId == card.memoryId) {
                known.push(MemoryCardRef {
                    store: self.coda.clone(),
                    memoryId: card.memoryId,
                    title: card.title,
                });
            }
        }
    }

    async fn submit(&self, call: &GrantCall<'_>) -> String {
        let source = self.pendingSource();
        let sourceKey = source.key(&self.coda);
        let codes: Vec<String> = call
            .codes
            .iter()
            .filter(|code| validReviewCode(code))
            .cloned()
            .collect();
        let record = Pending {
            id: Uuid::new_v4().to_string(),
            createdAt: nowMs(),
            status: PendingStatus::Pending,
            resolvedAt: None,
            resolution: None,
            note: None,
            source,
            coda: self.coda.clone(),
            file: self.file.clone(),
            tool: call.tool.to_owned(),
            label: truncateChars(call.label, 80),
            preview: preview(call.tool, call.params),
            argsDigest: argsDigest(call.params),
            reason: truncateChars(call.reason, 300),
            codes,
            memoryCards: self.memoryCards.lock().clone(),
        };
        let data = self.data.clone();
        let saved = blocking(move || {
            update(&data, |state| {
                if let Some(existing) = state.pending.iter().find(|item| {
                    item.status == PendingStatus::Pending
                        && item.source.key(&item.coda) == sourceKey
                        && item.tool == record.tool
                        && item.argsDigest == record.argsDigest
                }) {
                    return Ok((existing.clone(), false));
                }
                if state
                    .pending
                    .iter()
                    .filter(|item| item.status == PendingStatus::Pending)
                    .count()
                    >= maxPending
                {
                    bail!("待批请求已满 {maxPending} 条，请先在 Coda App 里处理");
                }
                state.pending.push(record.clone());
                Ok((record, true))
            })
        })
        .await;
        match saved {
            Ok((pending, created)) => {
                if created {
                    tracing::info!(pending = %pending.id, tool = %pending.tool, "权限连接器登记待批请求");
                    deliverCard(self.host.clone(), pending);
                }
                format!(
                    "「{}」{}，需要主人授权。已把这个请求发到 Coda App 等主人批准，批准后会自动继续；先在回复里告诉主人要做什么、在等批准，不要换别的工具或写法绕过。",
                    call.label, call.reason
                )
            }
            Err(err) => {
                tracing::warn!("权限连接器登记待批失败：{err:#}");
                format!(
                    "「{}」{}，需要主人授权。现在没法发到 Coda App 等批准（{}），先在回复里说明要做什么，等主人在 Coda App 里让你做时再执行。",
                    call.label, call.reason, err
                )
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 待批卡写进 Coda 主会话（§6.2）
// ---------------------------------------------------------------------------

fn sourceTitle(source: &PendingSource) -> String {
    match source {
        PendingSource::Connector {
            connector,
            chatType,
            senderName,
            ..
        } => {
            let platform = connectors
                .iter()
                .find(|(id, _)| id == connector)
                .map_or(connector.as_str(), |(_, name)| name);
            let place = match chatType.as_str() {
                "group" => "群聊",
                "c2c" => "私聊",
                _ => "频道",
            };
            format!("{platform}{place} · {senderName}")
        }
        PendingSource::Routine { title, .. } => {
            if title.is_empty() {
                "例行任务".to_owned()
            } else {
                format!("例行任务「{title}」")
            }
        }
    }
}

fn cardRow(pending: &Pending) -> Value {
    json!({
        "type": "custom",
        "customType": "codaGrantRequest",
        "data": {
            "requestId": pending.id,
            "source": truncateChars(&sourceTitle(&pending.source), 120),
            "label": truncateChars(&pending.label, 120),
            "reason": truncateChars(&pending.reason, 300),
        },
    })
}

/// 写进 Coda 主会话；会话正忙时每 5 秒重试，最多 10 分钟。写不进去时待批请求仍在设置的待批列表里。
fn deliverCard(host: DesktopHost, pending: Pending) {
    tokio::spawn(async move {
        for _ in 0..120 {
            let hostClone = host.clone();
            let row = cardRow(&pending);
            let file = pending.file.clone();
            let outcome = tokio::task::spawn_blocking(move || -> Result<bool> {
                let home = hostClone.ensureBotHome().map_err(|e| anyhow::anyhow!(e.message))?;
                if hostClone.isSessionActive(&home, &file) {
                    return Ok(false);
                }
                let dir = hostClone
                    .openSessionsDirectorySync(&home)
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                let mut history = match dir.take(&file, Selection::Last) {
                    Ok(history) => history,
                    Err(err) if err.0 == "EBUSY" || err.0 == "SESSION_BUSY" => return Ok(false),
                    Err(err) => bail!("打不开 Coda 会话：{}", err.0),
                };
                history.appendHost(row)?;
                Ok(true)
            })
            .await;
            match outcome {
                Ok(Ok(true)) => return,
                Ok(Ok(false)) => tokio::time::sleep(Duration::from_secs(5)).await,
                Ok(Err(err)) => {
                    tracing::warn!("权限连接器待批卡写入 Coda 会话失败：{err:#}");
                    return;
                }
                Err(_) => return,
            }
        }
        tracing::warn!("权限连接器待批卡写入超时：Coda 会话一直在回复");
    });
}

// ---------------------------------------------------------------------------
// 管理动作（设置面板与待批卡；只经本机主人与同账号接力）
// ---------------------------------------------------------------------------

/// 批准后的续跑由后台插件协调器执行（QQ 回到原会话，例行任务立即补跑）。
#[async_trait]
pub trait Continuation: Send + Sync {
    async fn continueConnector(&self, pending: &Pending, note: &str) -> Result<String>;
    async fn continueRoutine(&self, pending: &Pending, note: &str) -> Result<String>;
}

/// `<coda>:<例行任务 ID>` → （标题、所属会话文件）。
type RoutineTitles = BTreeMap<String, (String, String)>;

fn routineTitles(host: &DesktopHost) -> RoutineTitles {
    let mut titles = BTreeMap::new();
    if let Ok(registry) = host.botRegistry().read() {
        for (file, meta) in &registry.bots {
            let coda = crate::desktop::reads::storeId(file);
            for timer in &meta.timers {
                titles.insert(
                    format!("{coda}:{}", timer.id),
                    (timer.title.clone(), file.clone()),
                );
            }
        }
    }
    titles
}

fn grantView(grant: &Grant, titles: &RoutineTitles) -> Value {
    let (scopeKind, title, file) = match &grant.scope {
        GrantScope::Connector { connector } => (
            "connector",
            connectors
                .iter()
                .find(|(id, _)| id == connector)
                .map_or(connector.clone(), |(_, name)| (*name).to_owned()),
            None,
        ),
        GrantScope::Routine { coda, routineId } => {
            let known = titles.get(&format!("{coda}:{routineId}"));
            (
                "routine",
                known.map_or_else(|| grant.title.clone(), |(title, _)| title.clone()),
                known.map(|(_, file)| file.clone()),
            )
        }
        GrantScope::Memory { .. } => ("memory", grant.title.clone(), None),
    };
    json!({
        "id": grant.id,
        "scope": grant.scope,
        "scopeKind": scopeKind,
        "scopeTitle": title,
        "file": file,
        "tool": grant.tool,
        "label": grant.label,
        "codes": grant.codes,
        "createdAt": grant.createdAt,
        "createdVia": grant.createdVia,
        "lastUsedAt": grant.lastUsedAt,
        "useCount": grant.useCount,
    })
}

fn pendingView(pending: &Pending) -> Value {
    let mut view = serde_json::to_value(pending).unwrap_or_else(|_| json!({}));
    if let Some(object) = view.as_object_mut() {
        object.remove("argsDigest");
        object.insert("sourceTitle".into(), json!(sourceTitle(&pending.source)));
        if let Some(source) = object.get_mut("source").and_then(Value::as_object_mut) {
            source.remove("senderId");
            source.remove("senderUnion");
        }
    }
    view
}

fn maskId(id: &str) -> String {
    let head: String = id.chars().take(6).collect();
    if id.chars().count() > 6 {
        format!("{head}…")
    } else {
        head
    }
}

fn stateView(enabled: bool, titles: &RoutineTitles, state: &State) -> Value {
    let owners: Vec<Value> = state
        .owners
        .iter()
        .flat_map(|(connector, owners)| {
            owners.groups.iter().map(move |(groupId, record)| {
                json!({
                    "connector": connector,
                    "groupId": groupId,
                    "member": maskId(&record.memberId),
                    "claimedAt": record.claimedAt,
                })
            })
        })
        .collect();
    let unions: Vec<&str> = state
        .owners
        .iter()
        .filter(|(_, owners)| owners.union.as_deref().is_some_and(|u| !u.is_empty()))
        .map(|(connector, _)| connector.as_str())
        .collect();
    let mut pending: Vec<&Pending> = state.pending.iter().collect();
    pending.sort_by_key(|item| std::cmp::Reverse(item.createdAt));
    let claim = state.claim.as_ref().map(|claim| {
        json!({
            "connector": claim.connector,
            "expiresAt": claim.expiresAt,
            "wrongAttempts": claim.wrongAttempts,
            "voided": claim.voided,
            "ownerMissing": claim.ownerMissing,
            "candidate": claim.candidate.as_ref().map(|c| json!({
                "groupId": c.groupId,
                "member": maskId(&c.memberId),
                "senderName": c.senderName,
                "at": c.at,
            })),
        })
    });
    json!({
        "enabled": enabled,
        "connectors": connectors.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        "owners": owners,
        "unionOwners": unions,
        "grants": state.grants.iter().map(|grant| grantView(grant, titles)).collect::<Vec<_>>(),
        "pending": pending.into_iter().map(pendingView).collect::<Vec<_>>(),
        "claim": claim,
    })
}

/// 让记忆卡授权跟上卡片：卡片被更新（换了新编号）时把授权移到最新一条上，卡片已删除时撤掉授权；移过去后与那张卡上
/// 同工具、同风险编码的授权重复时只留一条（使用次数合并）。查不了记忆库时原样保留，下次再对。
fn followMemoryCards(data: &Path, memory: &crate::memory::MemoryStore) -> Result<State> {
    let state = read(data)?;
    let mut moves: Vec<(String, Option<String>)> = Vec::new();
    for grant in &state.grants {
        if let GrantScope::Memory { memoryId, .. } = &grant.scope {
            match memory.currentEntryId(memoryId) {
                Ok(Some(current)) if &current == memoryId => {}
                Ok(next) => moves.push((grant.id.clone(), next)),
                Err(_) => {}
            }
        }
    }
    if moves.is_empty() {
        return Ok(state);
    }
    let state = update(data, |state| {
        for (grantId, next) in &moves {
            let Some(index) = state.grants.iter().position(|grant| &grant.id == grantId) else {
                continue;
            };
            let Some(current) = next else {
                state.grants.remove(index);
                continue;
            };
            if let GrantScope::Memory { memoryId, .. } = &mut state.grants[index].scope {
                *memoryId = current.clone();
            }
            let moved = state.grants[index].clone();
            let sameCodes = |grant: &Grant| {
                let mut left = grant.codes.clone();
                let mut right = moved.codes.clone();
                left.sort();
                right.sort();
                left == right
            };
            if let Some(twin) = state.grants.iter().position(|grant| {
                grant.id != moved.id
                    && grant.tool == moved.tool
                    && grant.scope.key() == moved.scope.key()
                    && sameCodes(grant)
            }) {
                let keep = &mut state.grants[twin];
                keep.useCount = keep.useCount.saturating_add(moved.useCount);
                keep.lastUsedAt = keep.lastUsedAt.max(moved.lastUsedAt);
                state.grants.retain(|grant| grant.id != moved.id);
            }
        }
        Ok(state.clone())
    })?;
    let removed = moves.iter().filter(|(_, next)| next.is_none()).count();
    tracing::info!(
        moved = moves.len() - removed,
        removed,
        "权限连接器记忆卡授权已跟上卡片变化"
    );
    Ok(state)
}

fn readForView(data: &Path, host: &DesktopHost) -> Result<(bool, RoutineTitles, State)> {
    let enabled = isEnabled(data);
    let titles = routineTitles(host);
    let state = followMemoryCards(data, host.memory())?;
    Ok((enabled, titles, state))
}

fn strField<'a>(input: &'a Map<String, Value>, key: &str, max: usize) -> Result<&'a str> {
    let value = input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= max)
        .with_context(|| format!("缺少有效的 {key}"))?;
    Ok(value)
}

/// 6 位认领码：系统安全随机数，拒绝采样避免取模偏差。
fn claimCode() -> Result<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let rng = SystemRandom::new();
    loop {
        let mut bytes = [0u8; 4];
        rng.fill(&mut bytes)
            .map_err(|_| anyhow::anyhow!("无法生成认领码"))?;
        let value = u32::from_le_bytes(bytes);
        if value < 4_294_000_000 {
            return Ok(format!("{:06}", value % 1_000_000));
        }
    }
}

fn knownConnector(id: &str) -> Result<()> {
    ensure!(
        connectors.iter().any(|(known, _)| *known == id),
        "未知的 IM 连接器"
    );
    Ok(())
}

/// 设置面板与待批卡的管理动作。`continuation` 为空时（后台插件未就绪）批准照常记下，只是不自动续跑。
pub async fn manage(
    data: &Path,
    host: &DesktopHost,
    continuation: Option<Arc<dyn Continuation>>,
    action: &str,
    input: &Map<String, Value>,
) -> Result<Value> {
    let dataOwned = data.to_path_buf();
    match action {
        "state" => {
            let hostOwned = host.clone();
            let (enabled, titles, state) =
                blocking(move || readForView(&dataOwned, &hostOwned)).await?;
            Ok(stateView(enabled, &titles, &state))
        }
        "pending" => {
            let id = strField(input, "id", 64)?.to_owned();
            let (enabled, state) =
                blocking(move || Ok((isEnabled(&dataOwned), read(&dataOwned)?))).await?;
            let pending = state
                .pending
                .iter()
                .find(|item| item.id == id)
                .map(pendingView);
            Ok(json!({ "pending": pending, "enabled": enabled }))
        }
        "revoke" => {
            let id = strField(input, "id", 64)?.to_owned();
            let removed = blocking(move || {
                update(&dataOwned, |state| {
                    let before = state.grants.len();
                    state.grants.retain(|grant| grant.id != id);
                    Ok(before != state.grants.len())
                })
            })
            .await?;
            if removed {
                tracing::info!("权限连接器撤销一条长期授权");
            }
            Ok(json!({ "removed": removed }))
        }
        "removeOwner" => {
            let connector = strField(input, "connector", 64)?.to_owned();
            let groupId = strField(input, "groupId", 256)?.to_owned();
            let removed = blocking(move || {
                update(&dataOwned, |state| {
                    Ok(state
                        .owners
                        .get_mut(&connector)
                        .and_then(|owners| owners.groups.remove(&groupId))
                        .is_some())
                })
            })
            .await?;
            Ok(json!({ "removed": removed }))
        }
        "forgetUnion" => {
            let connector = strField(input, "connector", 64)?.to_owned();
            blocking(move || {
                update(&dataOwned, |state| {
                    if let Some(owners) = state.owners.get_mut(&connector) {
                        owners.union = None;
                    }
                    Ok(())
                })
            })
            .await?;
            Ok(json!({ "removed": true }))
        }
        "startClaim" => {
            let connector = strField(input, "connector", 64)?.to_owned();
            knownConnector(&connector)?;
            let code = claimCode()?;
            let codeDigest = digest(code.as_bytes());
            let expiresAt = nowMs() + claimTtlMs;
            blocking(move || {
                ensure!(isEnabled(&dataOwned), "权限连接器已停用");
                update(&dataOwned, |state| {
                    state.claim = Some(Claim {
                        connector,
                        codeDigest,
                        expiresAt,
                        candidate: None,
                        wrongAttempts: 0,
                        voided: false,
                        ownerMissing: false,
                    });
                    Ok(())
                })
            })
            .await?;
            Ok(json!({ "code": code, "expiresAt": expiresAt }))
        }
        "confirmClaim" => {
            let accept = input.get("accept").and_then(Value::as_bool).unwrap_or(false);
            let claimed = blocking(move || {
                update(&dataOwned, |state| {
                    let candidate = state
                        .claim
                        .take()
                        .and_then(|claim| claim.candidate.map(|c| (claim.connector, c)))
                        .context("没有等待确认的认领，可能已过期，请重新开始")?;
                    if !accept {
                        return Ok(None);
                    }
                    let (connector, candidate) = candidate;
                    let owners = state.owners.entry(connector).or_default();
                    if owners.groups.len() >= maxOwnerGroups
                        && !owners.groups.contains_key(&candidate.groupId)
                    {
                        bail!("已认领的群过多，请先移除不用的群");
                    }
                    owners.groups.insert(
                        candidate.groupId.clone(),
                        OwnerRecord {
                            memberId: candidate.memberId,
                            claimedAt: nowMs(),
                            ownerKey: candidate.ownerKey,
                        },
                    );
                    Ok(Some(candidate.groupId))
                })
            })
            .await?;
            if claimed.is_some() {
                tracing::info!("权限连接器确认群主人身份");
            }
            Ok(json!({ "claimed": claimed.is_some(), "groupId": claimed }))
        }
        "cancelClaim" => {
            blocking(move || {
                update(&dataOwned, |state| {
                    state.claim = None;
                    Ok(())
                })
            })
            .await?;
            Ok(json!({ "cancelled": true }))
        }
        "resolve" => resolve(data, host, continuation, input).await,
        _ => bail!("未知的权限连接器操作：{action}"),
    }
}

/// 处理待批请求（§6.2–§6.3）：
/// - `tool`：该 IM 平台上这个工具都允许（只限 IM 来源）；
/// - `task`：任务卡授权，`scope` 为本条例行任务或本轮载入的某张记忆卡；
/// - `once`：只给自动续跑的那个回合发一张一次性许可；
/// - `deny`：只把卡标为已拒绝，不发消息。
async fn resolve(
    data: &Path,
    host: &DesktopHost,
    continuation: Option<Arc<dyn Continuation>>,
    input: &Map<String, Value>,
) -> Result<Value> {
    let id = strField(input, "id", 64)?.to_owned();
    let decision = strField(input, "decision", 16)?.to_owned();
    ensure!(
        matches!(decision.as_str(), "tool" | "task" | "once" | "deny"),
        "无效的处理方式"
    );
    let scopeKey = input
        .get("scope")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let dataOwned = data.to_path_buf();
    let decisionOwned = decision.clone();
    let hostOwned = host.clone();
    let canContinue = continuation.is_some();
    let pending = blocking(move || {
        ensure!(isEnabled(&dataOwned), "权限连接器已停用");
        let titles = routineTitles(&hostOwned);
        update(&dataOwned, |state| {
            let index = state
                .pending
                .iter()
                .position(|item| item.id == id)
                .context("待批请求不存在或已过期")?;
            ensure!(
                state.pending[index].status == PendingStatus::Pending,
                "这个请求已经处理过了"
            );
            let item = state.pending[index].clone();
            let ungrantable =
                item.codes.is_empty() || item.codes.iter().any(|code| onceOnlyCode(code));
            let now = nowMs();
            match decisionOwned.as_str() {
                "tool" => {
                    let PendingSource::Connector { connector, .. } = &item.source else {
                        bail!("例行任务的请求只能按这条例行任务授权");
                    };
                    ensure!(!ungrantable, "这类操作不能长期授权，只能允许这一次");
                    let scope = GrantScope::Connector {
                        connector: connector.clone(),
                    };
                    addGrant(state, scope, &item, vec!["*".into()], String::new(), "pending")?;
                }
                "task" => {
                    ensure!(!ungrantable, "这类操作不能长期授权，只能允许这一次");
                    let (scope, title) = taskScope(&item, scopeKey.as_deref(), &titles)?;
                    addGrant(state, scope, &item, item.codes.clone(), title, "pending")?;
                }
                "once" => {
                    state.permits.push(Permit {
                        id: Uuid::new_v4().to_string(),
                        pendingId: item.id.clone(),
                        sourceKey: item.source.key(&item.coda),
                        tool: item.tool.clone(),
                        argsDigest: item.argsDigest.clone(),
                        expiresAt: now + permitTtlMs,
                    });
                }
                _ => {}
            }
            let entry = &mut state.pending[index];
            entry.status = if decisionOwned == "deny" {
                PendingStatus::Denied
            } else {
                PendingStatus::Approved
            };
            entry.resolvedAt = Some(now);
            entry.resolution = Some(decisionOwned.clone());
            if decisionOwned != "deny" && !canContinue {
                entry.note = Some("已批准；Coda 后台还没就绪，没能自动继续".into());
            }
            Ok(entry.clone())
        })
    })
    .await?;
    tracing::info!(pending = %pending.id, decision = %decision, "权限连接器处理待批请求");
    if decision != "deny"
        && let Some(continuation) = continuation
    {
        let data = data.to_path_buf();
        let resumed = pending.clone();
        tokio::spawn(async move {
            let note = approvalNote(&resumed, &decision);
            let outcome = match resumed.source {
                PendingSource::Connector { .. } => {
                    continuation.continueConnector(&resumed, &note).await
                }
                PendingSource::Routine { .. } => continuation.continueRoutine(&resumed, &note).await,
            };
            let text = match outcome {
                Ok(text) => text,
                Err(err) => format!("没能自动继续：{err}"),
            };
            let id = resumed.id.clone();
            let _ = blocking(move || {
                update(&data, |state| {
                    if let Some(item) = state.pending.iter_mut().find(|item| item.id == id) {
                        item.note = Some(truncateChars(&text, 300));
                    }
                    Ok(())
                })
            })
            .await;
        });
    }
    Ok(json!({ "pending": pendingView(&pending) }))
}

fn approvalNote(pending: &Pending, decision: &str) -> String {
    let what = format!("「{}」（{}）", pending.label, pending.reason);
    match decision {
        "tool" => format!("主人已在 Coda App 批准：以后在这个平台上都可以用{what}"),
        "task" => format!("主人已在 Coda App 批准：以后执行这项任务时都可以用{what}"),
        _ => format!("主人已在 Coda App 批准这一次{what}，只对刚才那次完全相同的调用有效"),
    }
}

fn taskScope(
    item: &Pending,
    scopeKey: Option<&str>,
    titles: &RoutineTitles,
) -> Result<(GrantScope, String)> {
    let mut options: Vec<(GrantScope, String)> = Vec::new();
    if let PendingSource::Routine { routineId, title } = &item.source {
        let known = titles
            .get(&format!("{}:{routineId}", item.coda))
            .map_or_else(|| title.clone(), |(title, _)| title.clone());
        options.push((
            GrantScope::Routine {
                coda: item.coda.clone(),
                routineId: routineId.clone(),
            },
            known,
        ));
    }
    for card in &item.memoryCards {
        options.push((
            GrantScope::Memory {
                store: card.store.clone(),
                memoryId: card.memoryId.clone(),
            },
            card.title.clone(),
        ));
    }
    ensure!(!options.is_empty(), "这个请求没有可授权的任务卡");
    match scopeKey {
        Some(key) => options
            .into_iter()
            .find(|(scope, _)| scope.key() == key)
            .context("选择的任务卡不属于这个请求"),
        None if options.len() == 1 => Ok(options.remove(0)),
        None => bail!("请选择要授权的任务卡"),
    }
}

fn addGrant(
    state: &mut State,
    scope: GrantScope,
    item: &Pending,
    codes: Vec<String>,
    title: String,
    via: &str,
) -> Result<()> {
    ensure!(
        codes.iter().all(|code| code == "*" || validReviewCode(code)),
        "风险编码无效"
    );
    if let Some(existing) = state
        .grants
        .iter_mut()
        .find(|grant| grant.scope == scope && grant.tool == item.tool)
    {
        if existing.codes.iter().any(|code| code == "*") || codes.iter().any(|code| code == "*") {
            existing.codes = vec!["*".into()];
        } else {
            for code in codes {
                if !existing.codes.contains(&code) {
                    existing.codes.push(code);
                }
            }
        }
        return Ok(());
    }
    ensure!(state.grants.len() < maxGrants, "长期授权已达上限，请先撤销不用的");
    state.grants.push(Grant {
        id: Uuid::new_v4().to_string(),
        scope,
        tool: item.tool.clone(),
        label: item.label.clone(),
        codes,
        title,
        createdAt: nowMs(),
        createdVia: via.to_owned(),
        lastUsedAt: None,
        useCount: 0,
    });
    Ok(())
}

/// 会话内授予（§6.4）：主人已在授权卡上确认。例行任务必须属于这个 Coda 且存在。
pub async fn grantFromConversation(
    data: &Path,
    host: &DesktopHost,
    scope: GrantScope,
    tool: &str,
    codes: Vec<String>,
) -> Result<Value> {
    ensure!(
        !tool.is_empty()
            && tool.len() <= 128
            && tool
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        "工具名无效"
    );
    ensure!(tool != pluginId, "不能给权限连接器自己授权");
    let (enabled, titles) = {
        let data = data.to_path_buf();
        let host = host.clone();
        blocking(move || Ok((isEnabled(&data), routineTitles(&host)))).await?
    };
    ensure!(enabled, "权限连接器已停用");
    let title = match &scope {
        GrantScope::Routine { coda, routineId } => titles
            .get(&format!("{coda}:{routineId}"))
            .map(|(title, _)| title.clone())
            .context("这个 Coda 没有这条例行任务")?,
        GrantScope::Connector { connector } => {
            knownConnector(connector)?;
            String::new()
        }
        GrantScope::Memory { .. } => bail!("记忆卡授权只能在待批卡上批准"),
    };
    let item = Pending {
        id: String::new(),
        createdAt: 0,
        status: PendingStatus::Approved,
        resolvedAt: None,
        resolution: None,
        note: None,
        source: PendingSource::Routine {
            routineId: String::new(),
            title: String::new(),
        },
        coda: String::new(),
        file: String::new(),
        tool: tool.to_owned(),
        label: tool.to_owned(),
        preview: String::new(),
        argsDigest: String::new(),
        reason: String::new(),
        codes: Vec::new(),
        memoryCards: Vec::new(),
    };
    let dataOwned = data.to_path_buf();
    let scopeOwned = scope.clone();
    blocking(move || {
        update(&dataOwned, |state| {
            addGrant(state, scopeOwned, &item, codes, title, "conversation")
        })
    })
    .await?;
    tracing::info!(tool, "权限连接器会话内授予");
    let state = blocking({
        let data = data.to_path_buf();
        move || read(&data)
    })
    .await?;
    let grant = state
        .grants
        .iter()
        .find(|grant| grant.scope == scope && grant.tool == tool)
        .map(|grant| grantView(grant, &titles));
    Ok(json!(grant))
}

/// 例行任务删除时一并删掉挂在上面的任务卡授权（§5.2）。
pub fn forgetRoutine(data: &Path, coda: &str, routineId: &str) {
    if !statePath(data).exists() {
        return;
    }
    let target = GrantScope::Routine {
        coda: coda.to_owned(),
        routineId: routineId.to_owned(),
    };
    let result = update(data, |state| {
        state.grants.retain(|grant| grant.scope != target);
        Ok(())
    });
    if let Err(err) = result {
        tracing::warn!("权限连接器清理例行任务授权失败：{err:#}");
    }
}

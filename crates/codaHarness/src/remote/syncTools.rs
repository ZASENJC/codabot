//! 同步工具（`vpsSyncStatus` / `vpsSyncHandoff`）与同步工作区信任门的中枢侧逻辑（设计 §6.2、§6.8、§8.1）。
//! 这里只做与 `RemoteHub` 交互的取数、拼卡与批准；弹卡、拒绝措辞和工具注册在 `coda-runtime` 一侧。
//! 文件名来自远端，是攻击者可控文字：展示前统一去掉控制字符并截断。

use super::sync::cycle::kindFrom;
use super::sync::handoff::{PushEntryStamp, stampForLocal, stampForRow};
use super::sync::lifecycle::relativeDirectory;
use super::sync::localScan::statLocal;
use super::sync::runtime::Incoming;
use super::syncApi::*;
use super::{RemoteError, RemoteHub};
use serde::Serialize;
use std::collections::HashSet;

pub use super::sync::handoff::ApprovedPush;

/// 状态与冲突列表各自最多回传的条数。
const listCap: usize = 50;
/// 授权卡里最多逐项展示的文件数（其余只列数量）。
const cardItems: usize = 8;
/// 授权卡里每个文件的短 diff 最多展示的行数（删除与新增各自计）与单行字数。
const diffLines: usize = 10;
const lineChars: usize = 160;
const nameChars: usize = 200;
/// 推回清单在卡片上最多逐项列出的路径数。
const pushListed: usize = 15;
/// 预览结构体 `files` 展示列表的条目上限（内部批准指纹集 `approved` 不受此上限截断）。
const previewDisplayMax: usize = 500;

/// 去掉控制字符并截断，防止远端文件名伪造卡片或提示结构。
pub fn plainName(raw: &str) -> String {
    let cleaned: String = raw.chars().map(|c| if c.is_control() { '?' } else { c }).collect();
    if cleaned.chars().count() <= nameChars {
        return cleaned;
    }
    let head: String = cleaned.chars().take(nameChars).collect();
    format!("{head}…")
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PauseBrief {
    pub kind: SyncPauseKind,
    pub message: String,
}

/// 单个绑定的紧凑状态（`vpsSyncStatus` 的一项）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingReport {
    pub bindingId: String,
    pub hostId: String,
    pub hostAlias: String,
    pub remotePath: String,
    pub localDirectory: String,
    pub state: SyncState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause: Option<PauseBrief>,
    pub counts: SyncCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer: Option<SyncTransfer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastSyncAt: Option<i64>,
    /// 远端有、本机 git 还没跟上的提交数。
    pub newRemoteCommits: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub reviews: Vec<SyncReviewItem>,
    pub reviewsMore: u32,
    pub conflicts: Vec<SyncConflict>,
    pub conflictsMore: u32,
}

impl BindingReport {
    /// 是否含远端可控的文字（决定回合是否带污点）：待审与冲突列表里的文件名，以及分支切换暂停说明里的远端分支名。
    pub fn hasRemoteNames(&self) -> bool {
        !self.reviews.is_empty() || !self.conflicts.is_empty() || self.pause.as_ref().is_some_and(|p| p.kind == SyncPauseKind::Head)
    }
}

/// `vpsListSessions` 里的绑定概览：不含凭据与过滤规则。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingBrief {
    pub bindingId: String,
    pub hostId: String,
    pub hostAlias: String,
    pub remotePath: String,
    pub localDirectory: String,
    pub state: SyncState,
    pub counts: SyncCounts,
}

fn briefOf(status: &SyncStatus) -> BindingBrief {
    BindingBrief {
        bindingId: status.binding.bindingId.clone(),
        hostId: status.binding.hostId.clone(),
        hostAlias: status.hostAlias.clone(),
        remotePath: status.binding.remotePath.clone(),
        localDirectory: status.binding.localDirectory.clone(),
        state: status.state,
        counts: status.counts.clone(),
    }
}

impl RemoteHub {
    /// 全部镜像绑定的概览（`vpsListSessions` 用）。
    pub async fn bindingBriefs(&self) -> Vec<BindingBrief> {
        self.listBindings().await.map(|all| all.iter().map(briefOf).collect()).unwrap_or_default()
    }

    /// 由 `bindingId` 或本机目录（含其子目录）解析绑定；两者给了一个以上或都没给视为参数错误。
    pub async fn resolveSyncBinding(&self, bindingId: Option<&str>, directory: Option<&str>) -> Result<String, RemoteError> {
        match (bindingId, directory) {
            (Some(_), Some(_)) => Err(RemoteError::bad("bindingId 与 directory 只能给一个")),
            (None, None) => Err(RemoteError::bad("必须给出 bindingId 或 directory")),
            (Some(id), None) => Ok(self.bindingStatus(id).await?.binding.bindingId),
            (None, Some(dir)) => self
                .bindingIdFor(dir)
                .ok_or_else(|| RemoteError::notFound("BINDING_NOT_FOUND", "该目录不在任何同步绑定内")),
        }
    }

    /// `vpsSyncStatus`：给出绑定或目录时只含该绑定，否则列出全部绑定。
    pub async fn syncReports(&self, bindingId: Option<&str>, directory: Option<&str>) -> Result<Vec<BindingReport>, RemoteError> {
        let statuses = if bindingId.is_some() || directory.is_some() {
            let id = self.resolveSyncBinding(bindingId, directory).await?;
            vec![self.bindingStatus(&id).await?]
        } else {
            self.listBindings().await?
        };
        let mut reports = Vec::with_capacity(statuses.len());
        for status in statuses {
            reports.push(self.reportOf(status).await?);
        }
        Ok(reports)
    }

    async fn reportOf(&self, status: SyncStatus) -> Result<BindingReport, RemoteError> {
        let id = status.binding.bindingId.clone();
        let reviews = self.pendingChanges(&id).await?.reviews;
        let conflicts = self.listConflicts(&id).await?;
        let (reviews, reviewsMore) = capped(reviews, |r| SyncReviewItem { relPath: plainName(&r.relPath), ..r });
        let (conflicts, conflictsMore) = capped(conflicts, |c| SyncConflict { relPath: plainName(&c.relPath), ..c });
        Ok(BindingReport {
            bindingId: id,
            hostId: status.binding.hostId,
            hostAlias: status.hostAlias,
            remotePath: status.binding.remotePath,
            localDirectory: status.binding.localDirectory,
            state: status.state,
            pause: status.pause.map(|p| PauseBrief { kind: p.kind, message: p.message }),
            counts: status.counts,
            transfer: status.transfer,
            lastSyncAt: status.lastSyncAt,
            newRemoteCommits: status.newRemoteCommits,
            error: status.error,
            reviews,
            reviewsMore,
            conflicts,
            conflictsMore,
        })
    }

    /// 本机目录（含其子目录）相对所属绑定根目录的路径；根目录本身为空串，不在任何绑定内为 `None`。
    pub fn syncRelativeDir(&self, directory: &str) -> Option<String> {
        self.syncRelativeDirImpl(directory)
    }
}

fn capped<T>(items: Vec<T>, show: impl Fn(T) -> T) -> (Vec<T>, u32) {
    let more = items.len().saturating_sub(listCap) as u32;
    (items.into_iter().take(listCap).map(show).collect(), more)
}

// ---------------------------------------------------------------- 推回预览

/// 即将推回远端的本机改动（展示列截至 500 项；`approved` 覆盖全部待推回路径及指纹）。
#[derive(Clone, Debug)]
pub struct PushPreview {
    pub bindingId: String,
    pub hostAlias: String,
    pub remotePath: String,
    pub files: Vec<SyncChange>,
    /// 待推回总数（可能大于 `files.len()`）。
    pub count: u32,
    /// `files` 中已知大小之和；列表被截断时只是下限。
    pub bytes: u64,
    pub truncated: bool,
    pub approved: ApprovedPush,
}

impl PushPreview {
    /// 授权卡正文（路径经 [`plainName`] 清洗）。
    pub fn cardText(&self) -> String {
        let listed = self
            .files
            .iter()
            .take(pushListed)
            .map(|c| format!("· {}{}（{}）", changeLabel(c.kind), plainName(&c.relPath), sizeText(c.size)))
            .collect::<Vec<_>>()
            .join("\n");
        let more = (self.count as usize).saturating_sub(pushListed.min(self.files.len()));
        let more = if more > 0 { format!("\n…另有 {more} 项") } else { String::new() };
        let floor = if self.truncated { "至少" } else { "共" };
        format!(
            "本地 Harness 想把本机工作目录里的待推回改动发往远端 {} 的 {}：{} 项，{floor} {}。\n将推回：\n{listed}{more}\n推回会用本机版本覆盖远端同名文件，标记为删除的文件会在远端删除。允许吗？",
            plainName(&self.hostAlias),
            plainName(&self.remotePath),
            self.count,
            byteText(self.bytes),
        )
    }

    /// 授权卡参数展示的路径集合（展示列表有条数上限，实际推回前在屏障内按完整 `approved` 指纹清单核对）。
    pub fn pathSet(&self) -> Vec<String> {
        self.files.iter().map(|c| c.relPath.clone()).collect()
    }
}

fn changeLabel(kind: SyncChangeKind) -> &'static str {
    match kind {
        SyncChangeKind::Added => "新增 ",
        SyncChangeKind::Modified => "修改 ",
        SyncChangeKind::Deleted => "删除 ",
    }
}

fn sizeText(size: Option<u64>) -> String {
    size.map_or_else(|| "无内容".to_owned(), byteText)
}

fn byteText(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}

impl RemoteHub {
    /// 待推回清单；没有待推回改动时返回 `None`（此时仍由调用方传入空 [`ApprovedPush`] 以拦截屏障对账后新增的待推回改动）。
    pub async fn pushPreview(&self, bindingId: &str) -> Result<Option<PushPreview>, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        let status = rt.snapshot();
        let root = rt.root();
        let id = bindingId.to_owned();
        let bothRels: Vec<String> = rt.st.lock().incoming.iter().filter(|(_, kind)| matches!(kind, Incoming::Both { .. })).map(|(rel, _)| rel.clone()).collect();
        tokio::task::spawn_blocking(move || -> Result<Option<PushPreview>, RemoteError> {
            let mut pushes = rt.db.pushes()?;
            pushes.retain(|r| !r.hasConflict());
            pushes.sort_by(|a, b| a.relPath.cmp(&b.relPath));
            let listed: HashSet<String> = pushes.iter().map(|r| r.relPath.clone()).collect();
            let mut changes = Vec::with_capacity(pushes.len() + bothRels.len());
            let mut approved = ApprovedPush::default();
            for row in pushes {
                let Some(stamp) = stampForRow(&root, &row) else {
                    return Err(RemoteError::new(500, None, "无法计算待推回文件摘要"));
                };
                approved.entries.insert(row.relPath.clone(), stamp);
                changes.push(SyncChange {
                    size: (row.pushState != "deleted").then_some(row.localSize.unwrap_or(0).max(0) as u64),
                    kind: kindFrom(Some(&row.pushState)),
                    at: row.pushAt.unwrap_or(0),
                    relPath: row.relPath,
                });
            }
            for rel in bothRels {
                if listed.contains(&rel) {
                    continue;
                }
                let local = statLocal(&root, &rel).map_err(|_| RemoteError::new(500, None, "无法读取待推回文件状态"))?;
                let existing = rt.db.get(&rel)?;
                let (kind, stamp) = match &local {
                    Some(entry) => (SyncChangeKind::Modified, stampForLocal(&root, &rel, entry, existing.as_ref())),
                    None => (SyncChangeKind::Deleted, Some(PushEntryStamp::Deleted)),
                };
                let Some(stamp) = stamp else {
                    return Err(RemoteError::new(500, None, "无法计算待推回文件摘要"));
                };
                approved.entries.insert(rel.clone(), stamp);
                changes.push(SyncChange { size: local.as_ref().map(|e| e.size), kind, at: local.map_or(0, |e| e.mtimeMs), relPath: rel });
            }
            if changes.is_empty() {
                return Ok(None);
            }
            let count = changes.len() as u32;
            let truncated = changes.len() > previewDisplayMax;
            changes.truncate(previewDisplayMax);
            let bytes = changes.iter().filter_map(|c| c.size).sum();
            Ok(Some(PushPreview {
                bindingId: id,
                hostAlias: status.hostAlias,
                remotePath: status.binding.remotePath,
                files: changes,
                count,
                bytes,
                truncated,
                approved,
            }))
        })
        .await
        .map_err(|_| RemoteError::new(500, None, "待推回清单读取任务异常"))?
    }
}

// ---------------------------------------------------------------- 信任门

/// 信任门授权卡中的单个受影响绑定快照。
#[derive(Clone, Debug)]
pub struct GateBinding {
    pub bindingId: String,
    pub scope: Option<String>,
    pub items: Vec<SyncReviewItem>,
}

/// 信任门授权卡：工作目录、受影响绑定的待审项快照与卡片正文。
#[derive(Clone, Debug)]
pub struct GateCard {
    pub directory: String,
    pub bindings: Vec<GateBinding>,
    pub text: String,
}

fn categoryLabel(category: SyncReviewCategory) -> &'static str {
    match category {
        SyncReviewCategory::Exec => "可执行配置",
        SyncReviewCategory::Agent => "Agent 指令",
    }
}

fn kindLabel(kind: SyncChangeKind) -> &'static str {
    match kind {
        SyncChangeKind::Added => "新增",
        SyncChangeKind::Modified => "修改",
        SyncChangeKind::Deleted => "删除",
    }
}

fn clip(line: &str) -> String {
    let plain: String = line.chars().map(|c| if c.is_control() && c != '\t' { '?' } else { c }).collect();
    if plain.chars().count() <= lineChars {
        return plain;
    }
    let head: String = plain.chars().take(lineChars).collect();
    format!("{head}…")
}

/// 行数乘积不超过此值时做最长公共子序列比对，否则退化为只去掉相同的头尾行。
const lcsBudget: usize = 400_000;

/// 极简行级 diff：只展示被删除（`-`）与新增（`+`）的行，各自按行数与字数截断。
pub fn shortDiff(before: Option<&str>, after: Option<&str>) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) =
        (before.unwrap_or("").lines().collect(), after.unwrap_or("").lines().collect());
    let (gone, added) = changedLines(&old, &new);
    let mut out = Vec::new();
    for (mark, lines) in [('-', &gone), ('+', &added)] {
        out.extend(lines.iter().take(diffLines).map(|l| format!("  {mark} {}", clip(l))));
        if lines.len() > diffLines {
            out.push(format!("  {mark} …（另有 {} 行）", lines.len() - diffLines));
        }
    }
    if out.is_empty() {
        out.push("  （内容无文本差异）".to_owned());
    }
    out.join("\n")
}

fn changedLines<'a>(old: &[&'a str], new: &[&'a str]) -> (Vec<&'a str>, Vec<&'a str>) {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    if old.len().saturating_mul(new.len()) > lcsBudget {
        return (old.to_vec(), new.to_vec());
    }
    // table[i][j]：old[i..] 与 new[j..] 的最长公共子序列长度。
    let width = new.len() + 1;
    let mut table = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i * width + j] = if old[i] == new[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let (mut gone, mut added, mut i, mut j) = (Vec::new(), Vec::new(), 0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            (i, j) = (i + 1, j + 1);
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            gone.push(old[i]);
            i += 1;
        } else {
            added.push(new[j]);
            j += 1;
        }
    }
    gone.extend_from_slice(&old[i..]);
    added.extend_from_slice(&new[j..]);
    (gone, added)
}

impl RemoteHub {
    /// 本机目录是否有待审项；纯内存，无待审时调用方无需任何额外开销。
    pub fn hasSyncReviews(&self, directory: &str) -> bool {
        !self.syncReviewsFor(directory).is_empty()
    }

    /// 为目录对应全部受影响绑定（见 `reviewBindingsFor`）的待审项拼信任门授权卡；没有待审项返回 `None`。
    pub async fn gateCard(&self, directory: &str) -> Option<GateCard> {
        let mut bindings = Vec::new();
        for rt in self.reviewBindingsFor(directory) {
            // 卡片带出的版本标记要和确认时按库现算的一致：恢复回收目录、处理冲突、撤销本批等写库路径不一定刷新内存列表，这里先按库刷新
            rt.reloadReviews();
            let items = rt.reviews.lock().clone();
            if items.is_empty() {
                continue;
            }
            let root = rt.binding.lock().localDirectory.clone();
            let scope = relativeDirectory(directory, &root).filter(|rel| !rel.is_empty());
            bindings.push(GateBinding { bindingId: rt.id.clone(), scope, items });
        }
        if bindings.is_empty() {
            return None;
        }
        let scope = if bindings.len() == 1 {
            match &bindings[0].scope {
                Some(rel) => format!("（子目录 {}/）", plainName(rel)),
                None => String::new(),
            }
        } else {
            let dirs: Vec<String> = bindings
                .iter()
                .map(|b| match &b.scope {
                    Some(rel) => format!("{}/", plainName(rel)),
                    None => "./".to_owned(),
                })
                .collect();
            format!("（子目录 {}）", dirs.join("、"))
        };
        let total: usize = bindings.iter().map(|b| b.items.len()).sum();
        let mut counts = vec![0usize; bindings.len()];
        let mut shown = 0usize;
        while shown < cardItems {
            let mut progressed = false;
            for (i, b) in bindings.iter().enumerate() {
                if counts[i] < b.items.len() {
                    counts[i] += 1;
                    shown += 1;
                    progressed = true;
                    if shown == cardItems {
                        break;
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        let mut blocks = Vec::new();
        for (i, b) in bindings.iter().enumerate() {
            for item in b.items.iter().take(counts[i]) {
                blocks.push(self.gateBlock(&b.bindingId, b.scope.as_deref(), item).await);
            }
        }
        let more = total.saturating_sub(shown);
        let more = if more > 0 { format!("\n…另有 {more} 项待确认，未展开") } else { String::new() };
        let text = format!(
            "远端同步到本机{scope}的改动里有可执行配置或 Agent 指令文件，尚未经你确认。本地 Harness 即将在本机执行命令（构建、安装或运行脚本），这些命令可能执行远端写入的内容。\n待确认的改动（{total} 项）：\n{}{more}\n确认后这些改动将标为已审，继续执行命令。允许吗？",
            blocks.join("\n")
        );
        Some(GateCard { directory: directory.to_owned(), bindings, text })
    }

    async fn gateBlock(&self, bindingId: &str, scope: Option<&str>, item: &SyncReviewItem) -> String {
        let path = match scope {
            Some(rel) => format!("{}/{}", plainName(rel), plainName(&item.relPath)),
            None => plainName(&item.relPath),
        };
        let head = format!("· [{}] {} {}", categoryLabel(item.category), kindLabel(item.kind), path);
        let request = SyncDiffRequest { relPath: item.relPath.clone(), source: SyncDiffSource::Review };
        match self.syncDiff(bindingId, request).await {
            Ok(diff) if diff.binary => format!("{head}\n  （二进制内容，无法展示差异）"),
            Ok(diff) => {
                let tail = if diff.truncated { "\n  （文件较大，已截断对比）" } else { "" };
                format!("{head}\n{}{tail}", shortDiff(diff.before.as_deref(), diff.after.as_deref()))
            }
            Err(_) => format!("{head}\n  （差异读取失败）"),
        }
    }

    /// 主人确认后，逐绑定按卡片展示时的版本标记逐项核对并放行；已移除的绑定不阻断，最后复核目录再无待审项。
    pub async fn approveGate(&self, card: &GateCard) -> Result<(), RemoteError> {
        for binding in &card.bindings {
            let items: Vec<SyncApproveItem> = binding
                .items
                .iter()
                .map(|shown| SyncApproveItem { relPath: shown.relPath.clone(), version: shown.version.clone() })
                .collect();
            if items.is_empty() {
                continue;
            }
            match self.approveReview(&binding.bindingId, SyncApproveRequest { items }).await {
                Ok(result) => {
                    if !result.stale.is_empty() || result.status.counts.pendingReview > 0 {
                        return Err(RemoteError::conflict("CONFLICT", "确认期间远端又改动了待审文件，请重新确认最新内容"));
                    }
                }
                Err(e) if e.code == Some("BINDING_NOT_FOUND") => continue,
                Err(e) => return Err(e),
            }
        }
        if !self.hasSyncReviews(&card.directory) {
            return Ok(());
        }
        Err(RemoteError::conflict("CONFLICT", "确认期间远端又改动了待审文件，请重新确认最新内容"))
    }

    /// 本机目录下的工作区级 Agent 指令文件（如 `AGENTS.md`）若有待审改动，返回这些文件名；其余情况为空。
    pub fn withheldInstructionFiles(&self, directory: &str, names: &[&str]) -> Vec<String> {
        let reviews = self.syncReviewsFor(directory);
        if reviews.is_empty() {
            return Vec::new();
        }
        let Some(rel) = self.syncRelativeDir(directory) else {
            return Vec::new();
        };
        let prefix = if rel.is_empty() { String::new() } else { format!("{}/", rel.trim_end_matches('/')) };
        names
            .iter()
            .filter(|name| {
                let full = format!("{prefix}{name}");
                reviews
                    .iter()
                    .any(|r| r.category == SyncReviewCategory::Agent && r.kind != SyncChangeKind::Deleted && r.relPath == full)
            })
            .map(|name| (*name).to_owned())
            .collect()
    }
}

//! `harnessRemote` 的镜像同步工具：状态、交接、同步面板明细、暂停 / 恢复 / 提交历史 / 切换工作树、冲突与熔断处理、
//! 工作树工程的新建与归档（设计 harnessRemoteDesign §6、§8.2 与 harnessRemoteToolkitDesign §2）。
//! 远端来的文件名、差异与分支名都是不可信文字：结果带 `untrusted`，授权卡里先去控制字符再截断。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinToolOutput, BuiltinToolSpec, badRequest, hostFailure,
    harnessRemoteCaller::{
        RemoteCaller, ToolCall, bindingSelectorSchema, domain, filled, jsonSpec, jsonText, markUntrusted,
        output, ownerDenied, parseArgs,
    },
    harnessRemoteCards::{self as cards, truncateText},
};
use coda_contracts::HostFailure;
use coda_harness::remote::{
    syncApi::{
        SyncArchiveRequest, SyncArchiveScope, SyncConflictAction, SyncDiffRequest, SyncDiffSource,
        SyncDirection, SyncHandoffRequest, SyncHistoryRequest, SyncPauseAction, SyncPauseKind,
        SyncResolveConflictRequest, SyncResolvePauseRequest, SyncRestoreRequest, SyncSide,
        SyncStatus, SyncWorktreeProjectRequest, SyncWorktreeProjectSource, SyncWorktreeSwitchRequest,
    },
    syncTools::{ApprovedPush, plainName, shortDiff},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// 列表类结果最多列出的条目数（其余只给数量）。
const listMax: usize = 50;

pub(super) fn specs() -> Vec<BuiltinToolSpec> {
    let (bindingId, directory) = bindingSelectorSchema();
    vec![
            jsonSpec(
                "vpsSyncStatus",
                "查看镜像同步状态",
                "Show mirror binding status, counts (incoming = remote changes not yet synced to local; pendingPush = local changes not pushed), review and conflict lists (up to 50). Omit selectors for all. Untrusted names.",
                json!({
                    "bindingId": bindingId.clone(),
                    "directory": directory.clone()
                }),
                &[],
                &[],
                false,
            ),
            jsonSpec(
                "vpsSyncHandoff",
                "同步交接",
                "Sync now (bindingId or directory); nothing syncs on its own. to=local pulls remote changes & hash-verifies; to=remote (default, asks owner) also pushes local changes. Conflicts are never overwritten. Errors: OWNER_DENIED, SYNC_PAUSED, SYNC_BUSY, SYNC_PENDING_CHANGED, NOT_CONNECTED.",
                json!({
                    "bindingId": bindingId.clone(),
                    "directory": directory.clone(),
                    "to": { "type": "string", "enum": ["local", "remote"], "description": "Default remote." },
                    "timeoutMs": { "type": "integer", "minimum": 1000, "maximum": 600000, "description": "Timeout ms." }
                }),
                &[],
                &[],
                true,
            ),
            jsonSpec(
                "vpsWorktreeOpen",
                "在新工作树中开发",
                "Create or open a git worktree and local mirror binding (asks owner). Give bindingId/directory and branch/path. New project; use vpsTerminalOpen with returned remotePath. Errors: OWNER_DENIED, BRANCH_CHECKED_OUT, WORKTREE_BOUND, WORKTREE_PARTIAL, NOT_CONNECTED.",
                json!({
                    "bindingId": bindingId.clone(),
                    "directory": directory.clone(),
                    "branch": { "type": "string", "minLength": 1, "maxLength": 200, "description": "New/existing branch." },
                    "base": { "type": "string", "minLength": 1, "maxLength": 200, "description": "Base ref for new branch." },
                    "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Existing remote worktree path." }
                }),
                &[],
                &[],
                true,
            ),
            jsonSpec(
                "vpsSyncDetail",
                "查看同步面板明细",
                "Inspect sync panel (bindingId or directory): conflicts, pending, trash (batchId), worktrees, or diff (relPath + source). Untrusted data.",
                json!({
                    "bindingId": bindingId.clone(),
                    "directory": directory.clone(),
                    "view": { "type": "string", "enum": ["conflicts", "pending", "trash", "worktrees", "diff"] },
                    "relPath": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Diff: binding-relative path." },
                    "source": { "type": "string", "enum": ["review", "conflict", "push"], "description": "Diff version pair." }
                }),
                &["view"],
                &[],
                false,
            ),
            jsonSpec(
                "vpsSyncControl",
                "控制镜像同步",
                "Control mirror binding (bindingId or directory): pause (stop detecting; stays stopped across restarts)/resume, historyPull/historyPush (asks owner), switchWorktree (path, asks owner). Errors: OWNER_DENIED, SYNC_BUSY, NOT_CONNECTED.",
                json!({
                    "bindingId": bindingId.clone(),
                    "directory": directory.clone(),
                    "action": { "type": "string", "enum": ["pause", "resume", "historyPull", "historyPush", "switchWorktree"] },
                    "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "switchWorktree: remote path." }
                }),
                &["action"],
                &[],
                true,
            ),
            jsonSpec(
                "vpsSyncResolve",
                "处理同步冲突与暂停",
                "Resolve sync conflict (keepLocal/takeRemote/resolved + relPath), restoreTrash (batchId), or resolvePause (pauseAction + optional rules; continue/exclude/prefer* sync right away, undo skips the batch). Always asks owner; never approves review files. Errors: OWNER_DENIED, CONFLICT_NOT_FOUND, NOT_PAUSED.",
                json!({
                    "bindingId": bindingId.clone(),
                    "directory": directory.clone(),
                    "action": { "type": "string", "enum": ["keepLocal", "takeRemote", "resolved", "restoreTrash", "resolvePause"] },
                    "relPath": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Conflict file path." },
                    "batchId": { "type": "string", "minLength": 1, "maxLength": 64, "description": "Trash batch ID." },
                    "pauseAction": { "type": "string", "enum": ["continue", "exclude", "undo", "preferRemote", "preferLocal", "stayPaused"], "description": "Pause action." },
                    "rules": { "type": "array", "items": { "type": "string", "minLength": 1, "maxLength": 500 }, "maxItems": 50, "description": "Exclude gitignore rules." }
                }),
                &["action"],
                &[],
                true,
            ),
            jsonSpec(
                "vpsWorktreeArchive",
                "归档工作树工程",
                "Archive a worktree project (asks owner; refuses current project ARCHIVE_SELF): move unsynced files & chats to main, delete local (and remote if scope=both; stashRemote=true if ARCHIVE_REMOTE_DIRTY). Errors: OWNER_DENIED, ARCHIVE_BLOCKED, ARCHIVE_BUSY, ARCHIVE_REMOTE_DIRTY, ARCHIVE_TOO_LARGE.",
                json!({
                    "bindingId": bindingId.clone(),
                    "directory": directory.clone(),
                    "scope": { "type": "string", "enum": ["local", "both"] },
                    "stashRemote": { "type": "boolean", "description": "Stash dirty remote changes (scope=both)." }
                }),
                &["scope"],
                &[],
                true,
            ),
    ]
}

/// 本模块的工具；不属于本模块时返回 `None`。
pub(super) fn dispatch<'a>(
    c: &'a RemoteCaller,
    name: &str,
    args: Map<String, Value>,
) -> Option<ToolCall<'a>> {
    Some(match name {
        "vpsSyncStatus" => Box::pin(syncStatus(c, args)),
        "vpsSyncHandoff" => Box::pin(syncHandoff(c, args)),
        "vpsWorktreeOpen" => Box::pin(worktreeOpen(c, args)),
        "vpsSyncDetail" => Box::pin(syncDetail(c, args)),
        "vpsSyncControl" => Box::pin(syncControl(c, args)),
        "vpsSyncResolve" => Box::pin(syncResolve(c, args)),
        "vpsWorktreeArchive" => Box::pin(worktreeArchive(c, args)),
        _ => return None,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SyncSelector {
    #[serde(default)]
    bindingId: Option<String>,
    #[serde(default)]
    directory: Option<String>,
}

async fn syncStatus(
    c: &RemoteCaller,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let selector: SyncSelector = parseArgs(args)?;
    let mut reports = c.raced(c.hub.syncReports(selector.bindingId.as_deref(), selector.directory.as_deref())).await?;
    reports.retain(|r| c.hostVisible(&r.hostId));
    let untrusted = reports.iter().any(|r| r.hasRemoteNames());
    let (text, mut details) = jsonText(&json!({ "bindings": reports }))?;
    if let Some(map) = details.as_object_mut() {
        map.insert("untrusted".into(), json!(untrusted));
    }
    let note = if untrusted { "镜像同步状态（含远端文件名，不可信）" } else { "镜像同步状态" };
    output(format!("[执行域：本机镜像同步 · {note}]"), text, details)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoffArgs {
    #[serde(default)]
    bindingId: Option<String>,
    #[serde(default)]
    directory: Option<String>,
    #[serde(default)]
    to: Option<SyncSide>,
    #[serde(default)]
    timeoutMs: Option<u64>,
}

async fn syncHandoff(
    c: &RemoteCaller,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    let request: HandoffArgs = parseArgs(args)?;
    let bindingId = selectBinding(c, request.bindingId.as_deref(), request.directory.as_deref()).await?.binding.bindingId;
    let to = request.to.unwrap_or(SyncSide::Remote);
    let started = SyncHandoffRequest { to: Some(to), timeoutMs: request.timeoutMs };
    let result = if to == SyncSide::Local {
        c.raced(c.hub.handoff(&bindingId, started)).await?
    } else {
        // 推回总是弹卡并在屏障内核对完整指纹清单；预览为空时传空清单，拦截对账后新出现的待推回改动，不一致时最多重弹一次。
        let mut out = None;
        for attempt in 0..2 {
            let approved = match c.raced(c.hub.pushPreview(&bindingId)).await? {
                Some(preview) => {
                    let toolArgs = json!({ "bindingId": bindingId, "to": "remote", "files": preview.pathSet() });
                    if !cards::pushCard(c, &preview, toolArgs).await? {
                        return ownerDenied("把本机待推回改动推到远端");
                    }
                    preview.approved
                }
                None => ApprovedPush::default(),
            };
            match c.raced(c.hub.handoffApproved(&bindingId, started.clone(), approved)).await {
                Ok(res) => {
                    out = Some(res);
                    break;
                }
                Err(error) if attempt == 0 && error.code.as_str() == "SYNC_PENDING_CHANGED" => continue,
                Err(error) => return Err(error),
            }
        }
        out.ok_or_else(|| hostFailure(409, "SYNC_PENDING_CHANGED", "授权期间待推回清单变化，请重新确认"))?
    };
    handoffOutput(&bindingId, to, &result)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorktreeArgs {
    #[serde(default)]
    bindingId: Option<String>,
    #[serde(default)]
    directory: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

async fn worktreeOpen(
    c: &RemoteCaller,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    c.lease()?;
    let request: WorktreeArgs = parseArgs(args)?;
    let filled = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let (branch, base, path) = (filled(&request.branch), filled(&request.base), filled(&request.path));
    if branch.is_some() == path.is_some() {
        return Err(badRequest("branch（新建工作树）与 path（打开已有工作树）须二选一"));
    }
    let source = selectBinding(c, request.bindingId.as_deref(), request.directory.as_deref()).await?;
    let bindingId = source.binding.bindingId.clone();
    let what = match (&branch, &path) {
        (Some(branch), _) => format!(
            "新建工作树，检出分支 {}（远端已有该分支就检出它，否则基于 {} 新建）",
            truncateText(branch, 200),
            base.as_deref().map_or("当前同步的提交".to_owned(), |b| truncateText(b, 200))
        ),
        (_, Some(path)) => format!("把已有的远端工作树 {} 开成工程", truncateText(path, 400)),
        _ => unreachable!(),
    };
    let question = format!(
        "本地 Harness 想在远端 {alias} 的仓库里{what}，并在本机仓库旁边建立同名工作树（两端都放在主工作树旁的 <仓库目录名>.worktrees/ 下）、为它开启新的镜像同步。\n来源工程：{local}（同步远端 {remote}）\n当前对话仍留在原工程，新工程会出现在左侧工程列表。允许吗？",
        alias = source.hostAlias,
        local = source.binding.localDirectory,
        remote = source.binding.remotePath,
    );
    // 打开已有远端工作树时，结果里的分支名取自远端：按远端可控文字计污点
    let fromRemote = path.is_some();
    let toolArgs = json!({ "bindingId": bindingId, "branch": branch, "base": base, "path": path });
    if !cards::worktreeCard(c, question, toolArgs).await? {
        return ownerDenied("新建工作树工程");
    }
    let started = SyncWorktreeProjectRequest { path, branch, base };
    let result = c.raced(c.hub.openWorktreeProject(&bindingId, started, SyncWorktreeProjectSource::Tool)).await?;
    let (text, details) = jsonText(&json!({
        "bindingId": result.status.binding.bindingId,
        "sourceBindingId": bindingId,
        "localDirectory": result.localDirectory,
        "remotePath": result.remotePath,
        "branch": result.branch,
        "createdBranch": result.createdBranch,
        "createdWorktree": result.createdWorktree,
        "localGit": result.git,
        "untrusted": fromRemote,
    }))?;
    let note = format!(
        "已建立工作树工程，首轮同步在后台进行。当前对话仍在原工程 {}；要在新分支上工作，用 vpsTerminalOpen 并把 cwd 设为 {}，或请主人在左侧切到新工程 {}。",
        source.binding.localDirectory, result.remotePath, result.localDirectory
    );
    output(domain(&source.hostAlias, "已建立工作树工程"), format!("{note}\n{text}"), details)
}

fn handoffOutput(
    bindingId: &str,
    to: SyncSide,
    result: &coda_harness::remote::syncApi::SyncHandoffResult,
) -> Result<BuiltinToolOutput, HostFailure> {
    let conflicts: Vec<Value> = result
        .conflicts
        .iter()
        .take(50)
        .map(|c| json!({ "relPath": plainName(&c.relPath), "reason": c.reason }))
        .collect();
    let more = result.conflicts.len().saturating_sub(50);
    let (text, mut details) = jsonText(&json!({
        "bindingId": bindingId,
        "to": to,
        "pushed": result.pushed,
        "pulled": result.pulled,
        "verified": result.verified,
        "durationMs": result.durationMs,
        "conflicts": conflicts,
        "conflictsMore": more,
    }))?;
    if let Some(map) = details.as_object_mut() {
        map.insert("untrusted".into(), json!(!conflicts.is_empty()));
    }
    let warning = if !result.conflicts.is_empty() {
        format!("有 {} 个未决冲突，涉及的文件没有被覆盖：不要自行改动或绕过，向主人报告并等主人在同步面板处理。", result.conflicts.len())
    } else if !result.verified {
        "两端核对未通过：不要假设本机已是最新内容，向主人说明。".to_owned()
    } else {
        "已同步并核对一致。".to_owned()
    };
    output("[执行域：本机镜像同步 · 交接结果]".into(), format!("{warning}\n{text}"), details)
}

/// 选中一个绑定并取它的当前状态（主机别名、两端目录）。
async fn selectBinding(c: &RemoteCaller, bindingId: Option<&str>, directory: Option<&str>) -> Result<SyncStatus, HostFailure> {
    let id = c.raced(c.hub.resolveSyncBinding(bindingId, directory)).await?;
    let status = c.raced(c.hub.bindingStatus(&id)).await?;
    // 两者都缺省时按调用方工程落到的绑定也要在主机范围内（外部授权、联调来信回合）
    c.checkHost(&status.binding.hostId)?;
    Ok(status)
}

fn bindingLine(status: &SyncStatus) -> String {
    format!(
        "工程：{}（同步远端 {} 的 {}）",
        status.binding.localDirectory, status.hostAlias, status.binding.remotePath
    )
}

/// 截取列表：最多 [`listMax`] 项与剩余数量。
fn capped<T: serde::Serialize>(items: &[T]) -> (Vec<&T>, usize) {
    (items.iter().take(listMax).collect(), items.len().saturating_sub(listMax))
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum DetailView {
    Conflicts,
    Pending,
    Trash,
    Worktrees,
    Diff,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DetailArgs {
    #[serde(default)]
    bindingId: Option<String>,
    #[serde(default)]
    directory: Option<String>,
    view: DetailView,
    #[serde(default)]
    relPath: Option<String>,
    #[serde(default)]
    source: Option<SyncDiffSource>,
}

async fn syncDetail(c: &RemoteCaller, args: Map<String, Value>) -> Result<BuiltinToolOutput, HostFailure> {
    let request: DetailArgs = parseArgs(args)?;
    let status = selectBinding(c, request.bindingId.as_deref(), request.directory.as_deref()).await?;
    let id = status.binding.bindingId.clone();
    let body = match request.view {
        DetailView::Conflicts => {
            let list = c.raced(c.hub.listConflicts(&id)).await?;
            let (items, more) = capped(&list);
            json!({ "conflicts": items, "more": more })
        }
        DetailView::Pending => {
            let pending = c.raced(c.hub.pendingWithOrigins(&id)).await?;
            let (pushes, pushesMore) = capped(&pending.pushes);
            let (reviews, reviewsMore) = capped(&pending.reviews);
            json!({
                "pushes": pushes, "pushesMore": pushesMore,
                "reviews": reviews, "reviewsMore": reviewsMore,
                "truncated": pending.truncated, "remoteHead": pending.remoteHead,
            })
        }
        DetailView::Trash => {
            let list = c.raced(c.hub.listTrash(&id)).await?;
            let (items, more) = capped(&list);
            json!({ "batches": items, "more": more })
        }
        DetailView::Worktrees => json!(c.raced(c.hub.listWorktrees(&id)).await?),
        DetailView::Diff => {
            let (Some(relPath), Some(source)) = (filled(&request.relPath), request.source) else {
                return Err(badRequest("view=diff 需要 relPath 与 source"));
            };
            json!(c.raced(c.hub.syncDiff(&id, SyncDiffRequest { relPath, source })).await?)
        }
    };
    let (text, mut details) = jsonText(&json!({ "bindingId": id, "detail": body }))?;
    markUntrusted(&mut details, true);
    output(domain(&status.hostAlias, &format!("同步面板明细（远端文字不可信） · {}", bindingLine(&status))), text, details)
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum ControlAction {
    Pause,
    Resume,
    HistoryPull,
    HistoryPush,
    SwitchWorktree,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ControlArgs {
    #[serde(default)]
    bindingId: Option<String>,
    #[serde(default)]
    directory: Option<String>,
    action: ControlAction,
    #[serde(default)]
    path: Option<String>,
}

async fn syncControl(c: &RemoteCaller, args: Map<String, Value>) -> Result<BuiltinToolOutput, HostFailure> {
    let toolArgs = Value::Object(args.clone());
    let request: ControlArgs = parseArgs(args)?;
    let status = selectBinding(c, request.bindingId.as_deref(), request.directory.as_deref()).await?;
    let id = status.binding.bindingId.clone();
    let alias = status.hostAlias.clone();
    let (note, body) = match request.action {
        ControlAction::Pause => ("已停止同步（重启或重新连接后仍保持停止）", json!(c.raced(c.hub.pauseBinding(&id)).await?)),
        ControlAction::Resume => ("已恢复同步检测（改动仍须手动同步）", json!(c.raced(c.hub.resumeBinding(&id)).await?)),
        ControlAction::HistoryPull | ControlAction::HistoryPush => {
            let pull = request.action == ControlAction::HistoryPull;
            let question = if pull {
                format!("本地 Harness 想把远端 {alias} 仓库当前分支的提交取入本机仓库（本机落后时本机检出跟到远端提交）。\n{}\n允许吗？", bindingLine(&status))
            } else {
                format!("本地 Harness 想把本机仓库当前分支的提交打包发往远端 {alias} 的仓库（本机提交历史将离开这台电脑）。\n{}\n允许吗？", bindingLine(&status))
            };
            if !cards::confirm(c, question, toolArgs).await? {
                return ownerDenied(if pull { "拉取远端提交历史" } else { "把本机提交推送到远端" });
            }
            let direction = if pull { SyncDirection::Pull } else { SyncDirection::Push };
            let result = c.raced(c.hub.historyPull(&id, SyncHistoryRequest { direction })).await?;
            (if pull { "已拉取提交历史" } else { "已推送提交历史" }, json!(result))
        }
        ControlAction::SwitchWorktree => {
            let Some(path) = filled(&request.path) else {
                return Err(badRequest("switchWorktree 需要 path"));
            };
            let question = format!(
                "本地 Harness 想把同步切换到远端 {alias} 的另一个工作树：{}\n{}\n本机文件夹会以新工作树为准对齐（被覆盖或删除的本机文件进回收目录），本机 git 跟到同一分支。允许吗？",
                truncateText(&plainName(&path), 400),
                bindingLine(&status)
            );
            if !cards::confirm(c, question, toolArgs).await? {
                return ownerDenied("切换同步的工作树");
            }
            let result = c.raced(c.hub.switchWorktree(&id, SyncWorktreeSwitchRequest { path })).await?;
            ("已切换工作树", json!(result))
        }
    };
    let (text, mut details) = jsonText(&json!({ "bindingId": id, "result": body }))?;
    markUntrusted(&mut details, request.action != ControlAction::Pause && request.action != ControlAction::Resume);
    output(domain(&alias, note), text, details)
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum ResolveAction {
    KeepLocal,
    TakeRemote,
    Resolved,
    RestoreTrash,
    ResolvePause,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResolveArgs {
    #[serde(default)]
    bindingId: Option<String>,
    #[serde(default)]
    directory: Option<String>,
    action: ResolveAction,
    #[serde(default)]
    relPath: Option<String>,
    #[serde(default)]
    batchId: Option<String>,
    #[serde(default)]
    pauseAction: Option<SyncPauseAction>,
    #[serde(default)]
    rules: Vec<String>,
}

fn pauseLabel(action: SyncPauseAction) -> &'static str {
    match action {
        SyncPauseAction::Continue => "照常同步改动较多的这一批（立即同步到本机）",
        SyncPauseAction::Exclude => "把下列规则加入排除，再同步其余改动",
        SyncPauseAction::Undo => "跳过这一批（远端新增与变更不拉取，远端删除在本机保留并记入待推回）",
        SyncPauseAction::PreferRemote => "分支切换后以远端为准，立即把远端内容同步到本机",
        SyncPauseAction::PreferLocal => "分支切换后以本机为准（本机差异进入待推回）",
        SyncPauseAction::StayPaused => "先不处理",
    }
}

async fn syncResolve(c: &RemoteCaller, args: Map<String, Value>) -> Result<BuiltinToolOutput, HostFailure> {
    let toolArgs = Value::Object(args.clone());
    let request: ResolveArgs = parseArgs(args)?;
    let status = selectBinding(c, request.bindingId.as_deref(), request.directory.as_deref()).await?;
    let id = status.binding.bindingId.clone();
    let alias = status.hostAlias.clone();
    let body = match request.action {
        ResolveAction::KeepLocal | ResolveAction::TakeRemote | ResolveAction::Resolved => {
            let Some(relPath) = filled(&request.relPath) else {
                return Err(badRequest("处理冲突需要 relPath"));
            };
            let (action, what) = match request.action {
                ResolveAction::KeepLocal => (SyncConflictAction::KeepLocal, "保留本机版本（覆盖远端）"),
                ResolveAction::TakeRemote => (SyncConflictAction::TakeRemote, "采用远端版本（覆盖本机，本机旧版本进回收目录）"),
                _ => (SyncConflictAction::Resolved, "标记为已手动合并（以本机当前内容为准）"),
            };
            let diff = c
                .raced(c.hub.syncDiff(&id, SyncDiffRequest { relPath: relPath.clone(), source: SyncDiffSource::Conflict }))
                .await
                .map(|d| if d.binary { "（二进制文件）".to_owned() } else { shortDiff(d.before.as_deref(), d.after.as_deref()) })
                .unwrap_or_default();
            let question = format!(
                "本地 Harness 想处理同步冲突：{}\n文件：{}\n做法：{what}\n两端差异摘要：\n{}\n允许吗？",
                bindingLine(&status),
                truncateText(&plainName(&relPath), 400),
                truncateText(&diff, 1200)
            );
            if !cards::confirm(c, question, toolArgs).await? {
                return ownerDenied("处理这个同步冲突");
            }
            json!(c.raced(c.hub.resolveConflict(&id, SyncResolveConflictRequest { relPath, action })).await?)
        }
        ResolveAction::RestoreTrash => {
            let Some(batchId) = filled(&request.batchId) else {
                return Err(badRequest("restoreTrash 需要 batchId"));
            };
            let batches = c.raced(c.hub.listTrash(&id)).await?;
            let Some(batch) = batches.iter().find(|b| b.batchId == batchId) else {
                return Err(badRequest("回收目录里没有这一批（先用 vpsSyncDetail view=trash 查看）"));
            };
            let samples = batch.samples.iter().take(10).map(|s| format!("· {}", truncateText(&plainName(s), 200))).collect::<Vec<_>>().join("\n");
            let question = format!(
                "本地 Harness 想从回收目录恢复一批文件（{} 个，{} 字节），恢复后会覆盖当前版本：\n{}\n{samples}\n允许吗？",
                batch.files,
                batch.bytes,
                bindingLine(&status)
            );
            if !cards::confirm(c, question, toolArgs).await? {
                return ownerDenied("从回收目录恢复文件");
            }
            json!(c.raced(c.hub.restoreTrash(&id, SyncRestoreRequest { batchId })).await?)
        }
        ResolveAction::ResolvePause => {
            let Some(action) = request.pauseAction else {
                return Err(badRequest("resolvePause 需要 pauseAction"));
            };
            if action == SyncPauseAction::Exclude && request.rules.is_empty() {
                return Err(badRequest("pauseAction=exclude 需要 rules"));
            }
            let Some(pause) = status.pause.as_ref().filter(|p| !matches!(p.kind, SyncPauseKind::User | SyncPauseKind::Lock)) else {
                return Err(badRequest("这条同步当前没有等待确认的停顿（主人停止的同步只能由主人在状态条恢复）"));
            };
            let rules = request.rules.iter().map(|r| format!("· {}", truncateText(r, 200))).collect::<Vec<_>>().join("\n");
            let question = format!(
                "同步已暂停：{}\n{}\n本地 Harness 想{}。\n{rules}\n允许吗？",
                truncateText(&pause.message, 600),
                bindingLine(&status),
                pauseLabel(action)
            );
            if !cards::confirm(c, question, toolArgs).await? {
                return ownerDenied("处理同步暂停");
            }
            json!(c.raced(c.hub.resolvePause(&id, SyncResolvePauseRequest { action, rules: request.rules })).await?)
        }
    };
    let (text, mut details) = jsonText(&json!({ "bindingId": id, "result": body }))?;
    markUntrusted(&mut details, true);
    output(domain(&alias, "已处理"), text, details)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveArgs {
    #[serde(default)]
    bindingId: Option<String>,
    #[serde(default)]
    directory: Option<String>,
    scope: SyncArchiveScope,
    #[serde(default)]
    stashRemote: bool,
}

async fn worktreeArchive(c: &RemoteCaller, args: Map<String, Value>) -> Result<BuiltinToolOutput, HostFailure> {
    let request: ArchiveArgs = parseArgs(args)?;
    let status = selectBinding(c, request.bindingId.as_deref(), request.directory.as_deref()).await?;
    let id = status.binding.bindingId.clone();
    let alias = status.hostAlias.clone();
    if c.worksInside(&status.binding.localDirectory) {
        return Err(hostFailure(409, "ARCHIVE_SELF", "不能归档本对话所在的工作树工程：请主人切到主工程后在侧边栏归档"));
    }
    let what = match request.scope {
        SyncArchiveScope::Local => "只归档本机：停止同步并删除本机工作树，远端工作树保留",
        SyncArchiveScope::Both => {
            if request.stashRemote {
                "两端归档：停止同步、删除本机工作树，远端未提交改动先存入 git stash，再删除远端工作树"
            } else {
                "两端归档：停止同步、删除本机工作树与远端工作树"
            }
        }
    };
    let question = format!(
        "本地 Harness 想归档工作树工程。\n{}\n做法：{what}。\n两端的分支与提交都保留，未同步的本机文件与这个工程的对话并入主工程。允许吗？",
        bindingLine(&status)
    );
    let toolArgs = json!({ "bindingId": id, "scope": request.scope, "stashRemote": request.stashRemote });
    if !cards::confirm(c, question, toolArgs).await? {
        return ownerDenied("归档工作树工程");
    }
    let result = c
        .raced(c.hub.archiveWorktreeProject(
            &id,
            SyncArchiveRequest { scope: request.scope, stashRemote: request.stashRemote },
            SyncWorktreeProjectSource::Tool,
        ))
        .await?;
    let (text, details) = jsonText(&result)?;
    output(domain(&alias, "已归档工作树工程"), text, details)
}

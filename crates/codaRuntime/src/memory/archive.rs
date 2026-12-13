use super::ephemeral::{self, EphemeralEntry};
use super::search::searchTerms;
use super::store::{self, HighTierMeta, SessionDigest};
use super::*;
use coda_core::{
    lease::Leases,
    storage::{FileKind, LockKind, PathKey, ScopedFiles, StorageError, WriteGuard, WriteMode, WriteQueue},
};
use ring::digest::{SHA256, digest};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const emptyArchiveRevision: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const maxArchiveChars: usize = 40_000;
const maxArchiveBytes: usize = 150_000;
const maxArchiveReadBytes: usize = maxArchiveChars * 4;
const archiveLockWait: Duration = Duration::from_secs(10);
const overflowCommentPrefix: &str = "<!-- coda:overflow ";
const overflowQuotePrefix: &str = "> 另有 ";
const workspacesRegistryFile: &str = "workspaces.json";

#[derive(Debug, Clone, Serialize)]
pub struct SessionSkillView {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub relativePath: String,
    pub absolutePath: String,
    pub content: String,
}

/// 统一的记忆档案目标抽象：Coda Bot 单会话、全局共享、Coda Harness 工作区与 Coda for Science 论文工作区共用同一套读写与同步引擎。
#[derive(Debug, Clone)]
pub struct ArchiveTarget {
    pub scope: String,
    pub digestKey: String,
    pub displayName: String,
    pub rootDir: PathBuf,
    pub archiveRelPath: String,
    pub skillDirRelPath: Option<String>,
    pub sourceTag: Option<String>,
    pub autoGitExclude: bool,
    pub isScience: bool,
    pub leaseClient: Option<String>,
}

fn isLinkMeta(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

fn isRegularFile(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !isLinkMeta(&m) && m.is_file())
}

fn isRegularDir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !isLinkMeta(&m) && m.is_dir())
}

/// 识别目录是否为 Coda for Science 论文工作区（避免 Harness 误登记或反向导入论文私有记忆）。
pub fn isScienceWorkspaceDir(dir: &Path) -> bool {
    let dotCoda = dir.join(".coda");
    if !isRegularDir(&dotCoda) {
        return false;
    }
    let sciDir = dotCoda.join("science");
    if !isRegularDir(&sciDir) {
        return false;
    }
    isRegularFile(&sciDir.join("project.json"))
        || isRegularFile(&sciDir.join("memories").join("memory.db"))
}

impl ArchiveTarget {
    pub fn sharedOwner(botHome: &Path) -> Self {
        Self {
            scope: "owner".to_owned(),
            digestKey: "__shared__".to_owned(),
            displayName: "全局共享".to_owned(),
            rootDir: botHome.to_path_buf(),
            archiveRelPath: "shared/.memory/MEMORY.md".to_owned(),
            skillDirRelPath: None,
            sourceTag: None,
            autoGitExclude: false,
            isScience: false,
            leaseClient: None,
        }
    }

    pub fn botSession(botHome: &Path, botFile: &str, botName: &str) -> Self {
        let sid = crate::botIdentity::storeId(botFile);
        Self {
            scope: format!("agent:{botFile}"),
            digestKey: botFile.to_owned(),
            displayName: botName.to_owned(),
            rootDir: botHome.to_path_buf(),
            archiveRelPath: format!("{sid}/.memory/MEMORY.md"),
            skillDirRelPath: Some(format!("{sid}/skill")),
            sourceTag: Some(botFile.to_owned()),
            autoGitExclude: false,
            isScience: false,
            leaseClient: None,
        }
    }

    pub fn harnessWorkspace(workspaceDir: &Path, wsId: &str, displayName: &str) -> Self {
        let scope = format!("workspace:{wsId}");
        Self {
            scope: scope.clone(),
            digestKey: scope.clone(),
            displayName: displayName.to_owned(),
            rootDir: workspaceDir.to_path_buf(),
            archiveRelPath: ".memory/MEMORY.md".to_owned(),
            skillDirRelPath: Some(".memory/skill".to_owned()),
            sourceTag: Some(scope),
            autoGitExclude: true,
            isScience: false,
            leaseClient: None,
        }
    }

    pub fn scienceWorkspace(workspaceDir: &Path, displayName: &str) -> Self {
        Self {
            scope: "science:workspace".to_owned(),
            digestKey: "__science__".to_owned(),
            displayName: displayName.to_owned(),
            rootDir: workspaceDir.to_path_buf(),
            archiveRelPath: ".coda/science/memories/MEMORY.md".to_owned(),
            skillDirRelPath: Some(".coda/science/memories/skill".to_owned()),
            sourceTag: None,
            autoGitExclude: true,
            isScience: true,
            leaseClient: None,
        }
    }

    /// QQ 会话独立记忆库的档案：`<会话目录>/.memory/MEMORY.md`，技能沉淀在 `<会话目录>/skill/`（关掉「技能沉淀」时不设）。
    pub fn qqChat(chatDir: &Path, displayName: &str, skills: bool) -> Self {
        Self {
            scope: super::context::qqChatScope.to_owned(),
            digestKey: super::context::qqChatDigestKey.to_owned(),
            displayName: displayName.to_owned(),
            rootDir: chatDir.to_path_buf(),
            archiveRelPath: ".memory/MEMORY.md".to_owned(),
            skillDirRelPath: skills.then(|| "skill".to_owned()),
            sourceTag: Some(super::context::qqChatDigestKey.to_owned()),
            autoGitExclude: false,
            isScience: false,
            leaseClient: None,
        }
    }

    /// 档案自带独立记忆库（论文工作区、QQ 会话），整理状态与周期按库各自记录。
    pub fn ownsStore(&self) -> bool {
        self.isScience || self.digestKey == super::context::qqChatDigestKey
    }

    pub fn withLease(mut self, leaseClient: Option<String>) -> Self {
        self.leaseClient = leaseClient
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self
    }

    pub fn requiresWorkspaceLease(&self) -> bool {
        self.autoGitExclude
    }

    pub fn assertWriteLease(&self) -> MemoryResult<()> {
        if !self.requiresWorkspaceLease() {
            return Ok(());
        }
        Leases::assertWrite(&self.rootDir, self.leaseClient.as_deref()).map_err(|err| match err {
            StorageError::Lost | StorageError::Held => {
                MemoryError::new(409, "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目")
            }
            other => other.into(),
        })
    }
}

/// 根据规范化目录路径派生稳定的工作区记忆标识（`ws-<16hex>`）与显示名称。
pub fn workspaceMemoryIdentity(workspaceDir: &Path) -> MemoryResult<(String, String)> {
    let canonical = coda_core::path::canonicalizePath(workspaceDir).map_err(|_| {
        MemoryError::new(404, "工作区目录不存在或无法访问")
    })?;
    let mut normalized = canonical.to_string_lossy().into_owned();
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        normalized = normalized.to_lowercase();
    }
    let hex = hexHash(normalized.as_bytes());
    let wsId = format!("ws-{}", &hex[..16]);
    let folderName = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("工作区")
        .to_owned();
    Ok((wsId, folderName))
}

fn isValidCommonGitDir(dir: &Path) -> bool {
    isRegularDir(dir)
        && isRegularFile(&dir.join("HEAD"))
        && isRegularDir(&dir.join("objects"))
}

fn readSmallRegularText(path: &Path, maxBytes: u64) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if isLinkMeta(&meta) || !meta.is_file() || meta.len() > maxBytes {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn parseGitConfigWorktree(configText: &str) -> Option<String> {
    let mut inCore = false;
    for rawLine in configText.lines() {
        let line = rawLine.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].trim();
            inCore = section.eq_ignore_ascii_case("core");
            continue;
        }
        if inCore
            && let Some((key, val)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("worktree")
        {
            let cleaned = val.trim().trim_matches('"');
            if !cleaned.is_empty() && !cleaned.contains('\0') {
                return Some(cleaned.to_owned());
            }
        }
    }
    None
}

/// 严格校验 `.git` 元数据与当前工作树的双向关联，并解析 Git 实际读取 `info/exclude` 的公共目录（`$GIT_COMMON_DIR/info`）。
/// 拒绝未建立反向关联的外部 `gitdir:`，防止打开外部目录时越界写工作区外文件。
fn resolveGitInfoDir(repoRoot: &Path) -> Option<PathBuf> {
    let canonRoot = coda_core::path::canonicalizePath(repoRoot).ok()?;
    let dotGit = canonRoot.join(".git");
    let meta = fs::symlink_metadata(&dotGit).ok()?;
    if isLinkMeta(&meta) {
        return None;
    }
    if meta.is_dir() {
        let canonDotGit = coda_core::path::canonicalizePath(&dotGit).ok()?;
        if !isValidCommonGitDir(&canonDotGit) {
            return None;
        }
        return Some(canonDotGit.join("info"));
    }
    if meta.is_file() {
        let raw = readSmallRegularText(&dotGit, 4096)?;
        let firstNonEmpty = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
        let gitDirRaw = firstNonEmpty.strip_prefix("gitdir:")?.trim();
        if gitDirRaw.is_empty() || gitDirRaw.contains('\0') {
            return None;
        }
        let gitDirPath = {
            let p = Path::new(gitDirRaw);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                canonRoot.join(p)
            }
        };
        if fs::symlink_metadata(&gitDirPath).is_ok_and(|m| isLinkMeta(&m)) {
            return None;
        }
        let canonGitDir = coda_core::path::canonicalizePath(&gitDirPath).ok()?;
        if !isRegularDir(&canonGitDir) || !isRegularFile(&canonGitDir.join("HEAD")) {
            return None;
        }
        let canonDotGit = coda_core::path::canonicalizePath(&dotGit).ok()?;

        // 1. Linked git worktree：须具备双向 gitdir 回指当前 .git，且 commondir 指向公共 Git 目录（Git 从公共目录读取 info/exclude）。
        let backGitdirPath = canonGitDir.join("gitdir");
        let commonDirPath = canonGitDir.join("commondir");
        if isRegularFile(&backGitdirPath) && isRegularFile(&commonDirPath) {
            let backRaw = readSmallRegularText(&backGitdirPath, 4096)?;
            let backTrimmed = backRaw.trim();
            if backTrimmed.is_empty() || backTrimmed.contains('\0') {
                return None;
            }
            let backTarget = {
                let p = Path::new(backTrimmed);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    canonGitDir.join(p)
                }
            };
            let canonBackTarget = coda_core::path::canonicalizePath(&backTarget).ok()?;
            if canonBackTarget != canonDotGit {
                return None;
            }
            let commonRaw = readSmallRegularText(&commonDirPath, 4096)?;
            let commonTrimmed = commonRaw.trim();
            if commonTrimmed.is_empty() || commonTrimmed.contains('\0') {
                return None;
            }
            let commonCandidate = {
                let p = Path::new(commonTrimmed);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    canonGitDir.join(p)
                }
            };
            if fs::symlink_metadata(&commonCandidate).is_ok_and(|m| isLinkMeta(&m)) {
                return None;
            }
            let canonCommonDir = coda_core::path::canonicalizePath(&commonCandidate).ok()?;
            let worktreesRoot = coda_core::path::canonicalizePath(&canonCommonDir.join("worktrees")).ok()?;
            if !isValidCommonGitDir(&canonCommonDir)
                || !coda_core::path::isSameOrWithinPath(&worktreesRoot, &canonGitDir)
                || canonGitDir == worktreesRoot
            {
                return None;
            }
            return Some(canonCommonDir.join("info"));
        }

        // 2. Git submodule：目标为完整 Git 目录且其 config 中 [core] worktree 回指当前工作树根。
        if isValidCommonGitDir(&canonGitDir)
            && let Some(cfgText) = readSmallRegularText(&canonGitDir.join("config"), 64 * 1024)
            && let Some(wtRaw) = parseGitConfigWorktree(&cfgText)
        {
            let wtCandidate = {
                let p = Path::new(&wtRaw);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    canonGitDir.join(p)
                }
            };
            let canonWt = coda_core::path::canonicalizePath(&wtCandidate).ok()?;
            if canonWt == canonRoot {
                return Some(canonGitDir.join("info"));
            }
        }
        return None;
    }
    None
}

/// 检测论文工作区根目录是否保留了旧版 Science 记忆档案（`.memory/MEMORY.md` 且元数据确认为 `botFile: __science__`）。
fn hasLegacyScienceArchive(workspaceDir: &Path) -> bool {
    let Ok(scoped) = ScopedFiles::openUnleased(workspaceDir) else {
        return false;
    };
    let Ok(bytes) = scoped.read(".memory/MEMORY.md", maxArchiveReadBytes) else {
        return false;
    };
    let text = String::from_utf8_lossy(&bytes);
    parseArchiveMarkdownStrict(&text, true, true)
        .is_ok_and(|parsed| parsed.botFile.as_deref() == Some("__science__"))
}

/// 若工作区处于 Git 仓库（含子目录、linked worktree 或 submodule）中，将本地记忆路径写入公共 `$GIT_COMMON_DIR/info/exclude`，
/// 默认不追踪 `.memory/`（Science 写入 `.coda/science/memories/`，若仍保留已确认归属 Science 的旧版 `.memory/` 档案与技能则一并排除），
/// 且绝不改动用户仓库的 `.gitignore`。
pub fn ensureGitExclude(workspaceDir: &Path, includeScienceStore: bool) {
    let Ok(canonicalWs) = coda_core::path::canonicalizePath(workspaceDir) else {
        return;
    };
    let mut current: Option<&Path> = Some(canonicalWs.as_path());
    let mut foundRepo: Option<(&Path, PathBuf)> = None;
    while let Some(dir) = current {
        if let Some(infoDir) = resolveGitInfoDir(dir) {
            foundRepo = Some((dir, infoDir));
            break;
        }
        current = dir.parent();
    }
    let Some((repoRoot, infoDir)) = foundRepo else {
        return;
    };
    let relPrefix = canonicalWs
        .strip_prefix(repoRoot)
        .ok()
        .map(|rel| {
            let parts: Vec<&str> = rel.iter().filter_map(|s| s.to_str()).collect();
            if parts.is_empty() {
                String::new()
            } else {
                format!("/{}", parts.join("/"))
            }
        })
        .unwrap_or_default();

    let mut desired = if includeScienceStore {
        vec![format!("{relPrefix}/.coda/science/memories/")]
    } else {
        vec![format!("{relPrefix}/.memory/")]
    };
    if includeScienceStore && hasLegacyScienceArchive(&canonicalWs) {
        desired.push(format!("{relPrefix}/.memory/MEMORY.md"));
        desired.push(format!("{relPrefix}/.memory/skill/"));
    }

    if fs::symlink_metadata(&infoDir).is_ok_and(|m| isLinkMeta(&m)) {
        return;
    }
    if fs::create_dir_all(&infoDir).is_err() {
        return;
    }
    let excludePath = infoDir.join("exclude");
    if fs::symlink_metadata(&excludePath).is_ok_and(|m| isLinkMeta(&m)) {
        return;
    }
    let existing = fs::read_to_string(&excludePath).unwrap_or_default();
    let existingLines: HashSet<&str> = existing.lines().map(str::trim).collect();
    let missing: Vec<&String> = desired
        .iter()
        .filter(|rule| !existingLines.contains(rule.as_str()))
        .collect();
    if missing.is_empty() {
        return;
    }
    let mut next = existing;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    if !next.contains("# Coda local memory archive") {
        next.push_str("# Coda local memory archive\n");
    }
    for rule in missing {
        next.push_str(rule);
        next.push('\n');
    }
    let _ = fs::write(&excludePath, next.as_bytes());
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct WorkspaceRegistryEntry {
    wsId: String,
    directory: String,
    name: String,
    updatedAt: String,
}

pub(super) fn bytesHash(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(digest(&SHA256, bytes).as_ref());
    out
}

pub(crate) fn hexHash(bytes: &[u8]) -> String {
    bytesHash(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn formatOverflowFooter(omittedCount: usize) -> String {
    if omittedCount == 0 {
        return String::new();
    }
    format!(
        "\n{overflowCommentPrefix}count={omittedCount} -->\n{overflowQuotePrefix}{omittedCount} 条高熵记忆因档案容量上限未在此展开，仍保存在本地记忆库中参与检索；编辑保存本档案时会自动保留未展开条目。\n"
    )
}

fn renderArchiveMarkdown(
    target: &ArchiveTarget,
    effectiveName: &str,
    l0Abstract: &str,
    consolidatedAt: Option<&str>,
    clearEpoch: u64,
    entries: &[MemoryEntry],
) -> (String, Vec<String>, usize) {
    let nowIso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let cons = consolidatedAt.unwrap_or("");
    let title = if target.digestKey == "__shared__" {
        "全局共享高熵记忆档案"
    } else if target.isScience {
        "论文工作区记忆档案"
    } else if target.digestKey == super::context::qqChatDigestKey {
        "QQ 会话记忆档案"
    } else if target.digestKey.starts_with("workspace:") {
        "工程工作区记忆档案"
    } else {
        "会话记忆档案"
    };
    let cleanName: String = effectiveName
        .replace(['\r', '\n'], " ")
        .chars()
        .take(120)
        .collect();
    let cleanAbstract: String = jsTrim(l0Abstract).chars().take(200).collect();
    let abstractLine = if cleanAbstract.is_empty() {
        "（暂无摘要，将在周期整理或手动整理时自动生成）".to_owned()
    } else {
        cleanAbstract
    };

    let sPlaceholder = "（暂无 S 级锁定规则）";
    let aPlaceholder = "（暂无 A 级长期事实）";
    let header = format!(
        "---\nbotFile: {}\nbotName: {cleanName}\nupdatedAt: {nowIso}\nconsolidatedAt: {cons}\nclearEpoch: {clearEpoch}\n---\n\n# {title}\n\n## L0 摘要\n{abstractLine}\n\n## 核心规则与纠偏（S 级 · 最高熵）\n",
        target.digestKey
    );
    let middle = "\n\n## 事实与关键决策（A 级 · 高熵）\n";
    let tail = "\n";
    let overflowReserve = formatOverflowFooter(entries.len().max(1));

    let mut sLines: Vec<String> = Vec::new();
    let mut aLines: Vec<String> = Vec::new();
    let mut includedIds: Vec<String> = Vec::new();
    let mut omittedCount = 0usize;

    let mut sBytes = sPlaceholder.len();
    let mut sChars = jsLength(sPlaceholder);
    let mut aBytes = aPlaceholder.len();
    let mut aChars = jsLength(aPlaceholder);
    let fixedBytes = header.len() + middle.len() + tail.len();
    let fixedChars = jsLength(&header) + jsLength(middle) + jsLength(tail);

    for (idx, item) in entries.iter().enumerate() {
        let singleLine = item
            .content
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let formatted = if item.tier == "S" {
            if let Some(why) = item.why.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let cleanWhy = why.replace(['\r', '\n', '）'], " ");
                format!("- [mem_{}] {}（依据：{}）", item.id, singleLine, cleanWhy)
            } else {
                format!("- [mem_{}] {}", item.id, singleLine)
            }
        } else {
            format!("- [mem_{}] {}", item.id, singleLine)
        };
        let lineBytes = formatted.len();
        let lineChars = jsLength(&formatted);
        let (nextSBytes, nextSChars, nextABytes, nextAChars) = if item.tier == "S" {
            if sLines.is_empty() {
                (lineBytes, lineChars, aBytes, aChars)
            } else {
                (sBytes + 1 + lineBytes, sChars + 1 + lineChars, aBytes, aChars)
            }
        } else if aLines.is_empty() {
            (sBytes, sChars, lineBytes, lineChars)
        } else {
            (sBytes, sChars, aBytes + 1 + lineBytes, aChars + 1 + lineChars)
        };

        let reserveIfMore = if omittedCount > 0 || idx + 1 < entries.len() {
            (overflowReserve.len(), jsLength(&overflowReserve))
        } else {
            (0, 0)
        };
        let totalBytes = fixedBytes + nextSBytes + nextABytes + reserveIfMore.0;
        let totalChars = fixedChars + nextSChars + nextAChars + reserveIfMore.1;
        if totalBytes <= maxArchiveBytes && totalChars <= maxArchiveChars {
            if item.tier == "S" {
                sLines.push(formatted);
            } else {
                aLines.push(formatted);
            }
            sBytes = nextSBytes;
            sChars = nextSChars;
            aBytes = nextABytes;
            aChars = nextAChars;
            includedIds.push(item.id.clone());
        } else {
            omittedCount += 1;
        }
    }

    let sBody = if sLines.is_empty() {
        sPlaceholder.to_owned()
    } else {
        sLines.join("\n")
    };
    let aBody = if aLines.is_empty() {
        aPlaceholder.to_owned()
    } else {
        aLines.join("\n")
    };
    let overflowText = formatOverflowFooter(omittedCount);
    let md = format!("{header}{sBody}{middle}{aBody}{tail}{overflowText}");
    (md, includedIds, omittedCount)
}

struct ParsedBullet {
    id: Option<String>,
    tier: &'static str,
    content: String,
    why: Option<String>,
}

struct ParsedArchive {
    botFile: Option<String>,
    clearEpoch: u64,
    l0Abstract: String,
    bullets: Vec<ParsedBullet>,
    hasOverflowMarker: bool,
}

enum ArchiveFormatError {
    ForeignScienceArchive,
    Incompatible(String),
}

impl ArchiveFormatError {
    fn intoMemoryError(self) -> MemoryError {
        match self {
            Self::ForeignScienceArchive => MemoryError::new(
                409,
                "检测到该目录存在论文工作区专属记忆档案，已禁止导入个人记忆库并保留原文件",
            ),
            Self::Incompatible(msg) => MemoryError::new(409, msg),
        }
    }
}

fn parseFrontmatter(markdown: &str) -> (Option<(Option<String>, u64)>, &str) {
    let rest = if let Some(r) = markdown.strip_prefix("---\n") {
        r
    } else if let Some(r) = markdown.strip_prefix("---\r\n") {
        r
    } else {
        return (None, markdown);
    };
    let (fmBody, body) = if let Some((fm, after)) = rest.split_once("\n---\n") {
        (fm, after)
    } else if let Some((fm, after)) = rest.split_once("\r\n---\r\n") {
        (fm, after)
    } else if let Some((fm, after)) = rest.split_once("\n---\r\n") {
        (fm, after)
    } else if let Some((fm, after)) = rest.split_once("\r\n---\n") {
        (fm, after)
    } else {
        return (None, markdown);
    };
    let mut botFile = None;
    let mut clearEpoch = 0u64;
    for line in fmBody.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("botFile:") {
            let v = val.trim().trim_matches('"');
            if !v.is_empty() {
                botFile = Some(v.to_owned());
            }
        } else if let Some(val) = trimmed.strip_prefix("clearEpoch:")
            && let Ok(n) = val.trim().parse::<u64>()
        {
            clearEpoch = n;
        }
    }
    (Some((botFile, clearEpoch)), body)
}

fn parseBulletLine(raw: &str, tier: &'static str) -> Option<ParsedBullet> {
    let rest = raw
        .trim_start()
        .strip_prefix("- ")
        .or_else(|| raw.trim_start().strip_prefix("* "))?
        .trim();
    if rest.is_empty() || rest.starts_with("（暂无") {
        return None;
    }

    let (id, mut body) = if let Some(afterPrefix) = rest.strip_prefix("[mem_")
        && let Some((rawId, rem)) = afterPrefix.split_once(']')
    {
        let cleanId = rawId.trim();
        let validId = Uuid::parse_str(cleanId).is_ok();
        (validId.then(|| cleanId.to_owned()), rem.trim())
    } else {
        (None, rest)
    };

    let mut why = None;
    if let Some(idx) = body.rfind("（依据：")
        && body.ends_with('）')
    {
        let whySlice = &body[idx + "（依据：".len()..body.len() - '）'.len_utf8()];
        let trimmedWhy = whySlice.trim();
        if !trimmedWhy.is_empty() && jsLength(trimmedWhy) <= 200 {
            why = Some(trimmedWhy.to_owned());
            body = body[..idx].trim();
        }
    }

    let cleanContent = jsTrim(body);
    if cleanContent.is_empty() {
        return None;
    }
    let clipped: String = cleanContent.chars().take(500).collect();
    Some(ParsedBullet {
        id,
        tier,
        content: clipped,
        why,
    })
}

fn parseArchiveMarkdownStrict(
    markdown: &str,
    expectedScience: bool,
    requireFrontmatter: bool,
) -> Result<ParsedArchive, ArchiveFormatError> {
    let stripped = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let (fmOpt, withoutFrontmatter) = parseFrontmatter(stripped);
    let (botFile, clearEpoch) = match fmOpt {
        Some((bf, ep)) => (bf, ep),
        None if requireFrontmatter => {
            return Err(ArchiveFormatError::Incompatible(
                "检测到非 Coda 格式的记忆档案，已保留原文件未覆盖；如需迁入记忆库，请通过 memoryImport 技能明确导入"
                    .to_owned(),
            ));
        }
        None => (None, 0),
    };
    if requireFrontmatter && botFile.is_none() {
        return Err(ArchiveFormatError::Incompatible(
            "记忆档案缺少 Coda 元数据标识（botFile），已保留原文件未覆盖；如需迁入记忆库，请通过 memoryImport 技能明确导入"
                .to_owned(),
        ));
    }
    if !expectedScience && botFile.as_deref() == Some("__science__") {
        return Err(ArchiveFormatError::ForeignScienceArchive);
    }
    if expectedScience
        && requireFrontmatter
        && botFile.as_deref() != Some("__science__")
    {
        return Err(ArchiveFormatError::Incompatible(
            "论文工作区档案标识不匹配，已保留原文件未覆盖".to_owned(),
        ));
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Abstract,
        Explicit,
        Durable,
    }

    let mut section = Section::None;
    let mut sawKnownSection = false;
    let mut abstractLines = Vec::new();
    let mut bullets = Vec::new();
    let mut hasOverflowMarker = false;

    for line in withoutFrontmatter.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with(overflowCommentPrefix) && trimmed.ends_with("-->") {
            hasOverflowMarker = true;
            continue;
        }
        if hasOverflowMarker && trimmed.starts_with(overflowQuotePrefix) {
            continue;
        }
        if trimmed.starts_with("```") {
            return Err(ArchiveFormatError::Incompatible(
                "记忆档案包含不支持的代码块结构，已保留原文件未覆盖；如需迁入自定义文档，请使用 memoryImport 技能导入"
                    .to_owned(),
            ));
        }
        if let Some(heading) = trimmed.strip_prefix("## ") {
            let h = heading.trim();
            if h.contains("L0") || h.contains("摘要") {
                section = Section::Abstract;
                sawKnownSection = true;
            } else if h.contains("S 级") || h.contains("核心规则") || h.contains("最高熵") {
                section = Section::Explicit;
                sawKnownSection = true;
            } else if h.contains("A 级") || h.contains("事实与关键决策") || h.contains("高熵") {
                section = Section::Durable;
                sawKnownSection = true;
            } else {
                return Err(ArchiveFormatError::Incompatible(format!(
                    "记忆档案包含不支持的章节「{h}」，已保留原文件未覆盖；如需迁入自定义 Markdown，请使用 memoryImport 技能导入"
                )));
            }
            continue;
        }
        if trimmed.starts_with("### ") || trimmed.starts_with("#### ") {
            return Err(ArchiveFormatError::Incompatible(
                "记忆档案包含不支持的子标题结构，已保留原文件未覆盖；如需迁入自定义 Markdown，请使用 memoryImport 技能导入"
                    .to_owned(),
            ));
        }
        if trimmed.starts_with("# ") {
            if section != Section::None {
                return Err(ArchiveFormatError::Incompatible(
                    "记忆档案包含多个顶级标题，已保留原文件未覆盖".to_owned(),
                ));
            }
            continue;
        }
        match section {
            Section::Abstract => {
                if !trimmed.starts_with("（暂无") {
                    abstractLines.push(trimmed);
                }
            }
            Section::Explicit => {
                if trimmed.starts_with("（暂无") {
                    continue;
                }
                let Some(b) = parseBulletLine(trimmed, "S") else {
                    return Err(ArchiveFormatError::Incompatible(
                        "核心规则（S 级）区块仅支持以 `- ` 或 `* ` 开头的列表项，已保留原文件未覆盖"
                            .to_owned(),
                    ));
                };
                bullets.push(b);
            }
            Section::Durable => {
                if trimmed.starts_with("（暂无") {
                    continue;
                }
                let Some(b) = parseBulletLine(trimmed, "A") else {
                    return Err(ArchiveFormatError::Incompatible(
                        "事实与关键决策（A 级）区块仅支持以 `- ` 或 `* ` 开头的列表项，已保留原文件未覆盖"
                            .to_owned(),
                    ));
                };
                bullets.push(b);
            }
            Section::None => {
                return Err(ArchiveFormatError::Incompatible(
                    "记忆档案包含位于标准章节之外的自定义段落，已保留原文件未覆盖；如需导入请使用 memoryImport 技能"
                        .to_owned(),
                ));
            }
        }
    }

    if !sawKnownSection {
        return Err(ArchiveFormatError::Incompatible(
            "记忆档案缺少标准章节（L0 摘要 / 核心规则 / 事实与关键决策），已保留原文件未覆盖"
                .to_owned(),
        ));
    }

    let l0Abstract: String = abstractLines.join(" ").chars().take(200).collect();
    Ok(ParsedArchive {
        botFile,
        clearEpoch,
        l0Abstract,
        bullets,
        hasOverflowMarker,
    })
}

pub(crate) fn parseSkillFrontmatter(markdown: &str) -> Option<(String, String, String)> {
    let body = markdown
        .strip_prefix("---\n")
        .or_else(|| markdown.strip_prefix("---\r\n"))?;
    let (yamlBody, rest) = body
        .split_once("\n---")
        .or_else(|| body.split_once("\r\n---"))?;
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    let yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(yamlBody).ok()?;
    let name = yaml.get("name")?.as_str()?.trim().to_owned();
    let description = yaml
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_owned();
    if name.is_empty() {
        return None;
    }
    let snippet: String = rest
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(220)
        .collect();
    let abstractText = if description.is_empty() {
        snippet
    } else if snippet.is_empty() {
        description.clone()
    } else {
        format!("{description} — {snippet}")
    };
    Some((name, description, abstractText))
}

pub fn listTargetSkillsFromDisk(target: &ArchiveTarget) -> MemoryResult<Vec<SessionSkillView>> {
    let Some(ref skillRoot) = target.skillDirRelPath else {
        return Ok(Vec::new());
    };
    let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
    let entries = match scoped.list(skillRoot) {
        Ok(list) => list,
        Err(e) if e.code() == "ENOENT" => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for dir in entries {
        if dir.kind != FileKind::Directory {
            continue;
        }
        let slug = dir.name;
        let relPath = format!("{skillRoot}/{slug}/SKILL.md");
        let Ok(bytes) = scoped.read(&relPath, 256 * 1024) else {
            continue;
        };
        let content = String::from_utf8_lossy(&bytes).into_owned();
        let Some((name, description, _)) = parseSkillFrontmatter(&content) else {
            continue;
        };
        let absPath = target
            .rootDir
            .join(skillRoot)
            .join(&slug)
            .join("SKILL.md");
        let displayRel = if skillRoot.starts_with(".memory/") || skillRoot.starts_with(".coda/") {
            format!("{skillRoot}/{slug}/SKILL.md")
        } else {
            format!("skill/{slug}/SKILL.md")
        };
        out.push(SessionSkillView {
            slug,
            name,
            description,
            relativePath: displayRel,
            absolutePath: absPath.to_string_lossy().into_owned(),
            content,
        });
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    Ok(out)
}

pub fn listSessionSkillsFromDisk(
    botHome: &Path,
    botFile: &str,
) -> MemoryResult<Vec<SessionSkillView>> {
    listTargetSkillsFromDisk(&ArchiveTarget::botSession(botHome, botFile, ""))
}

/// 重写 `SKILL.md` YAML frontmatter 中的 `name:` 字段（保留引号与换行风格，避免重名迁移时遗漏引号或大小写差异）。
pub fn rewriteSkillFrontmatterName(markdown: &str, newName: &str) -> String {
    let (prefix, rest) = if let Some(r) = markdown.strip_prefix("---\r\n") {
        ("---\r\n", r)
    } else if let Some(r) = markdown.strip_prefix("---\n") {
        ("---\n", r)
    } else {
        return markdown.to_owned();
    };
    let (fmBody, sep, after) = if let Some((fm, a)) = rest.split_once("\r\n---") {
        (fm, "\r\n---", a)
    } else if let Some((fm, a)) = rest.split_once("\n---") {
        (fm, "\n---", a)
    } else {
        return markdown.to_owned();
    };
    let lineEnding = if prefix.ends_with("\r\n") { "\r\n" } else { "\n" };
    let mut replaced = false;
    let mut outLines = Vec::new();
    for line in fmBody.lines() {
        let trimmed = line.trim_start();
        if !replaced && trimmed.starts_with("name:") {
            let indentLen = line.len() - trimmed.len();
            let indent = &line[..indentLen];
            outLines.push(format!("{indent}name: {newName}"));
            replaced = true;
        } else {
            outLines.push(line.to_owned());
        }
    }
    if !replaced {
        outLines.insert(0, format!("name: {newName}"));
    }
    format!("{prefix}{}{sep}{after}", outLines.join(lineEnding))
}

pub fn migrateTargetSkillsToGlobal(
    target: &ArchiveTarget,
    dataRoot: &Path,
    retainSlugs: &HashSet<String>,
) -> MemoryResult<usize> {
    if target.isScience || retainSlugs.is_empty() {
        return Ok(0);
    }
    let sessionSkills = listTargetSkillsFromDisk(target)?;
    if sessionSkills.is_empty() {
        return Ok(0);
    }
    let globalScoped = ScopedFiles::openUnleased(dataRoot)?;
    let shortSuffix: String = target
        .digestKey
        .strip_prefix("workspace:ws-")
        .or_else(|| target.digestKey.strip_suffix(".jsonl"))
        .unwrap_or(&target.digestKey)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(6)
        .collect();
    let mut migrated = 0usize;
    for skill in sessionSkills {
        if !retainSlugs.contains(&skill.slug) {
            continue;
        }
        let validSlug = skill
            .slug
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase())
            && skill.slug.chars().all(|c| c.is_ascii_alphanumeric());
        if !validSlug {
            continue;
        }
        let mut targetSlug = skill.slug.clone();
        let probePath = format!("skills/{targetSlug}/SKILL.md");
        if globalScoped.stat(&probePath).is_ok() {
            targetSlug = format!(
                "{}{}",
                skill.slug,
                shortSuffix.to_ascii_uppercase().chars().next().map_or_else(
                    || "Saved".to_owned(),
                    |first| format!("{first}{}", &shortSuffix[first.len_utf8()..])
                )
            );
        }
        let destDir = format!("skills/{targetSlug}");
        let destRel = format!("{destDir}/SKILL.md");
        if globalScoped.stat(&destRel).is_ok() {
            continue;
        }
        if !globalScoped.directoryExists(&destDir)? {
            globalScoped.mkdir(&destDir, true)?;
        }
        let updatedContent = if targetSlug != skill.slug {
            rewriteSkillFrontmatterName(&skill.content, &targetSlug)
        } else {
            skill.content
        };
        if globalScoped
            .write(
                &destRel,
                updatedContent.as_bytes(),
                WriteMode::Exclusive,
                None,
            )
            .is_ok()
        {
            migrated += 1;
        }
    }
    Ok(migrated)
}

pub fn migrateSessionSkillsToGlobal(
    botHome: &Path,
    dataRoot: &Path,
    botFile: &str,
    retainSlugs: &HashSet<String>,
) -> MemoryResult<usize> {
    migrateTargetSkillsToGlobal(
        &ArchiveTarget::botSession(botHome, botFile, ""),
        dataRoot,
        retainSlugs,
    )
}

pub(super) fn archiveConflictError() -> MemoryError {
    MemoryError::new(409, "记忆档案已被其他操作修改，请先刷新加载最新内容")
}

pub(super) fn openArchiveLocked(
    target: &ArchiveTarget,
    writeAccess: bool,
) -> MemoryResult<(WriteGuard, ScopedFiles)> {
    if writeAccess && target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }
    let canonRoot = coda_core::path::canonicalizePath(&target.rootDir)?;
    let parts: Vec<&str> = target
        .archiveRelPath
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    // 锁住档案父目录（如 `.memory`、`cd-xxx/.memory` 或 `.coda/science/memories`），
    // 确保同作用域内首次 `mkdir(parentDir)` 与排他写入 `MEMORY.md` 均被外层写锁覆盖，避免 WriteQueue::classifyScope 报 Busy。
    let lockParts = if parts.len() > 1 {
        &parts[..parts.len() - 1]
    } else {
        &parts[..]
    };
    let archiveLockKey = PathKey::resolve(&canonRoot)?.joinParts(lockParts);
    let scopeId = Uuid::new_v4().to_string();
    let guard = WriteQueue::global().acquireLocal(
        std::slice::from_ref(&archiveLockKey),
        LockKind::Write,
        false,
        Some(&scopeId),
        Some(archiveLockWait),
    )?;
    if writeAccess && target.requiresWorkspaceLease() {
        target.assertWriteLease()?;
    }
    let scoped = if writeAccess
        && target.requiresWorkspaceLease()
        && let Some(ref client) = target.leaseClient
    {
        Leases::open(&canonRoot, client)?.scopeInQueue("", Some(&scopeId))?
    } else {
        ScopedFiles::openUnleasedScoped(&canonRoot, &scopeId)?
    };
    Ok((guard, scoped))
}

pub(super) fn readArchiveDiskBytes(scoped: &ScopedFiles, relPath: &str) -> MemoryResult<Option<Vec<u8>>> {
    match scoped.read(relPath, maxArchiveReadBytes) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn writeArchiveFileLocked(
    scoped: &ScopedFiles,
    target: &ArchiveTarget,
    markdown: &str,
    prevHash: Option<&[u8; 32]>,
) -> MemoryResult<()> {
    if target.autoGitExclude {
        ensureGitExclude(&target.rootDir, target.isScience);
    }
    if let Some((parentDir, _)) = target.archiveRelPath.rsplit_once('/')
        && !scoped.directoryExists(parentDir)?
    {
        scoped.mkdir(parentDir, true)?;
    }
    let mode = if prevHash.is_some() {
        WriteMode::Atomic
    } else {
        WriteMode::Exclusive
    };
    scoped
        .write(&target.archiveRelPath, markdown.as_bytes(), mode, prevHash)
        .map_err(|err| {
            if matches!(err.code(), "EEXIST" | "ESTALE") {
                archiveConflictError()
            } else if matches!(err, StorageError::Lost | StorageError::Held) {
                MemoryError::new(409, "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目")
            } else {
                err.into()
            }
        })
}

/// 将旧版落在 `<paperWorkspace>/.memory/MEMORY.md`（且元数据确认为 `botFile: __science__`）的论文记忆档案
/// 一次性迁移至隔离路径 `.coda/science/memories/MEMORY.md`，不触碰非论文归属的用户自定义文件。
fn migrateLegacyScienceArchiveIfPresent(target: &ArchiveTarget) {
    if !target.isScience {
        return;
    }
    if target.assertWriteLease().is_err() {
        return;
    }
    let Ok(unleased) = ScopedFiles::openUnleased(&target.rootDir) else {
        return;
    };
    if unleased.stat(&target.archiveRelPath).is_ok() {
        return;
    }
    let Ok(legacyBytes) = unleased.read(".memory/MEMORY.md", maxArchiveReadBytes) else {
        return;
    };
    let legacyText = String::from_utf8_lossy(&legacyBytes);
    let Ok(parsed) = parseArchiveMarkdownStrict(&legacyText, true, true) else {
        return;
    };
    if parsed.botFile.as_deref() != Some("__science__") {
        return;
    }
    let Ok((_guard, scoped)) = openArchiveLocked(target, true) else {
        return;
    };
    if scoped.stat(&target.archiveRelPath).is_ok() {
        return;
    }
    if writeArchiveFileLocked(&scoped, target, &legacyText, None).is_ok()
        && let Ok(skillEntries) = unleased.list(".memory/skill")
    {
        for dir in skillEntries {
            if dir.kind != FileKind::Directory {
                continue;
            }
            let slug = dir.name;
            let srcRel = format!(".memory/skill/{slug}/SKILL.md");
            let dstDir = format!(".coda/science/memories/skill/{slug}");
            let dstRel = format!("{dstDir}/SKILL.md");
            if let Ok(bytes) = unleased.read(&srcRel, 256 * 1024)
                && scoped.stat(&dstRel).is_err()
            {
                if !scoped.directoryExists(&dstDir).unwrap_or(false) {
                    let _ = scoped.mkdir(&dstDir, true);
                }
                let _ = scoped.write(&dstRel, &bytes, WriteMode::Exclusive, None);
            }
        }
    }
}

fn readExportedIdsSet(db: &Connection, digestKey: &str) -> MemoryResult<Option<HashSet<String>>> {
    let raw: Option<Option<String>> = db
        .query_row(
            "select exportedIds from sessionDigests where botFile = ?",
            [digestKey],
            |r| r.get(0),
        )
        .optional()?;
    let Some(Some(jsonText)) = raw else {
        return Ok(None);
    };
    let parsed: Vec<String> = serde_json::from_str(&jsonText).unwrap_or_default();
    Ok(Some(parsed.into_iter().collect()))
}

fn storedLabelFor(target: &ArchiveTarget, effectiveName: &str) -> String {
    if target.digestKey.starts_with("workspace:")
        && !effectiveName.is_empty()
        && !effectiveName.starts_with("工程「")
    {
        format!("工程「{effectiveName}」")
    } else {
        effectiveName.to_owned()
    }
}

fn applyParsedToTx(
    tx: &rusqlite::Transaction<'_>,
    target: &ArchiveTarget,
    parsed: &ParsedArchive,
) -> MemoryResult<()> {
    let writerName = if target.displayName.is_empty() {
        "主人"
    } else {
        target.displayName.as_str()
    };
    let storedLabel = storedLabelFor(target, &target.displayName);
    let existing = MemoryStore::listScopeActive(tx, &target.scope)?;
    let existingMap: HashMap<String, MemoryEntry> = existing
        .iter()
        .cloned()
        .map(|r| (r.id.clone(), r))
        .collect();
    let exportedFilter = readExportedIdsSet(tx, &target.digestKey)?;
    // 文件同时包含条目和摘要。原样保留的旧摘要不能覆盖下方条目变更引起的失效。
    let digest = MemoryStore::readDigestRow(tx, &target.digestKey)?;
    if digest.as_ref().is_some_and(|d| d.archiveStale)
        || store::readTargetClearedEpoch(tx, &target.digestKey)?
            .is_some_and(|epoch| parsed.clearEpoch < epoch)
    {
        return Err(archiveConflictError());
    }
    let previousAbstract = digest.map(|d| {
        d.l0Abstract
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(200)
            .collect::<String>()
    });
    let mut keptIds = HashSet::new();

    for bullet in &parsed.bullets {
        if let Some(ref id) = bullet.id
            && let Some(old) = existingMap.get(id)
        {
            keptIds.insert(id.clone());
            let whyChanged = bullet.why.as_deref() != old.why.as_deref();
            if old.content != bullet.content || old.tier != bullet.tier || whyChanged {
                store::invalidateDigest(tx, &target.scope)?;
                if old.content != bullet.content {
                    let terms = searchTerms(&bullet.content).join(" ");
                    tx.execute(
                        "update memories set content = ?, terms = ?, tier = ?, why = ?, embedding = null, embeddingModel = null, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
                        params![bullet.content, terms, bullet.tier, bullet.why, id],
                    )?;
                } else {
                    tx.execute(
                        "update memories set tier = ?, why = ?, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
                        params![bullet.tier, bullet.why, id],
                    )?;
                }
            }
        } else {
            if let Some(id) = &bullet.id
                && tx.query_row(
                    "select exists(select 1 from memories where id = ? and scope = ? and invalidAt is not null)",
                    params![id, target.scope],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(archiveConflictError());
            }
            let why = if bullet.tier == "S" {
                Some(bullet.why.as_deref().unwrap_or("用户在记忆档案中设定"))
            } else {
                bullet.why.as_deref()
            };
            let created = store::addWithMeta(
                tx,
                &target.scope,
                false,
                HighTierMeta {
                    tier: bullet.tier,
                    kind: if bullet.tier == "S" { "rule" } else { "fact" },
                    why,
                },
                MemoryWrite {
                    writer: writerName,
                    speaker: Some("主人"),
                    source: target.sourceTag.as_deref(),
                    content: &bullet.content,
                },
                None,
            )?;
            keptIds.insert(created.id);
        }
    }

    for old in &existing {
        if old.pinned || keptIds.contains(&old.id) {
            continue;
        }
        // 档案超容量被截断时，只失效曾展示在档案中的被删条目，完整保留未展开的溢出条目。
        if let Some(ref exportedSet) = exportedFilter {
            if !exportedSet.contains(&old.id) {
                continue;
            }
        } else if parsed.hasOverflowMarker {
            continue;
        }
        store::invalidate(
            tx,
            &old.id,
            std::slice::from_ref(&target.scope),
            "用户编辑记忆档案移除",
        )?;
    }

    if previousAbstract.as_deref() != Some(parsed.l0Abstract.as_str())
        && (!keptIds.is_empty() || !MemoryStore::listScopeActive(tx, &target.scope)?.is_empty())
    {
        tx.execute(
            "insert into sessionDigests (botFile, botName, l0Abstract, embedding, embeddingModel) values (?, ?, ?, null, null) on conflict(botFile) do update set botName = case when excluded.botName != '' then excluded.botName else sessionDigests.botName end, l0Abstract = excluded.l0Abstract, embedding = null, embeddingModel = null",
            params![target.digestKey, storedLabel, parsed.l0Abstract],
        )?;
    }
    Ok(())
}

pub(super) fn renderAndWriteInTx(
    tx: &rusqlite::Transaction<'_>,
    scoped: &ScopedFiles,
    target: &ArchiveTarget,
    prevHash: Option<&[u8; 32]>,
) -> MemoryResult<(String, String)> {
    let digestRow = MemoryStore::readDigestRow(tx, &target.digestKey)?;
    let l0 = digestRow.as_ref().map_or("", |d| d.l0Abstract.as_str());
    let cons = digestRow
        .as_ref()
        .and_then(|d| d.consolidatedAt.as_deref());
    let effectiveName = if !target.displayName.is_empty() {
        target.displayName.as_str()
    } else {
        digestRow.as_ref().map_or("", |d| d.botName.as_str())
    };
    let clearEpoch = store::readClearEpoch(tx)?;
    let entries = MemoryStore::listScopeActive(tx, &target.scope)?;
    let (markdown, includedIds, omittedCount) =
        renderArchiveMarkdown(target, effectiveName, l0, cons, clearEpoch, &entries);
    writeArchiveFileLocked(scoped, target, &markdown, prevHash)?;
    let rev = hexHash(markdown.as_bytes());
    let exportedJson = if omittedCount > 0 {
        Some(serde_json::json!(includedIds).to_string())
    } else {
        None
    };
    let storedLabel = storedLabelFor(target, effectiveName);
    tx.execute(
        "insert into sessionDigests (botFile, botName, fileSha256, exportedIds) values (?, ?, ?, ?) on conflict(botFile) do update set botName = case when excluded.botName != '' then excluded.botName else sessionDigests.botName end, fileSha256 = excluded.fileSha256, exportedIds = excluded.exportedIds, archiveStale = 0",
        params![target.digestKey, storedLabel, rev, exportedJson],
    )?;
    Ok((markdown, rev))
}

pub(super) fn verifyAndRenderArchiveInTx(
    tx: &rusqlite::Transaction<'_>,
    scoped: &ScopedFiles,
    target: &ArchiveTarget,
    prevBytes: Option<&[u8]>,
    allowSkipNonCoda: bool,
) -> MemoryResult<Option<(String, String)>> {
    let prevHash = prevBytes.map(bytesHash);
    let prevRev = prevBytes.map(hexHash);
    let digestRow = MemoryStore::readDigestRow(tx, &target.digestKey)?;
    let knownRev = digestRow.as_ref().map_or("", |d| d.fileSha256.as_str());

    if let Some(bytes) = prevBytes {
        if !knownRev.is_empty() && prevRev.as_deref() != Some(knownRev) {
            return Err(archiveConflictError());
        }
        if knownRev.is_empty() {
            let text = String::from_utf8_lossy(bytes);
            if let Err(fmtErr) = parseArchiveMarkdownStrict(&text, target.isScience, true) {
                if allowSkipNonCoda {
                    return Ok(None);
                }
                return Err(fmtErr.intoMemoryError());
            }
        }
    }

    let rendered = renderAndWriteInTx(tx, scoped, target, prevHash.as_ref())?;
    Ok(Some(rendered))
}

impl MemoryStore {
    /// 登记已打开过的 Harness / Work 工程工作区，供周期睡眠整理器与设置总览发现并回写 `.memory/MEMORY.md`。
    /// 识别为 Coda for Science 论文工作区时拒绝登记，严防论文私有记忆泄漏至个人记忆库。
    pub fn registerWorkspace(&self, wsId: &str, workspaceDir: &Path, displayName: &str) {
        if isScienceWorkspaceDir(workspaceDir) {
            return;
        }
        let Ok(scoped) = ScopedFiles::openUnleased(&self.memoryDir) else {
            return;
        };
        let mut list: Vec<WorkspaceRegistryEntry> = scoped
            .read(workspacesRegistryFile, 256 * 1024)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let dirStr = workspaceDir.to_string_lossy().into_owned();
        let nowIso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        if let Some(existing) = list.iter_mut().find(|item| item.wsId == wsId) {
            if existing.directory == dirStr && existing.name == displayName {
                return;
            }
            existing.directory = dirStr;
            if !displayName.is_empty() {
                existing.name = displayName.to_owned();
            }
            existing.updatedAt = nowIso;
        } else {
            list.push(WorkspaceRegistryEntry {
                wsId: wsId.to_owned(),
                directory: dirStr,
                name: displayName.to_owned(),
                updatedAt: nowIso,
            });
        }
        if list.len() > 200 {
            list.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
            list.truncate(200);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
            let mode = if scoped.stat(workspacesRegistryFile).is_ok() {
                WriteMode::Atomic
            } else {
                WriteMode::Exclusive
            };
            let _ = scoped.write(workspacesRegistryFile, &bytes, mode, None);
        }
    }

    pub fn listRegisteredWorkspaces(&self) -> Vec<(String, PathBuf, String)> {
        let Ok(scoped) = ScopedFiles::openUnleased(&self.memoryDir) else {
            return Vec::new();
        };
        let list: Vec<WorkspaceRegistryEntry> = scoped
            .read(workspacesRegistryFile, 256 * 1024)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        list.into_iter()
            .filter_map(|item| {
                let p = PathBuf::from(&item.directory);
                (p.is_dir() && !isScienceWorkspaceDir(&p)).then_some((item.wsId, p, item.name))
            })
            .collect()
    }

    pub fn resolveWorkspaceArchiveTarget(&self, wsIdOrScope: &str) -> Option<ArchiveTarget> {
        let wsId = wsIdOrScope.strip_prefix("workspace:").unwrap_or(wsIdOrScope);
        self.listRegisteredWorkspaces()
            .into_iter()
            .find(|(id, _, _)| id == wsId)
            .map(|(id, dir, name)| ArchiveTarget::harnessWorkspace(&dir, &id, &name))
    }

    /// 清空全部数据库记录并按本机清空时已知目标记录清空版本（`clearedTargets`），
    /// 同时尽力移除本机可访问且确认为 Coda 格式的 Bot / 共享 / Harness 旧档案，
    /// 既防止已清空的旧档案在重新打开时静默回灌，又保留之后首次从其他设备带来的外部工程档案。
    pub fn clearAllMemoriesAndArchives(
        &self,
        botHome: Option<&Path>,
        leaseClient: Option<&str>,
    ) -> MemoryResult<usize> {
        let mut targets: Vec<ArchiveTarget> = Vec::new();
        let mut knownTargets: Vec<String> = vec!["__shared__".to_owned()];
        if let Some(home) = botHome {
            targets.push(ArchiveTarget::sharedOwner(home));
            let sessionsDir = home.join(".agent").join("sessions");
            if let Ok(entries) = fs::read_dir(&sessionsDir) {
                for entry in entries.flatten() {
                    if entry.file_type().is_ok_and(|t| t.is_file())
                        && let Ok(name) = entry.file_name().into_string()
                        && name.ends_with(".jsonl")
                    {
                        knownTargets.push(name);
                    }
                }
            }
            if let Ok(entries) = fs::read_dir(home) {
                for entry in entries.flatten() {
                    if let Ok(meta) = entry.metadata()
                        && meta.is_dir()
                        && let Ok(name) = entry.file_name().into_string()
                        && crate::botIdentity::isBotStoreId(&name)
                    {
                        let rel = format!("{name}/.memory/MEMORY.md");
                        let fullPath = home.join(&rel);
                        if isRegularFile(&fullPath) {
                            let parsedKey = readSmallRegularText(&fullPath, maxArchiveReadBytes as u64)
                                .and_then(|text| parseArchiveMarkdownStrict(&text, false, true).ok())
                                .and_then(|p| p.botFile);
                            let digestKey = parsedKey.unwrap_or_else(|| name.clone());
                            knownTargets.push(digestKey.clone());
                            targets.push(ArchiveTarget {
                                scope: format!("agent:{digestKey}"),
                                digestKey,
                                displayName: String::new(),
                                rootDir: home.to_path_buf(),
                                archiveRelPath: rel,
                                skillDirRelPath: None,
                                sourceTag: None,
                                autoGitExclude: false,
                                isScience: false,
                                leaseClient: None,
                            });
                        }
                    }
                }
            }
        }
        for (wsId, wsDir, wsName) in self.listRegisteredWorkspaces() {
            knownTargets.push(format!("workspace:{wsId}"));
            targets.push(
                ArchiveTarget::harnessWorkspace(&wsDir, &wsId, &wsName)
                    .withLease(leaseClient.map(str::to_owned)),
            );
        }

        let (removed, newEpoch) = self.clearMemoriesWithTargets(&knownTargets)?;

        for target in targets {
            let Ok((_guard, scoped)) = openArchiveLocked(&target, true) else {
                continue;
            };
            let Ok(Some(bytes)) = readArchiveDiskBytes(&scoped, &target.archiveRelPath) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            if let Ok(parsed) = parseArchiveMarkdownStrict(&text, false, true)
                && parsed.clearEpoch < newEpoch
            {
                let _ = scoped.remove(&target.archiveRelPath, false);
            }
        }
        Ok(removed)
    }

    /// 查找指定条目的所属作用域（供管理接口在变更前校验工作区写租约）。
    pub fn entryScope(&self, id: &str) -> MemoryResult<Option<String>> {
        let state = self.lock()?;
        if let Some(scope) = state
            .db()?
            .query_row(
                "select scope from memories where id = ? and invalidAt is null",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(Some(scope));
        }
        let ephScope: Option<String> = state
            .ephDb()?
            .query_row(
                "select scope from ephemeralMemories where id = ?",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(ephScope)
    }

    /// 顺着「更新」留下的后继编号找到条目当前有效的编号：仍有效返回自身，被更新过返回最新一条，已删除或已失效返回 None。
    pub fn currentEntryId(&self, id: &str) -> MemoryResult<Option<String>> {
        let state = self.lock()?;
        let db = state.db()?;
        let mut current = id.to_owned();
        for _ in 0..32 {
            let row: Option<(bool, Option<String>)> = db
                .query_row(
                    "select invalidAt is null, supersededBy from memories where id = ?",
                    [&current],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match row {
                Some((true, _)) => return Ok(Some(current)),
                Some((false, Some(next))) if !next.is_empty() && next != current => current = next,
                Some(_) => return Ok(None),
                None => {
                    let ephemeral = state
                        .ephDb()?
                        .query_row(
                            "select 1 from ephemeralMemories where id = ?",
                            [&current],
                            |_| Ok(()),
                        )
                        .optional()?;
                    return Ok(ephemeral.map(|()| current));
                }
            }
        }
        // 链太长时先不下结论（保留授权），下次再对。
        Err(MemoryError::new(409, "记忆条目的更新链过长"))
    }

    pub(crate) fn readDigestRow(db: &Connection, digestKey: &str) -> MemoryResult<Option<SessionDigest>> {
        db.query_row(
            "select botFile, botName, l0Abstract, fileSha256, dirtySince, consolidatedAt, archiveStale from sessionDigests where botFile = ?",
            [digestKey],
            |r| {
                Ok(SessionDigest {
                    botFile: r.get(0)?,
                    botName: r.get(1)?,
                    l0Abstract: r.get(2)?,
                    fileSha256: r.get(3)?,
                    dirtySince: r.get(4)?,
                    consolidatedAt: r.get(5)?,
                    archiveStale: r.get(6)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub(crate) fn listScopeActive(db: &Connection, scope: &str) -> MemoryResult<Vec<MemoryEntry>> {
        let sql = format!(
            "select {} from memories m where m.scope = ? and m.invalidAt is null order by case when m.tier = 'S' then 0 else 1 end, m.createdAt asc",
            store::columns
        );
        let mut stmt = db.prepare(&sql)?;
        let rows = stmt
            .query_map([scope], store::entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 读取指定作用域当前 L0 摘要（供工作区或科研对话注入上下文）。
    pub fn digestAbstract(&self, digestKey: &str) -> MemoryResult<Option<String>> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        Ok(Self::readDigestRow(state.db()?, digestKey)?
            .map(|d| d.l0Abstract)
            .filter(|s| !s.trim().is_empty()))
    }

    /// 将目标作用域的当前高熵条目与 L0 摘要在写锁与事务内导出写回磁盘；
    /// 检测到外部修改、非 Coda 文件、租约失效或 `ESTALE`/`EEXIST` 时返回 409，绝不覆盖他人或用户改动。
    pub fn exportTargetArchive(&self, target: &ArchiveTarget) -> MemoryResult<(String, String)> {
        if !target.isScience && target.autoGitExclude && isScienceWorkspaceDir(&target.rootDir) {
            return Err(MemoryError::new(
                403,
                "该目录为论文工作区，请在 Coda for Science 中管理其垂直隔离记忆",
            ));
        }
        if target.isScience {
            migrateLegacyScienceArchiveIfPresent(target);
        }
        let (_guard, scoped) = openArchiveLocked(target, true)?;
        let prevBytes = readArchiveDiskBytes(&scoped, &target.archiveRelPath)?;
        let prevHash = prevBytes.as_deref().map(bytesHash);
        let prevRev = prevBytes.as_deref().map(hexHash);

        let mut state = self.lock()?;
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let digestRow = Self::readDigestRow(&tx, &target.digestKey)?;
        let knownRev = digestRow.as_ref().map_or("", |d| d.fileSha256.as_str());

        if let Some(ref bytes) = prevBytes {
            if !knownRev.is_empty() && prevRev.as_deref() != Some(knownRev) {
                return Err(archiveConflictError());
            }
            if knownRev.is_empty() {
                let text = String::from_utf8_lossy(bytes);
                if let Err(fmtErr) = parseArchiveMarkdownStrict(&text, target.isScience, true) {
                    return Err(fmtErr.intoMemoryError());
                }
            }
        }

        let (markdown, rev) = renderAndWriteInTx(&tx, &scoped, target, prevHash.as_ref())?;
        tx.commit()?;
        Ok((markdown, rev))
    }

    pub fn exportArchiveToDisk(
        &self,
        botHome: &Path,
        botFile: Option<&str>,
        botName: &str,
    ) -> MemoryResult<(String, String)> {
        let target = match botFile {
            Some(file) if file != "__shared__" => ArchiveTarget::botSession(botHome, file, botName),
            _ => ArchiveTarget::sharedOwner(botHome),
        };
        self.exportTargetArchive(&target)
    }

    fn reconcileTargetLocked(
        &self,
        target: &ArchiveTarget,
        createIfMissing: bool,
    ) -> MemoryResult<Option<(String, String)>> {
        if !target.isScience && target.autoGitExclude && isScienceWorkspaceDir(&target.rootDir) {
            return if createIfMissing {
                Err(MemoryError::new(
                    403,
                    "该目录为论文工作区，请在 Coda for Science 中管理其垂直隔离记忆",
                ))
            } else {
                Ok(None)
            };
        }
        if target.isScience {
            migrateLegacyScienceArchiveIfPresent(target);
        }
        if !createIfMissing {
            let unleased = ScopedFiles::openUnleased(&target.rootDir)?;
            if unleased.stat(&target.archiveRelPath).is_err() {
                return Ok(None);
            }
            if target.requiresWorkspaceLease() && target.assertWriteLease().is_err() {
                return Ok(None);
            }
        }

        let (_guard, scoped) = openArchiveLocked(target, true)?;
        let diskBytes = readArchiveDiskBytes(&scoped, &target.archiveRelPath)?;

        let mut state = self.lock()?;
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let Some(bytes) = diskBytes else {
            if !createIfMissing {
                return Ok(None);
            }
            let (md, rev) = renderAndWriteInTx(&tx, &scoped, target, None)?;
            tx.commit()?;
            return Ok(Some((md, rev)));
        };

        let diskHash = bytesHash(&bytes);
        let diskRev = hexHash(&bytes);
        let digest = Self::readDigestRow(&tx, &target.digestKey)?;
        if let Some(digest) = digest.filter(|d| d.fileSha256 == diskRev) {
            if digest.archiveStale {
                let rendered = renderAndWriteInTx(&tx, &scoped, target, Some(&diskHash))?;
                tx.commit()?;
                return Ok(Some(rendered));
            }
            if target.autoGitExclude {
                ensureGitExclude(&target.rootDir, target.isScience);
            }
            return Ok(Some((String::from_utf8_lossy(&bytes).into_owned(), diskRev)));
        }

        let diskText = String::from_utf8_lossy(&bytes);
        if jsLength(&diskText) > maxArchiveChars {
            return Err(MemoryError::new(413, "记忆档案不能超过 40000 个字符"));
        }
        let parsed = match parseArchiveMarkdownStrict(&diskText, target.isScience, true) {
            Ok(p) => p,
            Err(fmtErr) => {
                // 非 Coda 格式或含不支持结构时绝不覆盖原文件，保留原文交由用户显式导入。
                return if createIfMissing {
                    Err(fmtErr.intoMemoryError())
                } else {
                    Ok(None)
                };
            }
        };

        if !target.isScience
            && let Some(targetClearedEpoch) =
                store::readTargetClearedEpoch(&tx, &target.digestKey)?
            && parsed.clearEpoch < targetClearedEpoch
        {
            // 仅对本机清空时已记录在册的目标阻止早于其清空版本的旧档案回灌，
            // 首次从其他设备打开的新工程不在 clearedTargets 中，完整保留并导入其有效档案。
            let (md, rev) = renderAndWriteInTx(&tx, &scoped, target, Some(&diskHash))?;
            tx.commit()?;
            return Ok(Some((md, rev)));
        }

        applyParsedToTx(&tx, target, &parsed)?;
        let (md, rev) = renderAndWriteInTx(&tx, &scoped, target, Some(&diskHash))?;
        tx.commit()?;
        Ok(Some((md, rev)))
    }

    /// 仅当磁盘档案已存在且符合 Coda 档案格式时做反向对齐（不在只读进入新工程时提前创建空目录，也绝不覆盖非 Coda 原文）。
    pub fn reconcileTargetIfPresent(&self, target: &ArchiveTarget) -> MemoryResult<()> {
        let _ = self.reconcileTargetLocked(target, false)?;
        Ok(())
    }

    /// 检查磁盘档案是否被外部修改；不存在时导出初始模板。
    pub fn reconcileTargetArchive(&self, target: &ArchiveTarget) -> MemoryResult<(String, String)> {
        self.reconcileTargetLocked(target, true)?
            .ok_or_else(|| MemoryError::new(500, "同步记忆档案失败"))
    }

    pub fn reconcileArchiveFromDisk(
        &self,
        botHome: &Path,
        botFile: Option<&str>,
        botName: &str,
    ) -> MemoryResult<(String, String)> {
        let target = match botFile {
            Some(file) if file != "__shared__" => ArchiveTarget::botSession(botHome, file, botName),
            _ => ArchiveTarget::sharedOwner(botHome),
        };
        self.reconcileTargetArchive(&target)
    }

    pub fn syncSkillIndexForTarget(
        &self,
        target: &ArchiveTarget,
    ) -> MemoryResult<Vec<SessionSkillView>> {
        let skills = listTargetSkillsFromDisk(target)?;
        let mut state = self.lock()?;
        self.assertWorkspaceLease(target.leaseClient.as_deref())?;
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut activeIds = HashSet::new();
        for skill in &skills {
            let id = format!("target:{}:{}", target.digestKey, skill.slug);
            activeIds.insert(id.clone());
            let hash = hexHash(skill.content.as_bytes());
            let existingHash: Option<String> = tx
                .query_row(
                    "select fileSha256 from skillIndex where id = ?",
                    [&id],
                    |r| r.get(0),
                )
                .optional()?;
            if existingHash.as_deref() != Some(hash.as_str()) {
                let abstractText = parseSkillFrontmatter(&skill.content)
                    .map(|(_, _, abs)| abs)
                    .unwrap_or_else(|| skill.description.clone());
                let terms = searchTerms(&format!("{} {}", skill.name, abstractText)).join(" ");
                let skillPathForIndex = if target.digestKey.starts_with("workspace:") {
                    skill.absolutePath.as_str()
                } else {
                    skill.relativePath.as_str()
                };
                tx.execute(
                    "insert into skillIndex (id, botFile, skillName, skillPath, abstractText, terms, fileSha256, updatedAt, embedding, embeddingModel) values (?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now'), null, null) on conflict(id) do update set skillName = excluded.skillName, skillPath = excluded.skillPath, abstractText = excluded.abstractText, terms = excluded.terms, fileSha256 = excluded.fileSha256, updatedAt = excluded.updatedAt, embedding = null, embeddingModel = null",
                    params![
                        id,
                        target.digestKey,
                        skill.name,
                        skillPathForIndex,
                        abstractText,
                        terms,
                        hash,
                    ],
                )?;
            }
        }
        let stale: Vec<String> = {
            let mut stmt = tx.prepare("select id from skillIndex where botFile = ?")?;
            stmt.query_map([&target.digestKey], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|id| !activeIds.contains(id))
                .collect()
        };
        if !stale.is_empty() {
            tx.execute(
                "delete from skillIndex where id in (select value from json_each(?))",
                [serde_json::json!(stale).to_string()],
            )?;
        }
        tx.commit()?;
        Ok(skills)
    }

    pub fn syncSkillIndexForSession(
        &self,
        botHome: &Path,
        botFile: &str,
    ) -> MemoryResult<Vec<SessionSkillView>> {
        self.syncSkillIndexForTarget(&ArchiveTarget::botSession(botHome, botFile, ""))
    }

    /// 读取任意目标（Bot 会话 / Harness 工作区 / Science 论文工作区）的完整记忆卡片视图；
    /// 对尚未产生任何记忆的新工作区不提前落盘空目录，首次返回的 `revision` 统一为 `emptyArchiveRevision`（64 位十六进制空内容哈希）。
    pub fn readTargetMemoryView(&self, target: &ArchiveTarget) -> MemoryResult<Value> {
        if !target.isScience && target.autoGitExclude && isScienceWorkspaceDir(&target.rootDir) {
            return Err(MemoryError::new(
                403,
                "该目录为论文工作区，请在 Coda for Science 中管理其垂直隔离记忆",
            ));
        }
        if target.isScience {
            migrateLegacyScienceArchiveIfPresent(target);
        }
        let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
        let diskExists = scoped.stat(&target.archiveRelPath).is_ok();
        let (hasEntries, clearEpoch, archiveStale, clearedAt) = {
            let state = self.lock()?;
            let db = state.db()?;
            let digest = Self::readDigestRow(db, &target.digestKey)?;
            let has = !Self::listScopeActive(db, &target.scope)?.is_empty()
                || digest.as_ref().is_some_and(|d| !d.l0Abstract.is_empty());
            (
                has,
                store::readClearEpoch(db)?,
                digest.is_some_and(|d| d.archiveStale),
                store::readTargetClearedEpoch(db, &target.digestKey)?,
            )
        };

        let (content, revision) = if diskExists || hasEntries || (!target.autoGitExclude) {
            if target.requiresWorkspaceLease() && target.assertWriteLease().is_err() {
                // 工作区当前被他端占用时仅返回只读视图，不写磁盘也不反向改写库。
                if !archiveStale
                    && let Some(bytes) = readArchiveDiskBytes(&scoped, &target.archiveRelPath)?
                    && clearedAt.is_none_or(|epoch| {
                        parseArchiveMarkdownStrict(&String::from_utf8_lossy(&bytes), target.isScience, true)
                            .is_ok_and(|parsed| parsed.clearEpoch >= epoch)
                    })
                {
                    (
                        String::from_utf8_lossy(&bytes).into_owned(),
                        hexHash(&bytes),
                    )
                } else {
                    let state = self.lock()?;
                    let db = state.db()?;
                    let digest = Self::readDigestRow(db, &target.digestKey)?;
                    let entries = Self::listScopeActive(db, &target.scope)?;
                    let (md, _, _) = renderArchiveMarkdown(
                        target,
                        &target.displayName,
                        digest.as_ref().map_or("", |d| d.l0Abstract.as_str()),
                        digest.as_ref().and_then(|d| d.consolidatedAt.as_deref()),
                        clearEpoch,
                        &entries,
                    );
                    (md, emptyArchiveRevision.to_owned())
                }
            } else {
                self.reconcileTargetArchive(target)?
            }
        } else {
            let state = self.lock()?;
            let digest = Self::readDigestRow(state.db()?, &target.digestKey)?;
            let (md, _, _) = renderArchiveMarkdown(
                target,
                &target.displayName,
                digest.as_ref().map_or("", |d| d.l0Abstract.as_str()),
                digest.as_ref().and_then(|d| d.consolidatedAt.as_deref()),
                clearEpoch,
                &[],
            );
            (md, emptyArchiveRevision.to_owned())
        };

        let skills = if target.requiresWorkspaceLease() && target.assertWriteLease().is_err() {
            listTargetSkillsFromDisk(target)?
        } else {
            self.syncSkillIndexForTarget(target)?
        };
        let absPath = target.rootDir.join(&target.archiveRelPath);

        let state = self.lock()?;
        let digest = Self::readDigestRow(state.db()?, &target.digestKey)?;
        let entries = Self::listScopeActive(state.db()?, &target.scope)?;
        let ephemeralEntries = ephemeral::listEntries(
            state.ephDb()?,
            Some(&target.scope),
            None,
            state.settings.ephemeralRetentionDays,
            50,
        )?;
        Ok(json!({
            "botFile": target.digestKey,
            "content": content,
            "revision": revision,
            "filePath": absPath.to_string_lossy(),
            "l0Abstract": digest.as_ref().map_or("", |d| d.l0Abstract.as_str()),
            "consolidatedAt": digest.as_ref().and_then(|d| d.consolidatedAt.clone()),
            "dirtySince": digest.as_ref().and_then(|d| d.dirtySince.clone()),
            "entries": entries,
            "ephemeralEntries": ephemeralEntries,
            "skills": skills,
        }))
    }

    pub fn readSessionMemoryView(
        &self,
        botHome: &Path,
        botFile: &str,
        botName: &str,
    ) -> MemoryResult<Value> {
        self.readTargetMemoryView(&ArchiveTarget::botSession(botHome, botFile, botName))
    }

    pub fn saveTargetMemoryDocument(
        &self,
        target: &ArchiveTarget,
        nextContent: &str,
        expectedRevision: &str,
    ) -> MemoryResult<Value> {
        if !target.isScience && target.autoGitExclude && isScienceWorkspaceDir(&target.rootDir) {
            return Err(MemoryError::new(
                403,
                "该目录为论文工作区，请在 Coda for Science 中管理其垂直隔离记忆",
            ));
        }
        if jsLength(nextContent) > maxArchiveChars || nextContent.len() > maxArchiveBytes {
            return Err(MemoryError::new(
                413,
                "记忆档案不能超过 40000 个字符或 150KB",
            ));
        }
        let parsed = parseArchiveMarkdownStrict(nextContent, target.isScience, false)
            .map_err(|err| match err {
                ArchiveFormatError::ForeignScienceArchive => err.intoMemoryError(),
                ArchiveFormatError::Incompatible(msg) => MemoryError::new(400, msg),
            })?;
        if target.isScience {
            migrateLegacyScienceArchiveIfPresent(target);
        }

        let expectedClean = jsTrim(expectedRevision);
        {
            let (_guard, scoped) = openArchiveLocked(target, true)?;
            let prevBytes = readArchiveDiskBytes(&scoped, &target.archiveRelPath)?;
            let prevHash = prevBytes.as_deref().map(bytesHash);
            match prevBytes.as_deref() {
                None => {
                    if !expectedClean.is_empty()
                        && !expectedClean.eq_ignore_ascii_case(emptyArchiveRevision)
                    {
                        return Err(archiveConflictError());
                    }
                }
                Some(bytes) => {
                    let currentRev = hexHash(bytes);
                    if !expectedClean.eq_ignore_ascii_case(&currentRev) {
                        return Err(archiveConflictError());
                    }
                }
            }

            let mut state = self.lock()?;
            let db = state.db.as_mut().ok_or_else(closed)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            applyParsedToTx(&tx, target, &parsed)?;
            let _ = renderAndWriteInTx(&tx, &scoped, target, prevHash.as_ref())?;
            tx.commit()?;
        }

        self.readTargetMemoryView(target)
    }

    pub fn saveSessionMemoryDocument(
        &self,
        botHome: &Path,
        botFile: &str,
        botName: &str,
        nextContent: &str,
        expectedRevision: &str,
    ) -> MemoryResult<Value> {
        self.saveTargetMemoryDocument(
            &ArchiveTarget::botSession(botHome, botFile, botName),
            nextContent,
            expectedRevision,
        )
    }

    /// 供「设置 → 记忆 → 记忆库总览」查询全局高熵、各会话/工程工作区档案摘要或临时低熵池。
    pub fn listExplorerView(
        &self,
        view: &str,
        scopeFilter: Option<&str>,
        query: Option<&str>,
        limit: usize,
    ) -> MemoryResult<Value> {
        let capped = limit.clamp(1, 200);
        let state = self.lock()?;
        let db = state.db()?;
        let q = query.map(jsTrim).filter(|s| !s.is_empty());

        match view {
            "ephemeral" => {
                let items: Vec<EphemeralEntry> = ephemeral::listEntries(
                    state.ephDb()?,
                    scopeFilter,
                    q,
                    state.settings.ephemeralRetentionDays,
                    capped,
                )?;
                Ok(json!({ "view": "ephemeral", "items": items }))
            }
            "sessions" => {
                let mut stmt = db.prepare(
                    "select botFile, botName, l0Abstract, dirtySince, consolidatedAt from sessionDigests where botFile != '__shared__' order by coalesce(consolidatedAt, dirtySince, '') desc",
                )?;
                let mut items = Vec::new();
                for row in stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                })? {
                    let (botFile, botName, l0Abstract, dirtySince, consolidatedAt) = row?;
                    if let Some(qText) = q {
                        let lower = qText.to_lowercase();
                        if !botName.to_lowercase().contains(&lower)
                            && !l0Abstract.to_lowercase().contains(&lower)
                        {
                            continue;
                        }
                    }
                    let scope = if botFile.starts_with("workspace:") {
                        botFile.clone()
                    } else {
                        format!("agent:{botFile}")
                    };
                    let count: usize = db.query_row(
                        "select count(*) from memories where scope = ? and invalidAt is null",
                        [&scope],
                        |r| r.get(0),
                    )?;
                    items.push(json!({
                        "botFile": botFile,
                        "botName": botName,
                        "l0Abstract": l0Abstract,
                        "dirtySince": dirtySince,
                        "consolidatedAt": consolidatedAt,
                        "entryCount": count,
                    }));
                    if items.len() >= capped {
                        break;
                    }
                }
                Ok(json!({ "view": "sessions", "items": items }))
            }
            _ => {
                let scopes: Vec<String> = if let Some(s) = scopeFilter.filter(|s| !s.is_empty()) {
                    vec![s.to_owned()]
                } else {
                    let mut all = vec!["owner".to_owned()];
                    let mut stmt = db.prepare(
                        "select distinct scope from memories where invalidAt is null and (scope like 'agent:%' or scope like 'workspace:%')",
                    )?;
                    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
                        all.push(row?);
                    }
                    all
                };
                let rows = if let Some(qText) = q {
                    search::keywordRows(db, &scopes, qText, capped)?
                } else {
                    let sql = format!(
                        "select {} from memories m where m.invalidAt is null and m.scope in (select value from json_each(?)) order by case when m.tier = 'S' then 0 else 1 end, m.updatedAt desc limit ?",
                        store::columns
                    );
                    db.prepare(&sql)?
                        .query_map(
                            params![serde_json::json!(scopes).to_string(), capped as i64],
                            store::entry,
                        )?
                        .collect::<Result<Vec<_>, _>>()?
                };
                Ok(json!({ "view": "high", "items": rows }))
            }
        }
    }

    /// 人工星标切换（`B → S/A` 跨库提拔、`A ↔ S` 切换）、单条内容编辑或单条删除；
    /// 传入 `archiveTarget` 时在写锁与同一 SQLite 事务内同步导出磁盘档案，避免租约/并发写冲突导致库与磁盘分裂。
    #[allow(clippy::too_many_arguments)]
    pub fn mutateEntryByAdmin(
        &self,
        action: &str,
        id: &str,
        targetTier: Option<&str>,
        content: Option<&str>,
        why: Option<&str>,
        expectedScope: Option<&str>,
        archiveTarget: Option<&ArchiveTarget>,
    ) -> MemoryResult<(Option<String>, Value)> {
        let lockedArchive = if let Some(tgt) = archiveTarget {
            let (guard, scoped) = openArchiveLocked(tgt, true)?;
            let prevBytes = readArchiveDiskBytes(&scoped, &tgt.archiveRelPath)?;
            Some((guard, scoped, tgt, prevBytes))
        } else {
            None
        };

        let mut state = self.lock()?;
        let retentionDays = state.settings.ephemeralRetentionDays;
        match action {
            "delete" => {
                let affectedScope = {
                    let db = state.db.as_mut().ok_or_else(closed)?;
                    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                    let foundScope: Option<String> = tx
                        .query_row(
                            "select scope from memories where id = ? and invalidAt is null",
                            [id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(ref sc) = foundScope {
                        if expectedScope.is_some_and(|exp| exp != sc.as_str()) {
                            return Err(MemoryError::new(404, "未找到指定的记忆条目"));
                        }
                        tx.execute(
                            "update memories set invalidAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), invalidReason = '用户在记忆面板中删除' where id = ?",
                            [id],
                        )?;
                        store::invalidateDigest(&tx, sc)?;
                        if let Some((_, ref scoped, tgt, ref prevBytes)) = lockedArchive
                            && tgt.scope == *sc
                        {
                            let _ = verifyAndRenderArchiveInTx(
                                &tx,
                                scoped,
                                tgt,
                                prevBytes.as_deref(),
                                true,
                            )?;
                        }
                        tx.commit()?;
                        Some(sc.clone())
                    } else {
                        None
                    }
                };
                if let Some(sc) = affectedScope {
                    return Ok((Some(sc), json!({ "deleted": id })));
                }
                if let Some(exp) = expectedScope {
                    let eph = ephemeral::getById(state.ephDb()?, id, retentionDays)?;
                    if !eph.is_some_and(|item| item.scope == exp) {
                        return Err(MemoryError::new(404, "未找到指定的记忆条目"));
                    }
                }
                let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
                let removed = ephemeral::deleteByIds(ephDb, &[id.to_owned()])?;
                if removed == 0 {
                    return Err(MemoryError::new(404, "未找到指定的记忆条目"));
                }
                Ok((None, json!({ "deleted": id })))
            }
            "promote" | "edit" => {
                let desiredTier = match targetTier {
                    Some("S" | "explicit") => Some("S"),
                    Some("A" | "durable") => Some("A"),
                    _ => None,
                };
                let inMain: Option<MemoryEntry> = {
                    let sql = format!(
                        "select {} from memories m where m.id = ? and m.invalidAt is null",
                        store::columns
                    );
                    state.db()?.query_row(&sql, [id], store::entry).optional()?
                };
                if let Some(existing) = inMain {
                    if expectedScope.is_some_and(|exp| exp != existing.scope.as_str()) {
                        return Err(MemoryError::new(404, "未找到指定的记忆条目"));
                    }
                    let nextTier = desiredTier.unwrap_or(existing.tier.as_str());
                    let nextContent = content
                        .map(jsTrim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(existing.content.as_str());
                    if jsLength(nextContent) > 500 {
                        return Err(MemoryError::new(413, "每条记忆最多 500 字"));
                    }
                    let nextWhy = why.or(existing.why.as_deref()).or(if nextTier == "S" {
                        Some("用户手动星标锁定")
                    } else {
                        None
                    });
                    let db = state.db.as_mut().ok_or_else(closed)?;
                    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                    if nextContent != existing.content {
                        let terms = searchTerms(nextContent).join(" ");
                        tx.execute(
                            "update memories set content = ?, terms = ?, tier = ?, why = ?, embedding = null, embeddingModel = null, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
                            params![nextContent, terms, nextTier, nextWhy, id],
                        )?;
                        store::invalidateDigest(&tx, &existing.scope)?;
                    } else if nextTier != existing.tier || nextWhy != existing.why.as_deref() {
                        tx.execute(
                            "update memories set tier = ?, why = ?, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
                            params![nextTier, nextWhy, id],
                        )?;
                        store::invalidateDigest(&tx, &existing.scope)?;
                    }
                    let updated = tx.query_row(
                        &format!("select {} from memories m where m.id = ?", store::columns),
                        [id],
                        store::entry,
                    )?;
                    if let Some((_, ref scoped, tgt, ref prevBytes)) = lockedArchive
                        && tgt.scope == existing.scope
                    {
                        let _ = verifyAndRenderArchiveInTx(
                            &tx,
                            scoped,
                            tgt,
                            prevBytes.as_deref(),
                            true,
                        )?;
                    }
                    tx.commit()?;
                    return Ok((Some(existing.scope), json!({ "entry": updated })));
                }

                if let Some(eph) = ephemeral::getById(state.ephDb()?, id, retentionDays)? {
                    if expectedScope.is_some_and(|exp| exp != eph.scope.as_str()) {
                        return Err(MemoryError::new(404, "未找到指定的记忆条目"));
                    }
                    let nextContent = content
                        .map(jsTrim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(eph.content.as_str());
                    if jsLength(nextContent) > 500 {
                        return Err(MemoryError::new(413, "每条记忆最多 500 字"));
                    }
                    if let Some(promoteTier) = desiredTier.or((action == "promote").then_some("S"))
                    {
                        let nextWhy = why.or(eph.why.as_deref()).or(if promoteTier == "S" {
                            Some("用户从临时记忆手动提拔锁定")
                        } else {
                            None
                        });
                        let created = {
                            let db = state.db.as_mut().ok_or_else(closed)?;
                            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                            let row = store::addWithMeta(
                                &tx,
                                &eph.scope,
                                false,
                                HighTierMeta {
                                    tier: promoteTier,
                                    kind: if eph.kind == "episode" {
                                        "fact"
                                    } else {
                                        &eph.kind
                                    },
                                    why: nextWhy,
                                },
                                MemoryWrite {
                                    writer: &eph.writer,
                                    speaker: eph.speaker.as_deref(),
                                    source: eph.source.as_deref(),
                                    content: nextContent,
                                },
                                None,
                            )?;
                            if let Some((_, ref scoped, tgt, ref prevBytes)) = lockedArchive
                                && tgt.scope == eph.scope
                            {
                                let _ = verifyAndRenderArchiveInTx(
                                    &tx,
                                    scoped,
                                    tgt,
                                    prevBytes.as_deref(),
                                    true,
                                )?;
                            }
                            tx.commit()?;
                            row
                        };
                        let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
                        ephemeral::deleteByIds(ephDb, &[id.to_owned()])?;
                        return Ok((
                            Some(eph.scope),
                            json!({ "entry": created, "promoted": true }),
                        ));
                    }
                    let ephDb = state.ephDb.as_mut().ok_or_else(closed)?;
                    ephemeral::updateContent(ephDb, id, nextContent, eph.source.as_deref())?;
                    let updated = ephemeral::getById(ephDb, id, retentionDays)?;
                    return Ok((None, json!({ "entry": updated })));
                }

                Err(MemoryError::new(404, "未找到指定的记忆条目"))
            }
            _ => Err(MemoryError::new(400, "不支持的记忆管理动作")),
        }
    }
}

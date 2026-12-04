use super::ephemeral::{self, EphemeralEntry};
use super::search::searchTerms;
use super::store::{self, HighTierMeta, SessionDigest};
use super::*;
use coda_core::storage::{FileKind, ScopedFiles, WriteMode};
use ring::digest::{SHA256, digest};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

const maxArchiveChars: usize = 40_000;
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
        }
    }

    pub fn botSession(botHome: &Path, botFile: &str, botName: &str) -> Self {
        let sid = crate::desktop::reads::storeId(botFile);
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
        }
    }

    pub fn scienceWorkspace(workspaceDir: &Path, displayName: &str) -> Self {
        Self {
            scope: "science:workspace".to_owned(),
            digestKey: "__science__".to_owned(),
            displayName: displayName.to_owned(),
            rootDir: workspaceDir.to_path_buf(),
            archiveRelPath: ".memory/MEMORY.md".to_owned(),
            skillDirRelPath: Some(".memory/skill".to_owned()),
            sourceTag: None,
            autoGitExclude: true,
            isScience: true,
        }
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

fn resolveGitInfoDir(repoRoot: &Path) -> Option<PathBuf> {
    let dotGit = repoRoot.join(".git");
    let meta = fs::symlink_metadata(&dotGit).ok()?;
    if meta.is_symlink() {
        return None;
    }
    if meta.is_dir() {
        return Some(dotGit.join("info"));
    }
    if meta.is_file() {
        let raw = fs::read_to_string(&dotGit).ok()?;
        let gitDirRaw = raw.lines().find_map(|line| line.trim().strip_prefix("gitdir:"))?.trim();
        let gitDir = {
            let p = Path::new(gitDirRaw);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                repoRoot.join(p)
            }
        };
        let canonicalGitDir = gitDir.canonicalize().ok()?;
        // 若为 git worktree，同时优先检查其自身 info/exclude（Git 原生读取每棵工作树自己的 $GIT_DIR/info/exclude）。
        return Some(canonicalGitDir.join("info"));
    }
    None
}

/// 若工作区处于 Git 仓库（含子目录或 git worktree）中，将本地记忆路径写入 `$GIT_DIR/info/exclude`，
/// 默认不追踪 `.memory/`（及 Science 的 `.coda/science/memories/`），且绝不改动用户仓库的 `.gitignore`。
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

    let mut desired = vec![format!("{relPrefix}/.memory/")];
    if includeScienceStore {
        desired.push(format!("{relPrefix}/.coda/science/memories/"));
    }

    if fs::symlink_metadata(&infoDir).is_ok_and(|m| m.is_symlink()) {
        return;
    }
    if fs::create_dir_all(&infoDir).is_err() {
        return;
    }
    let excludePath = infoDir.join("exclude");
    if fs::symlink_metadata(&excludePath).is_ok_and(|m| m.is_symlink()) {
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

fn bytesHash(bytes: &[u8]) -> [u8; 32] {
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

fn renderArchiveMarkdown(
    target: &ArchiveTarget,
    effectiveName: &str,
    l0Abstract: &str,
    consolidatedAt: Option<&str>,
    entries: &[MemoryEntry],
) -> String {
    let nowIso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let cons = consolidatedAt.unwrap_or("");
    let title = if target.digestKey == "__shared__" {
        "全局共享高熵记忆档案"
    } else if target.isScience {
        "论文工作区记忆档案"
    } else if target.digestKey.starts_with("workspace:") {
        "工程工作区记忆档案"
    } else {
        "会话记忆档案"
    };
    let cleanName = effectiveName.replace(['\r', '\n'], " ");
    let abstractLine = if jsTrim(l0Abstract).is_empty() {
        "（暂无摘要，将在周期整理或手动整理时自动生成）"
    } else {
        jsTrim(l0Abstract)
    };

    let mut sLines = Vec::new();
    let mut aLines = Vec::new();
    for item in entries {
        let singleLine = item
            .content
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if item.tier == "S" {
            if let Some(why) = item.why.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let cleanWhy = why.replace(['\r', '\n', '）'], " ");
                sLines.push(format!("- [mem_{}] {}（依据：{}）", item.id, singleLine, cleanWhy));
            } else {
                sLines.push(format!("- [mem_{}] {}", item.id, singleLine));
            }
        } else {
            aLines.push(format!("- [mem_{}] {}", item.id, singleLine));
        }
    }

    let sBody = if sLines.is_empty() {
        "（暂无 S 级锁定规则）".to_owned()
    } else {
        sLines.join("\n")
    };
    let aBody = if aLines.is_empty() {
        "（暂无 A 级长期事实）".to_owned()
    } else {
        aLines.join("\n")
    };

    format!(
        "---\nbotFile: {}\nbotName: {cleanName}\nupdatedAt: {nowIso}\nconsolidatedAt: {cons}\n---\n\n# {title}\n\n## L0 摘要\n{abstractLine}\n\n## 核心规则与纠偏（S 级 · 最高熵）\n{sBody}\n\n## 事实与关键决策（A 级 · 高熵）\n{aBody}\n",
        target.digestKey
    )
}

struct ParsedBullet {
    id: Option<String>,
    tier: &'static str,
    content: String,
    why: Option<String>,
}

struct ParsedArchive {
    l0Abstract: String,
    bullets: Vec<ParsedBullet>,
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

fn parseArchiveMarkdown(markdown: &str) -> ParsedArchive {
    let withoutFrontmatter = if let Some(rest) = markdown.strip_prefix("---\n").or_else(|| markdown.strip_prefix("---\r\n"))
        && let Some((_, body)) = rest.split_once("\n---\n").or_else(|| rest.split_once("\r\n---\r\n"))
    {
        body
    } else {
        markdown
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Abstract,
        Explicit,
        Durable,
    }

    let mut section = Section::None;
    let mut abstractLines = Vec::new();
    let mut bullets = Vec::new();

    for line in withoutFrontmatter.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("## ") {
            let h = heading.trim();
            if h.contains("L0") || h.contains("摘要") {
                section = Section::Abstract;
            } else if h.contains("S 级") || h.contains("核心规则") || h.contains("最高熵") {
                section = Section::Explicit;
            } else if h.contains("A 级") || h.contains("事实与关键决策") || h.contains("高熵") {
                section = Section::Durable;
            } else {
                section = Section::None;
            }
            continue;
        }
        if trimmed.starts_with("# ") {
            continue;
        }
        match section {
            Section::Abstract => {
                if !trimmed.is_empty() && !trimmed.starts_with("（暂无") {
                    abstractLines.push(trimmed);
                }
            }
            Section::Explicit => {
                if let Some(b) = parseBulletLine(trimmed, "S") {
                    bullets.push(b);
                }
            }
            Section::Durable => {
                if let Some(b) = parseBulletLine(trimmed, "A") {
                    bullets.push(b);
                }
            }
            Section::None => {}
        }
    }

    let l0Abstract: String = abstractLines.join(" ").chars().take(200).collect();
    ParsedArchive {
        l0Abstract,
        bullets,
    }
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
        let displayRel = if skillRoot.starts_with(".memory/") {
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
            skill.content.replacen(
                &format!("name: {}", skill.name),
                &format!("name: {targetSlug}"),
                1,
            )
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

impl MemoryStore {
    /// 登记已打开过的 Harness / Work 工程工作区，供周期睡眠整理器与设置总览发现并回写 `.memory/MEMORY.md`。
    pub fn registerWorkspace(&self, wsId: &str, workspaceDir: &Path, displayName: &str) {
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
                p.is_dir().then_some((item.wsId, p, item.name))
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

    pub(crate) fn readDigestRow(db: &Connection, digestKey: &str) -> MemoryResult<Option<SessionDigest>> {
        db.query_row(
            "select botFile, botName, l0Abstract, fileSha256, dirtySince, consolidatedAt from sessionDigests where botFile = ?",
            [digestKey],
            |r| {
                Ok(SessionDigest {
                    botFile: r.get(0)?,
                    botName: r.get(1)?,
                    l0Abstract: r.get(2)?,
                    fileSha256: r.get(3)?,
                    dirtySince: r.get(4)?,
                    consolidatedAt: r.get(5)?,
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

    /// 将目标作用域的当前高熵条目与 L0 摘要导出写回 `.memory/MEMORY.md`（若在 Git 仓库内自动写入 `.git/info/exclude`）。
    pub fn exportTargetArchive(&self, target: &ArchiveTarget) -> MemoryResult<(String, String)> {
        if target.autoGitExclude {
            ensureGitExclude(&target.rootDir, target.isScience);
        }
        let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
        let relPath = &target.archiveRelPath;

        let (markdown, prevDiskHash, digestLabel) = {
            let state = self.lock()?;
            let db = state.db()?;
            let digestRow = Self::readDigestRow(db, &target.digestKey)?;
            let l0 = digestRow.as_ref().map_or("", |d| d.l0Abstract.as_str());
            let cons = digestRow
                .as_ref()
                .and_then(|d| d.consolidatedAt.as_deref());
            let effectiveName = if !target.displayName.is_empty() {
                target.displayName.as_str()
            } else {
                digestRow.as_ref().map_or("", |d| d.botName.as_str())
            };
            let entries = Self::listScopeActive(db, &target.scope)?;
            let md = renderArchiveMarkdown(target, effectiveName, l0, cons, &entries);
            let oldHash = match scoped.read(relPath, maxArchiveChars * 4) {
                Ok(existingBytes) => Some(bytesHash(&existingBytes)),
                Err(e) if e.code() == "ENOENT" => None,
                Err(e) => return Err(e.into()),
            };
            let storedLabel = if target.digestKey.starts_with("workspace:")
                && !effectiveName.is_empty()
                && !effectiveName.starts_with("工程「")
            {
                format!("工程「{effectiveName}」")
            } else {
                effectiveName.to_owned()
            };
            (md, oldHash, storedLabel)
        };

        if let Some((parentDir, _)) = relPath.rsplit_once('/')
            && !scoped.directoryExists(parentDir)?
        {
            scoped.mkdir(parentDir, true)?;
        }
        let mode = if prevDiskHash.is_some() {
            WriteMode::Atomic
        } else {
            WriteMode::Exclusive
        };
        if let Err(err) = scoped.write(relPath, markdown.as_bytes(), mode, prevDiskHash.as_ref()) {
            if matches!(err.code(), "EEXIST" | "ESTALE") {
                let latestHash = scoped
                    .read(relPath, maxArchiveChars * 4)
                    .ok()
                    .map(|b| bytesHash(&b));
                let fallbackMode = if latestHash.is_some() {
                    WriteMode::Atomic
                } else {
                    WriteMode::Exclusive
                };
                scoped.write(
                    relPath,
                    markdown.as_bytes(),
                    fallbackMode,
                    latestHash.as_ref(),
                )?;
            } else {
                return Err(err.into());
            }
        }
        let rev = hexHash(markdown.as_bytes());
        {
            let state = self.lock()?;
            state.db()?.execute(
                "insert into sessionDigests (botFile, botName, fileSha256) values (?, ?, ?) on conflict(botFile) do update set botName = case when excluded.botName != '' then excluded.botName else sessionDigests.botName end, fileSha256 = excluded.fileSha256",
                params![target.digestKey, digestLabel, rev],
            )?;
        }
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

    /// 仅当磁盘 `.memory/MEMORY.md` 已存在时做反向对齐（不在只读进入新工程时提前创建空目录）。
    pub fn reconcileTargetIfPresent(&self, target: &ArchiveTarget) -> MemoryResult<()> {
        let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
        let diskBytes = match scoped.read(&target.archiveRelPath, maxArchiveChars * 4) {
            Ok(bytes) => bytes,
            Err(e) if e.code() == "ENOENT" => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let diskRev = hexHash(&diskBytes);
        let knownRev = {
            let state = self.lock()?;
            Self::readDigestRow(state.db()?, &target.digestKey)?.map(|d| d.fileSha256)
        };
        if knownRev.as_deref() == Some(diskRev.as_str()) {
            return Ok(());
        }
        let diskText = String::from_utf8_lossy(&diskBytes);
        let _ = self.applyParsedTargetArchive(target, &diskText)?;
        Ok(())
    }

    /// 检查磁盘 `.memory/MEMORY.md` 是否被外部修改；不存在时导出初始模板。
    pub fn reconcileTargetArchive(&self, target: &ArchiveTarget) -> MemoryResult<(String, String)> {
        let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
        let diskBytes = match scoped.read(&target.archiveRelPath, maxArchiveChars * 4) {
            Ok(bytes) => bytes,
            Err(e) if e.code() == "ENOENT" => {
                return self.exportTargetArchive(target);
            }
            Err(e) => return Err(e.into()),
        };
        let diskRev = hexHash(&diskBytes);
        let knownRev = {
            let state = self.lock()?;
            Self::readDigestRow(state.db()?, &target.digestKey)?.map(|d| d.fileSha256)
        };
        if knownRev.as_deref() == Some(diskRev.as_str()) {
            if target.autoGitExclude {
                ensureGitExclude(&target.rootDir, target.isScience);
            }
            return Ok((String::from_utf8_lossy(&diskBytes).into_owned(), diskRev));
        }
        let diskText = String::from_utf8_lossy(&diskBytes);
        self.applyParsedTargetArchive(target, &diskText)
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

    fn applyParsedTargetArchive(
        &self,
        target: &ArchiveTarget,
        markdown: &str,
    ) -> MemoryResult<(String, String)> {
        if jsLength(markdown) > maxArchiveChars {
            return Err(MemoryError::new(413, "记忆档案不能超过 40000 个字符"));
        }
        let parsed = parseArchiveMarkdown(markdown);
        let writerName = if target.displayName.is_empty() {
            "主人"
        } else {
            target.displayName.as_str()
        };
        let storedLabel = if target.digestKey.starts_with("workspace:")
            && !target.displayName.is_empty()
            && !target.displayName.starts_with("工程「")
        {
            format!("工程「{}」", target.displayName)
        } else {
            target.displayName.clone()
        };

        {
            let mut state = self.lock()?;
            let db = state.db.as_mut().ok_or_else(closed)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = Self::listScopeActive(&tx, &target.scope)?;
            let existingMap: HashMap<String, MemoryEntry> = existing
                .iter()
                .cloned()
                .map(|r| (r.id.clone(), r))
                .collect();
            let mut keptIds = HashSet::new();

            for bullet in &parsed.bullets {
                if let Some(ref id) = bullet.id
                    && let Some(old) = existingMap.get(id)
                {
                    keptIds.insert(id.clone());
                    let whyChanged = bullet.why.as_deref() != old.why.as_deref();
                    if old.content != bullet.content || old.tier != bullet.tier || whyChanged {
                        let terms = searchTerms(&bullet.content).join(" ");
                        let clearVec = old.content != bullet.content;
                        if clearVec {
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
                    let why = if bullet.tier == "S" {
                        Some(bullet.why.as_deref().unwrap_or("用户在记忆档案中设定"))
                    } else {
                        bullet.why.as_deref()
                    };
                    let created = store::addWithMeta(
                        &tx,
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
                if !old.pinned && !keptIds.contains(&old.id) {
                    let _ = store::invalidate(
                        &tx,
                        &old.id,
                        std::slice::from_ref(&target.scope),
                        "用户编辑记忆档案移除",
                    );
                }
            }

            let prevL0: Option<String> = tx
                .query_row(
                    "select l0Abstract from sessionDigests where botFile = ?",
                    [&target.digestKey],
                    |r| r.get(0),
                )
                .optional()?;
            if prevL0.as_deref() != Some(parsed.l0Abstract.as_str()) {
                tx.execute(
                    "insert into sessionDigests (botFile, botName, l0Abstract, embedding, embeddingModel) values (?, ?, ?, null, null) on conflict(botFile) do update set botName = case when excluded.botName != '' then excluded.botName else sessionDigests.botName end, l0Abstract = excluded.l0Abstract, embedding = null, embeddingModel = null",
                    params![target.digestKey, storedLabel, parsed.l0Abstract],
                )?;
            }
            tx.commit()?;
        }

        self.exportTargetArchive(target)
    }

    pub fn syncSkillIndexForTarget(
        &self,
        target: &ArchiveTarget,
    ) -> MemoryResult<Vec<SessionSkillView>> {
        let skills = listTargetSkillsFromDisk(target)?;
        let mut state = self.lock()?;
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
    /// 对尚未产生任何记忆的新工作区不提前落盘空 `.memory/`，仅在已有磁盘档案或已有数据库条目时落盘并自动排除 Git。
    pub fn readTargetMemoryView(&self, target: &ArchiveTarget) -> MemoryResult<Value> {
        let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
        let diskExists = scoped.stat(&target.archiveRelPath).is_ok();
        let hasEntries = {
            let state = self.lock()?;
            !Self::listScopeActive(state.db()?, &target.scope)?.is_empty()
                || Self::readDigestRow(state.db()?, &target.digestKey)?
                    .is_some_and(|d| !d.l0Abstract.is_empty())
        };

        let (content, revision) = if diskExists || hasEntries || (!target.autoGitExclude) {
            self.reconcileTargetArchive(target)?
        } else {
            let state = self.lock()?;
            let digest = Self::readDigestRow(state.db()?, &target.digestKey)?;
            let md = renderArchiveMarkdown(
                target,
                &target.displayName,
                digest.as_ref().map_or("", |d| d.l0Abstract.as_str()),
                digest.as_ref().and_then(|d| d.consolidatedAt.as_deref()),
                &[],
            );
            (md, String::new())
        };

        let skills = self.syncSkillIndexForTarget(target)?;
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
        let scoped = ScopedFiles::openUnleased(&target.rootDir)?;
        let currentRev = match scoped.read(&target.archiveRelPath, maxArchiveChars * 4) {
            Ok(bytes) => hexHash(&bytes),
            Err(e) if e.code() == "ENOENT" => String::new(),
            Err(e) => return Err(e.into()),
        };
        if !currentRev.is_empty() && currentRev != expectedRevision {
            return Err(MemoryError::new(
                409,
                "记忆档案已被其他操作修改，请先刷新加载最新内容",
            ));
        }
        let _ = self.applyParsedTargetArchive(target, nextContent)?;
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
                    "select botFile, botName, l0Abstract, dirtySince, consolidatedAt from sessionDigests where botFile != '__shared__' order by coalesce(consolidatedAt, dirtySince, '') desc limit ?",
                )?;
                let mut items = Vec::new();
                for row in stmt.query_map([capped as i64], |r| {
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

    /// 人工星标切换（`B → S/A` 跨库提拔、`A ↔ S` 切换）、单条内容编辑或单条删除。
    pub fn mutateEntryByAdmin(
        &self,
        action: &str,
        id: &str,
        targetTier: Option<&str>,
        content: Option<&str>,
        why: Option<&str>,
    ) -> MemoryResult<(Option<String>, Value)> {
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
                        tx.execute(
                            "update memories set invalidAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), invalidReason = '用户在记忆面板中删除' where id = ?",
                            [id],
                        )?;
                        store::markDirtyForScope(&tx, sc)?;
                        tx.commit()?;
                        Some(sc.clone())
                    } else {
                        None
                    }
                };
                if let Some(sc) = affectedScope {
                    return Ok((Some(sc), json!({ "deleted": id })));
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
                    let terms = searchTerms(nextContent).join(" ");
                    if nextContent != existing.content {
                        tx.execute(
                            "update memories set content = ?, terms = ?, tier = ?, why = ?, embedding = null, embeddingModel = null, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
                            params![nextContent, terms, nextTier, nextWhy, id],
                        )?;
                    } else {
                        tx.execute(
                            "update memories set tier = ?, why = ?, updatedAt = strftime('%Y-%m-%dT%H:%M:%fZ','now') where id = ?",
                            params![nextTier, nextWhy, id],
                        )?;
                    }
                    store::markDirtyForScope(&tx, &existing.scope)?;
                    let updated = tx.query_row(
                        &format!("select {} from memories m where m.id = ?", store::columns),
                        [id],
                        store::entry,
                    )?;
                    tx.commit()?;
                    return Ok((Some(existing.scope), json!({ "entry": updated })));
                }

                if let Some(eph) = ephemeral::getById(state.ephDb()?, id, retentionDays)? {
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
                    ephemeral::updateContent(ephDb, id, nextContent)?;
                    let updated = ephemeral::getById(ephDb, id, retentionDays)?;
                    return Ok((None, json!({ "entry": updated })));
                }

                Err(MemoryError::new(404, "未找到指定的记忆条目"))
            }
            _ => Err(MemoryError::new(400, "不支持的记忆管理动作")),
        }
    }
}

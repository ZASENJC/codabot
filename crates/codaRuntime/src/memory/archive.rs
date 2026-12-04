use super::ephemeral::{self, EphemeralEntry};
use super::search::searchTerms;
use super::store::{self, HighTierMeta, SessionDigest};
use super::*;
use coda_core::storage::{FileKind, ScopedFiles, WriteMode};
use ring::digest::{SHA256, digest};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::HashMap, collections::HashSet, path::Path};

const maxArchiveChars: usize = 40_000;

#[derive(Debug, Clone, Serialize)]
pub struct SessionSkillView {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub relativePath: String,
    pub absolutePath: String,
    pub content: String,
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

fn archiveRelPath(botFile: Option<&str>) -> String {
    match botFile {
        Some(file) if file != "__shared__" => {
            format!("{}/.memory/MEMORY.md", crate::desktop::reads::storeId(file))
        }
        _ => "shared/.memory/MEMORY.md".to_owned(),
    }
}

fn scopeForTarget(botFile: Option<&str>) -> String {
    match botFile {
        Some(file) if file != "__shared__" => format!("agent:{file}"),
        _ => "owner".to_owned(),
    }
}

fn digestKeyForTarget(botFile: Option<&str>) -> &str {
    match botFile {
        Some(file) if !file.is_empty() => file,
        _ => "__shared__",
    }
}

fn renderArchiveMarkdown(
    digestKey: &str,
    botName: &str,
    l0Abstract: &str,
    consolidatedAt: Option<&str>,
    entries: &[MemoryEntry],
) -> String {
    let nowIso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let cons = consolidatedAt.unwrap_or("");
    let title = if digestKey == "__shared__" {
        "全局共享高熵记忆档案"
    } else {
        "会话记忆档案"
    };
    let cleanName = botName.replace(['\r', '\n'], " ");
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
        "---\nbotFile: {digestKey}\nbotName: {cleanName}\nupdatedAt: {nowIso}\nconsolidatedAt: {cons}\n---\n\n# {title}\n\n## L0 摘要\n{abstractLine}\n\n## 核心规则与纠偏（S 级 · 最高熵）\n{sBody}\n\n## 事实与关键决策（A 级 · 高熵）\n{aBody}\n"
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

fn parseBulletLine(line: &str, tier: &'static str) -> Option<ParsedBullet> {
    let rest = line
        .trim_start()
        .strip_prefix("- ")
        .or_else(|| line.trim_start().strip_prefix("* "))?
        .trim();
    if rest.is_empty() || rest.starts_with('（') && rest.ends_with('）') {
        return None;
    }
    let (id, afterId) = if let Some(afterPrefix) = rest.strip_prefix("[mem_")
        && let Some((rawId, tail)) = afterPrefix.split_once(']')
    {
        let cleanId = rawId.trim();
        let validId = Uuid::parse_str(cleanId).is_ok();
        if validId {
            (Some(cleanId.to_owned()), tail.trim())
        } else {
            (None, rest)
        }
    } else {
        (None, rest)
    };

    let (content, why) = if let Some((body, whyTail)) = afterId.rsplit_once("（依据：")
        && let Some(cleanWhy) = whyTail.strip_suffix('）')
    {
        let w = jsTrim(cleanWhy);
        (
            jsTrim(body).to_owned(),
            (!w.is_empty()).then(|| w.chars().take(200).collect()),
        )
    } else {
        (jsTrim(afterId).to_owned(), None)
    };

    if content.is_empty() {
        return None;
    }
    let clipped: String = content.chars().take(500).collect();
    Some(ParsedBullet {
        id,
        tier,
        content: clipped,
        why,
    })
}

fn parseArchiveMarkdown(markdown: &str) -> ParsedArchive {
    let normalized = markdown
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let body = if let Some(rest) = normalized.strip_prefix("---\n")
        && let Some((_, afterFront)) = rest.split_once("\n---\n")
    {
        afterFront
    } else {
        normalized.as_str()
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

    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("## ") {
            let h = heading.trim();
            if h.contains("L0") || h.contains("摘要") {
                section = Section::Abstract;
            } else if h.contains("S 级") || h.contains("核心规则") || h.contains("最高熵") {
                section = Section::Explicit;
            } else if h.contains("A 级") || h.contains("事实") || h.contains("高熵") {
                section = Section::Durable;
            } else {
                section = Section::None;
            }
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        match section {
            Section::Abstract => {
                if !trimmed.is_empty()
                    && !trimmed.starts_with("（暂无摘要")
                    && !(trimmed.starts_with('(') && trimmed.ends_with(')'))
                {
                    abstractLines.push(trimmed.to_owned());
                }
            }
            Section::Explicit => {
                if let Some(b) = parseBulletLine(line, "S") {
                    bullets.push(b);
                }
            }
            Section::Durable => {
                if let Some(b) = parseBulletLine(line, "A") {
                    bullets.push(b);
                }
            }
            Section::None => {}
        }
    }

    let l0: String = abstractLines.join(" ").chars().take(240).collect();
    ParsedArchive {
        l0Abstract: l0,
        bullets,
    }
}

fn parseSkillFrontmatter(markdown: &str) -> Option<(String, String, String)> {
    let text = markdown
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let (header, rest) = text.strip_prefix("---")?.split_once("\n---")?;
    let yamlBody = header
        .chars()
        .next()
        .map_or("", |c| &header[c.len_utf8()..]);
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

pub fn listSessionSkillsFromDisk(
    botHome: &Path,
    botFile: &str,
) -> MemoryResult<Vec<SessionSkillView>> {
    let scoped = ScopedFiles::openUnleased(botHome)?;
    let sid = crate::desktop::reads::storeId(botFile);
    let skillRoot = format!("{sid}/skill");
    let entries = match scoped.list(&skillRoot) {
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
        let absPath = botHome
            .join(&sid)
            .join("skill")
            .join(&slug)
            .join("SKILL.md");
        out.push(SessionSkillView {
            slug,
            name,
            description,
            relativePath: format!("skill/{}/SKILL.md", out.len()),
            absolutePath: absPath.to_string_lossy().into_owned(),
            content,
        });
    }
    for item in &mut out {
        item.relativePath = format!("skill/{}/SKILL.md", item.slug);
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    Ok(out)
}

/// 将选中的会话沉淀技能复制到全局 `<data>/skills/<slug>/SKILL.md`（若同名已存在则附加会话后缀防覆盖）。
pub fn migrateSessionSkillsToGlobal(
    botHome: &Path,
    dataRoot: &Path,
    botFile: &str,
    retainSlugs: &HashSet<String>,
) -> MemoryResult<usize> {
    if retainSlugs.is_empty() {
        return Ok(0);
    }
    let sessionSkills = listSessionSkillsFromDisk(botHome, botFile)?;
    if sessionSkills.is_empty() {
        return Ok(0);
    }
    let globalScoped = ScopedFiles::openUnleased(dataRoot)?;
    let shortSuffix: String = botFile
        .strip_suffix(".jsonl")
        .unwrap_or(botFile)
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

impl MemoryStore {
    fn readDigestRow(db: &Connection, digestKey: &str) -> MemoryResult<Option<SessionDigest>> {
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

    fn listScopeActive(db: &Connection, scope: &str) -> MemoryResult<Vec<MemoryEntry>> {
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

    /// 将数据库中的当前高熵条目与 L0 摘要导出写回 `.memory/MEMORY.md`，并记录最新 SHA-256。
    pub fn exportArchiveToDisk(
        &self,
        botHome: &Path,
        botFile: Option<&str>,
        botName: &str,
    ) -> MemoryResult<(String, String)> {
        let scoped = ScopedFiles::openUnleased(botHome)?;
        let relPath = archiveRelPath(botFile);
        let scope = scopeForTarget(botFile);
        let digestKey = digestKeyForTarget(botFile);

        let (markdown, prevDiskHash) = {
            let state = self.lock()?;
            let db = state.db()?;
            let digestRow = Self::readDigestRow(db, digestKey)?;
            let l0 = digestRow
                .as_ref()
                .map_or("", |d| d.l0Abstract.as_str());
            let cons = digestRow
                .as_ref()
                .and_then(|d| d.consolidatedAt.as_deref());
            let effectiveName = if !botName.is_empty() {
                botName
            } else {
                digestRow.as_ref().map_or("", |d| d.botName.as_str())
            };
            let entries = Self::listScopeActive(db, &scope)?;
            let md = renderArchiveMarkdown(digestKey, effectiveName, l0, cons, &entries);
            let oldHash = match scoped.read(&relPath, maxArchiveChars * 4) {
                Ok(existingBytes) => Some(bytesHash(&existingBytes)),
                Err(e) if e.code() == "ENOENT" => None,
                Err(e) => return Err(e.into()),
            };
            (md, oldHash)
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
        if let Err(err) = scoped.write(&relPath, markdown.as_bytes(), mode, prevDiskHash.as_ref()) {
            // 若并发创建导致 Exclusive/ESTALE，退回无 CAS 原子覆盖同步最新库状态。
            if matches!(err.code(), "EEXIST" | "ESTALE") {
                let latestHash = scoped
                    .read(&relPath, maxArchiveChars * 4)
                    .ok()
                    .map(|b| bytesHash(&b));
                let fallbackMode = if latestHash.is_some() {
                    WriteMode::Atomic
                } else {
                    WriteMode::Exclusive
                };
                scoped.write(
                    &relPath,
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
                params![digestKey, botName, rev],
            )?;
        }
        Ok((markdown, rev))
    }

    /// 检查磁盘 `.memory/MEMORY.md` 是否被用户在外部修改；若有变更则反向对齐回 `memory.db`。
    pub fn reconcileArchiveFromDisk(
        &self,
        botHome: &Path,
        botFile: Option<&str>,
        botName: &str,
    ) -> MemoryResult<(String, String)> {
        let scoped = ScopedFiles::openUnleased(botHome)?;
        let relPath = archiveRelPath(botFile);
        let digestKey = digestKeyForTarget(botFile);
        let diskBytes = match scoped.read(&relPath, maxArchiveChars * 4) {
            Ok(bytes) => bytes,
            Err(e) if e.code() == "ENOENT" => {
                return self.exportArchiveToDisk(botHome, botFile, botName);
            }
            Err(e) => return Err(e.into()),
        };
        let diskRev = hexHash(&diskBytes);
        let knownRev = {
            let state = self.lock()?;
            Self::readDigestRow(state.db()?, digestKey)?.map(|d| d.fileSha256)
        };
        if knownRev.as_deref() == Some(diskRev.as_str()) {
            return Ok((String::from_utf8_lossy(&diskBytes).into_owned(), diskRev));
        }
        let diskText = String::from_utf8_lossy(&diskBytes);
        self.applyParsedArchive(botHome, botFile, botName, &diskText)
    }

    fn applyParsedArchive(
        &self,
        botHome: &Path,
        botFile: Option<&str>,
        botName: &str,
        markdown: &str,
    ) -> MemoryResult<(String, String)> {
        if jsLength(markdown) > maxArchiveChars {
            return Err(MemoryError::new(413, "会话记忆档案不能超过 40000 个字符"));
        }
        let parsed = parseArchiveMarkdown(markdown);
        let scope = scopeForTarget(botFile);
        let digestKey = digestKeyForTarget(botFile);
        let writerName = if botName.is_empty() {
            "主人"
        } else {
            botName
        };

        {
            let mut state = self.lock()?;
            let db = state.db.as_mut().ok_or_else(closed)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing = Self::listScopeActive(&tx, &scope)?;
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
                        &scope,
                        false,
                        HighTierMeta {
                            tier: bullet.tier,
                            kind: if bullet.tier == "S" { "rule" } else { "fact" },
                            why,
                        },
                        MemoryWrite {
                            writer: writerName,
                            speaker: Some("主人"),
                            source: botFile.filter(|f| *f != "__shared__"),
                            content: &bullet.content,
                        },
                        None,
                    )?;
                    keptIds.insert(created.id);
                }
            }

            // 未置顶且从档案正文中移除的条目，自动标为失效保留追溯。
            for old in &existing {
                if !old.pinned && !keptIds.contains(&old.id) {
                    let _ = store::invalidate(&tx, &old.id, std::slice::from_ref(&scope), "用户编辑记忆档案移除");
                }
            }

            let prevL0: Option<String> = tx
                .query_row(
                    "select l0Abstract from sessionDigests where botFile = ?",
                    [digestKey],
                    |r| r.get(0),
                )
                .optional()?;
            if prevL0.as_deref() != Some(parsed.l0Abstract.as_str()) {
                tx.execute(
                    "insert into sessionDigests (botFile, botName, l0Abstract, embedding, embeddingModel) values (?, ?, ?, null, null) on conflict(botFile) do update set botName = case when excluded.botName != '' then excluded.botName else sessionDigests.botName end, l0Abstract = excluded.l0Abstract, embedding = null, embeddingModel = null",
                    params![digestKey, botName, parsed.l0Abstract],
                )?;
            }
            tx.commit()?;
        }

        // 重新标准化导出一次，确保手写的新增列表项立即获得稳定的 [mem_<uuid>] 锚点。
        self.exportArchiveToDisk(botHome, botFile, botName)
    }

    pub fn syncSkillIndexForSession(
        &self,
        botHome: &Path,
        botFile: &str,
    ) -> MemoryResult<Vec<SessionSkillView>> {
        let skills = listSessionSkillsFromDisk(botHome, botFile)?;
        let mut state = self.lock()?;
        let db = state.db.as_mut().ok_or_else(closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut activeIds = HashSet::new();
        for skill in &skills {
            let id = format!("bot:{botFile}:{}", skill.slug);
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
                tx.execute(
                    "insert into skillIndex (id, botFile, skillName, skillPath, abstractText, terms, fileSha256, updatedAt, embedding, embeddingModel) values (?, ?, ?, ?, ?, ?, ?, strftime('%Y-%m-%dT%H:%M:%fZ','now'), null, null) on conflict(id) do update set skillName = excluded.skillName, skillPath = excluded.skillPath, abstractText = excluded.abstractText, terms = excluded.terms, fileSha256 = excluded.fileSha256, updatedAt = excluded.updatedAt, embedding = null, embeddingModel = null",
                    params![
                        id,
                        botFile,
                        skill.name,
                        skill.relativePath,
                        abstractText,
                        terms,
                        hash,
                    ],
                )?;
            }
        }
        let stale: Vec<String> = {
            let mut stmt = tx.prepare("select id from skillIndex where botFile = ?")?;
            stmt.query_map([botFile], |r| r.get::<_, String>(0))?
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

    pub fn readSessionMemoryView(
        &self,
        botHome: &Path,
        botFile: &str,
        botName: &str,
    ) -> MemoryResult<Value> {
        let (content, revision) = self.reconcileArchiveFromDisk(botHome, Some(botFile), botName)?;
        let skills = self.syncSkillIndexForSession(botHome, botFile)?;
        let scope = format!("agent:{botFile}");
        let relPath = archiveRelPath(Some(botFile));
        let absPath = botHome.join(&relPath);

        let state = self.lock()?;
        let digest = Self::readDigestRow(state.db()?, botFile)?;
        let entries = Self::listScopeActive(state.db()?, &scope)?;
        let ephemeralEntries = ephemeral::listEntries(
            state.ephDb()?,
            Some(&scope),
            None,
            state.settings.ephemeralRetentionDays,
            50,
        )?;
        Ok(json!({
            "botFile": botFile,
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

    pub fn saveSessionMemoryDocument(
        &self,
        botHome: &Path,
        botFile: &str,
        botName: &str,
        nextContent: &str,
        expectedRevision: &str,
    ) -> MemoryResult<Value> {
        let scoped = ScopedFiles::openUnleased(botHome)?;
        let relPath = archiveRelPath(Some(botFile));
        let currentRev = match scoped.read(&relPath, maxArchiveChars * 4) {
            Ok(bytes) => hexHash(&bytes),
            Err(e) if e.code() == "ENOENT" => String::new(),
            Err(e) => return Err(e.into()),
        };
        if !currentRev.is_empty() && currentRev != expectedRevision {
            return Err(MemoryError::new(
                409,
                "会话记忆档案已被其他操作修改，请先刷新加载最新内容",
            ));
        }
        let _ = self.applyParsedArchive(botHome, Some(botFile), botName, nextContent)?;
        self.readSessionMemoryView(botHome, botFile, botName)
    }

    /// 供「设置 → 记忆 → 记忆库总览」查询全局高熵、各会话档案摘要或临时低熵池。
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
                    let scope = format!("agent:{botFile}");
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
                // high（默认）：支持全部高熵、仅 owner 或指定 agent:<botFile>
                let scopes: Vec<String> = if let Some(s) = scopeFilter.filter(|s| !s.is_empty()) {
                    vec![s.to_owned()]
                } else {
                    let mut all = vec!["owner".to_owned()];
                    let mut stmt = db.prepare(
                        "select distinct scope from memories where invalidAt is null and scope like 'agent:%'",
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
                            "update memories set invalidAt = strftime('%Y-%m-%dT%H:%M:%fZ','now'), invalidReason = '用户在设置中删除' where id = ?",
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
                // 1. 先检查是否在主库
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

                // 2. 检查是否在临时库：支持编辑或提拔进高熵主库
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

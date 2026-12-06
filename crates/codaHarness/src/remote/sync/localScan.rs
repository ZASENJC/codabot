//! 本机侧扫描：按规则集遍历工作树（遇到 `.gitignore` 即时生效，被忽略的目录不进入）、单路径状态与内容摘要。

use super::super::syncApi::{SyncFilter, SyncFilterMode};
use super::model::{Entry, EntryKind, hex};
use super::names::linkTargetInside;
use super::rules::{RuleSet, Verdict};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// 扫描结果。
pub(crate) struct LocalScan {
    pub entries: HashMap<String, Entry>,
    /// 纳入同步的目录（供监听逐目录注册）。
    pub dirs: Vec<String>,
    /// 被跳过的条目及原因（硬链接、设备、越界符号链接等）。
    pub skipped: Vec<(String, &'static str)>,
    pub rules: RuleSet,
    pub isGit: bool,
    /// gitignore 模式下遇到的嵌套仓库或工作树（含 `.git` 的子目录）：与 git 一样整体视为不透明，不进入。
    pub nested: Vec<String>,
}

pub(crate) fn entryOf(meta: &std::fs::Metadata, path: &Path, rel: &str) -> Result<Entry, &'static str> {
    let kind = meta.file_type();
    let mtimeMs = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o7777
    };
    #[cfg(not(unix))]
    let mode = 0o644;
    if kind.is_symlink() {
        let target = std::fs::read_link(path).map_err(|_| "无法读取符号链接")?;
        let text = target.to_str().ok_or("符号链接目标含非法字符")?.replace('\\', "/");
        if !linkTargetInside(rel, &text) {
            return Err("符号链接指向同步根之外");
        }
        return Ok(Entry { kind: EntryKind::Link, size: text.len() as u64, mtimeMs, mode, linkTarget: Some(text) });
    }
    if !kind.is_file() {
        return Err("设备、管道等特殊文件");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err("硬链接");
        }
    }
    Ok(Entry { kind: EntryKind::File, size: meta.len(), mtimeMs, mode, linkTarget: None })
}

/// 单个本机路径的当前状态；不存在返回 `Ok(None)`。
pub(crate) fn statLocal(root: &Path, rel: &str) -> Result<Option<Entry>, &'static str> {
    let path = root.join(rel);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => Ok(None),
        Ok(meta) => entryOf(&meta, &path, rel).map(Some),
        Err(_) => Ok(None),
    }
}

fn readText(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(1 << 20).read_to_string(&mut text).ok()?;
    Some(text)
}

struct Walker<'a> {
    root: &'a Path,
    gitignoreMode: bool,
    out: LocalScan,
}

impl Walker<'_> {
    fn walk(&mut self, dirRel: &str) {
        let abs: PathBuf = if dirRel.is_empty() { self.root.to_path_buf() } else { self.root.join(dirRel) };
        let Ok(read) = std::fs::read_dir(&abs) else { return };
        let names: Vec<_> = read.filter_map(|e| e.ok()).collect();
        if self.gitignoreMode {
            let own = abs.join(".gitignore");
            if std::fs::symlink_metadata(&own).is_ok_and(|m| m.is_file())
                && let Some(text) = readText(&own)
            {
                self.out.rules.addLevel(dirRel, &text);
            }
        }
        self.out.dirs.push(dirRel.to_owned());
        for item in names {
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                self.out.skipped.push((format!("{dirRel}/?"), "文件名含非法字符"));
                continue;
            };
            let rel = if dirRel.is_empty() { name } else { format!("{dirRel}/{name}") };
            self.visit(&rel, &item.path());
        }
    }

    fn visit(&mut self, rel: &str, path: &Path) {
        let Ok(meta) = std::fs::symlink_metadata(path) else { return };
        if meta.is_dir() {
            if self.out.rules.decide(rel, true) == Verdict::Include {
                if self.gitignoreMode && std::fs::symlink_metadata(path.join(".git")).is_ok() {
                    self.out.nested.push(rel.to_owned());
                    return;
                }
                self.walk(rel);
            }
            return;
        }
        match self.out.rules.decide(rel, false) {
            Verdict::Include => {}
            _ => return,
        }
        match entryOf(&meta, path, rel) {
            Ok(entry) => {
                self.out.entries.insert(rel.to_owned(), entry);
            }
            Err(reason) => self.out.skipped.push((rel.to_owned(), reason)),
        }
    }
}

/// 遍历本机工作树。
pub(crate) fn scanLocal(root: &Path, filter: &SyncFilter) -> LocalScan {
    let mut rules = RuleSet::new(filter, Vec::new(), None);
    let isGit = std::fs::symlink_metadata(root.join(".git")).is_ok();
    let gitignoreMode = filter.mode == SyncFilterMode::Gitignore;
    if gitignoreMode && let Some(text) = readText(&root.join(".git").join("info").join("exclude")) {
        rules.setInfo(&text);
    }
    let out = LocalScan { entries: HashMap::new(), dirs: Vec::new(), skipped: Vec::new(), rules, isGit, nested: Vec::new() };
    let mut walker = Walker { root, gitignoreMode, out };
    walker.walk("");
    walker.out
}

/// 流式 SHA-256；返回（十六进制摘要，字节数）。
pub(crate) fn sha256File(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex(&hasher.finalize()), total))
}

pub(crate) fn sha256Bytes(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// 本机文件内容摘要：普通文件按内容，符号链接按目标文本。
pub(crate) fn hashEntry(root: &Path, rel: &str, entry: &Entry) -> Option<String> {
    match entry.kind {
        EntryKind::File => sha256File(&root.join(rel)).ok().map(|(sha, _)| sha),
        EntryKind::Link => entry.linkTarget.as_deref().map(|t| sha256Bytes(format!("link:{t}").as_bytes())),
    }
}

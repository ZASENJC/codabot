//! `~/.ssh/config` 只读解析（`Host` / `HostName` / `User` / `Port` / `IdentityFile` / `ProxyJump`，`Include` 尽力而为），
//! 按 OpenSSH 规则求值：第一个 `Host` 之前的全局指令对所有主机生效；`Host` 块内的 `Include` 只在该块命中时生效，
//! 其后的指令仍属该块；`Match all` 视同全局，其余 `Match` 块与不支持的指令列入 `unsupported`。绝不回写该文件。

use super::api::{AuthKind, HostInput, ImportChange, ImportEntry, ImportField, ImportPreview};
use super::hosts::{HostRecord, expandHome, jumpChainOf};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const maxIncludeDepth: usize = 8;
const maxConfigBytes: u64 = 1024 * 1024;
const supported: [&str; 5] = ["hostname", "user", "port", "identityfile", "proxyjump"];

/// 一段指令：生效条件（每组模式都须命中；为空即对所有主机生效）与按出现顺序保留的指令（同一指令先出现者生效）。
struct Block {
    conds: Vec<Vec<String>>,
    options: Vec<(String, String)>,
}

#[derive(Default)]
struct Parsed {
    blocks: Vec<Block>,
    /// `Host` 行里的具体别名（不含通配与否定），按首次出现的顺序。
    aliases: Vec<String>,
    unsupported: BTreeSet<String>,
}

impl Parsed {
    /// 记一条指令并返回它所在的块：支持的写入当前块（没有则按 `scope` 另起一块），不支持的列入 `unsupported`；
    /// `scope` 为 `None`（未解析的 `Match` 块内）时忽略。
    fn record(&mut self, scope: Option<&[Vec<String>]>, current: Option<usize>, name: (&str, &str), value: &str) -> Option<usize> {
        let (key, written) = name;
        let Some(conds) = scope else { return current };
        if !supported.contains(&key) {
            let place = conds.last().map_or_else(|| "全局".to_owned(), |p| format!("Host {}", p.join(" ")));
            self.unsupported.insert(format!("{written}（{place}）"));
            return current;
        }
        let index = current.unwrap_or_else(|| {
            self.blocks.push(Block { conds: conds.to_vec(), options: Vec::new() });
            self.blocks.len() - 1
        });
        self.blocks[index].options.push((key.to_owned(), value.to_owned()));
        Some(index)
    }

    /// 收集 `Host` 行里能被该块命中的具体别名。
    fn noteAliases(&mut self, conds: &[Vec<String>]) {
        let Some(patterns) = conds.last() else { return };
        for p in patterns {
            let concrete = !p.starts_with('!') && !p.contains(['*', '?']);
            if concrete && !self.aliases.iter().any(|a| a.eq_ignore_ascii_case(p)) && matchesAll(conds, p) {
                self.aliases.push(p.clone());
            }
        }
    }
}

/// 读取并解析本机 SSH 配置；文件不存在时返回空预览。`records` 为已有主机，用于标记 `exists` 并比对差异。
pub(crate) fn previewFromDisk(records: &[HostRecord]) -> ImportPreview {
    let mut parsed = Parsed::default();
    if let Some(home) = std::env::home_dir() {
        let dir = home.join(".ssh");
        parseFile(&dir.join("config"), &dir, 0, Some(&[]), &mut parsed);
    }
    let entries = parsed.aliases.iter().map(|alias| entryFor(alias, &parsed.blocks, records)).collect();
    ImportPreview { entries, unsupported: parsed.unsupported.into_iter().collect(), failures: Vec::new() }
}

/// 待导入的一项：创建输入，以及 `ProxyJump` 的原文与按连接顺序解析出的跳板别名（任一元素不是别名或超过跳数上限则为 `None`）。
pub(crate) struct ImportItem {
    pub input: HostInput,
    pub proxyJump: Option<String>,
    pub hopAliases: Option<Vec<String>>,
}

/// 把选中的预览条目按所选顺序转换为创建输入（有 `IdentityFile` 用私钥文件，否则用 ssh-agent）。
/// 被引用的跳板由调用方在导入前按链条顺序补齐，不依赖这里的排序。
pub(crate) fn importOrder(preview: &ImportPreview, aliases: &[String]) -> Vec<ImportItem> {
    preview.entries.iter().filter(|e| !e.exists && aliases.contains(&e.alias)).map(itemOf).collect()
}

/// 按别名取预览中的一项（大小写不敏感，已存在的条目不返回）。
pub(crate) fn importItem(preview: &ImportPreview, alias: &str) -> Option<ImportItem> {
    preview.entries.iter().find(|e| !e.exists && e.alias.eq_ignore_ascii_case(alias)).map(itemOf)
}

fn itemOf(e: &ImportEntry) -> ImportItem {
    let input = HostInput {
        alias: e.alias.clone(),
        host: e.host.clone(),
        port: e.port,
        username: e.username.clone(),
        authKind: if e.keyPath.is_some() { AuthKind::KeyFile } else { AuthKind::Agent },
        keyPath: e.keyPath.clone(),
        secret: None,
        defaultRemoteDir: None,
        jumpHostId: None,
        persistencePreference: None,
    };
    ImportItem { input, proxyJump: e.proxyJump.clone(), hopAliases: hopAliases(e.proxyJump.as_deref()) }
}

/// `ProxyJump a,b` 表示先连 a、再连 b、最后到目标；每个元素都须写成纯别名（不含 `@`、`:`、`/`、空白），且不超过跳数上限。
pub(crate) fn hopAliases(proxyJump: Option<&str>) -> Option<Vec<String>> {
    let hops: Vec<String> = proxyJump?.split(',').map(|p| p.trim().to_owned()).collect();
    let plain = |h: &String| !h.is_empty() && !h.contains(['@', ':', '/']) && !h.chars().any(char::is_whitespace);
    (hops.len() <= super::hosts::maxJumpHops && hops.iter().all(plain)).then_some(hops)
}

/// `base`：本文件第一个 `Host` 之前的指令的生效条件，`None` 表示 `Include` 位于未解析的 `Match` 块内（这些指令被忽略）；
/// 文件内的 `Host` 块在 `base` 之上再加一组模式（`base` 为 `None` 时按无条件处理）。
fn parseFile(path: &Path, baseDir: &Path, depth: usize, base: Option<&[Vec<String>]>, out: &mut Parsed) {
    let Ok(meta) = std::fs::metadata(path) else { return };
    if !meta.is_file() || meta.len() > maxConfigBytes {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        out.unsupported.insert(format!("无法读取配置文件：{}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        return;
    };
    let hostBase = base.unwrap_or_default().to_vec();
    let mut scope = base.map(<[_]>::to_vec);
    // 当前写入的块：作用域变化或 `Include` 返回后另起一块，保持指令的先后顺序。
    let mut current: Option<usize> = None;
    for raw in text.lines() {
        let Some((written, value)) = splitDirective(raw) else { continue };
        let key = written.to_ascii_lowercase();
        current = match key.as_str() {
            "host" => {
                let mut conds = hostBase.clone();
                conds.push(splitWords(&value));
                out.noteAliases(&conds);
                scope = Some(conds);
                None
            }
            "match" if value.eq_ignore_ascii_case("all") => {
                scope = Some(hostBase.clone());
                None
            }
            "match" => {
                out.unsupported.insert(format!("Match {value}（条件块未解析）"));
                scope = None;
                None
            }
            "include" => {
                includeFiles(&value, baseDir, depth, scope.as_deref(), out);
                None
            }
            _ => out.record(scope.as_deref(), current, (&key, &written), &value),
        };
    }
}

fn includeFiles(value: &str, baseDir: &Path, depth: usize, base: Option<&[Vec<String>]>, out: &mut Parsed) {
    if depth >= maxIncludeDepth {
        out.unsupported.insert("Include 嵌套过深，已停止展开".to_owned());
        return;
    }
    for pattern in splitWords(value) {
        for file in resolveInclude(&pattern, baseDir) {
            parseFile(&file, baseDir, depth + 1, base, out);
        }
    }
}

/// `Include` 路径：`~` 展开，相对路径相对 `~/.ssh`；只支持最后一段文件名中的 `*` / `?`。
fn resolveInclude(pattern: &str, baseDir: &Path) -> Vec<PathBuf> {
    let expanded = expandHome(pattern).unwrap_or_else(|| pattern.to_owned());
    let path = Path::new(&expanded);
    let full = if path.is_absolute() { path.to_path_buf() } else { baseDir.join(path) };
    let Some(name) = full.file_name().map(|n| n.to_string_lossy().into_owned()) else { return Vec::new() };
    if !name.contains(['*', '?']) {
        return vec![full];
    }
    let Some(dir) = full.parent() else { return Vec::new() };
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = read
        .flatten()
        .filter(|e| wildcardMatch(&name, &e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

fn entryFor(alias: &str, blocks: &[Block], records: &[HostRecord]) -> ImportEntry {
    let pick = |key: &str| {
        blocks
            .iter()
            .filter(|b| matchesAll(&b.conds, alias))
            .flat_map(|b| b.options.iter())
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let host = pick("hostname").map(|h| h.replace("%h", alias)).unwrap_or_else(|| alias.to_owned());
    let port = pick("port").and_then(|p| p.parse::<u16>().ok()).filter(|p| *p != 0).unwrap_or(22);
    let username = pick("user").or_else(localUser).unwrap_or_default();
    let keyPath = pick("identityfile").and_then(|p| expandHome(&p));
    let proxyJump = pick("proxyjump").filter(|p| !p.eq_ignore_ascii_case("none"));
    let mut entry = ImportEntry { alias: alias.to_owned(), host, port, username, keyPath, proxyJump, exists: false, changes: Vec::new() };
    if let Some(record) = records.iter().find(|r| r.alias.eq_ignore_ascii_case(alias)) {
        entry.exists = true;
        entry.changes = changesFor(&entry, record, records);
    }
    entry
}

/// 配置未写 `User` 时与 OpenSSH 一样用本机登录名；读不到时留空，由界面提示补填，不猜测。
fn localUser() -> Option<String> {
    ["USER", "USERNAME"].into_iter().filter_map(|k| std::env::var(k).ok()).find(|u| !u.is_empty())
}

/// 已有主机与配置当前导入结果的差异。配置表达不了的部分不比对：钥匙串私钥或密码认证、
/// 无法映射为跳板链的 `ProxyJump`、读不到的用户名，以及已损坏的跳板链。
fn changesFor(entry: &ImportEntry, record: &HostRecord, records: &[HostRecord]) -> Vec<ImportChange> {
    let mut changes = Vec::new();
    let mut add = |field, from: String, to: String| {
        if from != to {
            changes.push(ImportChange { field, from, to });
        }
    };
    add(ImportField::Host, record.host.clone(), entry.host.clone());
    add(ImportField::Port, record.port.to_string(), entry.port.to_string());
    if !entry.username.is_empty() {
        add(ImportField::Username, record.username.clone(), entry.username.clone());
    }
    if matches!(record.authKind, AuthKind::Agent | AuthKind::KeyFile) {
        add(ImportField::KeyPath, record.keyPath.clone().unwrap_or_default(), entry.keyPath.clone().unwrap_or_default());
    }
    let target = match &entry.proxyJump {
        Some(raw) => hopAliases(Some(raw)),
        None => Some(Vec::new()),
    };
    if let (Some(target), Ok(chain)) = (target, jumpChainOf(records, record)) {
        let current: Vec<String> = chain.iter().rev().map(|r| r.alias.clone()).collect();
        let same = current.len() == target.len() && current.iter().zip(&target).all(|(a, b)| a.eq_ignore_ascii_case(b));
        if !same {
            add(ImportField::Jump, current.join(" → "), target.join(" → "));
        }
    }
    changes
}

fn matchesAll(conds: &[Vec<String>], alias: &str) -> bool {
    conds.iter().all(|patterns| blockMatches(patterns, alias))
}

/// OpenSSH 规则：任一正向模式命中且没有被 `!` 否定的模式命中（主机名不区分大小写）。
fn blockMatches(patterns: &[String], alias: &str) -> bool {
    let alias = alias.to_ascii_lowercase();
    let hit = |p: &str| wildcardMatch(&p.to_ascii_lowercase(), &alias);
    let negated = patterns.iter().filter_map(|p| p.strip_prefix('!')).any(hit);
    !negated && patterns.iter().filter(|p| !p.starts_with('!')).any(|p| hit(p))
}

fn wildcardMatch(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// 拆分 `Key value` / `Key=value`，去掉注释与空行；键保持原文写法。
fn splitDirective(raw: &str) -> Option<(String, String)> {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let at = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..at].to_owned();
    let value = line[at..].trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim();
    (!value.is_empty()).then(|| (key, unquote(value)))
}

fn unquote(value: &str) -> String {
    let inner = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
    inner.unwrap_or(value).to_owned()
}

/// 按空白拆词，支持双引号包裹含空格的词。
fn splitWords(value: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in value.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

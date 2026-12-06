//! `~/.ssh/config` 只读解析（`Host` / `HostName` / `User` / `Port` / `IdentityFile` / `ProxyJump`，
//! `Include` 尽力而为）；`Match` 块与不支持的指令列入 `unsupported`。绝不回写该文件。

use super::api::{AuthKind, HostInput, ImportEntry, ImportPreview};
use super::hosts::expandHome;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const maxIncludeDepth: usize = 8;
const maxConfigBytes: u64 = 1024 * 1024;

/// 一个 `Host` 块：模式列表与按出现顺序保留的指令（OpenSSH 规则：同一指令先出现者生效）。
struct Block {
    patterns: Vec<String>,
    options: Vec<(String, String)>,
}

#[derive(Default)]
struct Parsed {
    blocks: Vec<Block>,
    unsupported: BTreeSet<String>,
}

/// 读取并解析本机 SSH 配置；文件不存在时返回空预览。`existing` 为已有别名，用于标记 `exists`。
pub(crate) fn previewFromDisk(existing: &[String]) -> ImportPreview {
    let mut parsed = Parsed::default();
    if let Some(home) = std::env::home_dir() {
        let dir = home.join(".ssh");
        parseFile(&dir.join("config"), &dir, 0, &mut parsed);
    }
    buildPreview(parsed, existing)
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
fn hopAliases(proxyJump: Option<&str>) -> Option<Vec<String>> {
    let hops: Vec<String> = proxyJump?.split(',').map(|p| p.trim().to_owned()).collect();
    let plain = |h: &String| !h.is_empty() && !h.contains(['@', ':', '/']) && !h.chars().any(char::is_whitespace);
    (hops.len() <= super::hosts::maxJumpHops && hops.iter().all(plain)).then_some(hops)
}

fn parseFile(path: &Path, baseDir: &Path, depth: usize, out: &mut Parsed) {
    let Ok(meta) = std::fs::metadata(path) else { return };
    if !meta.is_file() || meta.len() > maxConfigBytes {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        out.unsupported.insert(format!("无法读取配置文件：{}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        return;
    };
    // `Some(i)`：当前在 blocks[i] 内；`None`：顶层或 Match 块（其指令被忽略）。
    let mut current: Option<usize> = None;
    for raw in text.lines() {
        let Some((written, value)) = splitDirective(raw) else { continue };
        let key = written.to_ascii_lowercase();
        match key.as_str() {
            "host" => {
                out.blocks.push(Block { patterns: splitWords(&value), options: Vec::new() });
                current = Some(out.blocks.len() - 1);
            }
            "match" => {
                out.unsupported.insert(format!("Match {value}（条件块未解析）"));
                current = None;
            }
            "include" => {
                includeFiles(&value, baseDir, depth, out);
                current = None;
            }
            _ => recordOption(out, current, (&key, &written), &value),
        }
    }
}

/// `name` 为 `(小写键, 原文写法)`：匹配用小写，提示用户时用原文。
fn recordOption(out: &mut Parsed, current: Option<usize>, name: (&str, &str), value: &str) {
    let (key, written) = name;
    const supported: [&str; 5] = ["hostname", "user", "port", "identityfile", "proxyjump"];
    let Some(index) = current else { return };
    if supported.contains(&key) {
        out.blocks[index].options.push((key.to_owned(), value.to_owned()));
        return;
    }
    let scope = out.blocks[index].patterns.join(" ");
    out.unsupported.insert(format!("{written}（Host {scope}）"));
}

fn includeFiles(value: &str, baseDir: &Path, depth: usize, out: &mut Parsed) {
    if depth >= maxIncludeDepth {
        out.unsupported.insert("Include 嵌套过深，已停止展开".to_owned());
        return;
    }
    for pattern in splitWords(value) {
        for file in resolveInclude(&pattern, baseDir) {
            parseFile(&file, baseDir, depth + 1, out);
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

fn buildPreview(parsed: Parsed, existing: &[String]) -> ImportPreview {
    let mut aliases: Vec<String> = Vec::new();
    for block in &parsed.blocks {
        for p in &block.patterns {
            let concrete = !p.starts_with('!') && !p.contains(['*', '?']);
            if concrete && !aliases.contains(p) {
                aliases.push(p.clone());
            }
        }
    }
    let entries = aliases.iter().map(|alias| entryFor(alias, &parsed.blocks, existing)).collect();
    ImportPreview { entries, unsupported: parsed.unsupported.into_iter().collect() }
}

fn entryFor(alias: &str, blocks: &[Block], existing: &[String]) -> ImportEntry {
    let pick = |key: &str| {
        blocks
            .iter()
            .filter(|b| blockMatches(&b.patterns, alias))
            .flat_map(|b| b.options.iter())
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let host = pick("hostname").map(|h| h.replace("%h", alias)).unwrap_or_else(|| alias.to_owned());
    let port = pick("port").and_then(|p| p.parse::<u16>().ok()).filter(|p| *p != 0).unwrap_or(22);
    let username = pick("user").unwrap_or_else(localUser);
    let keyPath = pick("identityfile").and_then(|p| expandHome(&p));
    let proxyJump = pick("proxyjump").filter(|p| !p.eq_ignore_ascii_case("none"));
    let exists = existing.iter().any(|a| a.eq_ignore_ascii_case(alias));
    ImportEntry { alias: alias.to_owned(), host, port, username, keyPath, proxyJump, exists }
}

fn localUser() -> String {
    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "root".to_owned())
}

/// OpenSSH 规则：任一正向模式命中且没有被 `!` 否定的模式命中。
fn blockMatches(patterns: &[String], alias: &str) -> bool {
    let negated = patterns.iter().filter_map(|p| p.strip_prefix('!')).any(|p| wildcardMatch(p, alias));
    !negated && patterns.iter().filter(|p| !p.starts_with('!')).any(|p| wildcardMatch(p, alias))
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

//! 路径映射与读写边界（设计 §5 路径映射、§6.1、§6.2）。
//!
//! 远端给出的路径先按同步映射换成相对本机工作区的路径，再做词法规范化（不能越过工作区根）、排除清单检查，
//! 最后在本机按真实路径核对仍在工作区内（任何一级是指向工作区外的符号链接都拒绝）。

use super::LinkFail;
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::path::{Path, PathBuf};

/// 密钥类文件（按文件名匹配，任何层级，设计 §6.2）。
const secretPatterns: [&str; 18] = [
    ".env",
    ".env.*",
    "!.env.example",
    "!.env.sample",
    "!.env.template",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "*.keystore",
    "*.jks",
    "*.kdbx",
    "id_rsa*",
    "id_ecdsa*",
    "id_ed25519*",
    "id_dsa*",
    "credentials*.json",
    ".netrc",
];

/// 另外两个常含令牌的配置文件。
const secretNames: [&str; 2] = [".npmrc", ".pypirc"];

/// 读写排除规则：内置清单加主人追加的模式。
pub(crate) struct Exclusions {
    secrets: Gitignore,
    extra: Gitignore,
}

/// 排除规则不区分大小写：macOS、Windows 默认的文件系统上 `.ENV`、`ID_RSA` 就是 `.env`、`id_rsa`（多排除只会更严）。
fn build(lines: &[impl AsRef<str>]) -> Gitignore {
    let mut builder = GitignoreBuilder::new("/");
    let _ = builder.case_insensitive(true);
    for line in lines {
        let _ = builder.add_line(None, line.as_ref());
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

/// 校验主人追加的排除模式（`.gitignore` 语法），返回第一个非法行。
pub(crate) fn invalidExclude(lines: &[String]) -> Option<String> {
    lines.iter().find(|line| GitignoreBuilder::new("/").add_line(None, line).is_err()).cloned()
}

impl Exclusions {
    pub(crate) fn new(extra: &[String]) -> Self {
        Self { secrets: build(&secretPatterns), extra: build(extra) }
    }

    /// 被排除的原因；`None` 表示可以访问。对路径本身与每一级上级目录都检查。
    /// 按 [`fold`] 后的路径段比较：大小写不敏感的文件系统上 `.GIT/config` 就是 `.git/config`。
    pub(crate) fn reason(&self, rel: &str) -> Option<&'static str> {
        if rel.is_empty() {
            return None;
        }
        let parts: Vec<String> = rel.split('/').map(fold).collect();
        if matches!(parts[0].as_str(), ".coda" | ".coda.json" | ".agent" | ".memory") {
            return Some("属于本机专属目录（.coda/、.agent/、.memory/），不对远端开放");
        }
        let temp = crate::remote::sync::rules::tempPrefix.to_lowercase();
        if parts.iter().any(|p| p == ".git" || p.starts_with(&temp)) {
            return Some("属于 .git/ 或同步临时文件，不对远端开放");
        }
        let name = parts[parts.len() - 1].as_str();
        if secretNames.contains(&name) || matches!(self.secrets.matched(name, false), Match::Ignore(_)) {
            return Some("像密钥或凭据文件，不对远端开放");
        }
        if matches!(self.extra.matched_path_or_any_parents(parts.join("/"), false), Match::Ignore(_)) {
            return Some("被主人追加的排除规则排除");
        }
        None
    }

    /// 目录条目是否该隐藏（列目录时用）。
    pub(crate) fn hidden(&self, rel: &str, isDir: bool) -> bool {
        if self.reason(rel).is_some() {
            return true;
        }
        isDir && matches!(self.extra.matched(rel, true), Match::Ignore(_))
    }
}

/// 比较用的路径段：转小写（macOS、Windows 默认的文件系统不区分大小写），并去掉段尾的点和空格（Windows 打开文件时会去掉）。
fn fold(part: &str) -> String {
    part.trim_end_matches(['.', ' ']).to_lowercase()
}

/// 词法规范化：拼接、去掉 `.`、解析 `..`；越过根目录返回错误。结果为相对工作区的路径（根为空）。
fn normalize(base: &str, raw: &str) -> Result<String, LinkFail> {
    let mut parts: Vec<&str> = if base.is_empty() { Vec::new() } else { base.split('/').collect() };
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(LinkFail::outside("路径越过了本机工作区根目录"));
                }
            }
            other => {
                if other.contains('\0') || other.chars().any(char::is_control) || other.len() > 255 {
                    return Err(LinkFail::outside("路径含非法字符"));
                }
                parts.push(other);
            }
        }
    }
    let rel = parts.join("/");
    if rel.len() > 4096 {
        return Err(LinkFail::outside("路径过长"));
    }
    Ok(rel)
}

/// 远端目录 `dir` 在远端绑定目录 `remoteRoot` 内时返回相对路径（根为空）。
pub(crate) fn remoteRel(remoteRoot: &str, dir: &str) -> Option<String> {
    let root = remoteRoot.trim_end_matches('/');
    if dir == root || (root.is_empty() && dir == "/") {
        return Some(String::new());
    }
    let rest = dir.strip_prefix(root)?.strip_prefix('/')?;
    normalize("", rest).ok()
}

/// 把远端给出的路径换成相对本机工作区的路径（设计 §5）。
pub(crate) fn mapPath(remoteRoot: &str, cwd: &str, raw: &str) -> Result<String, LinkFail> {
    if raw.starts_with('/') {
        return remoteRel(remoteRoot, raw).ok_or_else(|| LinkFail::outside(format!("{raw} 不在同步工作区（远端 {remoteRoot}）内")));
    }
    let base = remoteRel(remoteRoot, cwd).unwrap_or_default();
    normalize(&base, raw)
}

/// 本机绝对路径：`root` 为工作区根（已规范化的真实路径）。
pub(crate) fn localPath(root: &Path, rel: &str) -> PathBuf {
    if rel.is_empty() { root.to_path_buf() } else { rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part)) }
}

/// 已存在的路径：按真实路径核对仍在工作区内（穿过指向工作区外的符号链接即拒绝）。
pub(crate) fn existing(root: &Path, rel: &str) -> Result<PathBuf, LinkFail> {
    let path = localPath(root, rel);
    let real = dunce::canonicalize(&path).map_err(|_| LinkFail::notFound(format!("本机没有 {}", display(rel))))?;
    if !real.starts_with(root) {
        return Err(LinkFail::outside("路径经符号链接指向了本机工作区以外"));
    }
    Ok(real)
}

/// 写入目标在本机的真实相对路径：已存在的部分按真实路径取，尚不存在的部分原样接上；经符号链接穿出工作区即拒绝。
/// 大小写不敏感的文件系统（`.GIT/config`）、Windows 短文件名（`GIT~1/config`）与 `.git::$INDEX_ALLOCATION/config`
/// 这类写法都会落到 `.git/` 里，写入前须按这里的结果再判一次排除清单、同步范围与信任门。
/// Windows 会去掉段尾的点和空格、把冒号当作备用数据流，尚不存在的段无法按真实路径核对，这类写法在 Windows 上一律拒绝。
pub(crate) fn realRel(root: &Path, rel: &str) -> Result<String, LinkFail> {
    let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    if cfg!(windows) && parts.iter().any(|p| p.ends_with(['.', ' ']) || p.contains(':')) {
        return Err(LinkFail::outside("路径段以点或空格结尾或含冒号：Windows 会改写这类路径，不能经联调写入"));
    }
    let mut cur = root.to_path_buf();
    let mut found = 0;
    for part in &parts {
        cur.push(part);
        if std::fs::symlink_metadata(&cur).is_err() {
            break;
        }
        found += 1;
    }
    let mut real: Vec<String> = Vec::new();
    if found > 0 {
        let path = dunce::canonicalize(localPath(root, &parts[..found].join("/"))).map_err(|e| LinkFail::io(format!("无法解析本机路径：{e}")))?;
        let inner = path.strip_prefix(root).map_err(|_| LinkFail::outside("路径经符号链接指向了本机工作区以外"))?;
        real.extend(inner.components().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    }
    real.extend(parts[found..].iter().map(|p| (*p).to_owned()));
    Ok(real.join("/"))
}

/// 写入前准备父目录：逐级必须是真实目录（不穿过符号链接），缺失则创建。
pub(crate) fn prepareParents(root: &Path, rel: &str) -> Result<PathBuf, LinkFail> {
    let parts: Vec<&str> = rel.split('/').collect();
    let mut cur = root.to_path_buf();
    for part in &parts[..parts.len().saturating_sub(1)] {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(LinkFail::outside("上级路径不是普通目录（含符号链接）")),
            Err(_) => std::fs::create_dir(&cur).map_err(|e| LinkFail::io(format!("无法创建本机目录：{e}")))?,
        }
    }
    cur.push(parts[parts.len() - 1]);
    if std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(LinkFail::outside("目标是符号链接，不能经联调写入"));
    }
    Ok(cur)
}

/// 展示用的相对路径（根显示为「工作区根」）。
pub(crate) fn display(rel: &str) -> String {
    if rel.is_empty() { "工作区根目录".to_owned() } else { rel.to_owned() }
}


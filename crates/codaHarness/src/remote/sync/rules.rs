//! 同步规则集（设计 §6.3、§6.8）：基于 `ignore` 的对称过滤。
//! 只读取仓库内各级 `.gitignore`、`.git/info/exclude` 与绑定自带规则，**绝不**读取全局 `core.excludesFile` 与用户级忽略文件。
//! 规则集在本机计算：本机侧读本机文件，远端侧读从远端取回的同名文件内容，两端用同一套判定函数。

use super::super::syncApi::{SyncFilter, SyncFilterMode, SyncReviewCategory};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::collections::BTreeMap;

/// 同步落盘用的临时文件名前缀（任何层级都不同步）。
pub(crate) const tempPrefix: &str = ".codaSync-";

/// 默认排除的系统垃圾文件（任何目录层级）。
const junkNames: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// 可执行配置清单（设计 §6.8，`.gitignore` 语法）。
const execPatterns: [&str; 31] = [
    "package.json",
    "bun.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "Cargo.lock",
    "Cargo.toml",
    "build.rs",
    "**/.cargo/config*",
    "rust-toolchain*",
    "Makefile",
    "CMakeLists.txt",
    ".npmrc",
    ".yarnrc*",
    "bunfig.toml",
    ".envrc",
    ".tool-versions",
    "pyproject.toml",
    "setup.py",
    "requirements*.txt",
    ".pre-commit-config.yaml",
    ".husky/",
    ".githooks/",
    "lefthook.y*ml",
    ".lefthook.y*ml",
    "/.vscode/",
    "/.idea/",
    "/.devcontainer/",
    "**/.vscode/tasks.json",
    "**/.vscode/settings.json",
    "**/.vscode/launch.json",
];

/// Agent 指令文件清单。
const agentPatterns: [&str; 6] = ["AGENTS.md", "CLAUDE.md", "/.claude/", "/.cursor/", ".cursorrules", "SKILL.md"];

/// 信任门清单匹配器。
pub(crate) struct TrustGate {
    exec: Gitignore,
    agent: Gitignore,
}

/// 信任门清单不区分大小写：macOS、Windows 默认的文件系统上 `PACKAGE.JSON` 就是 `package.json`，GNU make 也读 `makefile`
///（多拦只会多弹一次确认）。
fn buildMatcher(patterns: &[&str]) -> Gitignore {
    let mut builder = GitignoreBuilder::new("/");
    let _ = builder.case_insensitive(true);
    for line in patterns {
        let _ = builder.add_line(None, line);
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

impl TrustGate {
    pub(crate) fn new() -> Self {
        Self { exec: buildMatcher(&execPatterns), agent: buildMatcher(&agentPatterns) }
    }

    /// 命中清单的类别；Agent 指令优先于可执行配置。
    pub(crate) fn classify(&self, rel: &str) -> Option<SyncReviewCategory> {
        let hit = |gi: &Gitignore| matches!(gi.matched_path_or_any_parents(rel, false), Match::Ignore(_));
        if hit(&self.agent) {
            Some(SyncReviewCategory::Agent)
        } else if hit(&self.exec) {
            Some(SyncReviewCategory::Exec)
        } else {
            None
        }
    }
}

/// 判定结果：为何不同步（供界面展示与计数）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Include,
    /// 安全硬排除（`.git/` 等，任何模式不可关闭）。
    Hard,
    Excluded,
}

/// 某一端的规则集。
pub(crate) struct RuleSet {
    mode: SyncFilterMode,
    syncEnv: bool,
    syncMemory: bool,
    levels: BTreeMap<String, Gitignore>,
    info: Option<Gitignore>,
    custom: Gitignore,
    force: Gitignore,
    exclude: Gitignore,
}

fn compile(lines: &[String]) -> Gitignore {
    let mut builder = GitignoreBuilder::new("/");
    for line in lines {
        let _ = builder.add_line(None, line);
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

/// 校验规则语法（`.gitignore` 语法），返回第一个非法行。
pub(crate) fn firstInvalidRule(lines: &[String]) -> Option<String> {
    let mut builder = GitignoreBuilder::new("/");
    lines.iter().find(|line| builder.add_line(None, line).is_err()).cloned()
}

fn levelOf(dirRel: &str, text: &str) -> Gitignore {
    let mut builder = GitignoreBuilder::new("/");
    for line in text.lines() {
        let _ = builder.add_line(None, line);
    }
    let _ = dirRel;
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

fn parentOf(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn baseName(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

impl RuleSet {
    /// `gitignores` 为（目录相对路径，文件内容）；根目录用空串。
    pub(crate) fn new(filter: &SyncFilter, gitignores: Vec<(String, String)>, infoExclude: Option<String>) -> Self {
        let levels = gitignores.iter().map(|(dir, text)| (dir.clone(), levelOf(dir, text))).collect();
        Self {
            mode: filter.mode,
            syncEnv: filter.syncEnv,
            syncMemory: filter.syncMemory,
            levels,
            info: infoExclude.map(|text| levelOf("", &text)),
            custom: compile(&filter.rules),
            force: compile(&filter.forceInclude),
            exclude: compile(&filter.exclude),
        }
    }

    /// 扫描中途发现某目录的 `.gitignore` 时追加一级。
    pub(crate) fn addLevel(&mut self, dirRel: &str, text: &str) {
        self.levels.insert(dirRel.to_owned(), levelOf(dirRel, text));
    }

    pub(crate) fn setInfo(&mut self, text: &str) {
        self.info = Some(levelOf("", text));
    }

    /// 安全硬排除（§6.8）：任意层级的 `.git`，根下的 `.coda`、`.coda.json`、`.agent`（Coda 的会话与附件，本机专属）、
    /// `.memory`（可单独开启）。
    fn hard(&self, rel: &str) -> bool {
        let mut parts = rel.split('/');
        let first = parts.next().unwrap_or("");
        if matches!(first, ".coda" | ".coda.json" | ".agent") || (first == ".memory" && !self.syncMemory) {
            return true;
        }
        rel.split('/').any(|part| part == ".git" || part.starts_with(tempPrefix))
    }

    fn gitIgnored(&self, rel: &str, isDir: bool) -> bool {
        let mut dir = parentOf(rel);
        loop {
            if let Some(level) = self.levels.get(dir) {
                let sub = if dir.is_empty() { rel } else { &rel[dir.len() + 1..] };
                match level.matched(sub, isDir) {
                    Match::Ignore(_) => return true,
                    Match::Whitelist(_) => return false,
                    Match::None => {}
                }
            }
            if dir.is_empty() {
                break;
            }
            dir = parentOf(dir);
        }
        self.info.as_ref().is_some_and(|info| matches!(info.matched(rel, isDir), Match::Ignore(_)))
    }

    /// 只判定这一条路径本身（不看祖先目录）。
    pub(crate) fn decide(&self, rel: &str, isDir: bool) -> Verdict {
        if self.hard(rel) {
            return Verdict::Hard;
        }
        if junkNames.contains(&baseName(rel)) {
            return Verdict::Excluded;
        }
        if matches!(self.exclude.matched(rel, isDir), Match::Ignore(_)) {
            return Verdict::Excluded;
        }
        if matches!(self.force.matched(rel, isDir), Match::Ignore(_)) {
            return Verdict::Include;
        }
        let included = match self.mode {
            SyncFilterMode::All => true,
            SyncFilterMode::Custom => !matches!(self.custom.matched(rel, isDir), Match::Ignore(_)),
            SyncFilterMode::Gitignore => !self.gitIgnored(rel, isDir) || (self.syncEnv && !isDir && baseName(rel).starts_with(".env")),
        };
        if included { Verdict::Include } else { Verdict::Excluded }
    }

    /// 路径及其全部祖先目录都被纳入同步。
    pub(crate) fn allowed(&self, rel: &str, isDir: bool) -> bool {
        let mut end = 0;
        while let Some(pos) = rel[end..].find('/') {
            end += pos;
            if self.decide(&rel[..end], true) != Verdict::Include {
                return false;
            }
            end += 1;
        }
        self.decide(rel, isDir) == Verdict::Include
    }

    /// 路径是否为某级 `.gitignore` 或 `.git/info/exclude` 本身（其变化需要重新计算规则集）。
    pub(crate) fn isRuleFile(rel: &str) -> bool {
        baseName(rel) == ".gitignore" || rel == ".git/info/exclude"
    }
}

/// 把远端报告的被忽略目录转成 `inotifywait --exclude` 的扩展正则（匹配相对根的路径前缀）。
pub(crate) fn watchExcludeRegex(dirs: &[String]) -> String {
    let mut alternatives = vec![r"\.git".to_owned()];
    for dir in dirs.iter().take(200) {
        alternatives.push(regexEscape(dir.trim_end_matches('/')));
    }
    format!("^\\./({})(/|$)", alternatives.join("|"))
}

fn regexEscape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "\\^$.|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

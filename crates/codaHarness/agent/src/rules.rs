//! 与同步引擎同一套判定语义的规则集（`crates/codaHarness/src/remote/sync/rules.rs` 的助手侧对应）：
//! 只读取仓库内各级 `.gitignore`、`.git/info/exclude` 与本地下发的绑定规则，绝不读取全局忽略文件。
//! 本地侧收到列表后仍会用自己的规则集二次过滤，两端判定一致。

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::Deserialize;
use std::collections::BTreeMap;

/// 同步落盘用的临时文件名前缀（任何层级都不同步）。
pub const tempPrefix: &str = ".codaSync-";
const junkNames: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// 本地下发的过滤配置（字段与 `SyncFilter` 一致）。
#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct RuleSpec {
    pub mode: String,
    pub syncEnv: bool,
    pub syncMemory: bool,
    pub rules: Vec<String>,
    pub forceInclude: Vec<String>,
    pub exclude: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Include,
    /// 安全硬排除（任何模式不可关闭）。
    Hard,
    Excluded,
}

pub struct Rules {
    spec: RuleSpec,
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

fn fromText(text: &str) -> Gitignore {
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    compile(&lines)
}

fn parentOf(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn baseName(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

impl Rules {
    pub fn new(spec: &RuleSpec) -> Self {
        Self { custom: compile(&spec.rules), force: compile(&spec.forceInclude), exclude: compile(&spec.exclude), spec: spec.clone(), levels: BTreeMap::new(), info: None }
    }

    pub fn gitignoreMode(&self) -> bool {
        !matches!(self.spec.mode.as_str(), "all" | "custom")
    }

    pub fn addLevel(&mut self, dirRel: &str, text: &str) {
        self.levels.insert(dirRel.to_owned(), fromText(text));
    }

    pub fn setInfo(&mut self, text: &str) {
        self.info = Some(fromText(text));
    }

    /// 安全硬排除（设计 §6.8）：任意层级的 `.git`，根下的 `.coda`、`.coda.json`、`.agent`（Coda 的会话与附件，本机专属）、
    /// `.memory`（可单独开启）。
    pub fn hard(&self, rel: &str) -> bool {
        let first = rel.split('/').next().unwrap_or("");
        if matches!(first, ".coda" | ".coda.json" | ".agent") || (first == ".memory" && !self.spec.syncMemory) {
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

    /// 只判定这一条路径本身（调用方保证祖先目录已被纳入）。
    pub fn decide(&self, rel: &str, isDir: bool) -> Verdict {
        if self.hard(rel) {
            return Verdict::Hard;
        }
        if junkNames.contains(&baseName(rel)) || matches!(self.exclude.matched(rel, isDir), Match::Ignore(_)) {
            return Verdict::Excluded;
        }
        if matches!(self.force.matched(rel, isDir), Match::Ignore(_)) {
            return Verdict::Include;
        }
        let included = match self.spec.mode.as_str() {
            "all" => true,
            "custom" => !matches!(self.custom.matched(rel, isDir), Match::Ignore(_)),
            _ => !self.gitIgnored(rel, isDir) || (self.spec.syncEnv && !isDir && baseName(rel).starts_with(".env")),
        };
        if included { Verdict::Include } else { Verdict::Excluded }
    }
}

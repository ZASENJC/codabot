//! `skills` 服务：对齐旧 `agent/skills/index.ts` 的 `createSkillContext`。
//! 工作区技能在 `<工作区>/skill`，全局技能在 `<数据根>/skills`。只经 `ScopedFiles` 读写，
//! 不跟随符号链接；工作区写入前核对租约。
//! ACT: 旧实现用 `ignore` 库匹配 `.gitignore`；这里是子集（通配符 `* ? **`、字符组、`!` 取反、
//! 行首 `/`、行尾 `/`），不处理转义以外的特殊写法，需要时再换成完整实现。
use super::common::{badRequest, storage, upstream};
use coda_contracts::HostFailure;
use coda_core::{
    lease::Leases,
    storage::{FileKind, ScopedFiles, WriteMode},
};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
};

const maxFileBytes: usize = 20 * 1024 * 1024;
const staticBuiltin: &[&str] = &["canvas", "episodeWorkflow", "memoryImport", "workflow"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scope {
    Workspace,
    Global,
}

impl Scope {
    pub(crate) fn parse(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "workspace" => Some(Self::Workspace),
            "global" => Some(Self::Global),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Global => "global",
        }
    }
    fn folder(self) -> &'static str {
        match self {
            Self::Workspace => "skill",
            Self::Global => "skills",
        }
    }
}

#[derive(Clone)]
pub(crate) struct SkillService {
    data: PathBuf,
    builtinRoots: Vec<PathBuf>,
}

/// 一次受信调用的技能范围：工作区目录与租约身份只来自宿主。
pub(crate) struct SkillCall<'a> {
    pub(crate) workspace: &'a Path,
    pub(crate) leaseClient: Option<&'a str>,
}

pub(crate) struct Skill {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) scope: Scope,
    /// 相对所属根目录（工作区或数据根）的路径，用 `/` 分隔。
    pub(crate) fileRel: String,
    pub(crate) baseRel: String,
    pub(crate) disableModelInvocation: bool,
}

struct Located {
    name: String,
    scope: Scope,
    path: String,
    targetRel: String,
    manifest: bool,
}

pub(crate) fn frontmatter(content: &str) -> Result<Map<String, Value>, String> {
    let text = content
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if !text.starts_with("---") {
        return Ok(Map::new());
    }
    let Some(end) = text[3..].find("\n---").map(|index| index + 3) else {
        return Ok(Map::new());
    };
    let rest = &text[3..end];
    let yaml = rest
        .strip_prefix('\n')
        .or_else(|| rest.split_once('\n').map(|(_, body)| body))
        .unwrap_or("");
    let parsed: Value = serde_yaml_ng::from_str(yaml).map_err(|error| error.to_string())?;
    Ok(match parsed {
        Value::Object(map) => map,
        _ => Map::new(),
    })
}

struct Rule {
    negated: bool,
    dirOnly: bool,
    regex: Regex,
}

fn globRegex(pattern: &str) -> Option<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                let atStart = i == 0 || chars[i - 1] == '/';
                if atStart && chars.get(i + 2) == Some(&'/') {
                    out.push_str("(?:.*/)?");
                    i += 3;
                } else {
                    out.push_str(".*");
                    i += 2;
                }
            }
            '*' => {
                out.push_str("[^/]*");
                i += 1;
            }
            '?' => {
                out.push_str("[^/]");
                i += 1;
            }
            '[' => {
                let close = chars[i + 1..].iter().position(|c| *c == ']')? + i + 1;
                let body: String = chars[i + 1..close].iter().collect();
                let body = body
                    .strip_prefix('!')
                    .map_or(body.clone(), |rest| format!("^{rest}"));
                out.push('[');
                out.push_str(&body.replace('\\', "\\\\"));
                out.push(']');
                i = close + 1;
            }
            '\\' if i + 1 < chars.len() => {
                out.push_str(&regex::escape(&chars[i + 1].to_string()));
                i += 2;
            }
            c => {
                out.push_str(&regex::escape(&c.to_string()));
                i += 1;
            }
        }
    }
    Some(out)
}

fn rule(line: &str, prefix: &str) -> Option<Rule> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let negated = line.starts_with('!');
    let body = line
        .strip_prefix('!')
        .or_else(|| line.strip_prefix("\\!"))
        .unwrap_or(line);
    let body = body.strip_prefix('/').unwrap_or(body);
    let full = format!("{prefix}{}", body.trim_end());
    let dirOnly = full.ends_with('/');
    let core = full.trim_end_matches('/');
    let anchored = core.contains('/');
    let source = globRegex(core)?;
    let pattern = if anchored {
        format!("^{source}$")
    } else {
        format!("^(?:.*/)?{source}$")
    };
    Some(Rule {
        negated,
        dirOnly,
        regex: Regex::new(&pattern).ok()?,
    })
}

#[derive(Default)]
struct Matcher(Vec<Rule>);

impl Matcher {
    fn ignores(&self, path: &str) -> bool {
        let isDir = path.ends_with('/');
        let target = path.trim_end_matches('/');
        let mut ignored = false;
        for rule in &self.0 {
            if (rule.dirOnly && !isDir) || !rule.regex.is_match(target) {
                continue;
            }
            ignored = !rule.negated;
        }
        ignored
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

impl SkillService {
    pub(crate) fn new(data: PathBuf, bundle: Option<&Path>) -> Self {
        // 随包技能目录：发行包旁的 `skills`，开发构建再加上源码里的 `packages/skills`。
        let assets = bundle.and_then(Path::parent);
        let builtinRoots = assets
            .map(|dir| dir.join("skills"))
            .into_iter()
            .chain(
                assets
                    .and_then(Path::parent)
                    .map(|dir| dir.join("packages").join("skills")),
            )
            .collect();
        Self { data, builtinRoots }
    }

    pub(crate) fn builtin(&self) -> BTreeSet<String> {
        let mut names: BTreeSet<String> = staticBuiltin.iter().map(|n| (*n).to_owned()).collect();
        for root in &self.builtinRoots {
            if let Ok(files) = ScopedFiles::openUnleased(root)
                && let Ok(entries) = files.list("")
            {
                names.extend(
                    entries
                        .into_iter()
                        .filter(|e| e.kind == FileKind::Directory)
                        .map(|e| e.name),
                );
            }
        }
        names
    }

    pub(crate) fn isBuiltin(&self, name: &str) -> bool {
        self.builtin().iter().any(|b| b.eq_ignore_ascii_case(name))
    }

    fn disabled(&self) -> HashSet<String> {
        ScopedFiles::openUnleased(&self.data)
            .and_then(|files| files.read("settings.json", 16 * 1024 * 1024))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|conf| conf["disabledSkills"].as_array().cloned())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    }

    fn load(files: &ScopedFiles, rel: &str, scope: Scope, out: &mut Vec<Skill>) {
        let declared = basename(rel) == "SKILL.md";
        let Ok(bytes) = files.read(rel, maxFileBytes) else {
            return;
        };
        let Ok(meta) = frontmatter(&String::from_utf8_lossy(&bytes)) else {
            return;
        };
        let Some(description) = meta
            .get("description")
            .and_then(Value::as_str)
            .filter(|d| !d.trim().is_empty())
        else {
            return;
        };
        let _ = declared;
        let baseRel = dirname(rel).to_owned();
        let name = meta
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty())
            .map_or_else(|| basename(&baseRel).to_owned(), str::to_owned);
        out.push(Skill {
            name,
            description: description.to_owned(),
            scope,
            fileRel: rel.to_owned(),
            baseRel,
            disableModelInvocation: meta.get("disable-model-invocation")
                == Some(&Value::Bool(true)),
        });
    }

    fn walk(
        files: &ScopedFiles,
        dir: &str,
        root: &str,
        matcher: &mut Matcher,
        scope: Scope,
        out: &mut Vec<Skill>,
    ) {
        let Ok(mut entries) = files.list(dir) else {
            return;
        };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let prefix = if dir == root {
            String::new()
        } else {
            format!("{}/", &dir[root.len() + 1..])
        };
        for name in [".gitignore", ".ignore", ".fdignore"] {
            let isFile = entries
                .iter()
                .any(|e| e.name == name && e.kind == FileKind::File);
            if let (true, Ok(bytes)) = (isFile, files.read(&format!("{dir}/{name}"), 1024 * 1024)) {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                matcher
                    .0
                    .extend(text.lines().filter_map(|line| rule(line, &prefix)));
            }
        }
        let manifest = entries
            .iter()
            .any(|e| e.name == "SKILL.md" && e.kind == FileKind::File);
        if manifest && !matcher.ignores(&format!("{prefix}SKILL.md")) {
            Self::load(files, &format!("{dir}/SKILL.md"), scope, out);
            return;
        }
        for entry in entries {
            if entry.name.starts_with('.') || entry.name == "node_modules" {
                continue;
            }
            let child = format!("{dir}/{}", entry.name);
            match entry.kind {
                FileKind::Directory => {
                    if !matcher.ignores(&format!("{prefix}{}/", entry.name)) {
                        Self::walk(files, &child, root, matcher, scope, out);
                    }
                }
                FileKind::File if dir == root && entry.name.ends_with(".md") => {
                    if !matcher.ignores(&format!("{prefix}{}", entry.name)) {
                        Self::load(files, &child, scope, out);
                    }
                }
                FileKind::File => {}
            }
        }
    }

    pub(crate) fn scan(&self, files: &ScopedFiles, scope: Scope) -> Vec<Skill> {
        let mut out = Vec::new();
        Self::walk(
            files,
            scope.folder(),
            scope.folder(),
            &mut Matcher::default(),
            scope,
            &mut out,
        );
        out
    }

    /// 工作区优先；系统内置技能不会被工作区同名文件覆盖或屏蔽。
    fn discover(&self, call: &SkillCall, scope: Option<Scope>) -> Vec<Skill> {
        let mut merged: Vec<Skill> = Vec::new();
        let mut seen = HashSet::new();
        let mut collect = |skills: Vec<Skill>| {
            for skill in skills {
                if seen.insert(skill.name.clone()) {
                    merged.push(skill);
                }
            }
        };
        if scope != Some(Scope::Global)
            && let Ok(files) = ScopedFiles::openUnleased(call.workspace)
        {
            let builtin = self.builtin();
            collect(
                self.scan(&files, Scope::Workspace)
                    .into_iter()
                    .filter(|s| !builtin.iter().any(|b| b.eq_ignore_ascii_case(&s.name)))
                    .collect(),
            );
        }
        if scope != Some(Scope::Workspace)
            && let Ok(files) = ScopedFiles::openUnleased(&self.data)
        {
            let disabled = self.disabled();
            collect(
                self.scan(&files, Scope::Global)
                    .into_iter()
                    .filter(|s| !disabled.contains(&s.name))
                    .collect(),
            );
        }
        merged
    }

    pub(crate) fn list(&self, call: &SkillCall, scope: Option<Scope>) -> Value {
        let skills: Vec<Value> = self
            .discover(call, scope)
            .into_iter()
            .map(|skill| {
                let root = match skill.scope {
                    Scope::Workspace => call.workspace.to_owned(),
                    Scope::Global => self.data.clone(),
                };
                json!({
                    "name": skill.name,
                    "description": skill.description,
                    "filePath": root.join(&skill.fileRel).to_string_lossy(),
                    "disableModelInvocation": skill.disableModelInvocation,
                    "scope": skill.scope.name(),
                })
            })
            .collect();
        json!({ "skills": skills })
    }

    fn files(&self, call: &SkillCall, scope: Scope) -> Result<ScopedFiles, HostFailure> {
        let root = match scope {
            Scope::Workspace => call.workspace,
            Scope::Global => &self.data,
        };
        ScopedFiles::openUnleased(root).map_err(storage)
    }

    fn locate(
        &self,
        call: &SkillCall,
        name: &str,
        requested: Option<Scope>,
        path: Option<&str>,
        create: bool,
    ) -> Result<Located, HostFailure> {
        let scope = if create {
            Some(requested.unwrap_or(Scope::Workspace))
        } else {
            requested
        };
        let skill = self
            .discover(call, scope)
            .into_iter()
            .find(|skill| skill.name == name);
        if skill.is_none() && !create {
            return Err(upstream(format!("技能不存在：{name}")));
        }
        if skill.is_none()
            && (name.len() > 64
                || !name.starts_with(|c: char| c.is_ascii_lowercase())
                || !name.chars().all(|c| c.is_ascii_alphanumeric()))
        {
            return Err(upstream("新技能名称必须为不超过 64 字符的小驼峰"));
        }
        let target = scope
            .or(skill.as_ref().map(|s| s.scope))
            .unwrap_or(Scope::Workspace);
        let baseRel = skill.as_ref().map_or_else(
            || format!("{}/{name}", target.folder()),
            |s| s.baseRel.clone(),
        );
        let file = path.map_or_else(
            || {
                skill
                    .as_ref()
                    .map_or("SKILL.md", |s| basename(&s.fileRel))
                    .to_owned()
            },
            str::to_owned,
        );
        let mut parts = Vec::new();
        for part in file
            .split(['/', '\\'])
            .filter(|p| !p.is_empty() && *p != ".")
        {
            if part == ".." {
                return Err(upstream("路径超出技能目录"));
            }
            parts.push(part);
        }
        let Some(last) = parts.last() else {
            return Err(badRequest("技能文件路径无效"));
        };
        let path = parts.join("/");
        if skill.is_none() && path != "SKILL.md" {
            return Err(upstream("请先创建技能的 SKILL.md，再添加参考资料"));
        }
        let targetRel = format!("{baseRel}/{path}");
        let manifest = last.eq_ignore_ascii_case("skill.md")
            || skill.as_ref().is_some_and(|s| s.fileRel == targetRel);
        Ok(Located {
            name: name.to_owned(),
            scope: target,
            path,
            targetRel,
            manifest,
        })
    }

    pub(crate) fn read(
        &self,
        call: &SkillCall,
        name: &str,
        scope: Option<Scope>,
        path: Option<&str>,
    ) -> Result<Value, HostFailure> {
        let located = self.locate(call, name, scope, path, false)?;
        let files = self.files(call, located.scope)?;
        let meta = files.stat(&located.targetRel).map_err(storage)?;
        if meta.kind != FileKind::File {
            return Err(upstream("只能读取普通文件"));
        }
        let bytes = files
            .read(&located.targetRel, maxFileBytes)
            .map_err(storage)?;
        let content =
            String::from_utf8(bytes).map_err(|_| upstream("技能文件不是有效的 UTF-8 文本"))?;
        Ok(json!({
            "name": located.name,
            "scope": located.scope.name(),
            "path": located.path,
            "content": content,
        }))
    }

    pub(crate) fn write(
        &self,
        call: &SkillCall,
        name: &str,
        scope: Option<Scope>,
        path: Option<&str>,
        content: &str,
        create: bool,
    ) -> Result<Value, HostFailure> {
        if self.isBuiltin(name) {
            return Err(upstream(format!("内置技能“{name}”不能被修改或同名覆盖")));
        }
        let located = self.locate(call, name, scope, path, create)?;
        if located.manifest {
            let meta = frontmatter(content).map_err(upstream)?;
            let described = meta
                .get("description")
                .and_then(Value::as_str)
                .is_some_and(|d| !d.trim().is_empty());
            if meta.get("name").and_then(Value::as_str) != Some(name) || !described {
                return Err(upstream("SKILL.md 必须包含匹配的 name 和非空 description"));
            }
        }
        if located.scope == Scope::Workspace {
            Leases::assertWrite(call.workspace, call.leaseClient).map_err(storage)?;
        }
        let files = self.files(call, located.scope)?;
        if create {
            files
                .mkdir(dirname(&located.targetRel), true)
                .map_err(storage)?;
        } else if files.stat(&located.targetRel).map_err(storage)?.kind != FileKind::File {
            return Err(upstream("只能修改已有的普通文件"));
        }
        let mode = if create {
            WriteMode::Exclusive
        } else {
            WriteMode::Atomic
        };
        files
            .write(&located.targetRel, content.as_bytes(), mode, None)
            .map_err(storage)?;
        Ok(json!({
            "name": located.name,
            "scope": located.scope.name(),
            "path": located.path,
        }))
    }
}

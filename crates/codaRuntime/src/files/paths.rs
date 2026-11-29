use super::{FilePolicy, FileResult};
use coda_core::{
    lease::Leases,
    storage::{PathKey, ScopedFiles, StorageError},
};
use std::path::{Component, Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// 这些目录、客户端和 Coda 身份只从宿主的本次调用上下文取得。
#[derive(Clone)]
pub struct FileGrant {
    pub workspace: PathBuf,
    pub clientId: String,
    pub botStoreId: Option<String>,
    pub boundWorkspace: Option<PathBuf>,
    pub globalSkills: Option<PathBuf>,
    pub userHome: Option<PathBuf>,
    pub restricted: bool,
}

struct Root {
    path: PathBuf,
    scope: ScopedFiles,
}

impl Root {
    fn open(path: &Path, client: &str) -> FileResult<Self> {
        if !path.is_absolute() {
            return Err("工作区需要绝对路径".into());
        }
        let path = dunce::canonicalize(path).map_err(error)?;
        let scope = Leases::open(&path, client)
            .and_then(|l| l.scope(""))
            .map_err(error)?;
        Ok(Self { path, scope })
    }
}

pub struct WorkspaceFiles {
    workspace: Root,
    bound: Option<Root>,
    globalSkills: Option<Root>,
    grant: FileGrant,
}

pub(super) struct Target<'a> {
    pub scope: &'a ScopedFiles,
    pub relative: String,
    pub absolute: PathBuf,
}

pub(super) fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn isBotStoreId(val: &str) -> bool {
    val.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("cd-"))
        && val.len() == 39
        && uuid::Uuid::try_parse(&val[3..]).is_ok()
}

fn top(path: &Path) -> &str {
    path.iter().next().and_then(|s| s.to_str()).unwrap_or("")
}
fn homePrefix(name: &str) -> bool {
    matches!(name, "shared" | "assets" | "skill") || isBotStoreId(name)
}

fn clean(path: &Path) -> FileResult<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => (),
            Component::ParentDir => {
                if !out.pop() {
                    return Err("路径超出根目录".into());
                }
            }
            _ => out.push(c),
        }
    }
    Ok(out)
}

// Windows 工具的输入也可以是 Git Bash、WSL 或 Cygwin 的盘符路径。
fn native(input: &str, userHome: Option<&Path>) -> FileResult<PathBuf> {
    let normalized = input.strip_prefix('@').unwrap_or(input).replace(
        [
            '\u{a0}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}',
            '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200a}', '\u{202f}', '\u{205f}',
            '\u{3000}',
        ],
        " ",
    );
    if normalized.starts_with("file://") {
        return url::Url::parse(&normalized)
            .ok()
            .and_then(|u| u.to_file_path().ok())
            .ok_or_else(|| "文件 URL 无效".into());
    }
    #[cfg(windows)]
    if !normalized.contains('\\') && normalized.starts_with('/') {
        let rest = normalized
            .strip_prefix("/mnt/")
            .or_else(|| normalized.strip_prefix("/cygdrive/"))
            .unwrap_or(&normalized[1..]);
        let (drive, suffix) = rest.split_once('/').unwrap_or((rest, ""));
        if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
            return Ok(PathBuf::from(format!(
                "{}:/{suffix}",
                drive.to_ascii_uppercase()
            )));
        }
    }
    let path = Path::new(&normalized);
    if let Ok(rest) = path.strip_prefix("~") {
        return userHome
            .map(|h| h.join(rest))
            .ok_or_else(|| "未提供用户目录".into());
    }
    Ok(path.to_path_buf())
}

fn relative(root: &Path, path: &Path) -> Option<PathBuf> {
    // 授权目录与输入可能分别使用普通盘符和 Windows verbatim 前缀。
    let root = dunce::simplified(root);
    let path = dunce::simplified(path);
    if let Ok(suffix) = path.strip_prefix(root) {
        return Some(suffix.to_owned());
    }
    if !cfg!(any(windows, target_os = "macos")) {
        return None;
    }
    let mut parts = path.components();
    for prefix in root.components() {
        let component = parts.next()?;
        if component
            .as_os_str()
            .to_str()?
            .nfd()
            .collect::<String>()
            .to_lowercase()
            != prefix
                .as_os_str()
                .to_str()?
                .nfd()
                .collect::<String>()
                .to_lowercase()
        {
            return None;
        }
    }
    Some(parts.as_path().to_owned())
}

impl WorkspaceFiles {
    pub fn open(grant: FileGrant) -> FileResult<Self> {
        if grant
            .botStoreId
            .as_ref()
            .is_some_and(|id| !isBotStoreId(id))
        {
            return Err("无效的 Coda 目录名".into());
        }
        let workspace = Root::open(&grant.workspace, &grant.clientId)?;
        let bound = grant
            .boundWorkspace
            .as_deref()
            .map(|p| Root::open(p, &grant.clientId))
            .transpose()?;
        let globalSkills = match &grant.globalSkills {
            Some(path) if !grant.restricted && path.try_exists().map_err(error)? => {
                Some(Root::open(path, &grant.clientId)?)
            }
            _ => None,
        };
        Ok(Self {
            workspace,
            bound,
            globalSkills,
            grant,
        })
    }

    fn botRoot(&self) -> PathBuf {
        self.grant.botStoreId.as_ref().map_or_else(
            || self.workspace.path.clone(),
            |s| self.workspace.path.join(s),
        )
    }

    pub fn cwd(&self) -> PathBuf {
        self.bound
            .as_ref()
            .map_or_else(|| self.botRoot(), |r| r.path.clone())
    }

    fn locate(&self, absolute: &Path) -> FileResult<Target<'_>> {
        let options = [
            (self.globalSkills.as_ref(), self.grant.globalSkills.as_ref()),
            (self.bound.as_ref(), self.grant.boundWorkspace.as_ref()),
            (Some(&self.workspace), Some(&self.grant.workspace)),
        ];
        for (root, configured) in options {
            let Some(root) = root else { continue };
            if let Some(suffix) = relative(&root.path, absolute)
                .or_else(|| configured.and_then(|p| relative(p, absolute)))
            {
                let text = suffix
                    .to_str()
                    .ok_or("路径不是有效的 UTF-8")?
                    .replace(std::path::MAIN_SEPARATOR, "/");
                return Ok(Target {
                    scope: &root.scope,
                    relative: text,
                    absolute: root.path.join(suffix),
                });
            }
        }
        Err("路径超出已授权目录".into())
    }

    /// 严格限定在当前授予工作区根内的相对路径（拒绝绝对路径、上级越界与根目录本身），
    /// 供 `assets` 服务的 `sourcePath` 读取与 `import` 写入使用。
    pub(super) fn resolveStrictWorkspace(&self, input: &str) -> FileResult<Target<'_>> {
        if input.is_empty()
            || input.encode_utf16().count() > 4096
            || input.starts_with('/')
            || (cfg!(windows) && input.starts_with('\\'))
            || Path::new(input).is_absolute()
            || input
                .split(['/', '\\'])
                .any(|part| part == ".." || part.chars().any(|c| c < ' ' || "<>:\"|?*".contains(c)))
        {
            return Err("文件路径无效".into());
        }
        let parts: Vec<&str> = input
            .split(['/', '\\'])
            .filter(|part| !part.is_empty() && *part != ".")
            .collect();
        if parts.is_empty() {
            return Err("不能修改工作区根目录".into());
        }
        let relative = parts.join("/");
        let mut absolute = self.workspace.path.clone();
        for part in parts {
            absolute.push(part);
        }
        Ok(Target {
            scope: &self.workspace.scope,
            relative,
            absolute,
        })
    }

    pub(super) fn resolve(&self, input: &str, write: bool, sdk: bool) -> FileResult<Target<'_>> {
        if input.encode_utf16().count() > 4096 || input.contains('\0') {
            return Err("文件路径无效".into());
        }
        let path = if sdk {
            native(input, self.grant.userHome.as_deref())?
        } else {
            PathBuf::from(input)
        };
        let cwd = self.cwd();
        let mut absolute = clean(&cwd.join(&path))?;
        if self.bound.is_none() && self.grant.botStoreId.is_some() {
            if let Some(suffix) = relative(&self.botRoot(), &absolute)
                && homePrefix(top(&suffix))
            {
                absolute = self.workspace.path.join(suffix);
            }
        } else if self.bound.is_some() && !path.is_absolute() && !sdk {
            if let Ok(suffix) = path.strip_prefix("..")
                && (matches!(top(suffix), "shared" | "assets") || isBotStoreId(top(suffix)))
            {
                absolute = clean(&self.workspace.path.join(suffix))?;
            } else if !write
                && (matches!(top(&path), "assets" | ".agent" | "shared")
                    || isBotStoreId(top(&path)))
            {
                let candidate = self.locate(&absolute)?;
                if matches!(candidate.scope.stat(&candidate.relative),Err(e) if e.code()=="ENOENT")
                {
                    let fallback = self.locate(&clean(&self.workspace.path.join(path))?)?;
                    if fallback.scope.stat(&fallback.relative).is_ok() {
                        absolute = fallback.absolute;
                    }
                }
            }
        }
        let target = self.locate(&absolute)?;
        if let Some(skills) = self.grant.globalSkills.as_deref()
            && (self.grant.restricted || write)
            && within(skills, &target.absolute)?
        {
            return Err("全局技能目录仅供本机读取".into());
        }
        Ok(target)
    }

    pub(super) fn writable(
        &self,
        t: &Target<'_>,
        policy: &FilePolicy,
        bytes: Option<&[u8]>,
    ) -> FileResult<()> {
        if t.relative.is_empty()
            || [&self.workspace.path, &self.cwd()]
                .iter()
                .any(|p| relative(&t.absolute, p).is_some())
        {
            return Err("不能修改工作区根目录".into());
        }
        let key = PathKey::resolve(&t.absolute).map_err(error)?;
        for protected in policy.protectedPaths.iter().chain(policy.openDocuments) {
            if PathKey::resolve(protected).map_err(error)?.overlaps(&key)
                || relative(protected, &t.absolute).is_some()
                || relative(&t.absolute, protected).is_some()
            {
                return Err("这是内部文件或正在打开的文档，不能修改".into());
            }
        }
        if let Some(id) = &self.grant.botStoreId
            && let Some(rel) = relative(&self.workspace.path, &t.absolute)
        {
            let first = top(&rel);
            if !(first.eq_ignore_ascii_case(id) || matches!(first, "shared" | "assets" | "skill")) {
                return Err("请写入自己的文件夹或共享目录".into());
            }
            if self.grant.restricted && first == "skill" {
                return Err("共享连接不能修改 Coda 共用技能目录".into());
            }
        }
        if within(&self.workspace.path.join("skill"), &t.absolute)?
            && t.absolute
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("SKILL.md"))
            && let Some(bytes) = bytes
        {
            checkSkill(bytes, policy.builtinSkills)?;
        }
        Ok(())
    }
}

fn within(root: &Path, path: &Path) -> FileResult<bool> {
    Ok(relative(root, path).is_some()
        || PathKey::resolve(root)
            .map_err(error)?
            .isPrefixOf(&PathKey::resolve(path).map_err(error)?))
}

fn checkSkill(bytes: &[u8], builtin: &[String]) -> FileResult<()> {
    let text = String::from_utf8_lossy(bytes)
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    // 与技能加载器 startsWith("---") + slice(4, end) 同步，起始行可能有尾随空格。
    if let Some((header, _)) = text.strip_prefix("---").and_then(|s| s.split_once("\n---")) {
        let body = header
            .chars()
            .next()
            .map_or("", |c| &header[c.len_utf8()..]);
        let yaml: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(body).map_err(|_| "技能 frontmatter 无效")?;
        if let Some(name) = yaml.get("name").and_then(|n| n.as_str())
            && builtin.iter().any(|s| s.eq_ignore_ascii_case(name.trim()))
        {
            return Err(format!("禁止在工作区创建与内置技能“{name}”同名的 SKILL.md"));
        }
    }
    Ok(())
}

pub(super) fn skippable(e: &StorageError) -> bool {
    matches!(e.code(), "ENOENT" | "ENOTDIR" | "EACCES")
}

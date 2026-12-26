use super::{FilePolicy, FileResult, WorkspaceMode};
use coda_core::{
    lease::Leases,
    storage::{PathKey, ScopedFiles, StorageError, glob::PathPattern},
};
use serde_json::Value;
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
        let path = coda_core::path::canonicalizePath(path).map_err(error)?;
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

fn matchesBotStoreId(first: &str, id: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        first == id
    }
    #[cfg(not(target_os = "linux"))]
    {
        first.eq_ignore_ascii_case(id)
    }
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
    if cfg!(windows) {
        return coda_core::path::stripLogicalPrefix(root, path);
    }
    if let Ok(suffix) = path.strip_prefix(root) {
        return Some(suffix.to_owned());
    }
    if !cfg!(target_os = "macos") {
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

// 根目录递归可能碰到大小写不同的会话目录和正在续期的租约。只接受结尾固定的源码模式，
// 不用示例文件名猜测通配符、字符组或备选分支能否覆盖所有受管文件。
fn sourceFilter(name: &str, args: &Value) -> bool {
    let key = match name {
        "glob" => "pattern",
        "grep" => "include",
        _ => return false,
    };
    let Some(pattern) = args.get(key).and_then(Value::as_str).map(str::trim) else {
        return false;
    };
    let Some((_, extension)) = pattern.rsplit_once('.') else {
        return false;
    };
    pattern.len() <= 1000
        && pattern
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'/' | b'-' | b'_' | b'*'))
        && matches!(
            extension.to_ascii_lowercase().as_str(),
            "rs" | "ts" | "tsx" | "js" | "jsx" | "vue" | "py" | "go"
        )
        && PathPattern::new(pattern).is_ok()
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

    /// 这里只判定分组，不读目录。实际搜索仍逐层通过 ScopedFiles 检查符号链接和读锁。
    pub(crate) fn independentSearch(&self, name: &str, args: &Value, second: bool) -> bool {
        if self.grant.restricted || self.grant.botStoreId.is_some() || self.bound.is_some() {
            return false;
        }
        let path = match args.get("path") {
            Some(Value::String(path)) => path.trim(),
            None => ".",
            _ => return false,
        };
        if path.is_empty()
            || Path::new(path)
                .components()
                .any(|p| p == Component::ParentDir)
        {
            return false;
        }
        let Ok(target) = self.resolve(path, false, false) else {
            return false;
        };
        // 直接进入会话或租约目录可能观察到前一项的提交。Windows 短文件名也不能证明独立。
        std::ptr::eq(target.scope, &self.workspace.scope)
            && (!second || !target.relative.is_empty() || sourceFilter(name, args))
            && !target.relative.split('/').any(|part| {
                (cfg!(windows) && part.contains('~'))
                    || [".agent", ".coda", ".coda.json", ".memory", ".git"]
                        .iter()
                        .any(|name| part.eq_ignore_ascii_case(name))
            })
    }

    pub(crate) fn checkSearchLease(&self) -> Result<(), StorageError> {
        Leases::assertWrite(&self.workspace.path, Some(&self.grant.clientId))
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

    /// 媒体工具与文件工具共享相对路径语义。只交给宿主已授权的根与根内路径，不能挂载全局技能目录。
    pub(crate) fn mediaTarget(
        &self,
        path: &str,
        directory: bool,
        write: Option<&FilePolicy<'_>>,
    ) -> FileResult<(&Path, String)> {
        let target = self.resolve(path, write.is_some(), false)?;
        let root = [&self.workspace].into_iter().chain(self.bound.as_ref())
            .find(|root| std::ptr::eq(&root.scope, target.scope))
            .ok_or("媒体文件必须位于工作区内")?;
        // 截图和拼接可指定当前目录，实际输出仍逐个经过宿主写守卫。
        if let Some(policy) = write
            && !(directory && target.absolute == self.cwd())
        {
            self.writable(&target, policy, None)?;
        }
        Ok((&root.path, target.relative))
    }

    /// 供原生文档工具（`documents`）复用工作区边界、Bot 目录隔离与受保护路径校验；
    /// `allowOpenDocument` 为 `true` 时允许修改正在打开的二进制文档（经 `DocSessionManager` 走活会话）。
    pub fn resolveDocumentTarget(
        &self,
        input: &str,
        write: bool,
        policy: &FilePolicy,
        allowOpenDocument: bool,
    ) -> FileResult<(PathBuf, String, String)> {
        let target = self.resolve(input, write, false)?;
        if write {
            if policy.mode != WorkspaceMode::ReadWrite {
                return Err("当前对话对工作区仅有只读权限，不能修改或创建文档".into());
            }
            if target.relative.is_empty()
                || [&self.workspace.path, &self.cwd()]
                    .iter()
                    .any(|p| relative(&target.absolute, p).is_some())
            {
                return Err("不能修改工作区根目录".into());
            }
            if target
                .relative
                .split('/')
                .any(|seg| seg.eq_ignore_ascii_case(".memory"))
            {
                return Err("这是内部记忆档案目录，请通过记忆工具或记忆面板维护".into());
            }
            let key = PathKey::resolve(&target.absolute).map_err(error)?;
            checkProtectedPathKey(&key, policy.protectedPaths)?;
            if !allowOpenDocument {
                checkProtectedPathKey(&key, policy.openDocuments)?;
            }
            for protected in policy.protectedPaths {
                if relative(protected, &target.absolute).is_some()
                    || relative(&target.absolute, protected).is_some()
                {
                    return Err("这是内部受保护文件，不能修改".into());
                }
            }
            if !allowOpenDocument {
                for opened in policy.openDocuments {
                    if relative(opened, &target.absolute).is_some()
                        || relative(&target.absolute, opened).is_some()
                    {
                        return Err("文档正在打开中，请通过文档会话工具编辑".into());
                    }
                }
            }
            if let Some(id) = &self.grant.botStoreId
                && let Some(rel) = relative(&self.workspace.path, &target.absolute)
            {
                let first = top(&rel);
                if !(matchesBotStoreId(first, id)
                    || matches!(first, "shared" | "assets" | "skill"))
                {
                    return Err("请写入自己的文件夹或共享目录".into());
                }
                if self.grant.restricted && first == "skill" {
                    return Err("受限设备不允许修改技能目录".into());
                }
            }
        } else {
            // 读取前经 ScopedFiles::stat 校验无符号链接越出工作区边界
            target.scope.stat(&target.relative).map_err(error)?;
        }

        let scopeRoot = [
            self.globalSkills.as_ref(),
            self.bound.as_ref(),
            Some(&self.workspace),
        ]
        .into_iter()
        .flatten()
        .find(|root| std::ptr::eq(&root.scope, target.scope))
        .map(|root| root.path.clone())
        .unwrap_or_else(|| self.workspace.path.clone());

        Ok((scopeRoot, target.relative, self.grant.clientId.clone()))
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
        if t.relative
            .split('/')
            .any(|seg| seg.eq_ignore_ascii_case(".memory"))
        {
            return Err("这是内部记忆档案目录，请通过记忆工具或记忆面板维护".into());
        }
        let key = PathKey::resolve(&t.absolute).map_err(error)?;
        checkProtectedPathKey(&key, policy.protectedPaths)?;
        checkProtectedPathKey(&key, policy.openDocuments)?;
        for protected in policy.protectedPaths.iter().chain(policy.openDocuments) {
            if relative(protected, &t.absolute).is_some()
                || relative(&t.absolute, protected).is_some()
            {
                return Err("这是内部文件或正在打开的文档，不能修改".into());
            }
        }
        if let Some(id) = &self.grant.botStoreId
            && let Some(rel) = relative(&self.workspace.path, &t.absolute)
        {
            let first = top(&rel);
            if !(matchesBotStoreId(first, id) || matches!(first, "shared" | "assets" | "skill")) {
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

/// 统一的受保护路径键校验：同时供内置 `FilePolicy`、插件 `FsMounts` 写守卫与 ffmpeg/ASR 输出复用。
pub fn checkProtectedPathKey(target: &PathKey, protected: &[PathBuf]) -> FileResult<()> {
    for item in protected {
        if PathKey::resolve(item).map_err(error)?.overlaps(target) {
            return Err("这是内部文件或正在打开的文档，不能修改".into());
        }
    }
    Ok(())
}

/// 统一的受保护绝对路径校验：按规范化 `PathKey` 与词法前后缀双重拦截。
pub fn checkProtectedPaths(target: &Path, protected: &[PathBuf]) -> FileResult<()> {
    let key = PathKey::resolve(target).map_err(error)?;
    checkProtectedPathKey(&key, protected)?;
    for item in protected {
        if relative(item, target).is_some() || relative(target, item).is_some() {
            return Err("这是内部文件或正在打开的文档，不能修改".into());
        }
    }
    Ok(())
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

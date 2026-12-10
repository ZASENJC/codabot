use crate::error::{ScienceError, ScienceResult};
use chrono::{DateTime, SecondsFormat, Utc};
use coda_core::{
    lease::Leases,
    storage::{FileKind, LockKind, PathKey, ScopedFiles, WriteMode, WriteQueue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs, io,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};
use uuid::Uuid;

pub const maxWorkspaceReadBytes: usize = 160 * 1024 * 1024;
pub const maxJsonReadBytes: usize = 16 * 1024 * 1024;
pub const defaultCanvasName: &str = "工作台1.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectManifestAsset {
    pub id: String,
    pub path: String,
    pub name: String,
    pub mimeType: String,
    pub size: u64,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clientRef: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transferId: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectManifest {
    pub formatVersion: u32,
    pub projectId: String,
    pub origin: String,
    pub siteId: Option<String>,
    pub userId: Option<String>,
    pub canvas: String,
    pub assets: Vec<ProjectManifestAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceProjectMeta {
    pub projectId: String,
    pub name: String,
    #[serde(default)]
    pub topic: Option<String>,
    pub origin: String,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownScienceProjectRecord {
    pub projectId: String,
    pub name: String,
    pub directory: String,
    #[serde(default)]
    pub topic: Option<String>,
    pub createdAt: String,
    pub updatedAt: String,
    pub lastOpenedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct KnownScienceProjectsLedger {
    formatVersion: u32,
    #[serde(default)]
    projects: Vec<KnownScienceProjectRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceProjectSummary {
    pub projectId: String,
    pub name: String,
    pub directory: String,
    #[serde(default)]
    pub topic: Option<String>,
    pub origin: String,
    pub exists: bool,
    pub manifestStatus: String,
    pub paperCount: usize,
    pub knowledgeCount: usize,
    pub figureCount: usize,
    pub manuscriptCount: usize,
    pub createdAt: String,
    pub updatedAt: String,
    pub lastModifiedAt: Option<String>,
    pub lastOpenedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateScienceProjectRequest {
    pub directory: PathBuf,
    pub name: Option<String>,
    pub topic: Option<String>,
    #[serde(default)]
    pub createOutline: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperMeta {
    pub paperSlug: String,
    pub citeKey: String,
    pub title: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub venue: Option<String>,
    #[serde(default)]
    pub doi: Option<String>,
    #[serde(default)]
    pub arxivId: Option<String>,
    #[serde(default)]
    pub pmid: Option<String>,
    #[serde(default)]
    pub pmcid: Option<String>,
    #[serde(default)]
    pub openalexId: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub abstractText: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    pub source: String,
    #[serde(default)]
    pub pdfRelPath: Option<String>,
    #[serde(default)]
    pub externalPdfPath: Option<String>,
    #[serde(default)]
    pub pdfSha256: Option<String>,
    #[serde(default)]
    pub pageCount: Option<u32>,
    pub ocrMode: String,
    pub status: String,
    pub addedAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceItemEntry {
    pub name: String,
    pub relPath: String,
    pub title: Option<String>,
    pub sizeBytes: u64,
    pub modifiedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScienceWorkspaceSnapshot {
    pub project: ScienceProjectSummary,
    pub papers: Vec<PaperMeta>,
    pub knowledgeCards: Vec<WorkspaceItemEntry>,
    pub manuscripts: Vec<WorkspaceItemEntry>,
}

pub fn nowIsoUtc() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn sha256Bytes(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

pub fn sha256Hex(bytes: &[u8]) -> String {
    let digest = sha256Bytes(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn decodeSha256Hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    for (idx, chunk) in pairs.iter().enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[idx] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

pub fn isSymlinkMeta(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

pub fn rejectLink(path: &Path) -> ScienceResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if isSymlinkMeta(&meta) {
                Err(ScienceError::forbidden("拒绝访问符号链接或重解析点"))
            } else {
                Ok(())
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

pub fn resolveExistingDirectory(dir: &Path) -> ScienceResult<PathBuf> {
    if !dir.is_absolute() {
        return Err(ScienceError::bad("工作区路径必须是绝对路径"));
    }
    if dir.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(ScienceError::bad("工作区路径包含非法空字符"));
    }
    rejectLink(dir)?;
    let canon = coda_core::path::canonicalizePath(dir).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound => ScienceError::notFound("工作区目录不存在"),
        io::ErrorKind::PermissionDenied => ScienceError::forbidden("没有权限访问工作区目录"),
        _ => ScienceError::from(err),
    })?;
    let meta = fs::symlink_metadata(&canon)?;
    if isSymlinkMeta(&meta) || !meta.is_dir() {
        return Err(ScienceError::bad("工作区路径必须是普通文件夹"));
    }
    Ok(canon)
}

pub fn ensureDirectoryTree(dir: &Path) -> ScienceResult<PathBuf> {
    if !dir.is_absolute() {
        return Err(ScienceError::bad("目录路径必须是绝对路径"));
    }
    if dir.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(ScienceError::bad("目录路径包含非法空字符"));
    }
    if dir.exists() {
        return resolveExistingDirectory(dir);
    }
    let comps: Vec<Component<'_>> = dir.components().collect();
    let mut existingIdx = comps.len();
    while existingIdx > 0 {
        let candidate: PathBuf = comps[..existingIdx].iter().map(|c| c.as_os_str()).collect();
        match fs::symlink_metadata(&candidate) {
            Ok(meta) => {
                if isSymlinkMeta(&meta) || !meta.is_dir() {
                    return Err(ScienceError::forbidden("父目录不能是符号链接或文件"));
                }
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                existingIdx -= 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
    if existingIdx == 0 {
        return Err(ScienceError::bad("无效的根目录路径"));
    }
    let anchor: PathBuf = comps[..existingIdx].iter().map(|c| c.as_os_str()).collect();
    let mut cur = resolveExistingDirectory(&anchor)?;
    for comp in &comps[existingIdx..] {
        match comp {
            Component::Normal(seg) => {
                let s = seg
                    .to_str()
                    .ok_or_else(|| ScienceError::bad("目录名包含无效 UTF-8"))?;
                if s == ".." || s.chars().any(|c| c < ' ') {
                    return Err(ScienceError::bad("目录名非法"));
                }
                cur.push(seg);
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if isSymlinkMeta(&meta) || !meta.is_dir() {
                            return Err(ScienceError::forbidden("目标路径包含符号链接或同名文件"));
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        fs::create_dir(&cur)?;
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            Component::CurDir => {}
            Component::ParentDir => return Err(ScienceError::bad("目录路径不允许包含 ..")),
            Component::RootDir | Component::Prefix(_) => return Err(ScienceError::bad("目录路径无效")),
        }
    }
    resolveExistingDirectory(&cur)
}

pub fn validateRelativeSegments(relative: &str) -> ScienceResult<Vec<String>> {
    if relative.is_empty()
        || relative.starts_with('/')
        || relative.contains('\\')
        || relative.encode_utf16().count() > 4096
        || relative.as_bytes().windows(2).any(|w| w[0].is_ascii_alphabetic() && w[1] == b':')
    {
        return Err(ScienceError::bad("工作区内相对路径无效"));
    }
    let mut parts = Vec::new();
    for part in relative.split('/').filter(|s| !s.is_empty() && *s != ".") {
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"));
        if part == ".."
            || part.ends_with([' ', '.'])
            || reserved
            || part.to_ascii_lowercase().starts_with(".codatxn")
            || part.chars().any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
        {
            return Err(ScienceError::bad(format!("非法路径片段：{part}")));
        }
        parts.push(part.to_owned());
    }
    if parts.is_empty() {
        return Err(ScienceError::bad("工作区文件路径不能为空"));
    }
    Ok(parts)
}

/// 把工具参数里的路径化成相对工作区根、以 `/` 分隔的路径（工作区根本身返回空串）。
/// 相对路径里的 `\` 视作分隔符；绝对路径只在落在当前工作区内时接受，包括
/// `\\wsl.localhost\<发行版>\...`、`\\wsl$\...` 与该 WSL 发行版内的 Linux 写法（`/home/...`）。
pub fn workspaceRelativePath(workspace: &Path, raw: &str) -> ScienceResult<String> {
    let trimmed = raw.trim();
    if matches!(trimmed, "" | "." | "./") {
        return Ok(String::new());
    }
    if !looksAbsolutePath(trimmed) {
        return validateRelativeSegments(&trimmed.replace('\\', "/"))
            .map(|parts| parts.join("/"))
            .map_err(|err| {
                ScienceError::bad(format!(
                    "{}。路径须相对论文工作区根目录、用 / 分隔，例如 reference/notes.md",
                    err.message
                ))
            });
    }
    let root = resolveExistingDirectory(workspace)?;
    let rel = absoluteWithin(&root, trimmed).ok_or_else(|| {
        ScienceError::bad(format!(
            "路径不在当前论文工作区内：{trimmed}。请改用相对工作区根目录的路径，例如 reference/notes.md"
        ))
    })?;
    if rel.is_empty() {
        return Ok(rel);
    }
    Ok(validateRelativeSegments(&rel)?.join("/"))
}

fn looksAbsolutePath(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    Path::new(raw).is_absolute()
        || raw.starts_with(['/', '\\'])
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        || raw.get(..7).is_some_and(|head| head.eq_ignore_ascii_case("file://"))
        || raw.get(..6).is_some_and(|head| head.eq_ignore_ascii_case("wsl://"))
}

fn absoluteWithin(root: &Path, raw: &str) -> Option<String> {
    let normalized = coda_core::path::normalizeDirectoryInput(raw);
    if let Some(suffix) = coda_core::path::stripLogicalPrefix(root, Path::new(&normalized)) {
        let mut parts = Vec::new();
        for comp in suffix.components() {
            match comp {
                Component::Normal(seg) => parts.push(seg.to_str()?),
                Component::CurDir => {}
                _ => return None,
            }
        }
        return Some(parts.join("/"));
    }
    // Windows 上打开的 WSL 工作区：模型常给发行版内的 Linux 路径。
    let (_, linuxRoot) = coda_core::path::parseWslUncPath(root)?;
    let base = linuxRoot.trim_end_matches('/');
    if normalized == base {
        return Some(String::new());
    }
    normalized
        .strip_prefix(base)?
        .strip_prefix('/')
        .map(str::to_owned)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDirEntry {
    pub name: String,
    pub relPath: String,
    /// `dir` 或 `file`。
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDirListing {
    pub relPath: String,
    pub entries: Vec<WorkspaceDirEntry>,
    pub total: usize,
    pub truncated: bool,
}

const maxListedEntries: usize = 300;

/// 只读列出工作区内一个目录（`relPath` 为空即根目录）：目录在前，隐藏以 `.` 开头的条目
/// （含 `.coda/`、`.git/`），不列符号链接，最多 300 条。
pub fn listWorkspaceDir(workspace: &Path, relPath: &str) -> ScienceResult<WorkspaceDirListing> {
    let root = resolveExistingDirectory(workspace)?;
    let dir = if relPath.is_empty() {
        String::new()
    } else {
        validateRelativeSegments(relPath)?.join("/")
    };
    let mut visible: Vec<_> = ScopedFiles::openUnleased(&root)?
        .list(&dir)?
        .into_iter()
        .filter(|entry| !entry.name.starts_with('.'))
        .collect();
    visible.sort_by_key(|entry| entry.kind != FileKind::Directory);
    let total = visible.len();
    let entries = visible
        .into_iter()
        .take(maxListedEntries)
        .map(|entry| {
            let isDir = entry.kind == FileKind::Directory;
            WorkspaceDirEntry {
                relPath: if dir.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{dir}/{}", entry.name)
                },
                name: entry.name,
                kind: if isDir { "dir" } else { "file" },
                size: (!isDir).then_some(entry.size),
            }
        })
        .collect();
    Ok(WorkspaceDirListing {
        relPath: dir,
        entries,
        total,
        truncated: total > maxListedEntries,
    })
}

pub fn resolveSafeWorkspacePath(
    workspace: &Path,
    relative: &str,
    allowMissing: bool,
) -> ScienceResult<PathBuf> {
    let root = resolveExistingDirectory(workspace)?;
    let parts = validateRelativeSegments(relative)?;
    let mut cur = root.clone();
    for (idx, part) in parts.iter().enumerate() {
        cur.push(part);
        let isLast = idx + 1 == parts.len();
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if isSymlinkMeta(&meta) {
                    return Err(ScienceError::forbidden("工作区内禁止通过符号链接访问"));
                }
                if !isLast && !meta.is_dir() {
                    return Err(ScienceError::bad("路径父级不是目录"));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if !allowMissing {
                    return Err(ScienceError::notFound(format!("文件不存在：{relative}")));
                }
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(cur)
}

pub fn sanitizeSlug(input: &str, fallback: &str, maxLen: usize) -> String {
    let mut out = String::new();
    let mut lastDash = false;
    for ch in input.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            lastDash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace() || ch == '.' || ch == '/')
            && !out.is_empty()
            && !lastDash
        {
            out.push('-');
            lastDash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    let mut result = if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed
    };
    if result.len() > maxLen {
        result.truncate(maxLen);
        result = result.trim_matches('-').to_owned();
    }
    if result.is_empty() {
        fallback.to_owned()
    } else {
        result
    }
}

pub const manuscriptDirectTextExts: &[&str] = &[
    "md", "markdown", "mdx", "txt", "text", "tex", "latex", "rst", "adoc", "asciidoc", "org",
];

pub const manuscriptNativeRichExts: &[&str] = &[
    "docx", "docm", "odt", "rtf", "html", "htm", "xhtml", "doc",
];

pub const manuscriptReadOnlyExts: &[&str] = &[
    "pdf", "epub", "ppt", "pps", "pot", "pptx", "pptm", "ppsx", "ppsm", "xls", "xlsx", "xlsm",
    "xlsb", "ods", "odp", "csv", "tsv",
];

pub fn isDirectTextManuscriptExtension(ext: &str) -> bool {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    manuscriptDirectTextExts.contains(&lower.as_str())
}

pub fn isNativeRichManuscriptExtension(ext: &str) -> bool {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    manuscriptNativeRichExts.contains(&lower.as_str())
}

pub fn isDirectlyEditableManuscriptExtension(ext: &str) -> bool {
    isDirectTextManuscriptExtension(ext) || isNativeRichManuscriptExtension(ext)
}

pub fn isConvertibleManuscriptExtension(ext: &str) -> bool {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    isNativeRichManuscriptExtension(&lower) || manuscriptReadOnlyExts.contains(&lower.as_str())
}

pub fn isSupportedManuscriptExtension(ext: &str) -> bool {
    isDirectTextManuscriptExtension(ext) || isConvertibleManuscriptExtension(ext)
}

pub fn validateSlug(slug: &str, label: &str) -> ScienceResult<()> {
    if slug.is_empty()
        || slug.len() > 96
        || slug == "."
        || slug == ".."
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ScienceError::bad(format!("{label} 标识仅允许字母、数字、- 与 _（1-96 字符）")));
    }
    Ok(())
}

pub fn readWorkspaceBytes(workspace: &Path, relPath: &str, maxBytes: usize) -> ScienceResult<Vec<u8>> {
    let root = resolveExistingDirectory(workspace)?;
    let _ = validateRelativeSegments(relPath)?;
    let files = ScopedFiles::openUnleased(&root)?;
    Ok(files.read(relPath, maxBytes)?)
}

pub fn readWorkspaceText(workspace: &Path, relPath: &str, maxBytes: usize) -> ScienceResult<String> {
    let bytes = readWorkspaceBytes(workspace, relPath, maxBytes)?;
    String::from_utf8(bytes).map_err(|_| ScienceError::bad(format!("文件不是有效 UTF-8：{relPath}")))
}

pub fn writeWorkspaceBytes(
    workspace: &Path,
    clientId: Option<&str>,
    relPath: &str,
    bytes: &[u8],
    mode: WriteMode,
    expected: Option<&[u8; 32]>,
) -> ScienceResult<()> {
    let root = resolveExistingDirectory(workspace)?;
    let parts = validateRelativeSegments(relPath)?;
    let normalizedRel = parts.join("/");
    let (leaf, parents) = parts.split_last().ok_or_else(|| ScienceError::bad("路径不能为空"))?;
    let parentRel = parents.join("/");

    if let Some(cid) = clientId.filter(|s| !s.is_empty()) {
        let lease = Leases::open(&root, cid)?;
        let rootFiles = lease.scope("")?;
        if !parentRel.is_empty() {
            rootFiles.mkdir(&parentRel, true)?;
        }
        rootFiles.write(&normalizedRel, bytes, mode, expected)?;
        return Ok(());
    }

    let mut lockTarget = root.clone();
    if parents.is_empty() {
        lockTarget.push(leaf);
    } else {
        for p in parents {
            lockTarget.push(p);
        }
    }
    let lockKey = PathKey::resolve(&lockTarget)?;
    let scopeId = format!("sci-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[lockKey],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    Leases::assertWrite(&root, None)?;
    let scoped = ScopedFiles::openUnleasedScoped(&root, &scopeId)?;
    if !parentRel.is_empty() {
        scoped.mkdir(&parentRel, true)?;
    }
    scoped.write(&normalizedRel, bytes, mode, expected)?;
    Ok(())
}

pub fn writeWorkspaceText(
    workspace: &Path,
    clientId: Option<&str>,
    relPath: &str,
    text: &str,
    mode: WriteMode,
    expected: Option<&[u8; 32]>,
) -> ScienceResult<()> {
    writeWorkspaceBytes(workspace, clientId, relPath, text.as_bytes(), mode, expected)
}

pub fn ensureWorkspaceDirs(
    workspace: &Path,
    clientId: Option<&str>,
    relDirs: &[&str],
) -> ScienceResult<()> {
    let root = resolveExistingDirectory(workspace)?;
    let mut keys = Vec::with_capacity(relDirs.len());
    let mut normalized = Vec::with_capacity(relDirs.len());
    for rel in relDirs {
        let parts = validateRelativeSegments(rel)?;
        let mut target = root.clone();
        for p in &parts {
            target.push(p);
        }
        keys.push(PathKey::resolve(&target)?);
        normalized.push(parts.join("/"));
    }
    if let Some(cid) = clientId.filter(|s| !s.is_empty()) {
        let lease = Leases::open(&root, cid)?;
        let rootFiles = lease.scope("")?;
        for rel in &normalized {
            rootFiles.mkdir(rel, true)?;
        }
        return Ok(());
    }
    let scopeId = format!("sci-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &keys,
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    Leases::assertWrite(&root, None)?;
    let scoped = ScopedFiles::openUnleasedScoped(&root, &scopeId)?;
    for rel in &normalized {
        scoped.mkdir(rel, true)?;
    }
    Ok(())
}

pub fn removeWorkspaceDir(
    workspace: &Path,
    clientId: Option<&str>,
    relDir: &str,
) -> ScienceResult<()> {
    let root = resolveExistingDirectory(workspace)?;
    let parts = validateRelativeSegments(relDir)?;
    let normalizedRel = parts.join("/");
    if let Some(cid) = clientId.filter(|s| !s.is_empty()) {
        let lease = Leases::open(&root, cid)?;
        let rootFiles = lease.scope("")?;
        return match rootFiles.remove(&normalizedRel, true) {
            Ok(()) => Ok(()),
            Err(err) if err.code() == "ENOENT" => Ok(()),
            Err(err) => Err(err.into()),
        };
    }

    let mut lockTarget = root.clone();
    for p in &parts {
        lockTarget.push(p);
    }
    let lockKey = PathKey::resolve(&lockTarget)?;
    let scopeId = format!("sci-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[lockKey],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    Leases::assertWrite(&root, None)?;
    let scoped = ScopedFiles::openUnleasedScoped(&root, &scopeId)?;
    match scoped.remove(&normalizedRel, true) {
        Ok(()) => Ok(()),
        Err(err) if err.code() == "ENOENT" => Ok(()),
        Err(err) => Err(err.into()),
    }
}

pub fn removeWorkspaceFile(
    workspace: &Path,
    clientId: Option<&str>,
    relPath: &str,
) -> ScienceResult<bool> {
    let root = resolveExistingDirectory(workspace)?;
    let parts = validateRelativeSegments(relPath)?;
    let normalizedRel = parts.join("/");
    if let Some(cid) = clientId.filter(|s| !s.is_empty()) {
        let lease = Leases::open(&root, cid)?;
        let rootFiles = lease.scope("")?;
        return match rootFiles.remove(&normalizedRel, false) {
            Ok(()) => Ok(true),
            Err(err) if err.code() == "ENOENT" => Ok(false),
            Err(err) => Err(err.into()),
        };
    }

    let mut lockTarget = root.clone();
    for p in &parts {
        lockTarget.push(p);
    }
    let lockKey = PathKey::resolve(&lockTarget)?;
    let scopeId = format!("sci-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[lockKey],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    Leases::assertWrite(&root, None)?;
    let scoped = ScopedFiles::openUnleasedScoped(&root, &scopeId)?;
    match scoped.remove(&normalizedRel, false) {
        Ok(()) => Ok(true),
        Err(err) if err.code() == "ENOENT" => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn readDataRootBytes(dataRoot: &Path, relPath: &str, maxBytes: usize) -> ScienceResult<Option<Vec<u8>>> {
    if !dataRoot.exists() {
        return Ok(None);
    }
    let root = resolveExistingDirectory(dataRoot)?;
    let _ = validateRelativeSegments(relPath)?;
    let files = ScopedFiles::openUnleased(&root)?;
    match files.read(relPath, maxBytes) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.code() == "ENOENT" => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn readDataRootJson<T: for<'de> Deserialize<'de>>(
    dataRoot: &Path,
    relPath: &str,
) -> ScienceResult<Option<T>> {
    match readDataRootBytes(dataRoot, relPath, maxJsonReadBytes)? {
        Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        None => Ok(None),
    }
}

pub(crate) fn writeDataRootAtomic(dataRoot: &Path, relPath: &str, bytes: &[u8]) -> ScienceResult<()> {
    let root = ensureDirectoryTree(dataRoot)?;
    let parts = validateRelativeSegments(relPath)?;
    let normalizedRel = parts.join("/");
    let (_, parents) = parts.split_last().ok_or_else(|| ScienceError::bad("路径不能为空"))?;
    let parentRel = parents.join("/");

    let mut lockTarget = root.clone();
    if parents.is_empty() {
        lockTarget.push(&normalizedRel);
    } else {
        for p in parents {
            lockTarget.push(p);
        }
    }
    let lockKey = PathKey::resolve(&lockTarget)?;
    let scopeId = format!("sci-data-{}", Uuid::new_v4().simple());
    let _guard = WriteQueue::global().acquireLocal(
        &[lockKey],
        LockKind::Write,
        false,
        Some(&scopeId),
        None,
    )?;
    let scoped = ScopedFiles::openUnleasedScoped(&root, &scopeId)?;
    if !parentRel.is_empty() {
        scoped.mkdir(&parentRel, true)?;
    }
    scoped.write(&normalizedRel, bytes, WriteMode::Atomic, None)?;
    Ok(())
}

fn isValidContractUuid(value: &str) -> bool {
    if value.len() != 36 {
        return false;
    }
    if value.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
        || value.eq_ignore_ascii_case("ffffffff-ffff-ffff-ffff-ffffffffffff")
    {
        return true;
    }
    let Ok(parsed) = Uuid::parse_str(value) else {
        return false;
    };
    let ver = parsed.get_version_num();
    (1..=8).contains(&ver) && parsed.get_variant() == uuid::Variant::RFC4122
}

fn isValidAssetPath(path: &str) -> bool {
    if !path.starts_with("assets/") || path.len() > 1024 || path.contains('\\') {
        return false;
    }
    validateRelativeSegments(path).is_ok()
}

/// 严格校验 `.coda.json`，对齐 `@coda/contracts/projectManifest`（未知字段与半绑定一律报错）。
pub fn parseStrictProjectManifest(value: &Value) -> ScienceResult<ProjectManifest> {
    const allowedRoot: &[&str] = &[
        "formatVersion",
        "projectId",
        "origin",
        "siteId",
        "userId",
        "canvas",
        "assets",
    ];
    const allowedAsset: &[&str] = &[
        "id",
        "path",
        "name",
        "mimeType",
        "size",
        "kind",
        "clientRef",
        "state",
        "complete",
        "transferId",
    ];
    let invalid = |msg: &str| ScienceError::conflict("CORRUPT_MANIFEST", msg);
    let obj = value
        .as_object()
        .ok_or_else(|| invalid(".coda.json 清单根结构无效"))?;
    for key in obj.keys() {
        if !allowedRoot.contains(&key.as_str()) {
            return Err(invalid(&format!(".coda.json 清单包含未知字段：{key}")));
        }
    }
    if obj.get("formatVersion").and_then(Value::as_u64) != Some(1) {
        return Err(invalid(".coda.json 的 formatVersion 不受支持"));
    }
    let projectId = obj
        .get("projectId")
        .and_then(Value::as_str)
        .filter(|s| isValidContractUuid(s))
        .ok_or_else(|| invalid(".coda.json 的 projectId 无效"))?
        .to_owned();
    let origin = match obj.get("origin").and_then(Value::as_str) {
        Some("cloud") => "cloud".to_owned(),
        Some("desktop") => "desktop".to_owned(),
        _ => return Err(invalid(".coda.json 的 origin 无效")),
    };
    let siteId = match obj.get("siteId") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if matches!(s.as_str(), "coda" | "siteA" | "siteB") => {
            Some(s.clone())
        }
        _ => return Err(invalid(".coda.json 的 siteId 无效")),
    };
    let userId = match obj.get("userId") {
        Some(Value::Null) => None,
        Some(Value::String(s)) if isValidContractUuid(s) => Some(s.clone()),
        _ => return Err(invalid(".coda.json 的 userId 无效")),
    };
    if siteId.is_none() != userId.is_none() {
        return Err(invalid(".coda.json 的站点与用户绑定不完整"));
    }
    let canvas = obj
        .get("canvas")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(".coda.json 的 canvas 字段无效"))?
        .to_owned();
    validateRelativeSegments(&canvas)
        .map_err(|_| invalid(".coda.json 的 canvas 路径必须是工作区内相对路径"))?;

    let assetsArr = obj
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(".coda.json 的 assets 列表无效"))?;
    let mut assets = Vec::with_capacity(assetsArr.len());
    let mut seenIds = HashSet::with_capacity(assetsArr.len());
    let mut seenPaths = HashSet::with_capacity(assetsArr.len());
    for item in assetsArr {
        let map = item
            .as_object()
            .ok_or_else(|| invalid(".coda.json 的素材条目无效"))?;
        for key in map.keys() {
            if !allowedAsset.contains(&key.as_str()) {
                return Err(invalid(&format!(".coda.json 的素材条目包含未知字段：{key}")));
            }
        }
        let id = map
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| isValidContractUuid(s))
            .ok_or_else(|| invalid(".coda.json 素材 id 无效"))?
            .to_owned();
        let path = map
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| isValidAssetPath(s))
            .ok_or_else(|| invalid(".coda.json 素材 path 无效"))?
            .to_owned();
        let name = map
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 255 && !s.chars().any(|c| c == '/' || c == '\\' || c.is_control()))
            .ok_or_else(|| invalid(".coda.json 素材 name 无效"))?
            .to_owned();
        let mimeType = map
            .get("mimeType")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| invalid(".coda.json 素材 mimeType 无效"))?
            .to_owned();
        let size = map
            .get("size")
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(".coda.json 素材 size 无效"))?;
        let kind = map
            .get("kind")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "input" | "generated" | "export"))
            .ok_or_else(|| invalid(".coda.json 素材 kind 无效"))?
            .to_owned();
        let clientRef = match map.get("clientRef") {
            None => None,
            Some(Value::String(s)) if isValidContractUuid(s) => Some(s.clone()),
            _ => return Err(invalid(".coda.json 素材 clientRef 无效")),
        };
        let state = match map.get("state") {
            None => None,
            Some(Value::String(s)) if matches!(s.as_str(), "ready" | "pending") => Some(s.clone()),
            _ => return Err(invalid(".coda.json 素材 state 无效")),
        };
        let complete = match map.get("complete") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            _ => return Err(invalid(".coda.json 素材 complete 无效")),
        };
        let transferId = match map.get("transferId") {
            None => None,
            Some(Value::String(s)) if isValidContractUuid(s) => Some(s.clone()),
            _ => return Err(invalid(".coda.json 素材 transferId 无效")),
        };
        if !seenIds.insert(id.clone()) || !seenPaths.insert(path.clone()) {
            return Err(invalid(".coda.json 包含重复素材标识或路径"));
        }
        assets.push(ProjectManifestAsset {
            id,
            path,
            name,
            mimeType,
            size,
            kind,
            clientRef,
            state,
            complete,
            transferId,
        });
    }
    Ok(ProjectManifest {
        formatVersion: 1,
        projectId,
        origin,
        siteId,
        userId,
        canvas,
        assets,
    })
}

pub fn readProjectManifest(workspace: &Path) -> ScienceResult<Option<ProjectManifest>> {
    let root = resolveExistingDirectory(workspace)?;
    let files = ScopedFiles::openUnleased(&root)?;
    let bytes = match files.read(".coda.json", maxJsonReadBytes) {
        Ok(b) => b,
        Err(err) if err.code() == "ENOENT" => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| ScienceError::conflict("CORRUPT_MANIFEST", ".coda.json 不是有效 JSON"))?;
    parseStrictProjectManifest(&value).map(Some)
}

pub fn requireValidProjectManifest(workspace: &Path) -> ScienceResult<ProjectManifest> {
    readProjectManifest(workspace)?
        .ok_or_else(|| ScienceError::notFound("工作区缺少 .coda.json，请先初始化为论文工作区"))
}

pub fn createScienceProject(
    dataRoot: &Path,
    clientId: Option<&str>,
    request: CreateScienceProjectRequest,
) -> ScienceResult<ScienceProjectSummary> {
    let dir = ensureDirectoryTree(&request.directory)?;
    let now = nowIsoUtc();

    let manifest = match readProjectManifest(&dir)? {
        Some(existing) => existing,
        None => {
            let newManifest = ProjectManifest {
                formatVersion: 1,
                projectId: Uuid::new_v4().to_string(),
                origin: "desktop".to_owned(),
                siteId: None,
                userId: None,
                canvas: defaultCanvasName.to_owned(),
                assets: Vec::new(),
            };
            let bytes = serde_json::to_vec_pretty(&newManifest)?;
            if let Err(err) = writeWorkspaceBytes(
                &dir,
                clientId,
                ".coda.json",
                &bytes,
                WriteMode::Exclusive,
                None,
            ) {
                if err.code == "EEXIST" {
                    requireValidProjectManifest(&dir)?
                } else {
                    return Err(err);
                }
            } else {
                newManifest
            }
        }
    };

    ensureWorkspaceDirs(
        &dir,
        clientId,
        &[
            "literature",
            "knowledge",
            "figures",
            "manuscript",
            ".coda/sessions",
            ".coda/science",
            ".coda/science/ocrCache",
            ".coda/science/suggestions",
        ],
    )?;

    let fallbackName = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名论文工作区")
        .to_owned();
    let existingMeta: Option<ScienceProjectMeta> = readWorkspaceText(&dir, ".coda/science/project.json", maxJsonReadBytes)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());

    let projectName = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| existingMeta.as_ref().map(|m| m.name.clone()))
        .unwrap_or(fallbackName);
    let topic = request
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| existingMeta.as_ref().and_then(|m| m.topic.clone()));

    let meta = ScienceProjectMeta {
        projectId: manifest.projectId.clone(),
        name: projectName.clone(),
        topic: topic.clone(),
        origin: manifest.origin.clone(),
        createdAt: existingMeta
            .as_ref()
            .map(|m| m.createdAt.clone())
            .unwrap_or_else(|| now.clone()),
        updatedAt: now.clone(),
    };
    writeWorkspaceText(
        &dir,
        clientId,
        ".coda/science/project.json",
        &serde_json::to_string_pretty(&meta)?,
        WriteMode::Atomic,
        None,
    )?;

    // 初始化 references.bib（仅缺失时创建）
    let bibResult = writeWorkspaceText(
        &dir,
        clientId,
        "literature/references.bib",
        "% BibTeX bibliography synchronized by Coda for Science\n",
        WriteMode::Exclusive,
        None,
    );
    if let Err(err) = bibResult && err.code != "EEXIST" {
        return Err(err);
    }

    // 若携带 topic 且尚未建立选题种子卡，写入初始 knowledge/topicSeed.md
    if let Some(topicText) = topic.as_deref() {
        let seedContent = format!(
            "---\ntitle: \"{}\"\ncreatedAt: \"{}\"\nsourceType: \"topicSeed\"\ncitedPapers: []\n---\n\n# {}\n\n{}\n",
            projectName.replace('"', "\\\""),
            now,
            projectName,
            topicText
        );
        let seedRes = writeWorkspaceText(
            &dir,
            clientId,
            "knowledge/topicSeed.md",
            &seedContent,
            WriteMode::Exclusive,
            None,
        );
        if let Err(err) = seedRes && err.code != "EEXIST" {
            return Err(err);
        }
    }

    if request.createOutline {
        let outlineContent = format!(
            "# {}\n\n## 研究问题与假设\n\n- 待补充\n\n## 文献综述脉络\n\n- 待补充\n\n## 研究设计与方法\n\n- 待补充\n\n## 实证结果与讨论\n\n- 待补充\n",
            projectName
        );
        let outlineRes = writeWorkspaceText(
            &dir,
            clientId,
            "manuscript/outline.md",
            &outlineContent,
            WriteMode::Exclusive,
            None,
        );
        if let Err(err) = outlineRes && err.code != "EEXIST" {
            return Err(err);
        }
    }

    registerScienceProject(dataRoot, &dir, &meta)?;
    inspectScienceProject(&dir, Some(&meta.createdAt), Some(&now), Some(&now))
}

pub fn openScienceProject(
    dataRoot: &Path,
    directory: &Path,
) -> ScienceResult<ScienceWorkspaceSnapshot> {
    let dir = resolveExistingDirectory(directory)?;
    let manifest = requireValidProjectManifest(&dir)?;
    let now = nowIsoUtc();
    let existingMeta: Option<ScienceProjectMeta> =
        readWorkspaceText(&dir, ".coda/science/project.json", maxJsonReadBytes)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok());
    let fallbackName = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("论文工作区")
        .to_owned();
    let meta = ScienceProjectMeta {
        projectId: manifest.projectId.clone(),
        name: existingMeta
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or(fallbackName),
        topic: existingMeta.as_ref().and_then(|m| m.topic.clone()),
        origin: manifest.origin.clone(),
        createdAt: existingMeta
            .as_ref()
            .map(|m| m.createdAt.clone())
            .unwrap_or_else(|| now.clone()),
        updatedAt: existingMeta
            .as_ref()
            .map(|m| m.updatedAt.clone())
            .unwrap_or_else(|| now.clone()),
    };
    registerScienceProject(dataRoot, &dir, &meta)?;
    let project = inspectScienceProject(&dir, Some(&meta.createdAt), Some(&meta.updatedAt), Some(&now))?;
    let papers = listPaperMetas(&dir)?;
    let knowledgeCards = listMarkdownEntries(&dir, "knowledge")?;
    let manuscripts = listMarkdownEntries(&dir, "manuscript")?;
    Ok(ScienceWorkspaceSnapshot {
        project,
        papers,
        knowledgeCards,
        manuscripts,
    })
}

pub fn registerScienceProject(
    dataRoot: &Path,
    workspace: &Path,
    meta: &ScienceProjectMeta,
) -> ScienceResult<()> {
    let canonDir = resolveExistingDirectory(workspace)?;
    let dirStr = canonDir.to_string_lossy().into_owned();
    let now = nowIsoUtc();
    let mut ledger: KnownScienceProjectsLedger =
        readDataRootJson(dataRoot, "science/projects.json")?.unwrap_or(KnownScienceProjectsLedger {
            formatVersion: 1,
            projects: Vec::new(),
        });
    ledger.formatVersion = 1;
    ledger.projects.retain(|item| {
        if item.directory == dirStr {
            return false;
        }
        coda_core::path::canonicalizePath(Path::new(&item.directory))
            .map(|p| p != canonDir)
            .unwrap_or(true)
    });
    ledger.projects.insert(
        0,
        KnownScienceProjectRecord {
            projectId: meta.projectId.clone(),
            name: meta.name.clone(),
            directory: dirStr,
            topic: meta.topic.clone(),
            createdAt: meta.createdAt.clone(),
            updatedAt: meta.updatedAt.clone(),
            lastOpenedAt: now,
        },
    );
    ledger.projects.truncate(200);
    let bytes = serde_json::to_vec_pretty(&ledger)?;
    writeDataRootAtomic(dataRoot, "science/projects.json", &bytes)
}

pub fn listScienceProjects(
    dataRoot: &Path,
    includeMissing: bool,
) -> ScienceResult<Vec<ScienceProjectSummary>> {
    let ledger: KnownScienceProjectsLedger =
        readDataRootJson(dataRoot, "science/projects.json")?.unwrap_or(KnownScienceProjectsLedger {
            formatVersion: 1,
            projects: Vec::new(),
        });
    let mut results = Vec::with_capacity(ledger.projects.len());
    for rec in ledger.projects {
        let path = Path::new(&rec.directory);
        if !path.is_absolute() {
            continue;
        }
        match inspectScienceProject(
            path,
            Some(&rec.createdAt),
            Some(&rec.updatedAt),
            Some(&rec.lastOpenedAt),
        ) {
            Ok(mut summary) => {
                if summary.name.is_empty() {
                    summary.name = rec.name;
                }
                if summary.topic.is_none() {
                    summary.topic = rec.topic;
                }
                results.push(summary);
            }
            Err(err) if err.code == "NOT_FOUND" => {
                if includeMissing {
                    results.push(ScienceProjectSummary {
                        projectId: rec.projectId,
                        name: rec.name,
                        directory: rec.directory,
                        topic: rec.topic,
                        origin: "desktop".to_owned(),
                        exists: false,
                        manifestStatus: "missing".to_owned(),
                        paperCount: 0,
                        knowledgeCount: 0,
                        figureCount: 0,
                        manuscriptCount: 0,
                        createdAt: rec.createdAt,
                        updatedAt: rec.updatedAt,
                        lastModifiedAt: None,
                        lastOpenedAt: rec.lastOpenedAt,
                    });
                }
            }
            Err(err) if err.code == "CORRUPT_MANIFEST" => {
                results.push(ScienceProjectSummary {
                    projectId: rec.projectId,
                    name: rec.name,
                    directory: rec.directory,
                    topic: rec.topic,
                    origin: "desktop".to_owned(),
                    exists: true,
                    manifestStatus: "corrupt".to_owned(),
                    paperCount: 0,
                    knowledgeCount: 0,
                    figureCount: 0,
                    manuscriptCount: 0,
                    createdAt: rec.createdAt,
                    updatedAt: rec.updatedAt,
                    lastModifiedAt: None,
                    lastOpenedAt: rec.lastOpenedAt,
                });
            }
            Err(_) => {}
        }
    }
    Ok(results)
}

pub fn removeScienceProject(dataRoot: &Path, directory: &Path) -> ScienceResult<bool> {
    let rawDir = directory.to_string_lossy().into_owned();
    let canonDir = coda_core::path::canonicalizePath(directory).ok();
    let mut ledger: KnownScienceProjectsLedger =
        readDataRootJson(dataRoot, "science/projects.json")?.unwrap_or(KnownScienceProjectsLedger {
            formatVersion: 1,
            projects: Vec::new(),
        });
    let before = ledger.projects.len();
    ledger.projects.retain(|item| {
        if item.directory == rawDir {
            return false;
        }
        if let Some(canon) = &canonDir {
            if Path::new(&item.directory) == canon {
                return false;
            }
            if coda_core::path::canonicalizePath(Path::new(&item.directory)).ok().as_ref() == Some(canon) {
                return false;
            }
        }
        true
    });
    let removed = ledger.projects.len() != before;
    if removed {
        let bytes = serde_json::to_vec_pretty(&ledger)?;
        writeDataRootAtomic(dataRoot, "science/projects.json", &bytes)?;
    }
    Ok(removed)
}

fn systemTimeToIso(st: SystemTime) -> String {
    let dt: DateTime<Utc> = st.into();
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn inspectScienceProject(
    directory: &Path,
    fallbackCreatedAt: Option<&str>,
    fallbackUpdatedAt: Option<&str>,
    fallbackOpenedAt: Option<&str>,
) -> ScienceResult<ScienceProjectSummary> {
    let dir = resolveExistingDirectory(directory)?;
    let manifest = requireValidProjectManifest(&dir)?;
    let meta: Option<ScienceProjectMeta> =
        readWorkspaceText(&dir, ".coda/science/project.json", maxJsonReadBytes)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok());
    let fallbackName = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("论文工作区")
        .to_owned();

    let paperCount = countSubdirManifests(&dir.join("literature"), "meta.json");
    let knowledgeCount = countExtFiles(&dir.join("knowledge"), &["md"]);
    let figureCount = countSubdirManifests(&dir.join("figures"), "manifest.json");
    let manuscriptCount = countSupportedManuscriptFiles(&dir.join("manuscript"));

    let mut latestMtime: Option<SystemTime> = None;
    for rel in [".coda.json", "literature", "knowledge", "figures", "manuscript"] {
        let target = dir.join(rel);
        if let Ok(m) = fs::symlink_metadata(&target)
            && !isSymlinkMeta(&m)
            && let Ok(modTime) = m.modified()
            && latestMtime.is_none_or(|prev| modTime > prev)
        {
            latestMtime = Some(modTime);
        }
    }
    let lastModifiedAt = latestMtime.map(systemTimeToIso);
    let now = nowIsoUtc();

    Ok(ScienceProjectSummary {
        projectId: manifest.projectId,
        name: meta
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or(fallbackName),
        directory: dir.to_string_lossy().into_owned(),
        topic: meta.as_ref().and_then(|m| m.topic.clone()),
        origin: manifest.origin,
        exists: true,
        manifestStatus: "valid".to_owned(),
        paperCount,
        knowledgeCount,
        figureCount,
        manuscriptCount,
        createdAt: meta
            .as_ref()
            .map(|m| m.createdAt.clone())
            .or_else(|| fallbackCreatedAt.map(str::to_owned))
            .unwrap_or_else(|| now.clone()),
        updatedAt: meta
            .as_ref()
            .map(|m| m.updatedAt.clone())
            .or_else(|| fallbackUpdatedAt.map(str::to_owned))
            .or_else(|| lastModifiedAt.clone())
            .unwrap_or_else(|| now.clone()),
        lastModifiedAt,
        lastOpenedAt: fallbackOpenedAt
            .map(str::to_owned)
            .unwrap_or(now),
    })
}

fn countSubdirManifests(dir: &Path, marker: &str) -> usize {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if isSymlinkMeta(&meta) || !meta.is_dir() {
            continue;
        }
        let markerPath = path.join(marker);
        if let Ok(m) = fs::symlink_metadata(&markerPath)
            && !isSymlinkMeta(&m)
            && m.is_file()
        {
            count += 1;
        }
    }
    count
}

fn countExtFiles(dir: &Path, extensions: &[&str]) -> usize {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if isSymlinkMeta(&meta) || !meta.is_file() {
            continue;
        }
        let extOk = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| extensions.iter().any(|allowed| allowed.eq_ignore_ascii_case(e)));
        if extOk {
            count += 1;
        }
    }
    count
}

fn countSupportedManuscriptFiles(dir: &Path) -> usize {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if isSymlinkMeta(&meta) || !meta.is_file() {
            continue;
        }
        let extOk = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(isSupportedManuscriptExtension);
        if extOk {
            count += 1;
        }
    }
    count
}

pub fn readPaperMeta(workspace: &Path, paperSlug: &str) -> ScienceResult<PaperMeta> {
    validateSlug(paperSlug, "paperSlug")?;
    let rel = format!("literature/{paperSlug}/meta.json");
    let raw = readWorkspaceText(workspace, &rel, maxJsonReadBytes)?;
    Ok(serde_json::from_str(&raw)?)
}

pub fn writePaperMeta(
    workspace: &Path,
    clientId: Option<&str>,
    meta: &PaperMeta,
) -> ScienceResult<()> {
    validateSlug(&meta.paperSlug, "paperSlug")?;
    let rel = format!("literature/{}/meta.json", meta.paperSlug);
    writeWorkspaceText(
        workspace,
        clientId,
        &rel,
        &serde_json::to_string_pretty(meta)?,
        WriteMode::Atomic,
        None,
    )
}

pub fn listPaperMetas(workspace: &Path) -> ScienceResult<Vec<PaperMeta>> {
    let root = resolveExistingDirectory(workspace)?;
    let litDir = root.join("literature");
    if !litDir.exists() {
        return Ok(Vec::new());
    }
    rejectLink(&litDir)?;
    let mut slugs = Vec::new();
    for entry in fs::read_dir(&litDir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if isSymlinkMeta(&meta) || !meta.is_dir() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            slugs.push(name.to_owned());
        }
    }
    slugs.sort();
    let mut papers = Vec::new();
    for slug in slugs {
        if validateSlug(&slug, "paperSlug").is_err() {
            continue;
        }
        if let Ok(meta) = readPaperMeta(&root, &slug) {
            papers.push(meta);
        }
    }
    Ok(papers)
}

pub fn listMarkdownEntries(workspace: &Path, folder: &str) -> ScienceResult<Vec<WorkspaceItemEntry>> {
    let root = resolveExistingDirectory(workspace)?;
    let _ = validateRelativeSegments(folder)?;
    let targetDir = root.join(folder);
    if !targetDir.exists() {
        return Ok(Vec::new());
    }
    rejectLink(&targetDir)?;
    let mut items = Vec::new();
    for entry in fs::read_dir(&targetDir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if isSymlinkMeta(&meta) || !meta.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let supported = if folder == "manuscript" {
            isSupportedManuscriptExtension(ext)
        } else {
            ext.eq_ignore_ascii_case("md")
        };
        if !supported {
            continue;
        }
        let relPath = format!("{folder}/{name}");
        let isDirectText = folder != "manuscript" || isDirectTextManuscriptExtension(ext);
        let title = if isDirectText {
            readWorkspaceText(&root, &relPath, 1024 * 1024)
                .ok()
                .and_then(|text| extractMarkdownTitle(&text))
        } else {
            None
        };
        let modifiedAt = meta
            .modified()
            .map(systemTimeToIso)
            .unwrap_or_else(|_| nowIsoUtc());
        items.push(WorkspaceItemEntry {
            name,
            relPath,
            title,
            sizeBytes: meta.len(),
            modifiedAt,
        });
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(items)
}

pub fn extractMarkdownTitle(content: &str) -> Option<String> {
    let (frontmatter, body) = splitFrontmatter(content);
    if let Some(yaml) = frontmatter
        && let Ok(Value::Object(map)) = serde_yaml_ng::from_str::<Value>(yaml)
        && let Some(title) = map.get("title").and_then(Value::as_str).map(str::trim)
        && !title.is_empty()
    {
        return Some(title.to_owned());
    }
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("# ") {
            let h = heading.trim();
            if !h.is_empty() {
                return Some(h.to_owned());
            }
        }
    }
    None
}

pub fn splitFrontmatter(content: &str) -> (Option<&str>, &str) {
    let rest = if let Some(stripped) = content.strip_prefix("---\r\n") {
        stripped
    } else if let Some(stripped) = content.strip_prefix("---\n") {
        stripped
    } else {
        return (None, content);
    };
    if let Some(idx) = rest.find("\n---\n") {
        let yaml = &rest[..idx];
        let body = &rest[idx + 5..];
        return (Some(yaml), body);
    }
    if let Some(idx) = rest.find("\r\n---\r\n") {
        let yaml = &rest[..idx];
        let body = &rest[idx + 7..];
        return (Some(yaml), body);
    }
    (None, content)
}

pub fn deriveUniquePaperSlug(
    workspace: &Path,
    title: &str,
    authors: &[String],
    year: Option<i32>,
    fallbackId: &str,
) -> ScienceResult<String> {
    let existing: HashSet<String> = listPaperMetas(workspace)?
        .into_iter()
        .map(|m| m.paperSlug)
        .collect();
    let authorPart = authors
        .first()
        .map(|a| {
            let clean = a.split([',', ' ']).find(|s| !s.trim().is_empty()).unwrap_or(a);
            sanitizeSlug(clean, "paper", 24)
        })
        .unwrap_or_else(|| "paper".to_owned());
    let yearPart = year.map(|y| y.to_string()).unwrap_or_default();
    let titlePart = sanitizeSlug(title, &sanitizeSlug(fallbackId, "doc", 24), 40);
    let base = if yearPart.is_empty() {
        format!("{authorPart}-{titlePart}")
    } else {
        format!("{authorPart}-{yearPart}-{titlePart}")
    };
    let base = sanitizeSlug(&base, "paper", 72);
    if !existing.contains(&base) {
        return Ok(base);
    }
    for i in 2..=999 {
        let cand = format!("{base}-{i}");
        if !existing.contains(&cand) {
            return Ok(cand);
        }
    }
    Ok(format!("{base}-{}", &Uuid::new_v4().simple().to_string()[..6]))
}

pub fn jsonStringOrEmpty(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn emptyJsonObject() -> Value {
    json!({})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = fs::canonicalize(dir.path()).expect("canonicalize");
        (dir, root)
    }

    #[test]
    fn relativePathsAreNormalized() {
        let (_dir, root) = workspace();
        assert_eq!(workspaceRelativePath(&root, "reference\\notes.md").unwrap(), "reference/notes.md");
        assert_eq!(workspaceRelativePath(&root, " ./reference//a.md ").unwrap(), "reference/a.md");
        assert_eq!(workspaceRelativePath(&root, ".").unwrap(), "");
        let err = workspaceRelativePath(&root, "../secret.md").unwrap_err();
        assert!(err.message.contains("reference/notes.md"), "{}", err.message);
    }

    #[test]
    fn absolutePathsInsideWorkspaceBecomeRelative() {
        let (_dir, root) = workspace();
        let inside = root.join("reference").join("a.md");
        assert_eq!(
            workspaceRelativePath(&root, &inside.to_string_lossy()).unwrap(),
            "reference/a.md"
        );
        assert_eq!(workspaceRelativePath(&root, &root.to_string_lossy()).unwrap(), "");
        let outside = workspaceRelativePath(&root, "/etc/passwd").unwrap_err();
        assert!(outside.message.contains("不在当前论文工作区内"), "{}", outside.message);
        let escape = format!("{}/../x.md", root.display());
        assert!(workspaceRelativePath(&root, &escape).is_err());
    }

    #[test]
    fn listingHidesDotEntriesAndPutsDirectoriesFirst() {
        let (_dir, root) = workspace();
        fs::write(root.join("b.md"), "b").unwrap();
        fs::write(root.join(".hidden"), "h").unwrap();
        fs::create_dir_all(root.join(".coda/science")).unwrap();
        fs::create_dir_all(root.join("reference")).unwrap();
        fs::write(root.join("reference/c.txt"), "cc").unwrap();

        let top = listWorkspaceDir(&root, "").unwrap();
        let names: Vec<_> = top.entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(names, [("reference", "dir"), ("b.md", "file")]);
        assert_eq!(top.entries[1].size, Some(1));
        assert!(!top.truncated);

        let nested = listWorkspaceDir(&root, "reference").unwrap();
        assert_eq!(nested.entries[0].relPath, "reference/c.txt");
        assert!(listWorkspaceDir(&root, "missing").is_err());
    }
}

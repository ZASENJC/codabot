#![allow(non_snake_case, non_upper_case_globals)]

use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[cfg(any(windows, target_os = "macos"))]
use std::path::Component;
#[cfg(windows)]
use std::path::Prefix;

fn stripMatchingQuotes(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        return trimmed[1..trimmed.len() - 1].trim();
    }
    trimmed
}

fn stripAsciiPrefix<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let head = input.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &input[prefix.len()..])
}

#[cfg(windows)]
fn normalizeWslUri(input: &str) -> Option<String> {
    let rest = stripAsciiPrefix(input, "wsl://")?.trim_start_matches(['/', '\\']);
    if rest.is_empty() {
        return None;
    }
    let (distro, tail) = rest
        .split_once(['/', '\\'])
        .unwrap_or((rest, ""));
    if distro.is_empty()
        || distro.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
    {
        return None;
    }
    let cleanTail = tail.trim_start_matches(['/', '\\']).replace('/', "\\");
    if cleanTail.is_empty() {
        Some(format!(r"\\wsl.localhost\{distro}\"))
    } else {
        Some(format!(r"\\wsl.localhost\{distro}\{cleanTail}"))
    }
}

/// 规范化用户输入或粘贴的目录路径：剥离成对引号、转换 `file://` URL，
/// 在 Windows 上转换 `wsl://` 与 `//server/share` 正斜杠 UNC 路径。
pub fn normalizeDirectoryInput(raw: &str) -> String {
    let cleaned = stripMatchingQuotes(raw);
    if stripAsciiPrefix(cleaned, "file://").is_some()
        && let Ok(parsed) = url::Url::parse(cleaned)
        && let Ok(local) = parsed.to_file_path()
    {
        return local.to_string_lossy().into_owned();
    }
    #[cfg(windows)]
    {
        if let Some(wsl) = normalizeWslUri(cleaned) {
            return wsl;
        }
        if cleaned.starts_with("//") {
            return cleaned.replace('/', "\\");
        }
    }
    cleaned.to_owned()
}

/// 判定是否为 Windows 下误填的纯 POSIX 根路径（如 `/home/user/project`）。
pub fn isWindowsPosixPath(raw: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let cleaned = stripMatchingQuotes(raw);
    cleaned.starts_with('/') && !cleaned.starts_with("//")
}

/// Windows 外部子进程的中性工作目录 `%SystemRoot%\System32`：总是存在，不占住安装目录或工程目录，
/// 也不像 TEMP 那样可能已失效或可被用户写入（当前目录在 DLL 搜索路径里）。只在 Windows 分支调用。
pub fn windowsNeutralWorkingDir() -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
}

/// 判断路径是否为 Windows UNC 路径（含 `\\server\share` 与 `\\?\UNC\server\share`）。
pub fn isUncPath(path: &Path) -> bool {
    #[cfg(windows)]
    {
        matches!(
            path.components().next(),
            Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
        )
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

/// 若路径为 Windows WSL UNC 路径（`\\wsl.localhost\<Distro>\...` 或 `\\wsl$\<Distro>\...`），
/// 解析出 `(distro, linuxPath)`。
pub fn parseWslUncPath(path: &Path) -> Option<(String, String)> {
    #[cfg(windows)]
    {
        let mut comps = path.components();
        let Some(Component::Prefix(prefix)) = comps.next() else {
            return None;
        };
        let (server, share) = match prefix.kind() {
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => (server, share),
            _ => return None,
        };
        let serverStr = server.to_str()?;
        if !serverStr.eq_ignore_ascii_case("wsl.localhost")
            && !serverStr.eq_ignore_ascii_case("wsl$")
        {
            return None;
        }
        let distro = share.to_str()?.trim();
        if distro.is_empty() {
            return None;
        }
        let mut segments = Vec::new();
        for comp in comps {
            match comp {
                Component::RootDir | Component::CurDir => {}
                Component::Normal(seg) => {
                    segments.push(seg.to_str()?);
                }
                Component::ParentDir | Component::Prefix(_) => return None,
            }
        }
        let linuxPath = if segments.is_empty() {
            "/".to_owned()
        } else {
            format!("/{}", segments.join("/"))
        };
        Some((distro.to_owned(), linuxPath))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// 判断元数据是否指向符号链接或 Windows 重解析点（`FILE_ATTRIBUTE_REPARSE_POINT`）。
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

#[cfg(windows)]
fn isReservedDosName(name: &str) -> bool {
    let Some(stem) = Path::new(name).file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let trimmed = stem.trim_end_matches([' ', '.']);
    if trimmed.len() > 4 {
        return false;
    }
    matches!(
        trimmed.to_ascii_uppercase().as_str(),
        "AUX"
            | "NUL"
            | "PRN"
            | "CON"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

#[cfg(windows)]
fn isSafeSimplifiedSegment(seg: &std::ffi::OsStr) -> Option<&str> {
    let text = seg.to_str()?;
    if text.is_empty() || text.encode_utf16().count() > 255 {
        return None;
    }
    if text.ends_with([' ', '.'])
        || text
            .chars()
            .any(|c| (c as u32) <= 31 || "<>:\"/\\|?*".contains(c))
        || isReservedDosName(text)
    {
        return None;
    }
    Some(text)
}

/// 在 Windows 上安全剥离 `\\?\C:\...` 与 `\\?\UNC\server\share\...` verbatim 前缀；
/// 若包含保留设备名、非法字符或超出安全长度则保留原路径。非 Windows 原样返回。
pub fn simplifyPath(path: &Path) -> PathBuf {
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
    #[cfg(windows)]
    {
        let mut comps = path.components();
        let Some(Component::Prefix(prefixComp)) = comps.next() else {
            return path.to_path_buf();
        };
        let base = match prefixComp.kind() {
            Prefix::VerbatimDisk(drive) => format!("{}:", drive as char),
            Prefix::VerbatimUNC(server, share) => {
                let Some(s) = server.to_str().filter(|v| !v.is_empty()) else {
                    return path.to_path_buf();
                };
                let Some(sh) = share.to_str().filter(|v| !v.is_empty()) else {
                    return path.to_path_buf();
                };
                format!(r"\\{s}\{sh}")
            }
            _ => return path.to_path_buf(),
        };

        let mut normalSegs = Vec::new();
        for comp in comps {
            match comp {
                Component::RootDir => {}
                Component::Normal(seg) => {
                    let Some(valid) = isSafeSimplifiedSegment(seg) else {
                        return path.to_path_buf();
                    };
                    normalSegs.push(valid);
                }
                _ => return path.to_path_buf(),
            }
        }

        let simplified = if normalSegs.is_empty() {
            format!(r"{base}\")
        } else {
            format!(r"{base}\{}", normalSegs.join(r"\"))
        };
        if simplified.encode_utf16().count() > 248 {
            return path.to_path_buf();
        }
        PathBuf::from(simplified)
    }
}

#[cfg(windows)]
fn normalizeUncLexical(path: &Path) -> io::Result<(PathBuf, Vec<std::ffi::OsString>)> {
    let mut comps = path.components();
    let Some(Component::Prefix(prefixComp)) = comps.next() else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "路径缺少 UNC 前缀"));
    };
    let (server, share, verbatim) = match prefixComp.kind() {
        Prefix::UNC(s, sh) => (s, sh, false),
        Prefix::VerbatimUNC(s, sh) => (s, sh, true),
        _ => {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "路径不是 UNC 格式"));
        }
    };
    let serverStr = server
        .to_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "UNC 主机名无效"))?;
    let shareStr = share
        .to_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "UNC 共享名无效"))?;
    let root = if verbatim {
        PathBuf::from(format!(r"\\?\UNC\{serverStr}\{shareStr}\"))
    } else {
        PathBuf::from(format!(r"\\{serverStr}\{shareStr}\"))
    };

    let mut segs: Vec<std::ffi::OsString> = Vec::new();
    for comp in comps {
        match comp {
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => {
                if segs.pop().is_none() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "路径超出 UNC 根目录",
                    ));
                }
            }
            Component::Normal(seg) => segs.push(seg.to_os_string()),
            Component::Prefix(_) => {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "路径前缀无效"));
            }
        }
    }
    Ok((root, segs))
}

#[cfg(windows)]
fn resolveUncFallback(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    let mut hops = 0usize;

    'outer: loop {
        let (root, segs) = normalizeUncLexical(&current)?;
        let rootMeta = fs::symlink_metadata(&root)?;
        if isSymlinkMeta(&rootMeta) || !rootMeta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "拒绝访问符号链接或非目录共享根",
            ));
        }

        let mut cur = root.clone();
        for (idx, seg) in segs.iter().enumerate() {
            cur.push(seg);
            let meta = fs::symlink_metadata(&cur)?;
            if !isSymlinkMeta(&meta) {
                continue;
            }
            hops += 1;
            if hops > 32 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "符号链接嵌套层级过深",
                ));
            }
            let target = fs::read_link(&cur)
                .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "无法解析重解析点"))?;
            let remaining = &segs[idx + 1..];

            if isUncPath(&target) {
                let mut next = target;
                for rem in remaining {
                    next.push(rem);
                }
                current = next;
                continue 'outer;
            }

            if target.is_absolute() {
                let mut next = target;
                for rem in remaining {
                    next.push(rem);
                }
                return canonicalizePath(&next);
            }

            if target.has_root() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "拒绝访问无法解析的跨系统符号链接",
                ));
            }

            let mut next = cur.parent().unwrap_or(&root).to_path_buf();
            next.push(&target);
            for rem in remaining {
                next.push(rem);
            }
            current = next;
            continue 'outer;
        }
        return Ok(simplifyPath(&cur));
    }
}

/// 跨平台规范化已存在路径：优先调用 `std::fs::canonicalize` 并剥离安全 verbatim 前缀；
/// 在 Windows UNC（含 WSL 9P）遇到 `GetFinalPathNameByHandleW` 不支持时回退至逐段存在性与软链解析校验。
pub fn canonicalizePath(path: &Path) -> io::Result<PathBuf> {
    #[cfg(not(windows))]
    {
        fs::canonicalize(path)
    }
    #[cfg(windows)]
    {
        match fs::canonicalize(path) {
            Ok(real) => Ok(simplifyPath(&real)),
            Err(err) => {
                if isUncPath(path)
                    && (matches!(err.raw_os_error(), Some(1 | 50 | 87))
                        || fs::symlink_metadata(path).is_ok())
                {
                    resolveUncFallback(path)
                } else {
                    Err(err)
                }
            }
        }
    }
}

#[cfg(windows)]
fn normalizeUncServer(server: &std::ffi::OsStr) -> Option<String> {
    let text = server.to_str()?;
    if text.eq_ignore_ascii_case("wsl$") || text.eq_ignore_ascii_case("wsl.localhost") {
        Some("wsl.localhost".to_owned())
    } else {
        Some(text.to_lowercase())
    }
}

#[cfg(windows)]
enum PrefixKindTag {
    Disk,
    Unc,
    Other,
}

#[cfg(windows)]
fn matchPrefix(a: Prefix<'_>, b: Prefix<'_>) -> Option<PrefixKindTag> {
    match (a, b) {
        (
            Prefix::Disk(d1) | Prefix::VerbatimDisk(d1),
            Prefix::Disk(d2) | Prefix::VerbatimDisk(d2),
        ) => d1.eq_ignore_ascii_case(&d2).then_some(PrefixKindTag::Disk),
        (
            Prefix::UNC(s1, sh1) | Prefix::VerbatimUNC(s1, sh1),
            Prefix::UNC(s2, sh2) | Prefix::VerbatimUNC(s2, sh2),
        ) => {
            let n1 = normalizeUncServer(s1)?;
            let n2 = normalizeUncServer(s2)?;
            let sh1Str = sh1.to_str()?.to_lowercase();
            let sh2Str = sh2.to_str()?.to_lowercase();
            (n1 == n2 && sh1Str == sh2Str).then_some(PrefixKindTag::Unc)
        }
        (Prefix::Verbatim(v1), Prefix::Verbatim(v2)) => {
            (v1.to_str()?.to_lowercase() == v2.to_str()?.to_lowercase())
                .then_some(PrefixKindTag::Other)
        }
        (Prefix::DeviceNS(v1), Prefix::DeviceNS(v2)) => {
            (v1.to_str()?.to_lowercase() == v2.to_str()?.to_lowercase())
                .then_some(PrefixKindTag::Other)
        }
        _ => None,
    }
}

#[cfg(windows)]
fn samePhysicalDir(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (fs::symlink_metadata(a), fs::symlink_metadata(b)) else {
        return false;
    };
    if isSymlinkMeta(&ma) || isSymlinkMeta(&mb) || !ma.is_dir() || !mb.is_dir() {
        return false;
    }
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(ca), Ok(cb)) if ca == cb)
}

#[cfg(target_os = "macos")]
fn samePhysicalDir(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(ma), Ok(mb)) = (fs::symlink_metadata(a), fs::symlink_metadata(b)) else {
        return false;
    };
    if isSymlinkMeta(&ma) || isSymlinkMeta(&mb) || !ma.is_dir() || !mb.is_dir() {
        return false;
    }
    ma.ino() != 0 && ma.dev() == mb.dev() && ma.ino() == mb.ino()
}

/// 在平台规则下剥离 `root` 前缀：精确匹配目录段；仅当底层文件系统经真实目录身份确认
/// 大小写别名指向同一非符号链接目录时才放行大小写差异（区分大小写的 WSL / APFS / NTFS 目录严格隔离）。
pub fn stripLogicalPrefix(root: &Path, path: &Path) -> Option<PathBuf> {
    let sRoot = simplifyPath(root);
    let sPath = simplifyPath(path);
    if let Ok(suffix) = sPath.strip_prefix(&sRoot) {
        return Some(suffix.to_owned());
    }

    #[cfg(windows)]
    {
        let mut rComps = sRoot.components().peekable();
        let mut pComps = sPath.components().peekable();
        let (Some(Component::Prefix(rp)), Some(Component::Prefix(pp))) =
            (rComps.next(), pComps.next())
        else {
            return None;
        };
        let tag = matchPrefix(rp.kind(), pp.kind())?;
        let mut rCur = PathBuf::from(Component::Prefix(rp).as_os_str());
        let mut pCur = PathBuf::from(Component::Prefix(pp).as_os_str());
        match tag {
            PrefixKindTag::Disk | PrefixKindTag::Other => {
                if !matches!(rComps.next(), Some(Component::RootDir))
                    || !matches!(pComps.next(), Some(Component::RootDir))
                {
                    return None;
                }
                rCur.push(Component::RootDir.as_os_str());
                pCur.push(Component::RootDir.as_os_str());
            }
            PrefixKindTag::Unc => {
                if matches!(rComps.peek(), Some(Component::RootDir)) {
                    rComps.next();
                }
                if matches!(pComps.peek(), Some(Component::RootDir)) {
                    pComps.next();
                }
                rCur.push(Component::RootDir.as_os_str());
                pCur.push(Component::RootDir.as_os_str());
            }
        }
        for rComp in rComps {
            let pComp = pComps.next()?;
            match (rComp, pComp) {
                (Component::Normal(ra), Component::Normal(pa)) => {
                    rCur.push(ra);
                    pCur.push(pa);
                    if ra != pa
                        && (ra.to_str()?.to_lowercase() != pa.to_str()?.to_lowercase()
                            || !samePhysicalDir(&rCur, &pCur))
                    {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        let mut suffix = PathBuf::new();
        for rem in pComps {
            suffix.push(rem.as_os_str());
        }
        Some(suffix)
    }

    #[cfg(target_os = "macos")]
    {
        let mut rCur = PathBuf::new();
        let mut pCur = PathBuf::new();
        let mut pComps = sPath.components();
        for rComp in sRoot.components() {
            let pComp = pComps.next()?;
            match (rComp, pComp) {
                (Component::RootDir, Component::RootDir) => {
                    rCur.push(Component::RootDir.as_os_str());
                    pCur.push(Component::RootDir.as_os_str());
                }
                (Component::Normal(ra), Component::Normal(pa)) => {
                    rCur.push(ra);
                    pCur.push(pa);
                    if ra != pa
                        && (ra.to_str()?.to_lowercase() != pa.to_str()?.to_lowercase()
                            || !samePhysicalDir(&rCur, &pCur))
                    {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        Some(pComps.as_path().to_owned())
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

/// 判断 `path` 是否等于或位于 `root` 目录之内（按当前平台逻辑路径语义比较）。
pub fn isSameOrWithinPath(root: &Path, path: &Path) -> bool {
    stripLogicalPrefix(root, path).is_some()
}

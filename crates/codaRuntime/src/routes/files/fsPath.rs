//! 工作区文件路由共用的路径校验、错误映射、写队列锁、占用核验、原子写与文件名排序。
//! 规则对照 `packages/serverKit/src/files.ts`、`utils/workspace/{files,locks,lease}.ts` 与 `@coda/file`。
use super::super::{Fail, guard, workspace};
use crate::turn::TurnError;
use axum::http::StatusCode;
use coda_core::{
    lease::Leases,
    storage::{LockKind, PathKey, StorageError, WriteGuard, WriteQueue, renameExclusivePath},
};
use icu_collator::{
    Collator, CollatorBorrowed, CollatorPreferences, options::CollatorOptions,
    preferences::CollationNumericOrdering,
};
use std::{
    cmp::Ordering,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};
use uuid::Uuid;

static collator: LazyLock<Option<CollatorBorrowed<'static>>> = LazyLock::new(|| {
    let mut preferences = CollatorPreferences::from(icu_locale_core::locale!("zh-CN"));
    preferences.numeric_ordering = Some(CollationNumericOrdering::True);
    Collator::try_new(preferences, CollatorOptions::default()).ok()
});

/// 对应 `localeCompare(b, "zh-CN", { numeric: true })`。
pub(in crate::routes) fn compareNames(a: &str, b: &str) -> Ordering {
    collator
        .as_ref()
        .map_or_else(|| a.cmp(b), |c| c.compare(a, b))
}

pub(in crate::routes) fn fail(status: StatusCode, message: impl Into<String>) -> Fail {
    TurnError::new(status, message).into()
}

pub(in crate::routes) fn coded(status: StatusCode, message: impl Into<String>, code: &str) -> Fail {
    TurnError {
        status,
        message: message.into(),
        code: Some(code.into()),
    }
    .into()
}

pub(in crate::routes) fn badRequest(message: &str) -> Fail {
    fail(StatusCode::BAD_REQUEST, message)
}

pub(in crate::routes) fn forbidden(message: &str) -> Fail {
    fail(StatusCode::FORBIDDEN, message)
}

fn errorCode(error: &io::Error) -> &'static str {
    use io::ErrorKind as K;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    match error.raw_os_error() {
        Some(libc::EPERM) => return "EPERM",
        Some(libc::ELOOP) => return "ELOOP",
        _ => {}
    }
    match error.kind() {
        K::NotFound => "ENOENT",
        K::AlreadyExists => "EEXIST",
        K::PermissionDenied => "EACCES",
        K::NotADirectory => "ENOTDIR",
        K::IsADirectory => "EISDIR",
        K::DirectoryNotEmpty => "ENOTEMPTY",
        _ => "EIO",
    }
}

/// 与 `errorFromCause(cause, { fileErrors: true })` 一致的状态码、提示与 `data.code`。
pub(in crate::routes) fn ioFail(error: io::Error) -> Fail {
    let code = errorCode(&error);
    let (status, message) = match code {
        "ENOENT" => (
            404,
            "找不到这个文件或文件夹，可能已被移动、删除，或者位置选错了。",
        ),
        "ENOTDIR" => (404, "你选中的是文件，但这里需要选择文件夹。请重新选择。"),
        "EEXIST" => (
            409,
            "这个名称已经被占用了，请换一个名称。原来的内容不会被覆盖。",
        ),
        "ENOTEMPTY" => (
            409,
            "这个文件夹里还有内容，不能直接删除。请先清空或移走里面的文件。",
        ),
        "EACCES" => (
            403,
            "没有权限访问这个文件或文件夹。请检查权限，或换一个位置重试。",
        ),
        "EPERM" => (
            403,
            "系统不允许这次操作。文件可能正在被其他程序使用，请关闭后重试。",
        ),
        "EISDIR" => (
            500,
            "你选中的是文件夹，但这里需要的是文件。请重新选择具体文件。",
        ),
        _ => (500, "文件操作失败"),
    };
    coded(
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        message,
        code,
    )
}

/// 不存在返回 `None`，其他错误照常上抛；不跟随软链接。
pub(in crate::routes) fn lstat(path: &Path) -> Result<Option<fs::Metadata>, Fail> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ioFail(error)),
    }
}

pub(in crate::routes) fn canonical(path: &Path) -> Result<PathBuf, Fail> {
    coda_core::path::canonicalizePath(path).map_err(ioFail)
}

/// Windows 上忽略大小写比较（含 WSL UNC 与盘符前缀规范化），其他平台逐段比较，对应 node `path.relative` 的判定。
pub(in crate::routes) fn isWithin(root: &Path, path: &Path) -> bool {
    coda_core::path::isSameOrWithinPath(root, path)
}

/// `root` 之下的相对路径，用 `/` 连接。
pub(super) fn relative(root: &Path, path: &Path) -> String {
    if let Some(rel) = coda_core::path::stripLogicalPrefix(root, path) {
        return rel
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
    }
    path.components()
        .skip(root.components().count())
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn windowsReserved(part: &str) -> bool {
    if part == "." {
        return false;
    }
    if part.ends_with(['.', ' ']) {
        return true;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || stem
            .strip_prefix("com")
            .or_else(|| stem.strip_prefix("lpt"))
            .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
}

/// 工作区内相对路径：拒绝绝对路径、上级目录、控制字符与 Windows 保留名。
pub(in crate::routes) fn normalize(path: &str) -> Result<Vec<&str>, Fail> {
    let rooted = path.starts_with('/') || (cfg!(windows) && path.starts_with('\\'));
    let invalid = rooted
        || Path::new(path).is_absolute()
        || path.split(['/', '\\']).any(|part| {
            part == ".."
                || part.chars().any(|c| c < ' ' || "<>:\"|?*".contains(c))
                || (cfg!(windows) && !part.is_empty() && windowsReserved(part))
        });
    if invalid {
        return Err(badRequest("文件路径无效"));
    }
    Ok(path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect())
}

fn linkDenied() -> Fail {
    coded(StatusCode::FORBIDDEN, "不能通过符号链接操作文件", "ELOOP")
}

/// 解析工作区内的路径：目标与最近的父目录不能是软链接，真实路径必须仍在 `root` 内。
/// `root` 须是规范化后的目录。
pub(in crate::routes) fn resolve(root: &Path, path: &str, allowMissingParents: bool) -> Result<PathBuf, Fail> {
    let mut target = root.to_path_buf();
    target.extend(normalize(path)?);
    let info = lstat(&target)?;
    if info.as_ref().is_some_and(coda_core::path::isSymlinkMeta) {
        return Err(linkDenied());
    }
    let actual = if info.is_some() {
        canonical(&target)?
    } else {
        let mut parent = target.parent().unwrap_or(root).to_path_buf();
        let mut parentInfo = lstat(&parent)?;
        while allowMissingParents && parentInfo.is_none() {
            let Some(next) = parent.parent() else { break };
            parent = next.to_path_buf();
            parentInfo = lstat(&parent)?;
        }
        if parentInfo.as_ref().is_some_and(coda_core::path::isSymlinkMeta) {
            return Err(linkDenied());
        }
        let rest = target.strip_prefix(&parent).map_err(|_| linkDenied())?;
        canonical(&parent)?.join(rest)
    };
    if !isWithin(root, &actual) {
        return Err(forbidden("只能操作当前工作区内的文件"));
    }
    Ok(actual)
}

/// 去掉 `.` 与 `..` 的纯字符串解析，对应 node `path.resolve`。
pub(super) fn lexical(root: &Path, path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in root.join(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub(super) fn protectRoot(directory: &Path, path: &Path) -> Result<(), Fail> {
    if directory == path {
        return Err(badRequest("不能修改工作区根目录"));
    }
    Ok(())
}

/// 工作区接口的目录授权：先确认来自本应用页面或已认证的设备连接，再按来源限定可达目录。
pub(in crate::routes) fn workspaceRoot(
    data: &Path,
    bots: &Path,
    caller: &super::super::Caller,
    directory: &str,
) -> Result<PathBuf, Fail> {
    guard::appRequest(caller)?;
    Ok(workspace::resolveWorkspace(data, bots, caller, directory)?)
}

fn busy() -> Fail {
    coded(
        StatusCode::CONFLICT,
        "文件正在使用，请等待操作完成",
        "EBUSY",
    )
}

fn keys(paths: &[&Path]) -> Result<Vec<PathKey>, Fail> {
    paths
        .iter()
        .map(|path| PathKey::resolve(path).map_err(|_| busy()))
        .collect()
}

/// 写锁不等待：与重叠路径上的写者或原生回合的 `Owner` 占有冲突时立即返回 409 `EBUSY`。
/// 持锁期间只用 `std::fs` 操作，不再经 `ScopedFiles` 重复申请。
pub(in crate::routes) fn writeLock(paths: &[&Path]) -> Result<WriteGuard, Fail> {
    WriteQueue::global()
        .acquireLocal(&keys(paths)?, LockKind::Write, true, None, None)
        .map_err(|_| busy())
}

/// 读锁排队等待；与 `Owner` 占有兼容。
pub(in crate::routes) fn readLock(path: &Path) -> Result<WriteGuard, Fail> {
    WriteQueue::global()
        .acquireLocal(&keys(&[path])?, LockKind::Read, false, None, None)
        .map_err(|_| busy())
}

pub(super) fn assertAncestorsIdle(path: &Path) -> Result<(), Fail> {
    WriteQueue::global()
        .assertAncestorsIdle(&keys(&[path])?, None)
        .map_err(|_| busy())
}

/// 须在持有目标文件锁后调用：他端持有占用或本端已失去占用时拒绝写入。
pub(in crate::routes) fn assertLease(directory: &Path, client: Option<&str>) -> Result<(), Fail> {
    Leases::assertWrite(directory, client).map_err(|error| match error {
        StorageError::Lost => coded(
            StatusCode::CONFLICT,
            "项目已被其他客户端接管，本次写入已拒绝，请重新打开项目",
            "leaseLost",
        ),
        _ => fail(StatusCode::SERVICE_UNAVAILABLE, "工作区占用校验失败"),
    })
}

/// 临时文件加改名整份发布；`exclusive` 时已有同名条目返回 `EEXIST`。调用方须持有目标写锁。
pub(in crate::routes) fn writeAtomic(path: &Path, bytes: &[u8], exclusive: bool) -> Result<(), Fail> {
    writeAtomicMode(path, bytes, exclusive, 0o600)
}

/// 临时文件加改名整份发布（自定义 Unix 权限位）。调用方须持有目标写锁。
pub(in crate::routes) fn writeAtomicMode(
    path: &Path,
    bytes: &[u8],
    exclusive: bool,
    #[cfg_attr(not(unix), allow(unused_variables))] mode: u32,
) -> Result<(), Fail> {
    let parent = path.parent().ok_or_else(|| badRequest("文件路径无效"))?;
    let temporary = parent.join(format!(".write-{}.tmp", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    let mut file = options.open(&temporary).map_err(ioFail)?;
    let written = file.write_all(bytes);
    drop(file);
    // ACT: Windows 上目标被短暂占用时旧实现会重试改名，这里直接返回错误。
    let published = written.and_then(|()| {
        if exclusive {
            renameExclusivePath(&temporary, path)
        } else {
            fs::rename(&temporary, path)
        }
    });
    if published.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    published.map_err(ioFail)
}

/// 目标必须不存在；失败时删除本次建出的目标。
pub(super) fn copyExclusive(source: &Path, target: &Path) -> Result<(), Fail> {
    let mut input = fs::File::open(source).map_err(ioFail)?;
    let permissions = input.metadata().map_err(ioFail)?.permissions();
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(ioFail)?;
    let copied = io::copy(&mut input, &mut output)
        .and_then(|_| output.set_permissions(permissions))
        .map_err(ioFail);
    drop(output);
    if copied.is_err() {
        let _ = fs::remove_file(target);
    }
    copied
}

#[cfg(target_os = "linux")]
fn shouldFallbackFromHardLink(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::CrossesDevices | io::ErrorKind::Unsupported
    ) || matches!(
        error.raw_os_error(),
        Some(libc::EXDEV | libc::EPERM | libc::EOPNOTSUPP | libc::ENOSYS | libc::EMLINK)
    )
}

/// 对应 `renameWorkspaceFile`：目录要求目标不存在；Linux 普通文件优先原子 `hard_link` + 删除源（不覆盖已有目标），
/// 跨文件系统或不支持硬链接（如 FAT/exFAT）时回退独占复制；其他平台先独占复制完整再删源。调用方须持有两端写锁。
pub(super) fn rename(source: &Path, target: &Path) -> Result<(), Fail> {
    let info = fs::symlink_metadata(source).map_err(ioFail)?;
    let caseOnly = cfg!(windows)
        && source.to_string_lossy().to_lowercase() == target.to_string_lossy().to_lowercase();
    if source.as_os_str() == target.as_os_str() || caseOnly {
        if source.as_os_str() != target.as_os_str() {
            fs::rename(source, target).map_err(ioFail)?;
        }
        return Ok(());
    }
    if info.is_dir() {
        if lstat(target)?.is_some() {
            return Err(ioFail(io::ErrorKind::AlreadyExists.into()));
        }
        return fs::rename(source, target).map_err(ioFail);
    }
    #[cfg(target_os = "linux")]
    if info.is_file() {
        match fs::hard_link(source, target) {
            Ok(()) => {
                if let Err(error) = fs::remove_file(source) {
                    let _ = fs::remove_file(target);
                    return Err(ioFail(error));
                }
                return Ok(());
            }
            Err(error) if shouldFallbackFromHardLink(&error) => {}
            Err(error) => return Err(ioFail(error)),
        }
    }
    copyExclusive(source, target)?;
    // ACT: 目标完整写入后才移除源文件；移除失败只回滚本次目标。
    if let Err(error) = fs::remove_file(source) {
        let _ = fs::remove_file(target);
        return Err(ioFail(error));
    }
    Ok(())
}

//! 产品签名包的磁盘布局与只读校验。宿主和路由共用规格、指针及签名校验，缓存由路由管理器持有。
use coda_core::{
    storage::{LockKind, PathKey, WriteGuard, WriteQueue},
    update::{ModuleSpec, VerifiedModule},
};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BundleKind {
    #[cfg(feature = "work")]
    Workbench,
    #[cfg(feature = "harness")]
    Harness,
    #[cfg(feature = "science")]
    Science,
}

impl BundleKind {
    pub(crate) fn spec(self) -> ModuleSpec<'static> {
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => coda_work::workbenchSpec,
            #[cfg(feature = "harness")]
            Self::Harness => coda_harness::harnessSpec,
            #[cfg(feature = "science")]
            Self::Science => coda_science::scienceSpec,
        }
    }

    fn dirName(self) -> &'static str {
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => "workbench",
            #[cfg(feature = "harness")]
            Self::Harness => "harness",
            #[cfg(feature = "science")]
            Self::Science => "science",
        }
    }

    pub(crate) fn sigName(self) -> &'static str {
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => "workbench.sig.json",
            #[cfg(feature = "harness")]
            Self::Harness => "harness.sig.json",
            #[cfg(feature = "science")]
            Self::Science => "science.sig.json",
        }
    }
}

#[derive(Clone)]
pub(crate) struct VerifiedInstalled {
    pub(crate) directoryName: String,
    pub(crate) directory: PathBuf,
    pub(crate) version: String,
    pub(crate) hostVersion: u32,
    pub(crate) revision: String,
}

fn validDirName(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

pub(crate) fn rootDir(data: &Path, kind: BundleKind) -> PathBuf {
    data.join(kind.dirName())
}

pub(crate) fn pointerPath(data: &Path, kind: BundleKind) -> PathBuf {
    rootDir(data, kind).join("current.json")
}

pub(crate) fn removedPath(data: &Path, kind: BundleKind) -> PathBuf {
    rootDir(data, kind).join("removed")
}

// 与路由文件读取使用同一队列、路径规范和等待策略。取锁失败时按未能验证处理。
fn readLock(path: &Path) -> Option<WriteGuard> {
    let key = PathKey::resolve(path).ok()?;
    WriteQueue::global()
        .acquireLocal(&[key], LockKind::Read, false, None, None)
        .ok()
}

pub(crate) fn readPointerDir(data: &Path, kind: BundleKind) -> Option<String> {
    let path = pointerPath(data, kind);
    let _guard = readLock(&path)?;
    let bytes = fs::read(&path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let dir = value.get("directory")?.as_str()?;
    validDirName(dir).then(|| dir.to_owned())
}

pub(crate) fn verifyDirectory(
    data: &Path,
    kind: BundleKind,
    dirName: &str,
    appVersion: &str,
) -> Option<VerifiedInstalled> {
    checkDirectory(data, kind, dirName, |sig| {
        kind.spec().verify(sig, appVersion).ok()
    })
}

/// 读出版本目录的签名交给 `verify`，再核对两个文件的哈希。
fn checkDirectory(
    data: &Path,
    kind: BundleKind,
    dirName: &str,
    verify: impl FnOnce(&[u8]) -> Option<VerifiedModule>,
) -> Option<VerifiedInstalled> {
    let spec = kind.spec();
    let directory = rootDir(data, kind).join(dirName);
    let sigPath = directory.join(kind.sigName());
    let jsPath = directory.join(spec.jsName);
    let cssPath = directory.join(spec.cssName);
    let sigBytes = {
        let _g = readLock(&sigPath)?;
        fs::read(&sigPath).ok()?
    };
    let verified = verify(&sigBytes)?;
    let jsBytes = {
        let _g = readLock(&jsPath)?;
        fs::read(&jsPath).ok()?
    };
    let cssBytes = {
        let _g = readLock(&cssPath)?;
        fs::read(&cssPath).ok()?
    };
    verified.verifyFiles(&jsBytes[..], &cssBytes[..]).ok()?;
    let revision = verified.jsSha256().get(..16)?.to_owned();
    Some(VerifiedInstalled {
        directoryName: dirName.to_owned(),
        directory,
        version: verified.version().to_owned(),
        hostVersion: verified.hostVersion(),
        revision,
    })
}

/// 预取时按目标版本核对签名，实际激活仍须通过完整的宿主接口版本校验。
pub(crate) fn verifiedStaged(data: &Path, kind: BundleKind, dirName: &str, version: &str) -> bool {
    checkDirectory(data, kind, dirName, |sig| {
        kind.spec().verifyStaged(sig, version).ok()
    })
    .is_some()
}

#[cfg(any(feature = "work", feature = "science"))]
fn isBundleInstalled(data: &Path, kind: BundleKind, appVersion: &str) -> bool {
    if removedPath(data, kind).exists() {
        return false;
    }
    let Some(dirName) = readPointerDir(data, kind) else {
        return false;
    };
    verifyDirectory(data, kind, &dirName, appVersion).is_some()
}

/// 供 `DesktopHost::workbench()` 与路由共用的磁盘签名包校验：复用 `coda_work::workbenchSpec` 单一真值。
#[cfg(feature = "work")]
pub(crate) fn isWorkbenchInstalled(data: &Path, appVersion: &str) -> bool {
    isBundleInstalled(data, BundleKind::Workbench, appVersion)
}

/// 供 `DesktopHost::science()` 与路由共用的磁盘签名包校验：需存在 `current.json`、未标记 `removed` 且双文件验签通过。
#[cfg(feature = "science")]
pub(crate) fn isScienceInstalled(data: &Path, appVersion: &str) -> bool {
    isBundleInstalled(data, BundleKind::Science, appVersion)
}

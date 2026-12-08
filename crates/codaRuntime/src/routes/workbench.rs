//! 通用前端模块包（`workbench`、`harness` 与 `science`）状态查询、签名包下载安装、随应用更新预取、删除与静态文件分发。
//!
//! 单一事实源：磁盘 `<data>/<kind>/{current.json, removed, <ver>-<uuid>/}` 是唯一状态来源（预取的下一版本同为 `<ver>-<uuid>/`，
//! 未被 `current.json` 指向）。`<data>/<kind>/` 里还有别的数据（如 `harness/` 下的远程同步绑定），只能按 `bundleDirVersion` 认目录。
//! 桌面端仅由本模块写盘（经 `WriteQueue` 与原子写），`DesktopHost::workbench()` 均以磁盘 `current.json` 为准，避免双端缓存漂移。
//! 验签严格复用 `coda_core::update::ModuleSpec`（`verifyModule`）与构建期官方公钥，不另建信任根。
use super::{
    Caller, Control, Fail, Out,
    files::{fsPath, sendFile},
    invalidField, queryMap,
    shell::{Shell, WorkbenchSource},
    update::workbenchSourceUrls,
};
use crate::turn::TurnError;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use coda_core::update::{ModuleSpec, VerifiedModule};
use futures_util::StreamExt;
use parking_lot::Mutex;
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::OnceCell;
use url::Url;
use uuid::Uuid;

const maxSignatureBytes: usize = 16 * 1024;
const signatureTimeout: Duration = Duration::from_secs(30);
const fileTimeout: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BundleKind {
    #[cfg(feature = "work")]
    Workbench,
    #[cfg(feature = "harness")]
    Harness,
    #[cfg(feature = "science")]
    Science,
}

const allKinds: &[BundleKind] = &[
    #[cfg(feature = "work")]
    BundleKind::Workbench,
    #[cfg(feature = "harness")]
    BundleKind::Harness,
    #[cfg(feature = "science")]
    BundleKind::Science,
];

impl BundleKind {
    fn spec(self) -> ModuleSpec<'static> {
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

    fn sigName(self) -> &'static str {
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => "workbench.sig.json",
            #[cfg(feature = "harness")]
            Self::Harness => "harness.sig.json",
            #[cfg(feature = "science")]
            Self::Science => "science.sig.json",
        }
    }

    fn label(self) -> &'static str {
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => "工作台",
            #[cfg(feature = "harness")]
            Self::Harness => "Harness",
            #[cfg(feature = "science")]
            Self::Science => "Science",
        }
    }

    fn settingsPointer(self) -> &'static str {
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => "/settings/workbench/enabled",
            #[cfg(feature = "harness")]
            Self::Harness => "/settings/harness/enabled",
            #[cfg(feature = "science")]
            Self::Science => "/settings/science/enabled",
        }
    }

    fn reconcileMcp(self) -> bool {
        #[cfg(feature = "work")]
        if matches!(self, Self::Workbench) {
            return true;
        }
        #[cfg(feature = "science")]
        if matches!(self, Self::Science) {
            return true;
        }
        let _ = self;
        false
    }

    fn source(self, shell: &dyn Shell) -> WorkbenchSource {
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => shell.workbenchSource(),
            #[cfg(feature = "harness")]
            Self::Harness => shell.harnessSource(),
            #[cfg(feature = "science")]
            Self::Science => shell.scienceSource(),
        }
    }

    fn shouldAutoInstall(self, data: &Path) -> bool {
        let _ = data;
        match self {
            #[cfg(feature = "work")]
            Self::Workbench => {
                let settings = readSettingsJson(data);
                let hasProjects = settings
                    .get("knownProjects")
                    .and_then(Value::as_array)
                    .is_some_and(|list| !list.is_empty());
                let choseWork = settings
                    .pointer("/settings/botModeChoice")
                    .and_then(Value::as_str)
                    == Some("harness");
                hasProjects || choseWork
            }
            #[cfg(feature = "harness")]
            Self::Harness => readSettingsJson(data)
                .pointer("/settings/codaWork/harness")
                .is_some(),
            #[cfg(feature = "science")]
            Self::Science => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    State(BundleKind),
    Install(BundleKind),
    Remove(BundleKind),
    Files(BundleKind),
}

impl Op {
    pub(super) fn lookup(method: &axum::http::Method, path: &str) -> Option<Self> {
        let get = matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD);
        let post = *method == axum::http::Method::POST;
        Some(match path {
            #[cfg(feature = "work")]
            "/api/workbench/state" if get => Self::State(BundleKind::Workbench),
            #[cfg(feature = "work")]
            "/api/workbench/install" if post => Self::Install(BundleKind::Workbench),
            #[cfg(feature = "work")]
            "/api/workbench/remove" if post => Self::Remove(BundleKind::Workbench),
            #[cfg(feature = "work")]
            "/api/workbench/files" if get => Self::Files(BundleKind::Workbench),
            #[cfg(feature = "harness")]
            "/api/harness/state" if get => Self::State(BundleKind::Harness),
            #[cfg(feature = "harness")]
            "/api/harness/install" if post => Self::Install(BundleKind::Harness),
            #[cfg(feature = "harness")]
            "/api/harness/remove" if post => Self::Remove(BundleKind::Harness),
            #[cfg(feature = "harness")]
            "/api/harness/files" if get => Self::Files(BundleKind::Harness),
            #[cfg(feature = "science")]
            "/api/science/state" if get => Self::State(BundleKind::Science),
            #[cfg(feature = "science")]
            "/api/science/install" if post => Self::Install(BundleKind::Science),
            #[cfg(feature = "science")]
            "/api/science/remove" if post => Self::Remove(BundleKind::Science),
            #[cfg(feature = "science")]
            "/api/science/files" if get => Self::Files(BundleKind::Science),
            _ => return None,
        })
    }

    fn kind(self) -> BundleKind {
        match self {
            Self::State(k) | Self::Install(k) | Self::Remove(k) | Self::Files(k) => k,
        }
    }
}

#[derive(Clone)]
struct VerifiedInstalled {
    directoryName: String,
    directory: PathBuf,
    version: String,
    hostVersion: u32,
    revision: String,
}

struct State {
    cached: Option<VerifiedInstalled>,
    downloading: bool,
    removing: bool,
    lastError: Option<String>,
}

pub(super) struct ModuleBundleManager {
    state: Mutex<State>,
    maintained: OnceCell<()>,
}

impl Default for ModuleBundleManager {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                cached: None,
                downloading: false,
                removing: false,
                lastError: None,
            }),
            maintained: OnceCell::new(),
        }
    }
}

fn managerFor(control: &Control, kind: BundleKind) -> &Arc<ModuleBundleManager> {
    match kind {
        #[cfg(feature = "work")]
        BundleKind::Workbench => &control.workbench,
        #[cfg(feature = "harness")]
        BundleKind::Harness => &control.harness,
        #[cfg(feature = "science")]
        BundleKind::Science => &control.science,
    }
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

#[cfg(feature = "science")]
pub(crate) fn resolveScienceState(control: &Control) -> crate::profile::ScienceState {
    use crate::profile::ScienceState;
    let installed = match control.shell.scienceSource() {
        WorkbenchSource::Unavailable => return ScienceState::Missing,
        WorkbenchSource::Bundled => true,
        WorkbenchSource::Installed => {
            !removedPath(&control.data, BundleKind::Science).exists()
                && readInstalled(
                    &control.science,
                    &control.data,
                    BundleKind::Science,
                    &control.shell.updateInfo().version,
                )
                .is_some()
        }
    };
    if !installed {
        return ScienceState::Missing;
    }
    if isBundleEnabled(&control.data, BundleKind::Science) {
        ScienceState::Enabled
    } else {
        ScienceState::Installed
    }
}

fn validDirName(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

fn rootDir(data: &Path, kind: BundleKind) -> PathBuf {
    data.join(kind.dirName())
}

fn pointerPath(data: &Path, kind: BundleKind) -> PathBuf {
    rootDir(data, kind).join("current.json")
}

fn removedPath(data: &Path, kind: BundleKind) -> PathBuf {
    rootDir(data, kind).join("removed")
}

fn readSettingsJson(data: &Path) -> Value {
    fs::read(data.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_else(|| json!({}))
}

fn isBundleEnabled(data: &Path, kind: BundleKind) -> bool {
    readSettingsJson(data).pointer(kind.settingsPointer()) != Some(&Value::Bool(false))
}

/// Harness 模块是否在设置中启用（设置里关闭后，Harness 原生工具不再展开）。
#[cfg(feature = "harness")]
pub(crate) fn isHarnessEnabled(data: &Path) -> bool {
    isBundleEnabled(data, BundleKind::Harness)
}

fn readPointerDir(data: &Path, kind: BundleKind) -> Option<String> {
    let path = pointerPath(data, kind);
    let _guard = fsPath::readLock(&path).ok()?;
    let bytes = fs::read(&path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let dir = value.get("directory")?.as_str()?;
    validDirName(dir).then(|| dir.to_owned())
}

fn verifyDirectory(
    data: &Path,
    kind: BundleKind,
    dirName: &str,
    appVersion: &str,
) -> Option<VerifiedInstalled> {
    checkDirectory(data, kind, dirName, |sig| kind.spec().verify(sig, appVersion).ok())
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
        let _g = fsPath::readLock(&sigPath).ok()?;
        fs::read(&sigPath).ok()?
    };
    let verified = verify(&sigBytes)?;
    let jsBytes = {
        let _g = fsPath::readLock(&jsPath).ok()?;
        fs::read(&jsPath).ok()?
    };
    let cssBytes = {
        let _g = fsPath::readLock(&cssPath).ok()?;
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

/// 检查磁盘当前安装（以 `current.json` 为单一事实源；目录名未变时复用内存验签结果）。
fn readInstalled(
    manager: &ModuleBundleManager,
    data: &Path,
    kind: BundleKind,
    appVersion: &str,
) -> Option<VerifiedInstalled> {
    let Some(dirName) = readPointerDir(data, kind) else {
        manager.state.lock().cached = None;
        return None;
    };
    {
        let st = manager.state.lock();
        if let Some(cached) = &st.cached
            && cached.directoryName == dirName
            && cached.version == appVersion
        {
            return Some(cached.clone());
        }
    }
    let verified = verifyDirectory(data, kind, &dirName, appVersion);
    manager.state.lock().cached = verified.clone();
    verified
}

pub(super) fn httpClient(allowSameOriginRedirect: bool) -> Result<reqwest::Client, String> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_platform_verifier()
    .map_err(|e| e.to_string())?
    .with_no_client_auth();
    let policy = if allowSameOriginRedirect {
        reqwest::redirect::Policy::custom(|attempt| {
            let sameOrigin = attempt
                .previous()
                .first()
                .is_some_and(|first| first.origin() == attempt.url().origin());
            if sameOrigin && attempt.previous().len() <= 5 {
                attempt.follow()
            } else {
                attempt.stop()
            }
        })
    } else {
        reqwest::redirect::Policy::none()
    };
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(policy)
        .build()
        .map_err(|e| e.to_string())
}

async fn fetchSignature(url: Url) -> Result<Vec<u8>, String> {
    let client = httpClient(true).map_err(|_| "初始化下载客户端失败".to_owned())?;
    let response = client
        .get(url)
        .timeout(signatureTimeout)
        .send()
        .await
        .map_err(|_| "读取更新签名失败，请检查网络后重试".to_owned())?;
    if !response.status().is_success() {
        return Err(format!("读取更新签名失败：HTTP {}", response.status().as_u16()));
    }
    let mut out = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|_| "读取更新签名连接中断".to_owned())?;
        if out.len().saturating_add(bytes.len()) > maxSignatureBytes {
            return Err("更新签名文件过大".into());
        }
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

async fn fetchBundleFile(
    url: Url,
    expectedSize: u64,
    label: &str,
    onBytes: &(dyn Fn(u64) + Send + Sync),
) -> Result<Vec<u8>, String> {
    let client = httpClient(false).map_err(|_| "初始化下载客户端失败".to_owned())?;
    let response = client
        .get(url)
        .timeout(fileTimeout)
        .send()
        .await
        .map_err(|_| format!("下载{label}失败，请检查网络后重试"))?;
    if !response.status().is_success() {
        return Err(format!("下载{label}失败：HTTP {}", response.status().as_u16()));
    }
    let mut out = Vec::with_capacity(expectedSize.min(1024 * 1024) as usize);
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|_| format!("下载{label}连接中断"))?;
        if (out.len() as u64).saturating_add(bytes.len() as u64) > expectedSize {
            return Err(format!("{label}文件大小与签名不一致"));
        }
        out.extend_from_slice(&bytes);
        onBytes(bytes.len() as u64);
    }
    if out.len() as u64 != expectedSize {
        return Err(format!("{label}文件大小与签名不一致"));
    }
    Ok(out)
}

/// 模块安装目录名 `<版本>-<uuid>`（由 [`writeBundleDir`] 生成）的版本部分；其他名字返回 `None`。
/// `<数据目录>/<kind>/` 里还放着别的数据（如 `harness/` 下的同步绑定、同步记录与主机列表），清理只认这种目录名。
fn bundleDirVersion(name: &str) -> Option<&str> {
    let (version, uuid) = name.split_at_checked(name.len().checked_sub(37)?)?;
    let uuid = uuid.strip_prefix('-')?;
    (Uuid::try_parse(uuid).is_ok() && coda_core::update::validVersion(version)).then_some(version)
}

/// `<数据目录>/<kind>/` 下的模块安装目录名。
fn bundleDirs(data: &Path, kind: BundleKind) -> Vec<String> {
    let Ok(entries) = fs::read_dir(rootDir(data, kind)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| bundleDirVersion(name).is_some())
        .collect()
}

/// 删除 `keep` 以外的模块安装目录；`keepNewerThan` 给出时，版本比它新的目录（应用更新前预取的下一版本）也保留。
/// 只删 [`bundleDirVersion`] 认得的目录，同级的其他数据一律不碰。
fn removeOtherVersions(data: &Path, kind: BundleKind, keep: &[&str], keepNewerThan: Option<&str>) {
    let root = rootDir(data, kind);
    for name in bundleDirs(data, kind) {
        let newer = keepNewerThan.is_some_and(|current| {
            bundleDirVersion(&name).and_then(|v| coda_core::update::compareVersions(v, current))
                == Some(std::cmp::Ordering::Greater)
        });
        if keep.contains(&name.as_str()) || newer {
            continue;
        }
        let path = root.join(&name);
        if let Ok(_guard) = fsPath::writeLock(&[&path]) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// 已验签的 `<kind>-<version>.sig.json` 与下载两个文件所需的地址前缀。
struct FetchedSignature {
    base: Url,
    stem: String,
    bytes: Vec<u8>,
    verified: Arc<VerifiedModule>,
}

/// 拉取并验签签名声明；`staged` 时按预取规则验签（不核对宿主接口版本，见 `ModuleSpec::verifyStaged`）。
async fn fetchVerifiedSignature(
    kind: BundleKind,
    version: &str,
    baseUrl: &str,
    staged: bool,
) -> Result<FetchedSignature, String> {
    let label = kind.label();
    let spec = kind.spec();
    let base = Url::parse(&format!("{}/", baseUrl.trim_end_matches('/')))
        .map_err(|_| "更新源地址无效".to_owned())?;
    let stem = format!("{}-{version}", spec.kind);
    let sigUrl = base
        .join(&format!("{stem}.sig.json"))
        .map_err(|_| format!("{label}签名地址无效"))?;
    let bytes = fetchSignature(sigUrl).await?;
    let verified = if staged { spec.verifyStaged(&bytes, version) } else { spec.verify(&bytes, version) }
        .map_err(|e| format!("{label}签名校验失败：{e}"))?;
    Ok(FetchedSignature { base, stem, bytes, verified: Arc::new(verified) })
}

/// 本机已有的模块文件里与签名内容相同的那份（当前安装优先）。
fn localCopy(
    data: &Path,
    kind: BundleKind,
    fileName: &str,
    size: u64,
    matches: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let root = rootDir(data, kind);
    let current = readPointerDir(data, kind);
    let mut dirs = bundleDirs(data, kind);
    dirs.sort_by_key(|name| Some(name) != current.as_ref());
    dirs.into_iter().find_map(|dir| {
        let path = root.join(dir).join(fileName);
        if fs::metadata(&path).ok()?.len() != size {
            return None;
        }
        let _g = fsPath::readLock(&path).ok()?;
        let bytes = fs::read(&path).ok()?;
        matches(&bytes).then_some(bytes)
    })
}

/// 两个文件里本机能沿用的部分；为 `None` 的要下载。
struct LocalFiles {
    js: Option<Vec<u8>>,
    css: Option<Vec<u8>>,
}

impl LocalFiles {
    fn missingBytes(&self, verified: &VerifiedModule) -> u64 {
        self.js.as_ref().map_or(verified.jsSize(), |_| 0)
            + self.css.as_ref().map_or(verified.cssSize(), |_| 0)
    }
}

/// 版本升级时模块内容常常没变：签名里的哈希与本机已有文件相同的直接沿用，不重新下载。
async fn localFiles(data: &Path, kind: BundleKind, verified: &Arc<VerifiedModule>) -> LocalFiles {
    let data = data.to_path_buf();
    let verified = verified.clone();
    tokio::task::spawn_blocking(move || {
        let spec = kind.spec();
        LocalFiles {
            js: localCopy(&data, kind, spec.jsName, verified.jsSize(), |b| verified.verifyJs(b).is_ok()),
            css: localCopy(&data, kind, spec.cssName, verified.cssSize(), |b| verified.verifyCss(b).is_ok()),
        }
    })
    .await
    .unwrap_or(LocalFiles { js: None, css: None })
}

/// 下载本机没有的文件（不跟随重定向，按签名限定大小），再整体核对两个文件的哈希。
async fn completeFiles(
    kind: BundleKind,
    signature: &FetchedSignature,
    local: LocalFiles,
    onBytes: &(dyn Fn(u64) + Send + Sync),
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let label = kind.label();
    let verified = &signature.verified;
    let js = match local.js {
        Some(bytes) => bytes,
        None => {
            let url = signature
                .base
                .join(&format!("{}.js", signature.stem))
                .map_err(|_| format!("{label}脚本地址无效"))?;
            fetchBundleFile(url, verified.jsSize(), label, onBytes).await?
        }
    };
    let css = match local.css {
        Some(bytes) => bytes,
        None => {
            let url = signature
                .base
                .join(&format!("{}.css", signature.stem))
                .map_err(|_| format!("{label}样式地址无效"))?;
            fetchBundleFile(url, verified.cssSize(), label, onBytes).await?
        }
    };
    verified
        .verifyFiles(&js[..], &css[..])
        .map_err(|_| format!("{label}文件校验失败"))?;
    Ok((js, css))
}

/// 新建版本目录 `<version>-<uuid>` 并写入三个文件，失败时删掉半成品；返回目录名。
fn writeBundleDir(
    data: &Path,
    kind: BundleKind,
    version: &str,
    js: &[u8],
    css: &[u8],
    sig: &[u8],
) -> Result<String, String> {
    let label = kind.label();
    let spec = kind.spec();
    let root = rootDir(data, kind);
    fs::create_dir_all(&root).map_err(|e| format!("创建{label}目录失败：{e}"))?;
    let dirName = format!("{version}-{}", Uuid::new_v4());
    let dir = root.join(&dirName);
    fs::create_dir_all(&dir).map_err(|e| format!("创建{label}版本目录失败：{e}"))?;
    let written = [(spec.jsName, js), (spec.cssName, css), (kind.sigName(), sig)]
        .into_iter()
        .try_for_each(|(name, bytes)| {
            let path = dir.join(name);
            let _g = fsPath::writeLock(&[&path]).map_err(|e| e.error.message)?;
            fsPath::writeAtomicMode(&path, bytes, true, 0o644).map_err(|e| e.error.message)
        });
    match written {
        Ok(()) => Ok(dirName),
        Err(err) => {
            let _ = fs::remove_dir_all(&dir);
            Err(err)
        }
    }
}

/// 把 `current.json` 指向 `dirName`，并清除删除标记。
fn publishPointer(data: &Path, kind: BundleKind, dirName: &str) -> Result<(), String> {
    let pointer = pointerPath(data, kind);
    let bytes = serde_json::to_vec(&json!({ "directory": dirName })).map_err(|e| e.to_string())?;
    {
        let _g = fsPath::writeLock(&[&pointer]).map_err(|e| e.error.message)?;
        fsPath::writeAtomicMode(&pointer, &bytes, false, 0o644).map_err(|e| e.error.message)?;
    }
    let removed = removedPath(data, kind);
    if let Ok(_g) = fsPath::writeLock(&[&removed]) {
        let _ = fs::remove_file(&removed);
    }
    Ok(())
}

async fn installFrom(
    data: PathBuf,
    kind: BundleKind,
    appVersion: &str,
    baseUrl: &str,
) -> Result<(), String> {
    let label = kind.label();
    let signature = fetchVerifiedSignature(kind, appVersion, baseUrl, false).await?;
    let local = localFiles(&data, kind, &signature.verified).await;
    let (js, css) = completeFiles(kind, &signature, local, &|_| {}).await?;
    let version = appVersion.to_owned();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let dirName = writeBundleDir(&data, kind, &version, &js, &css, &signature.bytes)?;
        if let Err(err) = publishPointer(&data, kind, &dirName) {
            let _ = fs::remove_dir_all(rootDir(&data, kind).join(&dirName));
            return Err(err);
        }
        removeOtherVersions(&data, kind, &[&dirName], Some(&version));
        Ok(())
    })
    .await
    .map_err(|_| format!("写入{label}失败"))?
}

/// 已预取好的 `version` 版本目录（按预取规则验签并核对文件）。
fn stagedDir(data: &Path, kind: BundleKind, version: &str) -> Option<String> {
    bundleDirs(data, kind)
        .into_iter()
        .filter(|name| bundleDirVersion(name) == Some(version))
        .find(|name| checkDirectory(data, kind, name, |sig| kind.spec().verifyStaged(sig, version).ok()).is_some())
}

/// 应用内更新下载完安装包后，顺带预取新版本 `targetVersion` 的模块包（只处理已安装且未删除、当前没在下载或删除的模块）：
/// 本机已有相同内容的文件直接沿用，其余下载；只写新的版本目录、不切换 `current.json`，由新版本启动时 [`activateStaged`] 完整复核后启用。
/// 尽力而为：任何一步失败都只跳过该模块，新版本启动后照旧下载。`onProgress(已下载, 需下载总量)`。
pub(super) async fn prefetchForUpdate(
    control: &Control,
    targetVersion: &str,
    onProgress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
) {
    let urls = workbenchSourceUrls(&control.data, &control.shell.updateInfo());
    let kinds: Vec<BundleKind> = allKinds
        .iter()
        .copied()
        .filter(|&kind| kind.source(&*control.shell) == WorkbenchSource::Installed)
        .filter(|&kind| {
            let st = managerFor(control, kind).state.lock();
            !st.downloading && !st.removing
        })
        .collect();
    prefetchBundles(&control.data, &kinds, targetVersion, &urls, onProgress).await;
}

/// [`prefetchForUpdate`] 的实际步骤：先为每个待预取的模块取签名、找本机可沿用的文件，算出总共要下载多少，再逐个补齐并写入版本目录。
async fn prefetchBundles(
    data: &Path,
    kinds: &[BundleKind],
    targetVersion: &str,
    urls: &[String],
    onProgress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
) {
    let mut plans = Vec::new();
    for &kind in kinds {
        let (owned, target) = (data.to_path_buf(), targetVersion.to_owned());
        let pending = tokio::task::spawn_blocking(move || {
            readPointerDir(&owned, kind).is_some()
                && !removedPath(&owned, kind).exists()
                && stagedDir(&owned, kind, &target).is_none()
        })
        .await
        .unwrap_or(false);
        if !pending {
            continue;
        }
        let mut fetched = None;
        for url in urls {
            if let Ok(signature) = fetchVerifiedSignature(kind, targetVersion, url, true).await {
                fetched = Some(signature);
                break;
            }
        }
        let Some(signature) = fetched else {
            continue;
        };
        let local = localFiles(&data, kind, &signature.verified).await;
        plans.push((kind, signature, local));
    }

    let total: u64 = plans.iter().map(|(_, signature, local)| local.missingBytes(&signature.verified)).sum();
    let received = std::sync::atomic::AtomicU64::new(0);
    let onBytes = |count: u64| {
        let now = received.fetch_add(count, std::sync::atomic::Ordering::Relaxed) + count;
        onProgress(now, Some(total));
    };
    onProgress(0, (total > 0).then_some(total));
    for (kind, signature, local) in plans {
        let Ok((js, css)) = completeFiles(kind, &signature, local, &onBytes).await else {
            continue;
        };
        let data = data.to_path_buf();
        let target = targetVersion.to_owned();
        let _ = tokio::task::spawn_blocking(move || -> Result<(), String> {
            let dirName = writeBundleDir(&data, kind, &target, &js, &css, &signature.bytes)?;
            let current = readPointerDir(&data, kind);
            let keep: Vec<&str> = [Some(dirName.as_str()), current.as_deref()].into_iter().flatten().collect();
            removeOtherVersions(&data, kind, &keep, None);
            Ok(())
        })
        .await;
    }
}

/// 启用应用更新前预取好的模块包：当前安装已是本版本的目录、模块已删除或没有可用的预取目录时不动；
/// 否则取按本版本完整验签（含宿主接口版本）并核对文件通过的预取目录，切换 `current.json` 并清理旧版本。返回是否启用了预取包。
fn activateStaged(data: &Path, kind: BundleKind, appVersion: &str) -> bool {
    if removedPath(data, kind).exists()
        || readPointerDir(data, kind).as_deref().and_then(bundleDirVersion) == Some(appVersion)
    {
        return false;
    }
    let Some(dirName) = bundleDirs(data, kind)
        .into_iter()
        .filter(|name| bundleDirVersion(name) == Some(appVersion))
        .find(|name| verifyDirectory(data, kind, name, appVersion).is_some())
    else {
        return false;
    };
    if publishPointer(data, kind, &dirName).is_err() {
        return false;
    }
    removeOtherVersions(data, kind, &[&dirName], Some(appVersion));
    true
}

/// 进程启动时为各个按需下载的模块启用预取包（见 [`activateStaged`]），让应用更新后第一次打开就不必再下载模块。
pub(super) fn activateStagedBundles(data: &Path, shell: &dyn Shell) {
    let version = shell.updateInfo().version;
    if version.is_empty() {
        return;
    }
    for &kind in allKinds {
        if kind.source(shell) == WorkbenchSource::Installed {
            activateStaged(data, kind, &version);
        }
    }
}

fn startDownload(control: &Arc<Control>, kind: BundleKind) -> Result<(), Fail> {
    let label = kind.label();
    if kind.source(&*control.shell) != WorkbenchSource::Installed {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            format!("此版本的{label}随应用提供，无需下载"),
        )
        .into());
    }
    let manager = managerFor(control, kind);
    {
        let mut st = manager.state.lock();
        if st.removing {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                format!("{label}正在删除，请稍后再下载"),
            )
            .into());
        }
        if st.downloading {
            return Ok(());
        }
        st.downloading = true;
        st.lastError = None;
    }

    let control = control.clone();
    tokio::spawn(async move {
        let result = async {
            let local = control.shell.updateInfo();
            if local.version.is_empty() {
                return Err(format!("应用版本未知，无法下载{label}"));
            }
            let urls = workbenchSourceUrls(&control.data, &local);
            if urls.is_empty() {
                return Err(format!("没有可用的更新源，无法下载{label}"));
            }
            let mut errors = Vec::new();
            for url in urls {
                match installFrom(control.data.clone(), kind, &local.version, &url).await {
                    Ok(()) => return Ok(()),
                    Err(err) => {
                        let host = Url::parse(&url)
                            .ok()
                            .and_then(|u| u.host_str().map(str::to_owned))
                            .unwrap_or_else(|| url.clone());
                        errors.push(format!("{host}：{err}"));
                    }
                }
            }
            Err(format!("{label}下载失败：{}", errors.join("；")))
        }
        .await;

        let succeeded = result.is_ok();
        {
            let mut st = managerFor(&control, kind).state.lock();
            st.downloading = false;
            match result {
                Ok(()) => {
                    st.cached = None;
                    st.lastError = None;
                }
                Err(err) => {
                    st.lastError = Some(err);
                }
            }
        }
        if succeeded
            && kind.reconcileMcp()
            && let Some(mcp) = &control.mcpServer
        {
            mcp.reconcile().await;
        }
    });
    Ok(())
}

async fn maintain(control: &Arc<Control>, kind: BundleKind) {
    let manager = managerFor(control, kind);
    let _ = manager
        .maintained
        .get_or_init(|| async {
            let local = control.shell.updateInfo();
            let data = control.data.clone();
            let version = local.version.clone();
            let manager = manager.clone();
            let shouldStart = tokio::task::spawn_blocking(move || {
                if readInstalled(&manager, &data, kind, &version).is_some()
                    || activateStaged(&data, kind, &version)
                {
                    return false;
                }
                let hasAnyPointer = readPointerDir(&data, kind).is_some();
                if hasAnyPointer {
                    // 已安装旧版本（与本版本不一致）：即使开关关闭也自动更新。
                    return true;
                }
                isBundleEnabled(&data, kind)
                    && !removedPath(&data, kind).exists()
                    && kind.shouldAutoInstall(&data)
            })
            .await
            .unwrap_or(false);
            if shouldStart {
                let _ = startDownload(control, kind);
            }
        })
        .await;
}

async fn stateSnapshot(control: &Arc<Control>, kind: BundleKind) -> Result<Value, Fail> {
    let source = kind.source(&*control.shell);
    if source != WorkbenchSource::Installed {
        return Ok(json!({
            "source": source.asStr(),
            "installed": false,
            "downloading": false,
        }));
    }
    maintain(control, kind).await;
    let local = control.shell.updateInfo();
    let data = control.data.clone();
    let version = local.version;
    let manager = managerFor(control, kind).clone();
    let current = tokio::task::spawn_blocking(move || readInstalled(&manager, &data, kind, &version))
        .await
        .map_err(|_| super::unavailable())?;
    let (downloading, error) = {
        let st = managerFor(control, kind).state.lock();
        (st.downloading, st.lastError.clone())
    };
    let mut out = json!({
        "source": source.asStr(),
        "installed": current.is_some(),
        "downloading": downloading,
    });
    if let Some(obj) = out.as_object_mut() {
        if let Some(cur) = current {
            obj.insert("version".into(), Value::String(cur.version));
            obj.insert("hostVersion".into(), Value::Number(cur.hostVersion.into()));
            obj.insert("revision".into(), Value::String(cur.revision));
        }
        if let Some(err) = error {
            obj.insert("error".into(), Value::String(err));
        }
    }
    Ok(out)
}

async fn handleRemove(control: &Arc<Control>, kind: BundleKind) -> Result<Value, Fail> {
    let label = kind.label();
    if kind.source(&*control.shell) != WorkbenchSource::Installed {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            format!("此版本的{label}随应用提供，不能删除"),
        )
        .into());
    }
    let manager = managerFor(control, kind);
    {
        let mut st = manager.state.lock();
        if st.downloading {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                format!("{label}正在下载，请稍后再删除"),
            )
            .into());
        }
        if st.removing {
            return Err(TurnError::new(StatusCode::CONFLICT, format!("{label}正在删除")).into());
        }
        st.removing = true;
    }

    struct RemoveGuard(Arc<ModuleBundleManager>);
    impl Drop for RemoveGuard {
        fn drop(&mut self) {
            self.0.state.lock().removing = false;
        }
    }
    let _removeGuard = RemoveGuard(manager.clone());

    let data = control.data.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        let root = rootDir(&data, kind);
        fs::create_dir_all(&root).map_err(fsPath::ioFail)?;
        let removed = removedPath(&data, kind);
        {
            let _g = fsPath::writeLock(&[&removed])?;
            fsPath::writeAtomicMode(&removed, b"", false, 0o600)?;
        }
        let pointer = pointerPath(&data, kind);
        {
            let _g = fsPath::writeLock(&[&pointer])?;
            match fs::remove_file(&pointer) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(fsPath::ioFail(err)),
            }
        }
        removeOtherVersions(&data, kind, &[], None);
        Ok(())
    })
    .await
    .map_err(|_| super::unavailable())?;

    if result.is_ok() {
        manager.state.lock().cached = None;
    }
    drop(_removeGuard);
    result?;
    if kind.reconcileMcp()
        && let Some(mcp) = &control.mcpServer
    {
        mcp.reconcile().await;
    }
    stateSnapshot(control, kind).await
}

async fn handleFiles(
    control: &Arc<Control>,
    kind: BundleKind,
    parts: &Parts,
) -> Result<Out, Fail> {
    let spec = kind.spec();
    let label = kind.label();
    let query = queryMap(parts);
    let name = match query.get("name").and_then(Value::as_str) {
        Some(n) if n == spec.jsName => spec.jsName,
        Some(n) if n == spec.cssName => spec.cssName,
        _ => return Err(invalidField("name")),
    };
    let local = control.shell.updateInfo();
    let data = control.data.clone();
    let version = local.version;
    let manager = managerFor(control, kind).clone();
    let current = tokio::task::spawn_blocking(move || readInstalled(&manager, &data, kind, &version))
        .await
        .map_err(|_| super::unavailable())?;
    let Some(installed) = current else {
        return Err(TurnError::new(StatusCode::NOT_FOUND, format!("{label}尚未下载")).into());
    };
    let filePath = installed.directory.join(name);
    let mut extra = HeaderMap::new();
    extra.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    let response = sendFile::send(filePath, &parts.method, &parts.headers, extra).await?;
    Ok(Out::Raw(response))
}

pub(super) async fn handle(
    op: Op,
    control: &Arc<Control>,
    caller: &Caller,
    parts: &Parts,
) -> Result<Out, Fail> {
    let kind = op.kind();
    let label = kind.label();
    match op {
        Op::State(_) => Ok(Out::Data(stateSnapshot(control, kind).await?)),
        Op::Install(_) => {
            if !caller.localOwner {
                return Err(TurnError::new(StatusCode::FORBIDDEN, format!("请在电脑本机下载{label}")).into());
            }
            startDownload(control, kind)?;
            Ok(Out::Data(stateSnapshot(control, kind).await?))
        }
        Op::Remove(_) => {
            if !caller.localOwner {
                return Err(TurnError::new(StatusCode::FORBIDDEN, format!("请在电脑本机删除{label}")).into());
            }
            Ok(Out::Data(handleRemove(control, kind).await?))
        }
        Op::Files(_) => handleFiles(control, kind, parts).await,
    }
}

#[cfg(all(test, feature = "harness"))]
mod tests {
    use super::*;
    use base64::Engine;
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const harness: BundleKind = BundleKind::Harness;

    /// `<data>/harness/` 下与模块包同级的远程侧栏数据（同步绑定、同步记录、拖出暂存、主机列表）。
    fn harnessData() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("harness");
        fs::create_dir_all(root.join("syncBindings/b1")).unwrap();
        fs::write(root.join("syncBindings/index.json"), b"{}").unwrap();
        fs::create_dir_all(root.join("syncRecords")).unwrap();
        fs::create_dir_all(root.join("dragCache")).unwrap();
        fs::write(root.join("sshHosts.json"), b"[]").unwrap();
        dir
    }

    fn assertUserData(data: &Path) {
        let root = data.join("harness");
        for path in ["syncBindings/index.json", "syncBindings/b1", "syncRecords", "dragCache", "sshHosts.json"] {
            assert!(root.join(path).exists(), "{path} 被误删");
        }
    }

    #[test]
    fn bundleDirVersionOnlyMatchesInstallDirectories() {
        let uuid = Uuid::new_v4();
        assert_eq!(bundleDirVersion(&format!("0.1.7-{uuid}")), Some("0.1.7"));
        assert_eq!(bundleDirVersion(&format!("0.1.2-dev.3-{uuid}")), Some("0.1.2-dev.3"));
        for name in [
            "syncBindings".to_owned(),
            "syncRecords".to_owned(),
            "dragCache".to_owned(),
            "0.1.7".to_owned(),
            uuid.to_string(),
            format!("-{uuid}"),
            format!("latest-{uuid}"),
            format!("0.1.7_{uuid}"),
        ] {
            assert_eq!(bundleDirVersion(&name), None, "{name}");
        }
    }

    #[test]
    fn cleanupNeverTouchesHarnessUserData() {
        let dir = harnessData();
        let root = dir.path().join("harness");
        let [old, current, next] = ["0.1.6", "0.1.7", "0.1.8"].map(|v| format!("{v}-{}", Uuid::new_v4()));
        for name in [&old, &current, &next] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        removeOtherVersions(dir.path(), harness, &[&current], Some("0.1.7"));
        assert!(!root.join(&old).exists());
        assert!(root.join(&current).exists());
        assert!(root.join(&next).exists(), "预取的下一版本应保留");
        assertUserData(dir.path());

        // 删除模块：安装目录全删，用户数据照旧。
        removeOtherVersions(dir.path(), harness, &[], None);
        assert!(bundleDirs(dir.path(), harness).is_empty());
        assertUserData(dir.path());
    }

    fn testKey() -> ring::signature::Ed25519KeyPair {
        ring::signature::Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
    }

    fn sign(version: &str, hostVersion: u32, js: &[u8], css: &[u8]) -> Vec<u8> {
        let spec = harness.spec();
        let sha = |bytes: &[u8]| {
            ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let mut files = serde_json::Map::new();
        files.insert(spec.jsName.into(), json!({ "size": js.len(), "sha256": sha(js) }));
        files.insert(spec.cssName.into(), json!({ "size": css.len(), "sha256": sha(css) }));
        let payload = json!({ "kind": spec.kind, "version": version, "hostVersion": hostVersion, "files": files }).to_string();
        let signature = base64::engine::general_purpose::STANDARD.encode(testKey().sign(payload.as_bytes()));
        json!({ "schemaVersion": 1, "payload": payload, "signature": signature }).to_string().into_bytes()
    }

    /// 只认 GET 的最小静态文件服务，记下每个路径被请求的次数。
    struct Source {
        base: String,
        files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        hits: Arc<Mutex<HashMap<String, u32>>>,
    }

    impl Source {
        async fn start() -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
            let hits: Arc<Mutex<HashMap<String, u32>>> = Arc::default();
            let (servedFiles, servedHits) = (files.clone(), hits.clone());
            tokio::spawn(async move {
                while let Ok((mut socket, _)) = listener.accept().await {
                    let mut request = Vec::new();
                    let mut buffer = [0; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buffer).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => request.extend_from_slice(&buffer[..n]),
                        }
                    }
                    let line = String::from_utf8_lossy(&request).lines().next().unwrap_or_default().to_owned();
                    let path = line.split(' ').nth(1).unwrap_or_default().trim_start_matches('/').to_owned();
                    *servedHits.lock().entry(path.clone()).or_default() += 1;
                    let body = servedFiles.lock().get(&path).cloned();
                    let head = match &body {
                        Some(bytes) => format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", bytes.len()),
                        None => "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_owned(),
                    };
                    let _ = socket.write_all(head.as_bytes()).await;
                    if let Some(bytes) = body {
                        let _ = socket.write_all(&bytes).await;
                    }
                    let _ = socket.shutdown().await;
                }
            });
            Self { base, files, hits }
        }

        fn publish(&self, version: &str, hostVersion: u32, js: &[u8], css: &[u8]) {
            let mut files = self.files.lock();
            files.insert(format!("harness-{version}.sig.json"), sign(version, hostVersion, js, css));
            files.insert(format!("harness-{version}.js"), js.to_vec());
            files.insert(format!("harness-{version}.css"), css.to_vec());
        }

        fn hits(&self, file: &str) -> u32 {
            self.hits.lock().get(file).copied().unwrap_or(0)
        }
    }

    fn currentVersion(data: &Path) -> Option<String> {
        readPointerDir(data, harness).as_deref().and_then(bundleDirVersion).map(str::to_owned)
    }

    /// 签名校验只认编译期公钥，所以要用测试公钥重新编译：
    /// `CODA_DESKTOP_UPDATE_PUBLIC_KEYS=6kpsY-KcUgq-9VB7Ey7F-ZVHdq6-vnuSQh7qaRRG0iw cargo test -p coda-runtime --lib routes::workbench::tests -- --ignored`
    /// （公钥由 `testKey()` 的种子算出，不一致时断言会给出正确值）。
    #[tokio::test]
    #[ignore = "需用测试公钥编译，见注释"]
    async fn prefetchReusesUnchangedFilesAndActivatesOnNextVersion() {
        let expected = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(ring::signature::KeyPair::public_key(&testKey()).as_ref());
        assert_eq!(option_env!("CODA_DESKTOP_UPDATE_PUBLIC_KEYS"), Some(expected.as_str()), "请用 CODA_DESKTOP_UPDATE_PUBLIC_KEYS={expected} 编译后运行");
        let host = harness.spec().expectedHostVersion;
        let dir = harnessData();
        let data = dir.path();
        let source = Source::start().await;
        let urls = [source.base.clone()];
        let (js, css, newCss) = (b"export default 1;".as_slice(), b".a{}".as_slice(), b".a{color:red}".as_slice());

        // 首次安装：两个文件都要下载。
        source.publish("0.1.7", host, js, css);
        installFrom(data.to_path_buf(), harness, "0.1.7", &source.base).await.unwrap();
        assert_eq!(currentVersion(data).as_deref(), Some("0.1.7"));
        assert_eq!((source.hits("harness-0.1.7.js"), source.hits("harness-0.1.7.css")), (1, 1));

        // 更新前预取 0.1.8：脚本没变直接沿用本机，只下载样式；当前安装不变。
        source.publish("0.1.8", host, js, newCss);
        let progress: Mutex<Vec<(u64, Option<u64>)>> = Mutex::default();
        prefetchBundles(data, &[harness], "0.1.8", &urls, &|received, total| progress.lock().push((received, total))).await;
        assert_eq!((source.hits("harness-0.1.8.js"), source.hits("harness-0.1.8.css")), (0, 1));
        assert_eq!(progress.lock().last().copied(), Some((newCss.len() as u64, Some(newCss.len() as u64))));
        assert_eq!(currentVersion(data).as_deref(), Some("0.1.7"));
        assert!(stagedDir(data, harness, "0.1.8").is_some());
        assert!(verifyDirectory(data, harness, &readPointerDir(data, harness).unwrap(), "0.1.7").is_some());

        // 再次下载更新：已预取好的不再请求。
        prefetchBundles(data, &[harness], "0.1.8", &urls, &|_, _| {}).await;
        assert_eq!(source.hits("harness-0.1.8.sig.json"), 1);

        // 新版本启动：直接启用预取包，旧版本目录清掉，远程侧栏数据还在。
        assert!(activateStaged(data, harness, "0.1.8"));
        assert_eq!(currentVersion(data).as_deref(), Some("0.1.8"));
        assert_eq!(bundleDirs(data, harness).len(), 1);
        assert!(!activateStaged(data, harness, "0.1.8"));
        assertUserData(data);

        // 下一版本升级了宿主接口：预取照常（旧版本不认识新接口号），但启用时按新版本的接口号复核，对不上就不启用。
        source.publish("0.1.9", host + 1, js, newCss);
        prefetchBundles(data, &[harness], "0.1.9", &urls, &|_, _| {}).await;
        assert!(stagedDir(data, harness, "0.1.9").is_some());
        assert!(!activateStaged(data, harness, "0.1.9"));
        assert_eq!(currentVersion(data).as_deref(), Some("0.1.8"));

        // 没有预取、重启后才下载时，内容没变的文件同样不再下载；旧目录与过期的预取目录都清掉。
        source.publish("0.1.10", host, js, newCss);
        installFrom(data.to_path_buf(), harness, "0.1.10", &source.base).await.unwrap();
        assert_eq!((source.hits("harness-0.1.10.js"), source.hits("harness-0.1.10.css")), (0, 0));
        assert_eq!(currentVersion(data).as_deref(), Some("0.1.10"));
        assert_eq!(bundleDirs(data, harness).len(), 1);
        assertUserData(data);

        // 删除模块后不再预取，也不会启用。
        removeOtherVersions(data, harness, &[], None);
        fs::write(removedPath(data, harness), b"").unwrap();
        source.publish("0.1.11", host, js, newCss);
        prefetchBundles(data, &[harness], "0.1.11", &urls, &|_, _| {}).await;
        assert_eq!(source.hits("harness-0.1.11.sig.json"), 0);
        assertUserData(data);
    }
}

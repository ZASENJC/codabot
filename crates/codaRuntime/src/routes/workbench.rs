//! 通用前端模块包（`workbench` 与 `harness`）状态查询、签名包下载安装、删除与静态文件分发。
//!
//! 单一事实源：磁盘 `<data>/<kind>/{current.json, removed, <ver>-<uuid>/}` 是唯一状态来源。
//! `<data>/<kind>/` 里还有别的数据（如 `harness/` 下的远程同步绑定），只能按 `bundleDirVersion` 认安装目录。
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
use coda_core::update::ModuleSpec;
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

fn managerFor(control: &Arc<Control>, kind: BundleKind) -> &Arc<ModuleBundleManager> {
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
    let spec = kind.spec();
    let directory = rootDir(data, kind).join(dirName);
    let sigPath = directory.join(kind.sigName());
    let jsPath = directory.join(spec.jsName);
    let cssPath = directory.join(spec.cssName);
    let sigBytes = {
        let _g = fsPath::readLock(&sigPath).ok()?;
        fs::read(&sigPath).ok()?
    };
    let verified = spec.verify(&sigBytes, appVersion).ok()?;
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
    }
    if out.len() as u64 != expectedSize {
        return Err(format!("{label}文件大小与签名不一致"));
    }
    Ok(out)
}

/// 模块安装目录名 `<版本>-<uuid>`（由 `installFrom` 生成）的版本部分；其他名字返回 `None`。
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

/// 删除 `keep` 以外的模块安装目录；只删 [`bundleDirVersion`] 认得的目录，同级的其他数据一律不碰。
fn removeOtherVersions(data: &Path, kind: BundleKind, keep: Option<&str>) {
    let root = rootDir(data, kind);
    for name in bundleDirs(data, kind) {
        if keep == Some(name.as_str()) {
            continue;
        }
        let path = root.join(&name);
        if let Ok(_guard) = fsPath::writeLock(&[&path]) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

async fn installFrom(
    data: PathBuf,
    kind: BundleKind,
    appVersion: &str,
    baseUrl: &str,
) -> Result<(), String> {
    let label = kind.label();
    let spec = kind.spec();
    let base = Url::parse(&format!("{}/", baseUrl.trim_end_matches('/')))
        .map_err(|_| "更新源地址无效".to_owned())?;
    let stem = format!("{}-{appVersion}", spec.kind);
    let sigUrl = base
        .join(&format!("{stem}.sig.json"))
        .map_err(|_| format!("{label}签名地址无效"))?;
    let sigBytes = fetchSignature(sigUrl).await?;
    let verified = spec
        .verify(&sigBytes, appVersion)
        .map_err(|e| format!("{label}签名校验失败：{e}"))?;

    let jsUrl = base
        .join(&format!("{stem}.js"))
        .map_err(|_| format!("{label}脚本地址无效"))?;
    let cssUrl = base
        .join(&format!("{stem}.css"))
        .map_err(|_| format!("{label}样式地址无效"))?;
    let jsBytes = fetchBundleFile(jsUrl, verified.jsSize(), label).await?;
    let cssBytes = fetchBundleFile(cssUrl, verified.cssSize(), label).await?;
    verified
        .verifyFiles(&jsBytes[..], &cssBytes[..])
        .map_err(|_| format!("{label}文件校验失败"))?;

    let version = appVersion.to_owned();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let root = rootDir(&data, kind);
        fs::create_dir_all(&root).map_err(|e| format!("创建{label}目录失败：{e}"))?;
        let dirName = format!("{version}-{}", Uuid::new_v4());
        let dir = root.join(&dirName);
        fs::create_dir_all(&dir).map_err(|e| format!("创建{label}版本目录失败：{e}"))?;
        let publish = (|| -> Result<(), String> {
            let jsPath = dir.join(spec.jsName);
            let cssPath = dir.join(spec.cssName);
            let sigPath = dir.join(kind.sigName());
            let pointer = pointerPath(&data, kind);
            {
                let _g = fsPath::writeLock(&[&jsPath]).map_err(|e| e.error.message)?;
                fsPath::writeAtomicMode(&jsPath, &jsBytes, true, 0o644)
                    .map_err(|e| e.error.message)?;
            }
            {
                let _g = fsPath::writeLock(&[&cssPath]).map_err(|e| e.error.message)?;
                fsPath::writeAtomicMode(&cssPath, &cssBytes, true, 0o644)
                    .map_err(|e| e.error.message)?;
            }
            {
                let _g = fsPath::writeLock(&[&sigPath]).map_err(|e| e.error.message)?;
                fsPath::writeAtomicMode(&sigPath, &sigBytes, true, 0o644)
                    .map_err(|e| e.error.message)?;
            }
            let pointerBytes = serde_json::to_vec(&json!({ "directory": dirName }))
                .map_err(|e| e.to_string())?;
            {
                let _g = fsPath::writeLock(&[&pointer]).map_err(|e| e.error.message)?;
                fsPath::writeAtomicMode(&pointer, &pointerBytes, false, 0o644)
                    .map_err(|e| e.error.message)?;
            }
            Ok(())
        })();
        if let Err(err) = publish {
            let _ = fs::remove_dir_all(&dir);
            return Err(err);
        }
        let removed = removedPath(&data, kind);
        if let Ok(_g) = fsPath::writeLock(&[&removed]) {
            let _ = fs::remove_file(&removed);
        }
        removeOtherVersions(&data, kind, Some(&dirName));
        Ok(())
    })
    .await
    .map_err(|_| format!("写入{label}失败"))?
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
                if readInstalled(&manager, &data, kind, &version).is_some() {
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
        removeOtherVersions(&data, kind, None);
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
        let [old, current] = ["0.1.6", "0.1.7"].map(|v| format!("{v}-{}", Uuid::new_v4()));
        for name in [&old, &current] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        removeOtherVersions(dir.path(), harness, Some(&current));
        assert!(!root.join(&old).exists());
        assert!(root.join(&current).exists());
        assertUserData(dir.path());

        // 删除模块：安装目录全删，用户数据照旧。
        removeOtherVersions(dir.path(), harness, None);
        assert!(bundleDirs(dir.path(), harness).is_empty());
        assertUserData(dir.path());
    }
}

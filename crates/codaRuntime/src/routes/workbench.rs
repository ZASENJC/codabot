//! N4-C：Work 工作台状态查询、签名包下载安装、删除与静态文件分发（4 条路由）。
//!
//! 单一事实源：磁盘 `<data>/workbench/{current.json, removed, <ver>-<uuid>/}` 是唯一状态来源。
//! 桌面端仅由本模块写盘（经 `WriteQueue` 与原子写），`DesktopHost::workbench()` 与 Bun 的
//! `isWorkbenchInstalled`/`isWorkbenchAvailable` 均以磁盘 `current.json` 为准，避免双端缓存漂移。
//! 验签严格复用 `coda_core::update::verifyWorkbench` 与构建期官方公钥，不另建信任根。
use super::{
    Caller, Control, Fail, Out,
    files::{fsPath, sendFile},
    invalidField, queryMap,
    shell::WorkbenchSource,
    update::workbenchSourceUrls,
};
use crate::turn::TurnError;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use coda_core::update::verifyWorkbench;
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
pub(super) enum Op {
    State,
    Install,
    Remove,
    Files,
}

impl Op {
    pub(super) fn lookup(method: &axum::http::Method, path: &str) -> Option<Self> {
        let get = matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD);
        let post = *method == axum::http::Method::POST;
        Some(match path {
            "/api/workbench/state" if get => Self::State,
            "/api/workbench/install" if post => Self::Install,
            "/api/workbench/remove" if post => Self::Remove,
            "/api/workbench/files" if get => Self::Files,
            _ => return None,
        })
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

pub(super) struct WorkbenchManager {
    state: Mutex<State>,
    maintained: OnceCell<()>,
}

impl Default for WorkbenchManager {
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

fn validDirName(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

fn rootDir(data: &Path) -> PathBuf {
    data.join("workbench")
}

fn pointerPath(data: &Path) -> PathBuf {
    rootDir(data).join("current.json")
}

fn removedPath(data: &Path) -> PathBuf {
    rootDir(data).join("removed")
}

fn readSettingsJson(data: &Path) -> Value {
    fs::read(data.join("settings.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or_else(|| json!({}))
}

fn isWorkbenchEnabled(data: &Path) -> bool {
    readSettingsJson(data).pointer("/settings/workbench/enabled") != Some(&Value::Bool(false))
}

fn usedWork(data: &Path) -> bool {
    let settings = readSettingsJson(data);
    let hasProjects = settings
        .get("knownProjects")
        .and_then(Value::as_array)
        .is_some_and(|list| !list.is_empty());
    let choseWork = settings.pointer("/settings/botModeChoice").and_then(Value::as_str)
        == Some("harness");
    hasProjects || choseWork
}

fn readPointerDir(data: &Path) -> Option<String> {
    let path = pointerPath(data);
    let _guard = fsPath::readLock(&path).ok()?;
    let bytes = fs::read(&path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let dir = value.get("directory")?.as_str()?;
    validDirName(dir).then(|| dir.to_owned())
}

fn verifyDirectory(
    data: &Path,
    dirName: &str,
    appVersion: &str,
) -> Option<VerifiedInstalled> {
    let directory = rootDir(data).join(dirName);
    let sigPath = directory.join("workbench.sig.json");
    let jsPath = directory.join("workbench.js");
    let cssPath = directory.join("workbench.css");
    let sigBytes = {
        let _g = fsPath::readLock(&sigPath).ok()?;
        fs::read(&sigPath).ok()?
    };
    let verified = verifyWorkbench(&sigBytes, appVersion).ok()?;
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
    manager: &WorkbenchManager,
    data: &Path,
    appVersion: &str,
) -> Option<VerifiedInstalled> {
    let Some(dirName) = readPointerDir(data) else {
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
    let verified = verifyDirectory(data, &dirName, appVersion);
    manager.state.lock().cached = verified.clone();
    verified
}

fn httpClient(allowSameOriginRedirect: bool) -> Result<reqwest::Client, String> {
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

async fn fetchBundleFile(url: Url, expectedSize: u64) -> Result<Vec<u8>, String> {
    let client = httpClient(false).map_err(|_| "初始化下载客户端失败".to_owned())?;
    let response = client
        .get(url)
        .timeout(fileTimeout)
        .send()
        .await
        .map_err(|_| "下载工作台失败，请检查网络后重试".to_owned())?;
    if !response.status().is_success() {
        return Err(format!("下载工作台失败：HTTP {}", response.status().as_u16()));
    }
    let mut out = Vec::with_capacity(expectedSize.min(1024 * 1024) as usize);
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|_| "下载工作台连接中断".to_owned())?;
        if (out.len() as u64).saturating_add(bytes.len() as u64) > expectedSize {
            return Err("工作台文件大小与签名不一致".into());
        }
        out.extend_from_slice(&bytes);
    }
    if out.len() as u64 != expectedSize {
        return Err("工作台文件大小与签名不一致".into());
    }
    Ok(out)
}

fn removeOtherVersions(data: &Path, keep: Option<&str>) {
    let root = rootDir(data);
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(fileType) = entry.file_type() else {
            continue;
        };
        if !fileType.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(nameStr) = name.to_str() else {
            continue;
        };
        if keep.is_some_and(|k| k == nameStr) || !validDirName(nameStr) {
            continue;
        }
        let path = entry.path();
        if let Ok(_guard) = fsPath::writeLock(&[&path]) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

async fn installFrom(
    data: PathBuf,
    appVersion: &str,
    baseUrl: &str,
) -> Result<(), String> {
    let base = Url::parse(&format!("{}/", baseUrl.trim_end_matches('/')))
        .map_err(|_| "更新源地址无效".to_owned())?;
    let stem = format!("workbench-{appVersion}");
    let sigUrl = base
        .join(&format!("{stem}.sig.json"))
        .map_err(|_| "工作台签名地址无效".to_owned())?;
    let sigBytes = fetchSignature(sigUrl).await?;
    let verified = verifyWorkbench(&sigBytes, appVersion)
        .map_err(|e| format!("工作台签名校验失败：{e}"))?;

    let jsUrl = base
        .join(&format!("{stem}.js"))
        .map_err(|_| "工作台脚本地址无效".to_owned())?;
    let cssUrl = base
        .join(&format!("{stem}.css"))
        .map_err(|_| "工作台样式地址无效".to_owned())?;
    let jsBytes = fetchBundleFile(jsUrl, verified.jsSize()).await?;
    let cssBytes = fetchBundleFile(cssUrl, verified.cssSize()).await?;
    verified
        .verifyFiles(&jsBytes[..], &cssBytes[..])
        .map_err(|_| "工作台文件校验失败".to_owned())?;

    let version = appVersion.to_owned();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let root = rootDir(&data);
        fs::create_dir_all(&root).map_err(|e| format!("创建工作台目录失败：{e}"))?;
        let dirName = format!("{version}-{}", Uuid::new_v4());
        let dir = root.join(&dirName);
        fs::create_dir_all(&dir).map_err(|e| format!("创建工作台版本目录失败：{e}"))?;
        let publish = (|| -> Result<(), String> {
            let jsPath = dir.join("workbench.js");
            let cssPath = dir.join("workbench.css");
            let sigPath = dir.join("workbench.sig.json");
            let pointer = pointerPath(&data);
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
        let removed = removedPath(&data);
        if let Ok(_g) = fsPath::writeLock(&[&removed]) {
            let _ = fs::remove_file(&removed);
        }
        removeOtherVersions(&data, Some(&dirName));
        Ok(())
    })
    .await
    .map_err(|_| "写入工作台失败".to_owned())?
}

fn startDownload(control: &Arc<Control>, language: &str) -> Result<(), Fail> {
    if control.shell.workbenchSource() != WorkbenchSource::Installed {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "此版本的工作台随应用提供，无需下载",
        )
        .into());
    }
    {
        let mut st = control.workbench.state.lock();
        if st.removing {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "工作台正在删除，请稍后再下载",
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
    let language = language.to_owned();
    tokio::spawn(async move {
        let result = async {
            let local = control.shell.updateInfo();
            if local.version.is_empty() {
                return Err("应用版本未知，无法下载工作台".to_owned());
            }
            let urls = workbenchSourceUrls(&control.data, &local);
            if urls.is_empty() {
                return Err("没有可用的更新源，无法下载工作台".to_owned());
            }
            let mut errors = Vec::new();
            for url in urls {
                match installFrom(control.data.clone(), &local.version, &url).await {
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
            Err(format!("工作台下载失败：{}", errors.join("；")))
        }
        .await;

        let succeeded = result.is_ok();
        {
            let mut st = control.workbench.state.lock();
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
        if succeeded {
            let _ = control
                .relay
                .call("workbenchChanged", json!({}), &language)
                .await;
        }
    });
    Ok(())
}

async fn maintain(control: &Arc<Control>, language: &str) {
    let _ = control
        .workbench
        .maintained
        .get_or_init(|| async {
            let local = control.shell.updateInfo();
            let data = control.data.clone();
            let version = local.version.clone();
            let manager = control.workbench.clone();
            let shouldStart = tokio::task::spawn_blocking(move || {
                if readInstalled(&manager, &data, &version).is_some() {
                    return false;
                }
                let hasAnyPointer = readPointerDir(&data).is_some();
                if hasAnyPointer {
                    // 已安装旧版本（与本版本不一致）：即使开关关闭也自动更新，供 Coda 后台使用。
                    return true;
                }
                isWorkbenchEnabled(&data) && !removedPath(&data).exists() && usedWork(&data)
            })
            .await
            .unwrap_or(false);
            if shouldStart {
                let _ = startDownload(control, language);
            }
        })
        .await;
}

async fn stateSnapshot(control: &Arc<Control>, language: &str) -> Result<Value, Fail> {
    let source = control.shell.workbenchSource();
    if source != WorkbenchSource::Installed {
        return Ok(json!({
            "source": source.asStr(),
            "installed": false,
            "downloading": false,
        }));
    }
    maintain(control, language).await;
    let local = control.shell.updateInfo();
    let data = control.data.clone();
    let version = local.version;
    let manager = control.workbench.clone();
    let current = tokio::task::spawn_blocking(move || readInstalled(&manager, &data, &version))
        .await
        .map_err(|_| super::unavailable())?;
    let (downloading, error) = {
        let st = control.workbench.state.lock();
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

async fn handleRemove(control: &Arc<Control>, language: &str) -> Result<Value, Fail> {
    if control.shell.workbenchSource() != WorkbenchSource::Installed {
        return Err(TurnError::new(
            StatusCode::CONFLICT,
            "此版本的工作台随应用提供，不能删除",
        )
        .into());
    }
    {
        let mut st = control.workbench.state.lock();
        if st.downloading {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "工作台正在下载，请稍后再删除",
            )
            .into());
        }
        if st.removing {
            return Err(TurnError::new(StatusCode::CONFLICT, "工作台正在删除").into());
        }
        st.removing = true;
    }

    struct RemoveGuard(Arc<WorkbenchManager>);
    impl Drop for RemoveGuard {
        fn drop(&mut self) {
            self.0.state.lock().removing = false;
        }
    }
    let _removeGuard = RemoveGuard(control.workbench.clone());

    let data = control.data.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<(), Fail> {
        let root = rootDir(&data);
        fs::create_dir_all(&root).map_err(fsPath::ioFail)?;
        let removed = removedPath(&data);
        {
            let _g = fsPath::writeLock(&[&removed])?;
            fsPath::writeAtomicMode(&removed, b"", false, 0o600)?;
        }
        let pointer = pointerPath(&data);
        {
            let _g = fsPath::writeLock(&[&pointer])?;
            match fs::remove_file(&pointer) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(fsPath::ioFail(err)),
            }
        }
        removeOtherVersions(&data, None);
        Ok(())
    })
    .await
    .map_err(|_| super::unavailable())?;

    if result.is_ok() {
        control.workbench.state.lock().cached = None;
    }
    drop(_removeGuard);
    result?;
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    if let Some(dsh) = control.dshHarness() {
        dsh.stopProcess().await;
    }
    let _ = control
        .relay
        .call("workbenchChanged", json!({}), language)
        .await;
    stateSnapshot(control, language).await
}

async fn handleFiles(control: &Arc<Control>, parts: &Parts) -> Result<Out, Fail> {
    let query = queryMap(parts);
    let name = match query.get("name").and_then(Value::as_str) {
        Some("workbench.js") => "workbench.js",
        Some("workbench.css") => "workbench.css",
        _ => return Err(invalidField("name")),
    };
    let local = control.shell.updateInfo();
    let data = control.data.clone();
    let version = local.version;
    let manager = control.workbench.clone();
    let current = tokio::task::spawn_blocking(move || readInstalled(&manager, &data, &version))
        .await
        .map_err(|_| super::unavailable())?;
    let Some(installed) = current else {
        return Err(TurnError::new(StatusCode::NOT_FOUND, "工作台尚未下载").into());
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
    match op {
        Op::State => Ok(Out::Data(stateSnapshot(control, &caller.language).await?)),
        Op::Install => {
            if !caller.localOwner {
                return Err(TurnError::forbidden("请在电脑本机下载工作台").into());
            }
            startDownload(control, &caller.language)?;
            Ok(Out::Data(stateSnapshot(control, &caller.language).await?))
        }
        Op::Remove => {
            if !caller.localOwner {
                return Err(TurnError::forbidden("请在电脑本机删除工作台").into());
            }
            Ok(Out::Data(handleRemove(control, &caller.language).await?))
        }
        Op::Files => handleFiles(control, parts).await,
    }
}

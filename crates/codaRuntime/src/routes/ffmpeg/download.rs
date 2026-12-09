//! FFmpeg 二进制探测、已校验 HTTPS 下载、取消与状态管理。
//! 对照 `apps/desktop/server/src/utils/ffmpeg/index.ts` 与 `packages/ffmpeg/src/index.ts`。
use super::catalog::{
    self, AssetSpec, BuildSpec, DownloadSource, currentArch, currentBuild, currentPlatform,
    currentTarget, downloadSources, executableName, findOnPath, findSource,
};
use crate::{
    dispatch::LocaleService,
    executors::{
        Caller as ExecutorCaller, RootResolver,
        ffmpeg::{FfmpegPrograms, NativeFfmpegBridge, ProgramProvider},
        process,
    },
    routes::{Fail, files::fsPath, settings::SettingsStore},
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_contracts::FileRoot;
use coda_host::{publicIp, publicName};
use flate2::read::GzDecoder;
use parking_lot::{Mutex, RwLock};
use reqwest::{Client, redirect};
use rustls_platform_verifier::BuilderVerifierExt;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    net::IpAddr,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::AtomicBool,
    },
    time::Duration,
};
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;
use url::Host;

const versionTimeout: Duration = Duration::from_secs(15);
const downloadTimeout: Duration = Duration::from_secs(15 * 60);
const maxDownloadBytes: u64 = 128 * 1024 * 1024;
const maxExtractedBytes: u64 = 256 * 1024 * 1024;
const maxRedirects: usize = 10;

#[derive(Clone, Debug)]
pub(super) struct DownloadState {
    pub phase: &'static str,
    pub file: Option<&'static str>,
    pub received: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
}

impl Default for DownloadState {
    fn default() -> Self {
        Self {
            phase: "idle",
            file: None,
            received: 0,
            total: None,
            error: None,
        }
    }
}

impl DownloadState {
    pub(super) fn toJson(&self, locale: &dyn LocaleService, language: &str) -> Value {
        let mut map = Map::new();
        map.insert("phase".into(), json!(self.phase));
        if let Some(file) = self.file {
            map.insert("file".into(), json!(file));
        }
        map.insert("received".into(), json!(self.received));
        if let Some(total) = self.total {
            map.insert("total".into(), json!(total));
        }
        if let Some(ref error) = self.error {
            map.insert("error".into(), json!(locale.translate(language, error)));
        }
        Value::Object(map)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ToolEntry {
    pub path: Option<String>,
    pub origin: Option<&'static str>,
    pub version: Option<String>,
    pub error: Option<String>,
}

impl ToolEntry {
    fn toJson(&self, locale: &dyn LocaleService, language: &str) -> Value {
        json!({
            "path": self.path,
            "origin": self.origin,
            "version": self.version,
            "error": self.error.as_deref().map(|err| locale.translate(language, err)),
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ToolStatus {
    pub ffmpeg: ToolEntry,
    pub ffprobe: ToolEntry,
}

impl ToolStatus {
    pub(crate) fn programs(&self) -> Option<FfmpegPrograms> {
        let ffmpeg = self.ffmpeg.path.as_deref().filter(|_| self.ffmpeg.error.is_none())?;
        let ffprobe = self.ffprobe.path.as_deref().filter(|_| self.ffprobe.error.is_none())?;
        Some(FfmpegPrograms {
            ffmpeg: PathBuf::from(ffmpeg),
            ffprobe: PathBuf::from(ffprobe),
        })
    }
}

struct DownloadSlot {
    state: DownloadState,
    active: Option<CancellationToken>,
}

pub(super) struct ActiveExecute {
    pub cancel: CancellationToken,
    pub finished: Notify,
    pub done: AtomicBool,
}

struct EmptyRoots;
impl RootResolver for EmptyRoots {
    fn root(&self, _caller: &ExecutorCaller<'_>, _root: FileRoot) -> Option<PathBuf> {
        None
    }
}

struct CachedProgramProvider {
    cached: RwLock<Option<FfmpegPrograms>>,
}

impl ProgramProvider for CachedProgramProvider {
    fn programs(&self) -> Option<FfmpegPrograms> {
        self.cached.read().clone()
    }
}

/// 进程级 FFmpeg 状态权威：下载任务、required 事件广播、在途 execute 取消表与复用的 N2-C 执行器。
pub(crate) struct FfmpegManager {
    directory: PathBuf,
    settings: Arc<SettingsStore>,
    slot: Mutex<DownloadSlot>,
    required: broadcast::Sender<()>,
    pub(super) activeExecutes: Mutex<HashMap<String, Arc<ActiveExecute>>>,
    provider: Arc<CachedProgramProvider>,
    pub(super) bridge: Arc<NativeFfmpegBridge>,
}

impl FfmpegManager {
    pub(crate) fn new(data: PathBuf, settings: Arc<SettingsStore>) -> Arc<Self> {
        let directory = data.join("ffmpeg").join(currentTarget());
        let (required, _) = broadcast::channel(32);
        let provider = Arc::new(CachedProgramProvider {
            cached: RwLock::new(None),
        });
        let bridge = Arc::new(NativeFfmpegBridge::new(
            Arc::new(EmptyRoots),
            provider.clone(),
        ));
        Arc::new(Self {
            directory,
            settings,
            slot: Mutex::new(DownloadSlot {
                state: DownloadState::default(),
                active: None,
            }),
            required,
            activeExecutes: Mutex::new(HashMap::new()),
            provider,
            bridge,
        })
    }

    pub(crate) fn subscribeRequired(&self) -> broadcast::Receiver<()> {
        self.required.subscribe()
    }

    pub(crate) fn notifyRequired(&self) {
        let _ = self.required.send(());
    }

    fn readConfig(&self) -> (&'static str, &'static str) {
        let map = self.settings.read().unwrap_or_default();
        let ffmpeg = map
            .get("settings")
            .and_then(Value::as_object)
            .and_then(|s| s.get("ffmpeg"))
            .and_then(Value::as_object);
        let mode = match ffmpeg.and_then(|f| f.get("mode")).and_then(Value::as_str) {
            Some("download") => "download",
            Some("system") => "system",
            _ => "auto",
        };
        let source = ffmpeg
            .and_then(|f| f.get("source"))
            .and_then(Value::as_str)
            .and_then(findSource)
            .map_or("npmmirror", |src| src.id);
        (mode, source)
    }

    pub(crate) async fn probeTools(&self) -> ToolStatus {
        let (mode, _) = {
            let store = self.settings.clone();
            tokio::task::spawn_blocking(move || {
                let map = store.read().unwrap_or_default();
                let ffmpeg = map
                    .get("settings")
                    .and_then(Value::as_object)
                    .and_then(|s| s.get("ffmpeg"))
                    .and_then(Value::as_object);
                let mode = match ffmpeg.and_then(|f| f.get("mode")).and_then(Value::as_str) {
                    Some("download") => "download",
                    Some("system") => "system",
                    _ => "auto",
                };
                let source = ffmpeg
                    .and_then(|f| f.get("source"))
                    .and_then(Value::as_str)
                    .and_then(findSource)
                    .map_or("npmmirror", |src| src.id);
                (mode, source)
            })
            .await
            .unwrap_or(("auto", "npmmirror"))
        };
        let (ffmpeg, ffprobe) = tokio::join!(
            probeSingleTool(&self.directory, mode, "ffmpeg"),
            probeSingleTool(&self.directory, mode, "ffprobe"),
        );
        let status = ToolStatus { ffmpeg, ffprobe };
        *self.provider.cached.write() = status.programs();
        status
    }

    pub(crate) async fn requirePrograms(&self) -> Result<FfmpegPrograms, Fail> {
        let status = self.probeTools().await;
        match status.programs() {
            Some(programs) => Ok(programs),
            None => {
                self.notifyRequired();
                Err(fsPath::coded(
                    StatusCode::FAILED_DEPENDENCY,
                    "当前操作需要 FFmpeg，请在插件管理下载安装或配置可用版本后重试。",
                    "FFMPEG_REQUIRED",
                ))
            }
        }
    }

    pub(super) fn progress(&self, locale: &dyn LocaleService, language: &str) -> Value {
        self.slot.lock().state.toJson(locale, language)
    }

    pub(super) async fn status(&self, locale: &dyn LocaleService, language: &str) -> Value {
        let (mode, source) = {
            let managerConfig = self.settings.clone();
            tokio::task::spawn_blocking(move || {
                let map = managerConfig.read().unwrap_or_default();
                let ffmpeg = map
                    .get("settings")
                    .and_then(Value::as_object)
                    .and_then(|s| s.get("ffmpeg"))
                    .and_then(Value::as_object);
                let mode = match ffmpeg.and_then(|f| f.get("mode")).and_then(Value::as_str) {
                    Some("download") => "download",
                    Some("system") => "system",
                    _ => "auto",
                };
                let source = ffmpeg
                    .and_then(|f| f.get("source"))
                    .and_then(Value::as_str)
                    .and_then(findSource)
                    .map_or("npmmirror", |src| src.id);
                (mode, source)
            })
            .await
            .unwrap_or_else(|_| self.readConfig())
        };
        let (ffmpeg, ffprobe) = tokio::join!(
            probeSingleTool(&self.directory, mode, "ffmpeg"),
            probeSingleTool(&self.directory, mode, "ffprobe"),
        );
        let toolStatus = ToolStatus { ffmpeg, ffprobe };
        *self.provider.cached.write() = toolStatus.programs();
        let build = currentBuild();
        let sources: Vec<Value> = downloadSources
            .iter()
            .map(|item| {
                json!({
                    "id": item.id,
                    "label": locale.translate(language, item.label),
                    "description": locale.translate(language, item.description),
                    "available": item.available,
                    "homepage": item.homepage,
                })
            })
            .collect();
        json!({
            "platform": currentPlatform(),
            "arch": currentArch(),
            "target": currentTarget(),
            "supported": build.is_some(),
            "directory": self.directory.to_string_lossy(),
            "version": build.map_or("", |b| b.version),
            "sources": sources,
            "config": { "mode": mode, "source": source },
            "tools": {
                "ffmpeg": toolStatus.ffmpeg.toJson(locale, language),
                "ffprobe": toolStatus.ffprobe.toJson(locale, language),
            },
            "download": self.progress(locale, language),
        })
    }

    pub(super) fn startDownload(
        self: &Arc<Self>,
        sourceId: &str,
        locale: &dyn LocaleService,
        language: &str,
    ) -> Result<Value, Fail> {
        let mut slot = self.slot.lock();
        if slot.active.is_some() {
            return Err(TurnError::new(
                StatusCode::CONFLICT,
                "正在下载，请等待完成或取消后再试",
            )
            .into());
        }
        let Some(source) = findSource(sourceId).filter(|item| item.available) else {
            return Err(TurnError::bad("此下载源暂不可用，请选择其他下载源").into());
        };
        let Some(build) = currentBuild() else {
            let target = currentTarget();
            return Err(TurnError::new(
                StatusCode::BAD_REQUEST,
                format!("暂不支持自动下载 {target} 版本"),
            )
            .into());
        };
        let cancel = CancellationToken::new();
        slot.active = Some(cancel.clone());
        slot.state = DownloadState {
            phase: "downloading",
            file: None,
            received: 0,
            total: None,
            error: None,
        };
        let snapshot = slot.state.toJson(locale, language);
        drop(slot);

        let manager = Arc::clone(self);
        tokio::spawn(async move {
            let result = installFfmpeg(
                manager.directory.clone(),
                source,
                build,
                cancel.clone(),
                |state| {
                    manager.slot.lock().state = state;
                },
            )
            .await;
            let mut slot = manager.slot.lock();
            slot.active = None;
            slot.state = match result {
                Ok(()) => DownloadState {
                    phase: "completed",
                    file: None,
                    received: 0,
                    total: None,
                    error: None,
                },
                Err(_) if cancel.is_cancelled() => DownloadState {
                    phase: "cancelled",
                    file: None,
                    received: 0,
                    total: None,
                    error: None,
                },
                Err(error) => DownloadState {
                    phase: "error",
                    file: None,
                    received: 0,
                    total: None,
                    error: Some(error),
                },
            };
        });
        Ok(snapshot)
    }

    pub(super) fn cancelDownload(&self, locale: &dyn LocaleService, language: &str) -> Value {
        let slot = self.slot.lock();
        if slot.state.phase != "installing"
            && let Some(ref cancel) = slot.active
        {
            cancel.cancel();
        }
        slot.state.toJson(locale, language)
    }
}

async fn readVersion(path: &Path, name: &str) -> Result<String, String> {
    let mut command = Command::new(path);
    command.arg("-version");
    let output = process::run(command, 64 * 1024, versionTimeout)
        .await
        .map_err(|_| format!("{name} 无法运行，请检查平台兼容性或重新下载"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let firstLine = text
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_end_matches('\r');
    let prefix = format!("{name} version ");
    if !output.status.success() || !firstLine.starts_with(&prefix) {
        return Err(format!("{name} 无法运行，请检查平台兼容性或重新下载"));
    }
    Ok(firstLine.to_owned())
}

/// 同步按 `settings.ffmpeg.mode` 解析当前可用的 FFmpeg / FFprobe 程序路径，供 N2-C 插件执行器复用。
pub fn resolveFfmpegPrograms(dataRoot: &Path, settings: &SettingsStore) -> Option<FfmpegPrograms> {
    let directory = dataRoot.join("ffmpeg").join(currentTarget());
    let map = settings.read().unwrap_or_default();
    let mode = map
        .get("settings")
        .and_then(Value::as_object)
        .and_then(|s| s.get("ffmpeg"))
        .and_then(Value::as_object)
        .and_then(|f| f.get("mode"))
        .and_then(Value::as_str);
    let mode = match mode {
        Some("download") => "download",
        Some("system") => "system",
        _ => "auto",
    };
    let resolveOne = |name: &str| -> Option<PathBuf> {
        let exe = executableName(name);
        let downloaded = directory.join(&exe);
        if mode != "system" && downloaded.is_file() {
            return Some(downloaded);
        }
        if mode == "download" {
            return None;
        }
        findOnPath(&exe)
    };
    Some(FfmpegPrograms {
        ffmpeg: resolveOne("ffmpeg")?,
        ffprobe: resolveOne("ffprobe")?,
    })
}

async fn probeSingleTool(directory: &Path, mode: &str, name: &'static str) -> ToolEntry {
    let exe = executableName(name);
    let downloaded = directory.join(&exe);
    let hasDownload = mode != "system" && downloaded.is_file();
    let path = if hasDownload {
        Some(downloaded)
    } else if mode == "download" {
        None
    } else {
        findOnPath(&exe)
    };
    let origin = path
        .as_ref()
        .map(|_| if hasDownload { "download" } else { "system" });
    let Some(path) = path else {
        return ToolEntry {
            path: None,
            origin: None,
            version: None,
            error: Some("未找到可用程序".into()),
        };
    };
    let pathText = path.to_string_lossy().into_owned();
    match readVersion(&path, name).await {
        Ok(version) => ToolEntry {
            path: Some(pathText),
            origin,
            version: Some(version),
            error: None,
        },
        Err(error) => ToolEntry {
            path: Some(pathText),
            origin,
            version: None,
            error: Some(error),
        },
    }
}

fn canonicalIp(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

fn downloadClient() -> Result<Client, String> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| "无法初始化下载 TLS 配置".to_owned())?
    .with_platform_verifier()
    .map_err(|_| "无法初始化下载证书校验".to_owned())?
    .with_no_client_auth();
    let policy = redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= maxRedirects {
            return attempt.error("下载重定向次数过多");
        }
        let url = attempt.url();
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return attempt.error("下载源重定向目标无效");
        }
        let allowedHost = match url.host() {
            Some(Host::Ipv4(ip)) => publicIp(ip.into()),
            Some(Host::Ipv6(ip)) => publicIp(canonicalIp(ip.into())),
            Some(Host::Domain(domain)) => {
                publicName(&domain.trim_end_matches('.').to_ascii_lowercase())
            }
            None => false,
        };
        if !allowedHost {
            return attempt.error("下载源重定向到不允许的地址");
        }
        attempt.follow()
    });
    Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(policy)
        .connect_timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "无法初始化下载客户端".to_owned())
}

fn checkDirectory(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return Err(format!("安装目录必须是普通文件夹：{}", path.display()));
            }
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

async fn installFfmpeg(
    directory: PathBuf,
    source: &'static DownloadSource,
    build: &'static BuildSpec,
    cancel: CancellationToken,
    report: impl Fn(DownloadState) + Send + Sync,
) -> Result<(), String> {
    let urlPrefix = source
        .urlPrefix
        .ok_or_else(|| "此下载源暂不可用，请选择其他下载源".to_owned())?;
    if cancel.is_cancelled() {
        return Err("已取消".to_owned());
    }
    let (root, destination, temporary) = tokio::task::spawn_blocking(move || {
        let parent = directory
            .parent()
            .ok_or_else(|| format!("安装目录无效：{}", directory.display()))?;
        checkDirectory(parent)?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let root = dunce::canonicalize(parent).map_err(|e| e.to_string())?;
        let name = directory
            .file_name()
            .ok_or_else(|| format!("安装目录无效：{}", directory.display()))?;
        let destination = root.join(name);
        checkDirectory(&destination)?;
        let temporary = tempfile::Builder::new()
            .prefix(".install-")
            .tempdir_in(&root)
            .map_err(|e| e.to_string())?
            .keep();
        Ok::<_, String>((root, destination, temporary))
    })
    .await
    .map_err(|_| "安装目录准备失败".to_owned())??;

    let staged = temporary.join("bin");
    let previous = temporary.join("previous");
    let mut preserveBackup = false;

    let downloadWork = async {
        fs::create_dir(&staged).map_err(|e| e.to_string())?;
        let client = downloadClient()?;
        let tools: [(&'static str, &'static AssetSpec); 2] =
            [("ffmpeg", &build.ffmpeg), ("ffprobe", &build.ffprobe)];
        for (name, asset) in tools {
            if cancel.is_cancelled() {
                return Err("已取消".to_owned());
            }
            report(DownloadState {
                phase: "downloading",
                file: Some(name),
                received: 0,
                total: None,
                error: None,
            });
            let url = format!("{urlPrefix}{}", asset.fileName);
            let mut response = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("已取消".to_owned()),
                res = client.get(&url).send() => res.map_err(|e| format!("{name} 下载失败：{e}"))?,
            };
            if !response.status().is_success() {
                return Err(format!(
                    "{name} 下载失败（HTTP {}）",
                    response.status().as_u16()
                ));
            }
            let total = response.content_length().filter(|&n| n > 0);
            let compressed = temporary.join(asset.fileName);
            let mut outFile = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&compressed)
                .map_err(|e| e.to_string())?;
            let mut hasher = Sha256::new();
            let mut received: u64 = 0;
            loop {
                let next = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return Err("已取消".to_owned()),
                    chunk = response.chunk() => chunk.map_err(|e| format!("{name} 下载失败：{e}"))?,
                };
                let Some(chunk) = next else { break };
                received = received.saturating_add(chunk.len() as u64);
                if received > maxDownloadBytes {
                    return Err("下载文件超过允许大小".to_owned());
                }
                hasher.update(&chunk);
                outFile.write_all(&chunk).map_err(|e| e.to_string())?;
                report(DownloadState {
                    phase: "downloading",
                    file: Some(name),
                    received,
                    total,
                    error: None,
                });
            }
            drop(outFile);
            report(DownloadState {
                phase: "verifying",
                file: Some(name),
                received,
                total,
                error: None,
            });
            let actualHex = format!("{:x}", hasher.finalize());
            if actualHex != asset.sha256 {
                return Err(format!("{name} 文件校验失败，请换源重试"));
            }

            let binary = staged.join(executableName(name));
            let compressedClone = compressed.clone();
            let binaryClone = binary.clone();
            let cancelClone = cancel.clone();
            tokio::task::spawn_blocking(move || -> Result<(), String> {
                let input = File::open(&compressedClone).map_err(|e| e.to_string())?;
                let mut decoder = GzDecoder::new(input);
                let mut output = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&binaryClone)
                    .map_err(|e| e.to_string())?;
                let mut buffer = [0u8; 64 * 1024];
                let mut extracted: u64 = 0;
                loop {
                    if cancelClone.is_cancelled() {
                        return Err("已取消".to_owned());
                    }
                    let read = decoder.read(&mut buffer).map_err(|e| e.to_string())?;
                    if read == 0 {
                        break;
                    }
                    extracted = extracted.saturating_add(read as u64);
                    if extracted > maxExtractedBytes {
                        return Err("解压文件超过允许大小".to_owned());
                    }
                    output
                        .write_all(&buffer[..read])
                        .map_err(|e| e.to_string())?;
                }
                drop(output);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&binaryClone, fs::Permissions::from_mode(0o755))
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            })
            .await
            .map_err(|_| "解压任务失败".to_owned())??;

            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("已取消".to_owned()),
                ver = readVersion(&binary, name) => { ver?; }
            }
        }
        Ok::<(), String>(())
    };

    // 下载/校验/解压阶段受 15 分钟超时保护；超时、取消或失败都不会触碰旧版本目录，
    // 清理放在外层确保 `.install-*` 在任何终态下都被回收。
    let mut outcome = match tokio::time::timeout(downloadTimeout, downloadWork).await {
        Ok(res) => res,
        Err(_) => Err("下载超时".to_owned()),
    };

    if outcome.is_ok() {
        if cancel.is_cancelled() {
            outcome = Err("已取消".to_owned());
        } else {
            // ACT: 两个程序验证完毕再整体替换；提交开始后不响应取消，避免留下半套程序。
            report(DownloadState {
                phase: "installing",
                file: None,
                received: 0,
                total: None,
                error: None,
            });
            let destClone = destination.clone();
            let stagedClone = staged.clone();
            let prevClone = previous.clone();
            let swap = tokio::task::spawn_blocking(move || -> Result<(), (String, bool)> {
                let existed = checkDirectory(&destClone).map_err(|e| (e, false))?;
                if existed {
                    fs::rename(&destClone, &prevClone).map_err(|e| (e.to_string(), false))?;
                }
                if let Err(error) = fs::rename(&stagedClone, &destClone) {
                    if existed && fs::rename(&prevClone, &destClone).is_err() {
                        return Err((
                            format!(
                                "安装失败且无法恢复旧版本，旧文件保留在 {}",
                                prevClone.display()
                            ),
                            true,
                        ));
                    }
                    return Err((error.to_string(), false));
                }
                Ok(())
            })
            .await
            .map_err(|_| ("安装替换任务失败".to_owned(), false));
            match swap {
                Ok(Ok(())) => {}
                Ok(Err((message, keepBackup))) | Err((message, keepBackup)) => {
                    preserveBackup = keepBackup;
                    outcome = Err(message);
                }
            }
        }
    }

    if !preserveBackup && temporary.parent() == Some(root.as_path()) {
        let tempToClean = temporary.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for attempt in 0..5 {
                match fs::remove_dir_all(&tempToClean) {
                    Ok(()) => break,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    Err(_) if attempt < 4 => std::thread::sleep(Duration::from_millis(200)),
                    Err(e) => {
                        tracing::warn!("FFmpeg 临时目录清理失败：{} ({e})", tempToClean.display());
                    }
                }
            }
        })
        .await;
    }
    outcome
}

/// 供 `audio` 与其他模块复用的可执行文件检测（与 `catalog::isExecutable` 一致）。
pub(crate) fn isExecutableFile(path: &Path) -> bool {
    catalog::isExecutable(path)
}

/// 供 `audio` 复用的 PATH 查找。
pub(crate) fn whichOnPath(name: &str) -> Option<PathBuf> {
    findOnPath(name)
}

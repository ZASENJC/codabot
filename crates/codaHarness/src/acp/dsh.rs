//! DeepSeek Harness（`dsh`）供应商：探测本机 npm 全局安装的 `dsh`、核对版本表并生成 `dsh --profile acp` 的启动描述
//! （设计 `docs/harnessDshDesign.md` §4.2～§4.3）。ACP 协议与会话管理仍由中枢统一处理，历史会话读日志见 `dshLog`。
//!
//! - 版本只认 [`supportedDshVersions`]：`dsh` 的内部格式（会话日志、权限预设、模型分组）随版本变化，未验证的版本不启动。
//! - 只追加 `DSH_TELEMETRY_DISABLED=1`；不传 `DSH_PERMISSION_MODE` / `DSH_USER_AGENT_SUFFIX`，不改 `DSH_HOME`，不读任何凭据文件。
//! - Windows 只认 npm 生成的标准 `dsh.cmd` 垫片，解析出 `node.exe` 与 `bin.js` 后以参数数组直接启动，不经 `cmd.exe`。
//! - 工程连接有模型桥宿主时，启动前登记、写覆盖层并以 `--patch` 加载内嵌的「Coda 模型路由」插件（§4.3、§5.2）；
//!   覆盖层只在本进程启动期存在，进程退出时吊销登记。管理连接与没有宿主时不加载插件。

use super::AcpError;
use super::agy::augmentedPathEnv;
use super::api::{AcpSettings, AcpSettingsUpdateRequest};
use super::dshHost::{DshModelHost, DshPluginEvent, DshTicket};
use super::process::runQuickCommandEnv;
use super::vendor::{
    AcpVendor, AcpVendorId, BoxFuture, LaunchSpec, PluginSink, VendorFeatures, VendorProbe, isExecutableFile,
};
use parking_lot::Mutex;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use uuid::Uuid;

/// Coda 已验证的 `dsh` 版本，新在前；不在表内的版本中枢拒绝启动（`409 DSH_VERSION_UNSUPPORTED`）。
pub const supportedDshVersions: [&str; 3] = ["0.3.0-rc.4", "0.2.2-rc.5", "0.2.2-rc.4"];

const probeTimeout: Duration = Duration::from_secs(10);

/// 管理连接（没有工程目录）的空工作目录，位于 `<harnessDir>/dsh/control`。
const controlDirName: &str = "control";

/// 内嵌的 Coda 模型路由插件源码（单文件 ES 模块，零依赖）。
const routerSource: &str = include_str!("../../assets/dsh/codaModelRouter.mjs");

/// 覆盖层里插件行的 `id`。
const routerPluginId: &str = "coda-model-router";

/// 覆盖层文件的扩展名（中枢启动时按它清扫残留）。
const overlaySuffix: &str = ".patch.yml";

/// 启动参数：固定用 `acp` 档位。
fn profileArgs() -> Vec<String> {
    vec!["--profile".to_owned(), "acp".to_owned()]
}

/// 补齐桌面 GUI 启动时可能缺失的 npm 全局目录（Linux 其余目录已由 `augmentedPathEnv` 委托 `coda_core::linuxEnv` 覆盖）。
fn extraSearchDirs() -> Vec<PathBuf> {
    let mut list = Vec::new();
    #[cfg(target_os = "macos")]
    {
        list.push(PathBuf::from("/usr/local/bin"));
        list.push(PathBuf::from("/opt/homebrew/bin"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            list.push(home.join(".npm-global").join("bin"));
            list.push(home.join(".local").join("node").join("bin"));
            list.push(home.join(".local").join("bin"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            list.push(home.join(".local").join("node").join("bin"));
        }
    }
    #[cfg(windows)]
    {
        if let Some(appData) = std::env::var_os("APPDATA").map(PathBuf::from) {
            list.push(appData.join("npm"));
        }
    }
    list
}

/// 查找可执行文件的目录：`PATH`（含 `agy` 同款补齐）之后接 npm 全局目录，去重。
fn searchDirs() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&augmentedPathEnv())
        .filter(|d| !d.as_os_str().is_empty())
        .collect();
    #[cfg(not(target_os = "linux"))]
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&augmentedPathEnv()).collect();
    for candidate in extraSearchDirs() {
        if !dirs.contains(&candidate) {
            dirs.push(candidate);
        }
    }
    dirs
}

/// 给 `dsh` 子进程用的 `PATH`：`dsh` 所在目录在前（npm 的 `dsh` 是 `#!/usr/bin/env node` 脚本，`node` 通常与它同目录），
/// 其后是查找目录。桌面应用从图形界面启动时继承不到用户 shell 的 `PATH`，不补这一步 `node` 会找不到。
fn childPath(binaryDir: Option<&Path>) -> String {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "linux")]
    if let Some(dir) = binaryDir.filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(dir.to_path_buf());
    }
    #[cfg(not(target_os = "linux"))]
    if let Some(dir) = binaryDir {
        dirs.push(dir.to_path_buf());
    }
    for dir in searchDirs() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    let joined: OsString = std::env::join_paths(dirs).unwrap_or_default();
    joined.to_string_lossy().into_owned()
}

fn binaryFileNames() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["dsh.cmd"]
    }
    #[cfg(not(windows))]
    {
        &["dsh"]
    }
}


/// 定位本机的 `dsh`：设置里的绝对路径优先，否则在 `PATH` 与 npm 全局目录里找。
pub fn resolveDshBinary(configuredPath: &str) -> Result<PathBuf, AcpError> {
    let trimmed = configuredPath.trim();
    if !trimmed.is_empty() {
        let cleaned = coda_core::path::normalizeDirectoryInput(trimmed);
        let raw = PathBuf::from(&cleaned);
        if !raw.is_absolute() {
            return Err(AcpError::bad(
                "DSH_PATH_INVALID",
                "自定义 dsh 路径必须为绝对路径",
            ));
        }
        #[cfg(windows)]
        if !raw
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd"))
        {
            return Err(AcpError::bad(
                "DSH_PATH_INVALID",
                "Windows 上请指定 npm 安装生成的 dsh.cmd",
            ));
        }
        if !isExecutableFile(&raw) {
            return Err(AcpError::notFound(
                "DSH_NOT_FOUND",
                format!("指定的 dsh 可执行文件不存在或不可执行：{}", raw.display()),
            ));
        }
        return Ok(raw);
    }
    for dir in searchDirs() {
        for name in binaryFileNames() {
            let candidate = dir.join(name);
            if isExecutableFile(&candidate) {
                return Ok(candidate);
            }
        }
    }
    Err(AcpError::notFound(
        "DSH_NOT_FOUND",
        "未在本机检测到 DeepSeek Harness（dsh），请先用 npm 安装，或在设置中指定其绝对路径",
    ))
}

/// 实际启动的程序与前置参数：类 Unix 直接运行 `dsh`；Windows 运行 `node.exe <bin.js>`。
struct Launcher {
    program: PathBuf,
    leadArgs: Vec<String>,
}

#[cfg(not(windows))]
fn launcherFor(binary: &Path) -> Result<Launcher, AcpError> {
    Ok(Launcher {
        program: binary.to_path_buf(),
        leadArgs: Vec::new(),
    })
}

/// Windows：npm 的 `dsh.cmd` 垫片旁是 `node_modules\@deepseek-ai\dsh\lib\bin.js`，`node.exe` 在垫片旁或 `PATH` 上。
#[cfg(windows)]
fn launcherFor(binary: &Path) -> Result<Launcher, AcpError> {
    let dir = binary
        .parent()
        .ok_or_else(|| AcpError::notFound("DSH_NOT_FOUND", "无法确定 dsh.cmd 所在目录"))?;
    let binJs = dir
        .join("node_modules")
        .join("@deepseek-ai")
        .join("dsh")
        .join("lib")
        .join("bin.js");
    if !binJs.is_file() {
        return Err(AcpError::notFound(
            "DSH_NOT_FOUND",
            format!(
                "未识别的 dsh.cmd：{} 旁没有 node_modules\\@deepseek-ai\\dsh\\lib\\bin.js，请用 npm 全局安装 dsh",
                dir.display()
            ),
        ));
    }
    let sibling = dir.join("node.exe");
    let node = if sibling.is_file() {
        sibling
    } else {
        searchDirs()
            .into_iter()
            .map(|d| d.join("node.exe"))
            .find(|p| p.is_file())
            .ok_or_else(|| {
                AcpError::notFound(
                    "DSH_NOT_FOUND",
                    "未在本机找到 node.exe，dsh 需要 Node.js 才能运行",
                )
            })?
    };
    Ok(Launcher {
        program: node,
        leadArgs: vec![binJs.to_string_lossy().into_owned()],
    })
}

/// 运行 `dsh` 子命令用的程序、前置参数与 `PATH`（内核管理的插件命令与安装检查用）。
pub fn dshCommand(binary: &Path) -> Result<(PathBuf, Vec<String>, String), AcpError> {
    let launcher = launcherFor(binary)?;
    Ok((launcher.program, launcher.leadArgs, childPath(binary.parent())))
}

/// 新装好的 `dsh` 能否以 `acp` 档位启动。用临时 `DSH_HOME`，不碰用户数据。
pub async fn verifyAcp(binary: &Path, home: &Path) -> Result<(), String> {
    let (program, mut args, path) = dshCommand(binary).map_err(|err| err.message)?;
    args.extend(profileArgs());
    let env = [
        ("PATH".to_owned(), path),
        ("DSH_TELEMETRY_DISABLED".to_owned(), "1".to_owned()),
        ("DSH_HOME".to_owned(), home.to_string_lossy().into_owned()),
    ];
    let (process, mut lines) = super::process::ManagedAcpProcess::spawn(&program, &args, &env, Some(home))
        .map_err(|err| format!("无法启动 dsh：{err}"))?;
    let hello = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": { "name": super::vendor::clientName, "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let sent = process.sendLine(hello.to_string());
    let reply = tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(line) = lines.recv().await {
            let value: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
            if value["id"] == 1 {
                return value["result"].is_object();
            }
        }
        false
    })
    .await;
    let detail = process.stderrSummary();
    let _ = tokio::task::spawn_blocking(move || process.shutdown()).await;
    if sent.is_ok() && reply == Ok(true) {
        return Ok(());
    }
    let tail: String = detail.chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
    Err(format!("dsh 装好后无法启动：{}", if tail.is_empty() { "没有响应" } else { &tail }))
}

/// 运行 `dsh --version`（输出就是一行版本号，如 `0.2.2-rc.5`）。
pub fn probeVersion(binary: &Path) -> Result<String, AcpError> {
    let launcher = launcherFor(binary)?;
    let mut args: Vec<&str> = launcher.leadArgs.iter().map(String::as_str).collect();
    args.push("--version");
    let env = [
        ("PATH".to_owned(), childPath(binary.parent())),
        ("DSH_TELEMETRY_DISABLED".to_owned(), "1".to_owned()),
    ];
    let out = runQuickCommandEnv(&launcher.program, &args, &env, probeTimeout).map_err(|err| {
        AcpError::unavailable("DSH_PROBE_FAILED", format!("无法执行 dsh --version：{err}"))
    })?;
    if !out.success {
        return Err(AcpError::unavailable(
            "DSH_PROBE_FAILED",
            "dsh --version 返回非零状态，请确认本机 DeepSeek Harness 安装完整且 Node.js 可用",
        ));
    }
    let version = out
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let plausible = version.chars().next().is_some_and(|c| c.is_ascii_digit())
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    if !plausible {
        return Err(AcpError::unavailable(
            "DSH_PROBE_FAILED",
            "dsh --version 的输出不像版本号，请确认安装的是 DeepSeek Harness",
        ));
    }
    Ok(version.to_owned())
}

/// 一次登记后写好的覆盖层。
struct PluginLaunch {
    ticket: String,
    overlay: PathBuf,
}

/// DeepSeek Harness 供应商。`harnessDir` 是 Coda 数据目录下的 `harness`，管理连接的空工作目录建在其下的 `dsh/control`，
/// 覆盖层与插件文件放在 `dsh/`。
pub struct DshVendor {
    harnessDir: PathBuf,
    /// 模型桥宿主（宿主装配时设置；没有时 `dsh` 不加载模型路由插件）。
    host: Mutex<Option<Arc<dyn DshModelHost>>>,
    /// 中枢交来的插件事件接收器；登记回调经它把事件交回中枢。
    sink: Arc<Mutex<Option<PluginSink>>>,
}

impl DshVendor {
    pub fn new(harnessDir: PathBuf) -> Self {
        Self {
            harnessDir,
            host: Mutex::new(None),
            sink: Arc::new(Mutex::new(None)),
        }
    }

    /// 装配模型桥宿主（宿主在创建中枢前调用一次）。
    pub fn setModelHost(&self, host: Arc<dyn DshModelHost>) {
        *self.host.lock() = Some(host);
    }

    fn controlDir(&self) -> PathBuf {
        self.harnessDir.join("dsh").join(controlDirName)
    }

    fn pluginDir(&self) -> PathBuf {
        self.harnessDir.join("dsh")
    }

    /// 为工程目录登记一个进程并写好覆盖层；任何一步失败都按「不加载插件」处理（`dsh` 照常启动，只是没有 Coda 模型）。
    async fn preparePlugin(
        &self,
        host: Arc<dyn DshModelHost>,
        directory: &str,
    ) -> Option<PluginLaunch> {
        let slot: Arc<OnceLock<String>> = Arc::new(OnceLock::new());
        let events: Arc<dyn Fn(DshPluginEvent) + Send + Sync> = {
            let slot = slot.clone();
            let sink = self.sink.clone();
            Arc::new(move |event| {
                let Some(id) = slot.get() else { return };
                let current = sink.lock().clone();
                if let Some(sink) = current {
                    sink(id, event);
                }
            })
        };
        let ticket = match host.register(directory.to_owned(), events).await {
            Ok(ticket) => ticket,
            Err(reason) => {
                tracing::warn!(reason = %reason, "模型桥登记失败，dsh 不加载 Coda 模型路由插件");
                return None;
            }
        };
        let _ = slot.set(ticket.id.clone());
        match self.writeOverlay(&ticket) {
            Ok(overlay) => Some(PluginLaunch {
                ticket: ticket.id,
                overlay,
            }),
            Err(reason) => {
                tracing::warn!(reason = %reason, "写入 dsh 覆盖层失败，dsh 不加载 Coda 模型路由插件");
                host.revoke(&ticket.id);
                None
            }
        }
    }

    /// 写插件文件（内容哈希命名，同一内容复用）与本次启动的覆盖层（`0600`，内含一次性引导令牌）。
    fn writeOverlay(&self, ticket: &DshTicket) -> Result<PathBuf, String> {
        let dir = self.pluginDir();
        std::fs::create_dir_all(&dir).map_err(|err| format!("无法创建 {}：{err}", dir.display()))?;
        let plugin = ensurePluginFile(&dir)?;
        let pluginPath = dunce::simplified(&plugin).to_string_lossy().into_owned();
        let config = json!({
            "bridge": ticket.bridgeUrl,
            "bootstrap": ticket.bootstrap,
            "catalog": ticket.catalog,
        });
        // JSON 是 YAML 的子集：路径与配置都按 JSON 写，免去转义问题。
        let mut text = format!(
            "- insert:\n    - id: {routerPluginId}\n      name: {}\n      config: {config}\n",
            json!(pluginPath),
        );
        // `acp` 行的默认模型决定 `promptCapabilities.image`：目录里有支持图片的模型时，本次启动改用它。
        // 同 `id` 行整行替换，支持版本内 `acp` 行只有这两个字段。
        if let Some((route, model)) = &ticket.imageModel {
            text.push_str(&format!(
                "- id: acp\n  config: {}\n",
                json!({ "provider": route, "model": model }),
            ));
        }
        let path = dir.join(format!("{}{overlaySuffix}", Uuid::new_v4()));
        writePrivate(&path, text.as_bytes())
            .map_err(|err| format!("无法写入 {}：{err}", path.display()))?;
        Ok(path)
    }
}

/// 插件文件名前缀。
const pluginFilePrefix: &str = "codaModelRouter-";

/// 覆盖层多久没删就算上次运行的残留。
const overlayStaleAfter: std::time::Duration = std::time::Duration::from_secs(600);

/// 当前内嵌插件的文件名：`codaModelRouter-<内容哈希前 16 位>.mjs`。
fn pluginFileName() -> String {
    let hash = format!("{:x}", Sha256::digest(routerSource.as_bytes()));
    format!("{pluginFilePrefix}{}.mjs", &hash[..16])
}

/// 把内嵌插件写到盘上（只读权限）；同一内容已在盘上就直接复用。
fn ensurePluginFile(dir: &Path) -> Result<PathBuf, String> {
    let target = dir.join(pluginFileName());
    // 按内容核对，不只看大小：被改过的同名文件要重写。
    let intact = std::fs::read(&target).is_ok_and(|bytes| bytes == routerSource.as_bytes());
    if intact {
        return Ok(target);
    }
    // 先写临时文件再改名，并发启动的两个进程不会读到写了一半的插件。
    let temp = dir.join(format!("{}.tmp", Uuid::new_v4()));
    std::fs::write(&temp, routerSource).map_err(|err| format!("无法写入插件文件：{err}"))?;
    let mut permissions = std::fs::metadata(&temp)
        .map_err(|err| format!("无法读取插件文件属性：{err}"))?
        .permissions();
    permissions.set_readonly(true);
    let _ = std::fs::set_permissions(&temp, permissions);
    // 盘上那份内容不对（被改过）：先删掉；Windows 上只读文件既删不掉也改名覆盖不了，要先去掉只读。
    if target.is_file() {
        #[cfg(windows)]
        if let Ok(meta) = std::fs::metadata(&target) {
            let mut writable = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            writable.set_readonly(false);
            let _ = std::fs::set_permissions(&target, writable);
        }
        let _ = std::fs::remove_file(&target);
    }
    if let Err(err) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        // 别的进程恰好抢先写好了同一内容。
        if !std::fs::read(&target).is_ok_and(|bytes| bytes == routerSource.as_bytes()) {
            return Err(format!("无法放置插件文件：{err}"));
        }
    }
    Ok(target)
}

/// 新建仅属主可读写的文件（已存在则失败，免得沿用别人留下的文件）。
fn writePrivate(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)
}

impl AcpVendor for DshVendor {
    fn id(&self) -> AcpVendorId {
        AcpVendorId::Dsh
    }

    fn features(&self) -> VendorFeatures {
        VendorFeatures {
            replay: false,
            steering: false,
            modes: true,
            plan: false,
            elicit: false,
            fork: false,
            usage: false,
            auth: false,
            historyLog: true,
        }
    }

    fn probe(&self, settings: &AcpSettings) -> Result<VendorProbe, AcpError> {
        let binary = resolveDshBinary(&settings.path)?;
        let version = probeVersion(&binary)?;
        Ok(VendorProbe {
            binary,
            supported: supportedDshVersions.contains(&version.as_str()),
            version,
            verified: supportedDshVersions
                .iter()
                .map(|v| (*v).to_owned())
                .collect(),
            supportsProcessPerSession: false,
        })
    }

    fn launch<'a>(
        &'a self,
        probe: &'a VendorProbe,
        _settings: &'a AcpSettings,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LaunchSpec, AcpError>> {
        Box::pin(async move {
            let launcher = launcherFor(&probe.binary)?;
            let display = profileArgs();
            let mut args = launcher.leadArgs;
            args.extend(display.iter().cloned());
            // 只有工程连接才加载模型路由插件；覆盖层路径不进展示参数。
            let host = self.host.lock().clone();
            let plugin = match (cwd, host) {
                (Some(dir), Some(host)) => self.preparePlugin(host, dir).await,
                _ => None,
            };
            let mut cleanup = Vec::new();
            let mut ticket = None;
            if let Some(plugin) = plugin {
                args.push("--patch".to_owned());
                args.push(plugin.overlay.to_string_lossy().into_owned());
                cleanup.push(plugin.overlay);
                ticket = Some(plugin.ticket);
            }
            let workDir = if cwd.is_none() {
                let dir = self.controlDir();
                std::fs::create_dir_all(&dir).map_err(|err| {
                    AcpError::unavailable(
                        "ACP_SPAWN_FAILED",
                        format!("无法创建 dsh 管理连接的工作目录：{err}"),
                    )
                })?;
                Some(dir)
            } else {
                None
            };
            Ok(LaunchSpec {
                program: launcher.program,
                args,
                env: vec![
                    ("PATH".to_owned(), childPath(probe.binary.parent())),
                    ("DSH_TELEMETRY_DISABLED".to_owned(), "1".to_owned()),
                ],
                displayArgs: display,
                cleanup,
                ticket,
                workDir,
            })
        })
    }

    fn released(&self, spec: &LaunchSpec) {
        if let Some(ticket) = &spec.ticket
            && let Some(host) = self.host.lock().clone()
        {
            host.revoke(ticket);
        }
    }

    fn setPluginSink(&self, sink: PluginSink) {
        *self.sink.lock() = Some(sink);
    }

    /// 清扫上次运行遗留的覆盖层（进程异常退出时来不及删，里面的引导令牌随旧登记已失效，但不该留着）与旧版本的插件文件。
    /// 覆盖层只删 10 分钟前的，免得误删同一数据目录下另一个刚启动的进程正要读的那份。
    fn sweepStale(&self) {
        let Ok(entries) = std::fs::read_dir(self.pluginDir()) else {
            return;
        };
        let current = pluginFileName();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let stale = if name.ends_with(overlaySuffix) {
                entry
                    .metadata()
                    .ok()
                    .and_then(|meta| meta.modified().ok())
                    .and_then(|time| time.elapsed().ok())
                    .is_some_and(|age| age >= overlayStaleAfter)
            } else {
                name.starts_with(pluginFilePrefix) && name.ends_with(".mjs") && name != current
            };
            if stale && path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    fn modelHost(&self) -> Option<Arc<dyn DshModelHost>> {
        self.host.lock().clone()
    }

    fn applyVendorSettings(&self, settings: &mut AcpSettings, patch: &AcpSettingsUpdateRequest) {
        if let Some(path) = &patch.path {
            settings.path = path.trim().to_owned();
        }
        if let Some(preset) = &patch.preset {
            settings.preset = preset.trim().to_owned();
        }
    }

    fn configuredPath<'a>(&self, settings: &'a AcpSettings) -> &'a str {
        &settings.path
    }

    fn previewArgs(&self, _settings: &AcpSettings) -> Vec<String> {
        profileArgs()
    }

    /// 只有可执行文件路径变化才重启：完全访问在 `dsh` 里是会话级的权限预设切换，不改启动参数。
    fn restartsOn(&self, before: &AcpSettings, after: &AcpSettings) -> bool {
        after.path != before.path
    }
}

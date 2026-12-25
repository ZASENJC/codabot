//! 官方 Antigravity CLI（`agy`）探测与合规参数白名单构造（`C-1`、`C-2`、`C-3`、`C-6`）。

use super::AcpError;
use super::api::{AcpSettings, AcpSettingsUpdateRequest};
use serde_json::{Value, json};
use super::process::runQuickCommand;
use super::vendor::{
    AcpVendor, AcpVendorId, BoxFuture, LaunchSpec, VendorFeatures, VendorProbe, isExecutableFile,
};
use crate::quota::{AccountQuota, classifyAgyUsageError, parseAgyUsageJson};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const probeCacheTtl: Duration = Duration::from_secs(15);
const probeTimeout: Duration = Duration::from_secs(6);
const usageTimeout: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
pub struct AgyProbe {
    pub binary: PathBuf,
    pub version: String,
    pub supportsProcessPerSession: bool,
}

/// 构造公开白名单参数（`C-1`、`C-6`）：只允许官方 ACP 文档公开参数。默认不附 `--dangerously-skip-permissions`，
/// 只有主人在权限菜单里明确开启「完全放行」并确认后（`A-D12`，设置项 `fullAccess`）才附上。
pub fn buildPublicArgs(settings: &AcpSettings) -> Vec<String> {
    buildWorkspaceArgs(settings, false)
}

/// 构造工程连接的公开白名单参数（`C-1`、`C-6`）：当本机 `agy acp` 支持 `--process-per-session` 时启用按会话独立 worker，
/// 彻底消除多会话共享进程时的 `coda-*_<8hex>` MCP 命名漂移、重复 stdio 子进程堆积与 Eager 工具预算挤占。
pub fn buildWorkspaceArgs(settings: &AcpSettings, processPerSession: bool) -> Vec<String> {
    let mut args = vec!["acp".to_owned()];
    if processPerSession {
        args.push("--process-per-session".to_owned());
    }
    if settings.sandbox {
        args.push("--sandbox".to_owned());
    }
    if settings.fullAccess {
        args.push("--dangerously-skip-permissions".to_owned());
    }
    args
}

/// 补齐桌面 GUI 启动时可能缺失的常见用户二进制目录，不覆写用户现有顺序。
pub fn augmentedPathEnv() -> OsString {
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&existing).collect();
    for candidate in extraSearchDirs() {
        if candidate.is_dir() && !dirs.iter().any(|d| d == &candidate) {
            dirs.push(candidate);
        }
    }
    std::env::join_paths(dirs).unwrap_or(existing)
}

fn extraSearchDirs() -> Vec<PathBuf> {
    let mut list = Vec::new();
    #[cfg(target_os = "macos")]
    {
        list.push(PathBuf::from("/opt/homebrew/bin"));
        list.push(PathBuf::from("/usr/local/bin"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            list.push(home.join(".local/bin"));
            list.push(home.join(".antigravity/bin"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        list.push(PathBuf::from("/usr/local/bin"));
        list.push(PathBuf::from("/usr/bin"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            list.push(home.join(".local/bin"));
            list.push(home.join(".antigravity/bin"));
        }
    }
    #[cfg(windows)]
    {
        if let Some(localAppData) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            // 官方安装器的默认位置。
            list.push(localAppData.join("agy").join("bin"));
            list.push(localAppData.join("Programs").join("antigravity"));
            list.push(localAppData.join("Programs").join("Antigravity"));
            list.push(localAppData.join("antigravity").join("bin"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            list.push(home.join(".local").join("bin"));
            list.push(home.join(".antigravity").join("bin"));
        }
    }
    list
}

fn binaryFileNames() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["agy.exe", "agy.cmd", "agy.bat"]
    }
    #[cfg(not(windows))]
    {
        &["agy"]
    }
}


/// 定位用户本机安装的官方 `agy` 可执行文件（不打包；安装只经官方安装器）。
pub fn resolveAgyBinary(configuredPath: &str) -> Result<PathBuf, AcpError> {
    let trimmed = configuredPath.trim();
    if !trimmed.is_empty() {
        let cleaned = coda_core::path::normalizeDirectoryInput(trimmed);
        let raw = PathBuf::from(&cleaned);
        if !raw.is_absolute() {
            return Err(AcpError::bad(
                "AGY_PATH_INVALID",
                "自定义 agy 路径必须为绝对路径",
            ));
        }
        if !isExecutableFile(&raw) {
            return Err(AcpError::notFound(
                "AGY_NOT_FOUND",
                format!("指定的 agy 可执行文件不存在或不可执行：{}", raw.display()),
            ));
        }
        return Ok(raw);
    }

    let pathEnv = augmentedPathEnv();
    for dir in std::env::split_paths(&pathEnv) {
        for name in binaryFileNames() {
            let candidate = dir.join(name);
            if isExecutableFile(&candidate) {
                return Ok(candidate);
            }
        }
    }

    Err(AcpError::notFound(
        "AGY_NOT_FOUND",
        "未在本机检测到 Antigravity CLI（agy），请先安装官方 CLI 或在设置中指定其绝对路径",
    ))
}

static probeCache: parking_lot::Mutex<Option<(Instant, SystemTime, AgyProbe)>> =
    parking_lot::Mutex::new(None);

/// 安装或更新后丢弃探测缓存。
pub(super) fn forgetProbe() {
    *probeCache.lock() = None;
}

/// 运行 `agy --version` 与 `agy acp --help` 验证官方二进制与 ACP 子命令可用性。
pub fn probeAgy(binary: &Path) -> Result<AgyProbe, AcpError> {
    // 只在阻塞池中执行。探测指令与工程、账号无关，各工程建连共用最近一次成功结果。
    let mut cached = probeCache.lock();
    let modified = binary.metadata().and_then(|m| m.modified()).ok();
    if let Some((at, stamp, probe)) = cached.as_ref()
        && probe.binary == binary
        && ((Some(*stamp) == modified && at.elapsed() < probeCacheTtl) || super::process::kernelHeld(binary))
    {
        return Ok(probe.clone());
    }
    *cached = None;
    let versionOut = runQuickCommand(binary, &["--version"], probeTimeout).map_err(|err| {
        AcpError::unavailable(
            "AGY_PROBE_FAILED",
            format!("无法执行 agy --version：{err}"),
        )
    })?;
    if !versionOut.success {
        return Err(AcpError::unavailable(
            "AGY_PROBE_FAILED",
            "agy --version 返回非零状态，请确认本机 Antigravity CLI 安装完整",
        ));
    }
    let version = versionOut
        .stdout
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("unknown")
        .trim()
        .to_owned();

    let helpOut = runQuickCommand(binary, &["acp", "--help"], probeTimeout).map_err(|err| {
        AcpError::unavailable(
            "AGY_ACP_UNSUPPORTED",
            format!("无法检查 agy acp 能力：{err}"),
        )
    })?;
    if !helpOut.success {
        return Err(AcpError::unavailable(
            "AGY_ACP_UNSUPPORTED",
            format!("当前 agy（{version}）不支持 acp 子命令，请升级 Antigravity CLI"),
        ));
    }

    let supportsProcessPerSession = helpOut.stdout.contains("--process-per-session")
        || helpOut.stderr.contains("--process-per-session");

    let probe = AgyProbe {
        binary: binary.to_path_buf(),
        version,
        supportsProcessPerSession,
    };
    if let Some(stamp) = modified {
        *cached = Some((Instant::now(), stamp, probe.clone()));
    }
    Ok(probe)
}

/// 运行公开子命令 `agy usage --json` 读取当前官方账号的配额余量（`C-1` 公开参数白名单、`C-3` 凭据零接触）。
pub fn fetchAgyUsage(binary: &Path, tier: Option<String>) -> Result<AccountQuota, AcpError> {
    let out = runQuickCommand(binary, &["usage", "--json"], usageTimeout).map_err(|err| {
        if err.kind() == std::io::ErrorKind::TimedOut {
            AcpError::timeout("读取 Antigravity 账号额度超时，请稍后重试")
        } else {
            AcpError::unavailable("ACP_USAGE_FAILED", format!("无法执行 agy usage：{err}"))
        }
    })?;
    if !out.success {
        let (code, message) = classifyAgyUsageError(&out.stderr, &out.stdout);
        tracing::warn!(code, "本机 agy usage 返回非零状态");
        return Err(match code {
            "ACP_AUTH_REQUIRED" => AcpError::authRequired(message),
            "AGY_USAGE_UNSUPPORTED" => AcpError::unavailable(code, message),
            _ => AcpError::badGateway(code, message),
        });
    }
    parseAgyUsageJson(&out.stdout, "acp:agy", tier).map_err(|msg| {
        let (code, fallback) = classifyAgyUsageError(&out.stderr, &out.stdout);
        tracing::warn!(code, "本机 agy usage 输出解析失败");
        if code == "ACP_AUTH_REQUIRED" {
            AcpError::authRequired(fallback)
        } else {
            AcpError::badGateway("ACP_USAGE_FAILED", msg)
        }
    })
}

/// 官方 Antigravity CLI 供应商：探测、白名单参数与额度查询沿用本文件的函数，ACP 协议与会话管理由中枢统一处理。
pub struct AgyVendor;

/// 注入 `coda-browser` 时经 ACP `_meta.antigravity.systemPrompt.append` 附加的静态策略（零动态字段，不破坏前缀缓存）：
/// 引导主会话把网页浏览/多步交互委派给 `Model: "flash"` 子代理（`gemini-4-hydrogen`）执行，避免重型主模型直接吞入大段 DOM 快照与截图；
/// 子代理自身直接调用 `coda-browser` 而不递归。
const agyBrowserDelegationAppend: &str = "When web browsing or interactive page inspection via the `coda-browser` MCP server (`browser` tool) is needed: if you are the main agent, delegate the browsing task using `invoke_subagent` with `TypeName: \"self\"`, `Role: \"Browser Operator\"`, and `Model: \"flash\"` (which runs on the fast `gemini-4-hydrogen` model), passing the target URL, goal, and any existing `browserSessionId`, and instructing the subagent to call `coda-browser` directly and return concise findings plus the `browserSessionId` (leave the browser open unless closing is requested). If you are already running as a delegated Browser Operator subagent, call the `coda-browser` `browser` tool directly and do NOT invoke another subagent. For a single quick `close` action, you may call `coda-browser` directly.";

impl AcpVendor for AgyVendor {
    fn id(&self) -> AcpVendorId {
        AcpVendorId::Agy
    }

    fn features(&self) -> VendorFeatures {
        VendorFeatures {
            replay: true,
            steering: true,
            modes: true,
            plan: true,
            elicit: true,
            fork: true,
            usage: true,
            auth: true,
            historyLog: false,
        }
    }

    fn probe(&self, settings: &AcpSettings) -> Result<VendorProbe, AcpError> {
        let binary = resolveAgyBinary(&settings.agyPath)?;
        let probed = probeAgy(&binary)?;
        Ok(VendorProbe {
            binary: probed.binary,
            version: probed.version,
            supported: true,
            verified: Vec::new(),
            supportsProcessPerSession: probed.supportsProcessPerSession,
        })
    }

    fn launch<'a>(
        &'a self,
        probe: &'a VendorProbe,
        settings: &'a AcpSettings,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LaunchSpec, AcpError>> {
        Box::pin(async move {
            // 工程连接启用官方公开参数 `--process-per-session`（按会话独立 worker，消除跨会话 MCP 命名冲突）；
            // 无目录控制连接（status / authenticate / listSessions / 历史回退探测）保持轻量单进程。
            let args = buildWorkspaceArgs(settings, cwd.is_some() && probe.supportsProcessPerSession);
            Ok(LaunchSpec {
                program: probe.binary.clone(),
                displayArgs: args.clone(),
                args,
                env: Vec::new(),
                cleanup: Vec::new(),
                ticket: None,
                workDir: None,
            })
        })
    }

    fn applyVendorSettings(&self, settings: &mut AcpSettings, patch: &AcpSettingsUpdateRequest) {
        if let Some(path) = &patch.agyPath {
            settings.agyPath = path.trim().to_owned();
        }
        if let Some(sandbox) = patch.sandbox {
            settings.sandbox = sandbox;
        }
    }

    fn sessionMeta(&self, mcpServers: &[Value]) -> Option<Value> {
        mcpServers
            .iter()
            .any(|item| item.get("name").and_then(Value::as_str) == Some("coda-browser"))
            .then(|| json!({ "antigravity": { "systemPrompt": { "append": agyBrowserDelegationAppend } } }))
    }

    fn configuredPath<'a>(&self, settings: &'a AcpSettings) -> &'a str {
        &settings.agyPath
    }

    fn previewArgs(&self, settings: &AcpSettings) -> Vec<String> {
        buildPublicArgs(settings)
    }

    fn restartsOn(&self, before: &AcpSettings, after: &AcpSettings) -> bool {
        after.agyPath != before.agyPath
            || after.sandbox != before.sandbox
            || after.fullAccess != before.fullAccess
    }

    fn fetchUsage(
        &self,
        settings: &AcpSettings,
        knownBinary: Option<PathBuf>,
        tier: Option<String>,
    ) -> Result<AccountQuota, AcpError> {
        let binary = match knownBinary {
            Some(path) if path.is_file() => path,
            _ => resolveAgyBinary(&settings.agyPath)?,
        };
        fetchAgyUsage(&binary, tier)
    }
}

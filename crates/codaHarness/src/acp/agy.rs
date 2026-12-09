//! 官方 Antigravity CLI（`agy`）探测与合规参数白名单构造（`C-1`、`C-2`、`C-3`、`C-6`）。

use super::AcpError;
use super::api::AcpSettings;
use super::process::runQuickCommand;
use crate::quota::{AccountQuota, classifyAgyUsageError, parseAgyUsageJson};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// ACP `initialize.clientInfo.name`：固定如实申报，严禁伪装白名单 IDE（`C-2`）。
pub const clientName: &str = "Coda Harness";

const probeTimeout: Duration = Duration::from_secs(6);
const usageTimeout: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
pub struct AgyProbe {
    pub binary: PathBuf,
    pub version: String,
}

/// 构造公开白名单参数（`C-1`、`C-6`）：只允许官方 ACP 文档公开参数。默认不附 `--dangerously-skip-permissions`，
/// 只有主人在权限菜单里明确开启「完全放行」并确认后（`A-D12`，设置项 `fullAccess`）才附上。
pub fn buildPublicArgs(settings: &AcpSettings) -> Vec<String> {
    let mut args = vec!["acp".to_owned()];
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

fn isExecutableFile(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// 定位用户本机安装的官方 `agy` 可执行文件（不打包、不分发）。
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

/// 运行 `agy --version` 与 `agy acp --help` 验证官方二进制与 ACP 子命令可用性。
pub fn probeAgy(binary: &Path) -> Result<AgyProbe, AcpError> {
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

    Ok(AgyProbe {
        binary: binary.to_path_buf(),
        version,
    })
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

//! 本机官方 Codex CLI（`codex`）探测与 `codex app-server --stdio` 启动描述构造。
//!
//! - 不打包、不修改 `codex` 二进制（主人可在内核管理里确认后由 Coda 代为运行官方安装），不读取 `~/.codex/auth.json` 等任何凭据文件。
//! - 版本校验采取宽容策略（仅确认 `--version` 与 `app-server --help` 可用，不锁死版本号）。
//! - 原生通道使用用户未改动的 `CODEX_HOME` / `config.toml`（仅追加 `-c analytics.enabled=false`）；
//! - Coda 模型桥通道追加 `-c model_provider="coda"` 与回环 `model_providers.coda.*`，令牌只经进程环境变量
//!   `CODA_CODEX_BRIDGE_TOKEN` 注入，同时设置 `shell_environment_policy.set.CODA_CODEX_BRIDGE_TOKEN=""`
//!   让 Codex 启动的子 shell 拿到空值（只加一个键，不覆盖用户自己的 `exclude` 与 `set`）。

use super::host::CodexBridgeTicket;
use crate::acp::{
    AcpError,
    agy::augmentedPathEnv,
    process::runQuickCommandEnv,
    vendor::{LaunchSpec, isExecutableFile},
};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const probeTimeout: Duration = Duration::from_secs(8);
const probeCacheTtl: Duration = Duration::from_secs(15);
pub(crate) const bridgeTokenEnv: &str = "CODA_CODEX_BRIDGE_TOKEN";

#[derive(Clone, Debug)]
pub struct CodexProbe {
    pub binary: PathBuf,
    pub version: String,
}

/// 补齐桌面 GUI 启动时可能缺失的平台目录（Linux 已由 `augmentedPathEnv` 委托 `coda_core::linuxEnv` 全量覆盖）。
fn extraSearchDirs() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        Vec::new()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut list = Vec::new();
        #[cfg(target_os = "macos")]
        {
            list.push(PathBuf::from("/usr/local/bin"));
            list.push(PathBuf::from("/opt/homebrew/bin"));
            if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                list.push(home.join(".npm-global").join("bin"));
                list.push(home.join(".local").join("bin"));
                list.push(home.join(".cargo").join("bin"));
                list.push(home.join(".bun").join("bin"));
            }
        }
        #[cfg(windows)]
        {
            if let Some(appData) = std::env::var_os("APPDATA").map(PathBuf::from) {
                list.push(appData.join("npm"));
            }
            if let Some(localAppData) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
                // 官方安装器的默认位置。
                list.push(localAppData.join("Programs").join("OpenAI").join("Codex").join("bin"));
                list.push(localAppData.join("Programs").join("codex"));
                list.push(localAppData.join("Programs").join("Codex"));
            }
            if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
                list.push(home.join(".local").join("bin"));
                list.push(home.join(".cargo").join("bin"));
                list.push(home.join(".bun").join("bin"));
            }
        }
        list
    }
}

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

fn childPath(binaryDir: Option<&Path>) -> String {
    let mut dirs = Vec::new();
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
        &["codex.exe", "codex.cmd", "codex.bat"]
    }
    #[cfg(not(windows))]
    {
        &["codex"]
    }
}

/// 定位用户本机安装的官方 `codex` 可执行文件。
pub fn resolveCodexBinary(configuredPath: &str) -> Result<PathBuf, AcpError> {
    let trimmed = configuredPath.trim();
    if !trimmed.is_empty() {
        let cleaned = coda_core::path::normalizeDirectoryInput(trimmed);
        let raw = PathBuf::from(&cleaned);
        if !raw.is_absolute() {
            return Err(AcpError::bad(
                "CODEX_PATH_INVALID",
                "自定义 codex 路径必须为绝对路径",
            ));
        }
        if !isExecutableFile(&raw) {
            return Err(AcpError::notFound(
                "CODEX_NOT_FOUND",
                format!("指定的 codex 可执行文件不存在或不可执行：{}", raw.display()),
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
        "CODEX_NOT_FOUND",
        "未在本机检测到 Codex CLI（codex），请先安装官方 Codex CLI 或在设置中指定其绝对路径",
    ))
}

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

/// Windows：优先直接运行 `.exe`；若定位到 npm 生成的 `codex.cmd` 垫片，解析出 `node.exe` 与 `codex.js` 以参数数组启动。
#[cfg(windows)]
fn launcherFor(binary: &Path) -> Result<Launcher, AcpError> {
    let isCmd = binary
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    if !isCmd {
        return Ok(Launcher {
            program: binary.to_path_buf(),
            leadArgs: Vec::new(),
        });
    }
    let dir = binary
        .parent()
        .ok_or_else(|| AcpError::notFound("CODEX_NOT_FOUND", "无法确定 codex.cmd 所在目录"))?;
    let binJs = dir
        .join("node_modules")
        .join("@openai")
        .join("codex")
        .join("bin")
        .join("codex.js");
    if binJs.is_file() {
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
                        "CODEX_NOT_FOUND",
                        "未在本机找到 node.exe，无法运行 npm 安装的 codex.cmd",
                    )
                })?
        };
        return Ok(Launcher {
            program: node,
            leadArgs: vec![binJs.to_string_lossy().into_owned()],
        });
    }
    Ok(Launcher {
        program: binary.to_path_buf(),
        leadArgs: Vec::new(),
    })
}

fn parseVersionLine(stdout: &str) -> String {
    let line = stdout
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("unknown");
    line.strip_prefix("codex-cli ")
        .or_else(|| line.strip_prefix("codex "))
        .unwrap_or(line)
        .trim()
        .to_owned()
}

static probeCache: parking_lot::Mutex<Option<(Instant, SystemTime, CodexProbe)>> =
    parking_lot::Mutex::new(None);

/// 安装或更新后丢弃探测缓存：npm 包里的文件时间固定，不能靠修改时间发现换了版本。
pub(crate) fn forgetProbe() {
    *probeCache.lock() = None;
}

/// 执行 `codex --version` 与 `codex app-server --help` 验证本机 CLI 可用且支持 `app-server`。
pub fn probeCodex(binary: &Path) -> Result<CodexProbe, AcpError> {
    // Bot 的中枢每轮重建。与 agy 一样仅复用同一可执行文件的成功探测，不缓存账号和模型。
    let cache = &probeCache;
    let modified = binary.metadata().and_then(|m| m.modified()).ok();
    if let Some((at, stamp, probe)) = cache.lock().as_ref()
        && probe.binary == binary
        && ((Some(*stamp) == modified && at.elapsed() < probeCacheTtl) || crate::acp::process::kernelHeld(binary))
    {
        return Ok(probe.clone());
    }
    let probe = verifyCodex(binary)?;
    if let Some(modified) = modified {
        *cache.lock() = Some((Instant::now(), modified, probe.clone()));
    }
    Ok(probe)
}

/// 直接试运行，不读也不写探测缓存（内核更新前检查临时目录里的新版本用）。
pub fn verifyCodex(binary: &Path) -> Result<CodexProbe, AcpError> {
    let launcher = launcherFor(binary)?;
    let env = [("PATH".to_owned(), childPath(binary.parent()))];

    let mut versionArgs: Vec<&str> = launcher.leadArgs.iter().map(String::as_str).collect();
    versionArgs.push("--version");
    let versionOut = runQuickCommandEnv(&launcher.program, &versionArgs, &env, probeTimeout)
        .map_err(|err| {
            AcpError::unavailable("CODEX_PROBE_FAILED", format!("无法执行 codex --version：{err}"))
        })?;
    if !versionOut.success {
        return Err(AcpError::unavailable(
            "CODEX_PROBE_FAILED",
            "codex --version 返回非零状态，请确认本机 Codex CLI 安装完整",
        ));
    }
    let version = parseVersionLine(&versionOut.stdout);

    let mut helpArgs: Vec<&str> = launcher.leadArgs.iter().map(String::as_str).collect();
    helpArgs.extend(["app-server", "--help"]);
    let helpOut = runQuickCommandEnv(&launcher.program, &helpArgs, &env, probeTimeout).map_err(
        |err| {
            AcpError::unavailable(
                "CODEX_UNSUPPORTED",
                format!("无法检查 codex app-server 能力：{err}"),
            )
        },
    )?;
    if !helpOut.success {
        return Err(AcpError::unavailable(
            "CODEX_UNSUPPORTED",
            format!("当前 codex（{version}）不支持 app-server 子命令，请升级 Codex CLI"),
        ));
    }

    let probe = CodexProbe {
        binary: binary.to_path_buf(),
        version,
    };
    Ok(probe)
}

fn tomlStringLiteral(raw: &str) -> String {
    serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".to_owned())
}

/// 原生通道启动描述：使用用户自身的 `~/.codex/config.toml` 与账号，只关闭遥测分析上报。
pub fn buildNativeLaunchSpec(binary: &Path) -> Result<LaunchSpec, AcpError> {
    let launcher = launcherFor(binary)?;
    let mut args = launcher.leadArgs;
    args.extend([
        "app-server".to_owned(),
        "--stdio".to_owned(),
        "-c".to_owned(),
        "analytics.enabled=false".to_owned(),
    ]);
    Ok(LaunchSpec {
        program: launcher.program,
        args,
        env: vec![("PATH".to_owned(), childPath(binary.parent()))],
        displayArgs: vec!["app-server".to_owned(), "--stdio".to_owned()],
        cleanup: Vec::new(),
        ticket: None,
        workDir: None,
    })
}

/// Coda 模型桥通道启动描述：指定 `model_provider="coda"` 指向本机回环 `/codex/v1` Responses 端点，
/// 运行令牌仅经环境变量传入，同时从子 shell 环境中排除该变量。
pub fn buildCodaLaunchSpec(
    binary: &Path,
    ticket: &CodexBridgeTicket,
) -> Result<LaunchSpec, AcpError> {
    let launcher = launcherFor(binary)?;
    let mut args = launcher.leadArgs;
    args.extend([
        "app-server".to_owned(),
        "--stdio".to_owned(),
        "-c".to_owned(),
        "analytics.enabled=false".to_owned(),
        "-c".to_owned(),
        "model_provider=\"coda\"".to_owned(),
        "-c".to_owned(),
        "model_providers.coda.name=\"Coda\"".to_owned(),
        "-c".to_owned(),
        format!("model_providers.coda.base_url={}", tomlStringLiteral(&ticket.baseUrl)),
        "-c".to_owned(),
        "model_providers.coda.wire_api=\"responses\"".to_owned(),
        "-c".to_owned(),
        format!("model_providers.coda.env_key={}", tomlStringLiteral(bridgeTokenEnv)),
        "-c".to_owned(),
        // 只往 `set` 表里加一个键把令牌置空：`-c` 对数组整体替换，写 `exclude` 会冲掉用户自己配置的排除名单。
        format!("shell_environment_policy.set.{bridgeTokenEnv}=\"\""),
    ]);
    Ok(LaunchSpec {
        program: launcher.program,
        args,
        env: vec![
            ("PATH".to_owned(), childPath(binary.parent())),
            (bridgeTokenEnv.to_owned(), ticket.token.to_string()),
        ],
        displayArgs: vec![
            "app-server".to_owned(),
            "--stdio".to_owned(),
            "-c".to_owned(),
            "model_provider=coda".to_owned(),
        ],
        cleanup: Vec::new(),
        ticket: Some(ticket.id.clone()),
        workDir: None,
    })
}

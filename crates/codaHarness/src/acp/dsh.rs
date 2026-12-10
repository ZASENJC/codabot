//! DeepSeek Harness（`dsh`）供应商：探测本机 npm 全局安装的 `dsh`、核对版本表并生成 `dsh --profile acp` 的启动描述
//! （设计 `docs/harnessDshDesign.md` §4.2～§4.3）。ACP 协议与会话管理仍由中枢统一处理，历史会话读日志见 `dshLog`。
//!
//! - 版本只认 [`supportedDshVersions`]：`dsh` 的内部格式（会话日志、权限预设、模型分组）随版本变化，未验证的版本不启动。
//! - 只追加 `DSH_TELEMETRY_DISABLED=1`；不传 `DSH_PERMISSION_MODE` / `DSH_USER_AGENT_SUFFIX`，不改 `DSH_HOME`，不读任何凭据文件。
//! - Windows 只认 npm 生成的标准 `dsh.cmd` 垫片，解析出 `node.exe` 与 `bin.js` 后以参数数组直接启动，不经 `cmd.exe`。

use super::AcpError;
use super::agy::augmentedPathEnv;
use super::api::AcpSettings;
use super::process::runQuickCommandEnv;
use super::vendor::{AcpVendor, AcpVendorId, BoxFuture, LaunchSpec, VendorFeatures, VendorProbe};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Coda 已验证的 `dsh` 版本，新在前；不在表内的版本中枢拒绝启动（`409 DSH_VERSION_UNSUPPORTED`）。
pub const supportedDshVersions: [&str; 2] = ["0.2.2-rc.5", "0.2.2-rc.4"];

const probeTimeout: Duration = Duration::from_secs(10);

/// 管理连接（没有工程目录）的空工作目录，位于 `<harnessDir>/dsh/control`。
const controlDirName: &str = "control";

/// 启动参数：固定用 `acp` 档位。
fn profileArgs() -> Vec<String> {
    vec!["--profile".to_owned(), "acp".to_owned()]
}

/// 补齐桌面 GUI 启动时可能缺失的 npm 全局目录。
fn extraSearchDirs() -> Vec<PathBuf> {
    let mut list = Vec::new();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        list.push(PathBuf::from("/usr/local/bin"));
        #[cfg(target_os = "macos")]
        list.push(PathBuf::from("/opt/homebrew/bin"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            list.push(home.join(".npm-global").join("bin"));
            list.push(home.join(".local").join("node").join("bin"));
            list.push(home.join(".local").join("bin"));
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

/// 运行 `dsh --version`（输出就是一行版本号，如 `0.2.2-rc.5`）。
fn probeVersion(binary: &Path) -> Result<String, AcpError> {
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

/// DeepSeek Harness 供应商。`harnessDir` 是 Coda 数据目录下的 `harness`，管理连接的空工作目录建在其下的 `dsh/control`。
pub struct DshVendor {
    harnessDir: PathBuf,
}

impl DshVendor {
    pub fn new(harnessDir: PathBuf) -> Self {
        Self { harnessDir }
    }

    fn controlDir(&self) -> PathBuf {
        self.harnessDir.join("dsh").join(controlDirName)
    }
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
                cleanup: Vec::new(),
                ticket: None,
                workDir,
            })
        })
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

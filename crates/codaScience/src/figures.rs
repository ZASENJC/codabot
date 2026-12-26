use crate::{
    error::{ScienceError, ScienceResult},
    process::{applySanitizedBaseEnv, maxProcessOutputBytes, runSupervisedProcess},
    workspace::{
        ensureWorkspaceDirs, isSymlinkMeta, maxJsonReadBytes, maxWorkspaceReadBytes, nowIsoUtc,
        readWorkspaceBytes, readWorkspaceText, removeWorkspaceDir, requireValidProjectManifest,
        resolveExistingDirectory, resolveSafeWorkspacePath, sanitizeSlug, sha256Hex,
        validateRelativeSegments, validateSlug, writeWorkspaceBytes, writeWorkspaceText,
    },
};
use coda_core::storage::WriteMode;
use regex::Regex;
use serde::{Deserialize, Serialize};
use similar::TextDiff;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const defaultFigureTimeoutSecs: u64 = 60;
const maxFigureTimeoutSecs: u64 = 180;
const maxInputSnapshotBytes: u64 = 5 * 1024 * 1024;
const maxScriptBytes: usize = 1024 * 1024;

static pythonImportRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:import|from)\s+([A-Za-z_][A-Za-z0-9_]*)").expect("static py import regex")
});
static rLibraryRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:library|require)\(\s*["']?([A-Za-z0-9_.]+)["']?"#).expect("static r lib regex")
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FigureLanguage {
    Python,
    R,
}

impl FigureLanguage {
    pub fn asStr(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::R => "r",
        }
    }

    pub fn fromStr(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "python" | "py" => Some(Self::Python),
            "r" => Some(Self::R),
            _ => None,
        }
    }

    pub fn scriptFileName(self) -> &'static str {
        match self {
            Self::Python => "script.py",
            Self::R => "script.r",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DataIntegrityState {
    Verified,
    Modified,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureInputRecord {
    pub relPath: String,
    pub sizeBytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub snapshotRelPath: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureInputCheck {
    pub relPath: String,
    pub expectedSha256: String,
    pub currentSha256: Option<String>,
    pub dataIntegrity: DataIntegrityState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureEnvFingerprint {
    pub interpreterPath: String,
    pub interpreterVersion: String,
    #[serde(default)]
    pub uvLockSha256: Option<String>,
    #[serde(default)]
    pub packages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureArtifacts {
    #[serde(default)]
    pub svgRelPath: Option<String>,
    #[serde(default)]
    pub pdfRelPath: Option<String>,
    #[serde(default)]
    pub pngRelPath: Option<String>,
    #[serde(default)]
    pub extraRelPaths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureVersionRecord {
    pub version: String,
    pub language: FigureLanguage,
    pub scriptRelPath: String,
    #[serde(default)]
    pub derivedFrom: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub sessionId: Option<String>,
    #[serde(default)]
    pub entryId: Option<String>,
    #[serde(default)]
    pub inputFiles: Vec<FigureInputRecord>,
    pub environment: FigureEnvFingerprint,
    pub artifacts: FigureArtifacts,
    #[serde(default)]
    pub diffFromPrevious: Option<String>,
    pub exitCode: Option<i32>,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    pub createdAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureManifest {
    pub figId: String,
    pub title: String,
    pub currentVersion: String,
    #[serde(default)]
    pub versions: Vec<FigureVersionRecord>,
    pub createdAt: String,
    pub updatedAt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunScienceFigureRequest {
    pub figId: String,
    #[serde(default)]
    pub title: Option<String>,
    pub language: FigureLanguage,
    pub script: String,
    #[serde(default)]
    pub inputFiles: Vec<String>,
    #[serde(default = "defaultSnapshotInputs")]
    pub snapshotInputs: bool,
    #[serde(default)]
    pub timeoutSecs: Option<u64>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub sessionId: Option<String>,
    #[serde(default)]
    pub entryId: Option<String>,
    #[serde(default)]
    pub derivedFrom: Option<String>,
}

fn defaultSnapshotInputs() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FigureInspectResponse {
    pub manifest: FigureManifest,
    pub inspectedVersion: FigureVersionRecord,
    pub dataIntegrity: DataIntegrityState,
    pub inputChecks: Vec<FigureInputCheck>,
    pub script: String,
    #[serde(default)]
    pub unifiedDiff: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RollbackMode {
    Pointer,
    Rerun,
}

impl RollbackMode {
    pub fn fromStr(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pointer" => Some(Self::Pointer),
            "rerun" => Some(Self::Rerun),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RollbackFigureRequest {
    pub figId: String,
    pub targetVersion: String,
    pub mode: RollbackMode,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub sessionId: Option<String>,
    #[serde(default)]
    pub entryId: Option<String>,
    #[serde(default)]
    pub timeoutSecs: Option<u64>,
}

fn validateFigId(figId: &str) -> ScienceResult<String> {
    let trimmed = figId.trim();
    validateSlug(trimmed, "figId")?;
    Ok(trimmed.to_owned())
}

pub fn validateVersionTag(version: &str) -> ScienceResult<()> {
    let valid = version.starts_with('v')
        && version.len() >= 4
        && version[1..].bytes().all(|b| b.is_ascii_digit());
    if !valid {
        return Err(ScienceError::bad(format!("版本号格式无效：{version}")));
    }
    Ok(())
}

fn nextFigureVersionNumber(figDir: &Path, existing: Option<&FigureManifest>) -> u32 {
    let mut maxNum = 0u32;
    if let Some(m) = existing {
        for v in &m.versions {
            if let Some(num) = v.version.strip_prefix('v').and_then(|s| s.parse::<u32>().ok()) {
                maxNum = maxNum.max(num);
            }
        }
    }
    if let Ok(rd) = fs::read_dir(figDir) {
        for entry in rd.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && let Some(num) = name.strip_prefix('v').and_then(|s| s.parse::<u32>().ok())
            {
                maxNum = maxNum.max(num);
            }
        }
    }
    maxNum.saturating_add(1)
}

fn isInsideDir(candidate: &Path, root: &Path, canonRoot: &Path) -> bool {
    if coda_core::path::isSameOrWithinPath(root, candidate)
        || coda_core::path::isSameOrWithinPath(canonRoot, candidate)
    {
        return true;
    }
    if let Ok(canonCand) = coda_core::path::canonicalizePath(candidate) {
        return coda_core::path::isSameOrWithinPath(canonRoot, &canonCand)
            || coda_core::path::isSameOrWithinPath(root, &canonCand);
    }
    false
}

/// 子进程 `PATH`：所选解释器所在目录放在最前（conda 等解释器要用同目录的 DLL 与辅助程序），
/// 其余为排除工作区内部目录后的进程 `PATH`（Linux 桌面启动器下补全常见用户工具目录）。
fn filteredSystemPath(workspace: &Path, exe: &Path) -> Option<std::ffi::OsString> {
    #[cfg(target_os = "linux")]
    let pathEnv = coda_core::linuxEnv::augmentedPath(None);
    #[cfg(not(target_os = "linux"))]
    let pathEnv = std::env::var_os("PATH").unwrap_or_default();
    let canonRoot =
        coda_core::path::canonicalizePath(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let isSafe = |dir: &Path| dir.is_absolute() && !isInsideDir(dir, workspace, &canonRoot);
    let head: Vec<PathBuf> = exe
        .parent()
        .filter(|dir| isSafe(dir))
        .map(Path::to_path_buf)
        .into_iter()
        .collect();
    let rest = std::env::split_paths(&pathEnv).filter(|dir| isSafe(dir) && !head.contains(dir));
    std::env::join_paths(head.iter().cloned().chain(rest)).ok()
}

fn applyIsolatedFigureEnv(cmd: &mut Command, workspace: &Path, scratchDir: &Path, exe: &Path) {
    applySanitizedBaseEnv(cmd);
    if let Some(safePath) = filteredSystemPath(workspace, exe) {
        cmd.env("PATH", safePath);
    } else {
        cmd.env_remove("PATH");
    }
    // Windows 的用户级包库由这两个变量定位（Python `pip install --user` 在 %APPDATA%\Python，R 在 %LOCALAPPDATA%\R\win-library）。
    #[cfg(windows)]
    for key in ["APPDATA", "LOCALAPPDATA"] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    // Linux 透传字体配置、XDG 数据目录与科学计算共享库路径，并在 Flatpak 沙箱下剥离 `/app/lib`。
    #[cfg(target_os = "linux")]
    {
        for key in [
            "FONTCONFIG_FILE",
            "FONTCONFIG_PATH",
            "XDG_DATA_HOME",
            "XDG_DATA_DIRS",
            "LD_LIBRARY_PATH",
        ] {
            if let Some(val) = std::env::var_os(key)
                && !val.is_empty()
            {
                cmd.env(key, val);
            }
        }
        coda_core::linuxEnv::stripFlatpakLibraryPath(cmd);
    }
    cmd.env("TMPDIR", scratchDir)
        .env("TEMP", scratchDir)
        .env("TMP", scratchDir)
        .env("MPLCONFIGDIR", scratchDir)
        .env("XDG_CACHE_HOME", scratchDir)
        .env("PYTHONPYCACHEPREFIX", scratchDir)
        .env("PYTHONSAFEPATH", "1")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("MPLBACKEND", "Agg");
}

/// 已用 `--version` 实测能运行的绘图解释器。
struct Interpreter {
    exe: PathBuf,
    /// 脚本路径之前的启动参数：`py` 启动器的 `-3` 与 R 的启动文件隔离参数。
    prefixArgs: Vec<String>,
    /// `--version` 输出首行，直接复用为环境指纹。
    version: String,
}

const interpreterProbeTimeout: Duration = Duration::from_secs(10);
const condaRootNames: [&str; 4] = ["miniforge3", "mambaforge", "miniconda3", "anaconda3"];

/// 按序实测候选解释器，取第一个能运行的，跳过 Microsoft Store 占位壳（退出码 9009）、坏掉的 shim 与 Python 2。
// ACT: 只覆盖进程 `PATH` 与各平台常见安装位置（python.org 安装包与 `py` 启动器、Homebrew、CRAN R、conda / Miniforge
// 默认根目录、`~/.local/bin`，以及 Linux 经 `coda_core::linuxEnv::userSearchDirs()` 补全的 pyenv / mise / asdf / uv / Linuxbrew 目录），
// 不展开交互式 shell 初始化，也不认自定义安装目录与 conda 非 base 环境；
// macOS 未装命令行工具时探测 `/usr/bin/python3` 会像终端里一样弹出安装提示。以后可加设置项让用户指定解释器路径。
async fn resolveInterpreter(
    workspace: &Path,
    lang: FigureLanguage,
    scratchDir: &Path,
    cancel: &CancellationToken,
) -> ScienceResult<Interpreter> {
    for (exe, launcherArgs) in interpreterCandidates(workspace, lang) {
        let mut cmd = Command::new(&exe);
        applyIsolatedFigureEnv(&mut cmd, workspace, scratchDir, &exe);
        cmd.args(&launcherArgs).arg("--version");
        let probe = runSupervisedProcess(cmd, interpreterProbeTimeout, 8192, cancel).await;
        if cancel.is_cancelled() {
            return Err(ScienceError::cancelled());
        }
        let Ok(out) = probe else { continue };
        let text = if out.stdout.trim().is_empty() {
            &out.stderr
        } else {
            &out.stdout
        };
        let version = text
            .trim()
            .lines()
            .next()
            .unwrap_or("unknown")
            .trim()
            .to_owned();
        if !out.status.success()
            || (lang == FigureLanguage::Python && !version.starts_with("Python 3"))
        {
            continue;
        }
        let mut prefixArgs = launcherArgs;
        if lang == FigureLanguage::R {
            prefixArgs.extend(
                [
                    "--no-save",
                    "--no-restore",
                    "--no-init-file",
                    "--no-site-file",
                ]
                .map(str::to_owned),
            );
        }
        return Ok(Interpreter {
            exe,
            prefixArgs,
            version,
        });
    }
    let (what, searched, advice) = interpreterHints(lang);
    Err(ScienceError::unavailable(format!(
        "未找到可运行的 {what}。已查找：{searched}。{advice}"
    )))
}

/// 候选解释器（可执行文件与启动参数）按优先级排列，已排除不存在的文件与工作区内部路径。
fn interpreterCandidates(workspace: &Path, lang: FigureLanguage) -> Vec<(PathBuf, Vec<String>)> {
    let names: &[&str] = match lang {
        FigureLanguage::Python => &["python3", "python"],
        FigureLanguage::R => &["Rscript"],
    };
    let dirs = searchDirs();
    let mut list: Vec<(PathBuf, Vec<String>)> = dirs
        .iter()
        .flat_map(|dir| {
            names.iter().map(move |name| {
                (
                    dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
                    Vec::new(),
                )
            })
        })
        .collect();
    // py 启动器按注册表找 python.org 安装（含自定义目录），放在最后兜底。
    #[cfg(windows)]
    {
        if lang == FigureLanguage::Python {
            let envDir = |key: &str| std::env::var_os(key).map(PathBuf::from);
            let launcherDirs = dirs.iter().cloned().chain(envDir("WINDIR")).chain(
                envDir("LOCALAPPDATA")
                    .map(|dir| dir.join("Programs").join("Python").join("Launcher")),
            );
            list.extend(launcherDirs.map(|dir| (dir.join("py.exe"), vec!["-3".to_owned()])));
        }
    }
    let canonRoot =
        coda_core::path::canonicalizePath(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let mut seen = HashSet::new();
    list.retain(|(exe, args)| {
        let key = format!("{}\0{}", exe.display(), args.join(" "));
        exe.is_absolute()
            && exe.is_file()
            && !isInsideDir(exe, workspace, &canonRoot)
            && seen.insert(if cfg!(windows) {
                key.to_lowercase()
            } else {
                key
            })
    });
    list
}

/// 进程 `PATH` 中的绝对目录，再补上平台常见安装目录：插在第一个系统目录之前，贴近终端登录 shell 的顺序
/// （从 Dock / Finder 启动的 macOS 进程 `PATH` 只有系统目录）；Windows 没有这类系统目录，补在末尾。
fn searchDirs() -> Vec<PathBuf> {
    let pathEnv = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&pathEnv)
        .filter(|dir| dir.is_absolute())
        .collect();
    let extras: Vec<PathBuf> = extraSearchDirs()
        .into_iter()
        .filter(|dir| !dirs.contains(dir))
        .collect();
    let systemDirs = ["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(Path::new);
    let at = dirs
        .iter()
        .position(|dir| systemDirs.contains(&dir.as_path()))
        .unwrap_or(dirs.len());
    dirs.splice(at..at, extras);
    dirs
}

#[cfg(target_os = "linux")]
fn extraSearchDirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut list = Vec::new();
    let mut pushUnique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && !list.contains(&dir) {
            list.push(dir);
        }
    };
    // conda / Miniforge base：终端里由 `conda init` 放在 `PATH` 最前。
    for base in home.iter().cloned().chain([PathBuf::from("/opt")]) {
        for name in condaRootNames {
            pushUnique(base.join(name).join("bin"));
        }
    }
    for dir in coda_core::linuxEnv::userSearchDirs() {
        pushUnique(dir);
    }
    if let Some(dir) = home {
        pushUnique(dir.join(".local").join("bin"));
    }
    list
}

#[cfg(all(unix, not(target_os = "linux")))]
fn extraSearchDirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut list = Vec::new();
    // conda / Miniforge base：终端里由 `conda init` 放在 `PATH` 最前。
    for base in home.iter().cloned().chain([PathBuf::from("/opt")]) {
        list.extend(condaRootNames.map(|name| base.join(name).join("bin")));
    }
    #[cfg(target_os = "macos")]
    list.extend(
        [
            "/Library/Frameworks/Python.framework/Versions/Current/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/Library/Frameworks/R.framework/Resources/bin",
        ]
        .map(PathBuf::from),
    );
    list.extend(home.map(|dir| dir.join(".local").join("bin")));
    list
}

#[cfg(windows)]
fn extraSearchDirs() -> Vec<PathBuf> {
    let envDir = |key: &str| std::env::var_os(key).map(PathBuf::from);
    let mut list = Vec::new();
    // python.org 安装包默认不加 `PATH`：每用户与全体用户两处，高版本在前。
    if let Some(dir) = envDir("LOCALAPPDATA") {
        list.extend(versionedDirs(
            &dir.join("Programs").join("Python"),
            "Python3",
        ));
    }
    if let Some(dir) = envDir("ProgramFiles") {
        list.extend(versionedDirs(&dir, "Python3"));
    }
    // conda / Miniforge base 的 python.exe 在根目录下。
    for base in [envDir("USERPROFILE"), envDir("ProgramData")]
        .into_iter()
        .flatten()
    {
        list.extend(condaRootNames.map(|name| base.join(name)));
    }
    // CRAN R 安装包从不加 `PATH`：全体用户与每用户两处，各版本的 bin 与 bin\x64，高版本在前。
    let rBases = [
        envDir("ProgramFiles"),
        envDir("LOCALAPPDATA").map(|dir| dir.join("Programs")),
    ];
    for base in rBases.into_iter().flatten() {
        for dir in versionedDirs(&base.join("R"), "R-") {
            list.push(dir.join("bin"));
            list.push(dir.join("bin").join("x64"));
        }
    }
    list
}

#[cfg(not(any(unix, windows)))]
fn extraSearchDirs() -> Vec<PathBuf> {
    Vec::new()
}

/// `parent` 下以 `prefix` 开头的子目录，按名称里的数字版本从高到低（`Python313` 在 `Python39` 前，`R-4.10.0` 在 `R-4.9.3` 前）。
#[cfg(windows)]
fn versionedDirs(parent: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut found: Vec<(Vec<u64>, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
                return None;
            }
            let version: Vec<u64> = name[prefix.len()..]
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|part| part.parse().ok())
                .collect();
            Some((version, entry.path()))
        })
        .collect();
    found.sort();
    found.reverse();
    found.into_iter().map(|(_, dir)| dir).collect()
}

/// 找不到解释器时的说明：解释器名称、已查找的位置类别与安装建议。
#[cfg(windows)]
fn interpreterHints(lang: FigureLanguage) -> (&'static str, &'static str, &'static str) {
    match lang {
        FigureLanguage::Python => (
            "Python 3 解释器",
            "系统 PATH 中的 python3.exe / python.exe（已跳过 Microsoft Store 占位程序等无法运行的候选）、%LOCALAPPDATA%\\Programs\\Python 与 %ProgramFiles% 下的 Python3*、用户目录与 %ProgramData% 下的 Miniforge / Miniconda / Anaconda，以及 py 启动器（py -3）",
            "可从 python.org 安装 Python 3 或安装 Miniforge，再在同一环境中安装 matplotlib 等绘图库；装在其他位置时请把 python.exe 所在目录加入系统 PATH 后重启 Coda",
        ),
        FigureLanguage::R => (
            "Rscript",
            "系统 PATH，以及 %ProgramFiles%\\R 与 %LOCALAPPDATA%\\Programs\\R 下各版本的 bin 与 bin\\x64",
            "可从 CRAN 安装 R，再安装 ggplot2 等绘图包；装在其他位置时请把 Rscript.exe 所在目录加入系统 PATH 后重启 Coda",
        ),
    }
}

#[cfg(target_os = "macos")]
fn interpreterHints(lang: FigureLanguage) -> (&'static str, &'static str, &'static str) {
    match lang {
        FigureLanguage::Python => (
            "Python 3 解释器",
            "系统 PATH、Homebrew（/opt/homebrew/bin、/usr/local/bin）、python.org 安装包（/Library/Frameworks/Python.framework）、用户目录与 /opt 下的 Miniforge / Miniconda / Anaconda，以及 ~/.local/bin",
            "可用 Homebrew（brew install python）、python.org 安装包或 Miniforge 安装 Python 3，再在同一环境中安装 matplotlib 等绘图库；装在其他位置时可把解释器链接到上述任一目录",
        ),
        FigureLanguage::R => (
            "Rscript",
            "系统 PATH、Homebrew（/opt/homebrew/bin、/usr/local/bin）、CRAN 安装包（/Library/Frameworks/R.framework）与常见 conda 目录",
            "可从 CRAN 下载 R 安装包或用 brew install r 安装，再安装 ggplot2 等绘图包",
        ),
    }
}

#[cfg(target_os = "linux")]
fn interpreterHints(lang: FigureLanguage) -> (&'static str, &'static str, &'static str) {
    match lang {
        FigureLanguage::Python => (
            "Python 3 解释器",
            "系统 PATH、~/.local/bin、pyenv / mise / asdf / uv Python 目录、/home/linuxbrew/.linuxbrew/bin、/usr/local/bin，以及用户目录与 /opt 下的 Miniforge / Miniconda / Anaconda",
            "可用系统包管理器（如 apt install python3-matplotlib）、uv 或 Miniforge 安装 Python 3 与 matplotlib 等绘图库；装在其他位置时请把所在目录加入登录会话的 PATH 后重启 Coda",
        ),
        FigureLanguage::R => (
            "Rscript",
            "系统 PATH、~/.local/bin、/home/linuxbrew/.linuxbrew/bin、/usr/local/bin 与常见 conda 目录",
            "可用系统包管理器（如 apt install r-base）安装 R，再安装 ggplot2 等绘图包",
        ),
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn interpreterHints(lang: FigureLanguage) -> (&'static str, &'static str, &'static str) {
    match lang {
        FigureLanguage::Python => (
            "Python 3 解释器",
            "系统 PATH、~/.local/bin，以及用户目录与 /opt 下的 Miniforge / Miniconda / Anaconda",
            "可用系统包管理器（如 apt install python3-matplotlib）或 Miniforge 安装 Python 3 与 matplotlib 等绘图库；装在其他位置时请把所在目录加入登录会话的 PATH 后重启 Coda",
        ),
        FigureLanguage::R => (
            "Rscript",
            "系统 PATH、~/.local/bin 与常见 conda 目录",
            "可用系统包管理器（如 apt install r-base）安装 R，再安装 ggplot2 等绘图包",
        ),
    }
}

async fn collectEnvFingerprint(
    workspace: &Path,
    lang: FigureLanguage,
    interpreter: &Interpreter,
    script: &str,
    scratchDir: &Path,
    cancel: &CancellationToken,
) -> FigureEnvFingerprint {
    let uvLockSha256 = readWorkspaceBytes(workspace, "uv.lock", 16 * 1024 * 1024)
        .ok()
        .map(|b| sha256Hex(&b));
    let Interpreter {
        exe,
        prefixArgs,
        version,
    } = interpreter;

    let mut pkgList = Vec::new();
    match lang {
        FigureLanguage::Python => {
            let mut mods: Vec<String> = pythonImportRegex
                .captures_iter(script)
                .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
                .collect();
            mods.sort();
            mods.dedup();
            if !mods.is_empty() {
                let probeCode = format!(
                    "import importlib.metadata as m\nfor n in {:?}:\n    try:\n        print(f'{{n}}=={{m.version(n)}}')\n    except Exception:\n        pass",
                    mods
                );
                let mut pkgCmd = Command::new(exe);
                applyIsolatedFigureEnv(&mut pkgCmd, workspace, scratchDir, exe);
                for a in prefixArgs {
                    pkgCmd.arg(a);
                }
                pkgCmd.arg("-c").arg(&probeCode);
                if let Ok(out) =
                    runSupervisedProcess(pkgCmd, Duration::from_secs(10), 16 * 1024, cancel).await
                    && out.status.success()
                {
                    pkgList = out
                        .stdout
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
            }
            if pkgList.is_empty() {
                pkgList = mods;
            }
        }
        FigureLanguage::R => {
            let mut mods: Vec<String> = rLibraryRegex
                .captures_iter(script)
                .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
                .collect();
            mods.sort();
            mods.dedup();
            if !mods.is_empty() {
                let probeCode = format!(
                    "for (p in c({})) {{ v <- tryCatch(as.character(packageVersion(p)), error=function(e) ''); if (nzchar(v)) cat(paste0(p, '==', v, '\\n')) }}",
                    mods.iter()
                        .map(|m| format!("'{}'", m.replace('\'', "")))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                let mut pkgCmd = Command::new(exe);
                applyIsolatedFigureEnv(&mut pkgCmd, workspace, scratchDir, exe);
                for a in prefixArgs {
                    pkgCmd.arg(a);
                }
                pkgCmd.arg("-e").arg(&probeCode);
                if let Ok(out) =
                    runSupervisedProcess(pkgCmd, Duration::from_secs(10), 16 * 1024, cancel).await
                    && out.status.success()
                {
                    pkgList = out
                        .stdout
                        .lines()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
            }
            if pkgList.is_empty() {
                pkgList = mods;
            }
        }
    }

    FigureEnvFingerprint {
        interpreterPath: exe.to_string_lossy().into_owned(),
        interpreterVersion: version.clone(),
        uvLockSha256,
        packages: pkgList,
    }
}

fn collectVersionArtifacts(root: &Path, figId: &str, versionTag: &str) -> FigureArtifacts {
    let verDirRel = format!("figures/{figId}/{versionTag}");
    let verDir = root.join("figures").join(figId).join(versionTag);
    let mut svgRelPath = None;
    let mut pdfRelPath = None;
    let mut pngRelPath = None;
    let mut extraRelPaths = Vec::new();

    if let Ok(rd) = fs::read_dir(&verDir) {
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let meta = fs::symlink_metadata(&path).ok()?;
                if isSymlinkMeta(&meta) || !meta.is_file() {
                    return None;
                }
                e.file_name().to_str().map(str::to_owned)
            })
            .collect();
        names.sort();
        for name in names {
            if name == "script.py" || name == "script.r" {
                continue;
            }
            let rel = format!("{verDirRel}/{name}");
            let lower = name.to_ascii_lowercase();
            if lower == "output.svg" || (svgRelPath.is_none() && lower.ends_with(".svg")) {
                svgRelPath = Some(rel);
            } else if lower == "output.pdf" || (pdfRelPath.is_none() && lower.ends_with(".pdf")) {
                pdfRelPath = Some(rel);
            } else if lower == "preview.png" || (pngRelPath.is_none() && lower.ends_with(".png")) {
                pngRelPath = Some(rel);
            } else if lower.ends_with(".svg") || lower.ends_with(".pdf") || lower.ends_with(".png")
            {
                extraRelPaths.push(rel);
            }
        }
    }

    FigureArtifacts {
        svgRelPath,
        pdfRelPath,
        pngRelPath,
        extraRelPaths,
    }
}

pub fn computeUnifiedDiff(
    oldLabel: &str,
    oldText: &str,
    newLabel: &str,
    newText: &str,
) -> String {
    TextDiff::from_lines(oldText, newText)
        .unified_diff()
        .context_radius(3)
        .header(oldLabel, newLabel)
        .to_string()
}

pub async fn runScienceFigure(
    workspace: &Path,
    clientId: Option<&str>,
    request: RunScienceFigureRequest,
    cancel: &CancellationToken,
) -> ScienceResult<FigureVersionRecord> {
    let root = resolveExistingDirectory(workspace)?;
    let _ = requireValidProjectManifest(&root)?;
    let figId = validateFigId(&request.figId)?;
    if request.script.trim().is_empty() || request.script.len() > maxScriptBytes {
        return Err(ScienceError::bad("绘图脚本不能为空且不得超过 1 MiB"));
    }

    let timeoutSecs = request
        .timeoutSecs
        .unwrap_or(defaultFigureTimeoutSecs)
        .clamp(1, maxFigureTimeoutSecs);

    // 1. 校验并锁定所有输入源数据文件哈希
    let mut seenInputs = HashSet::new();
    let mut inputRecords = Vec::with_capacity(request.inputFiles.len());
    let mut inputBytesForSnapshot: Vec<(String, Vec<u8>)> = Vec::new();
    for rawRel in &request.inputFiles {
        let parts = validateRelativeSegments(rawRel)?;
        let normRel = parts.join("/");
        if !seenInputs.insert(normRel.clone()) {
            continue;
        }
        let absPath = resolveSafeWorkspacePath(&root, &normRel, false)?;
        let meta = fs::symlink_metadata(&absPath)?;
        if isSymlinkMeta(&meta) || !meta.is_file() {
            return Err(ScienceError::bad(format!("输入数据不是常规文件：{normRel}")));
        }
        let bytes = readWorkspaceBytes(&root, &normRel, maxWorkspaceReadBytes)?;
        let sha256 = sha256Hex(&bytes);
        let mut snapshotRelPath = None;
        if request.snapshotInputs && meta.len() <= maxInputSnapshotBytes {
            let idx = inputBytesForSnapshot.len();
            let safeName = sanitizeSlug(&normRel, "input", 64);
            let ext = Path::new(&normRel)
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or("dat");
            let snapName = format!("{idx:02}-{safeName}.{ext}");
            snapshotRelPath = Some(snapName.clone());
            inputBytesForSnapshot.push((snapName, bytes));
        }
        inputRecords.push(FigureInputRecord {
            relPath: normRel,
            sizeBytes: meta.len(),
            sha256,
            snapshotRelPath,
        });
    }

    // 先解析并实测解释器，找不到时不留下只有脚本的空版本目录
    let scratchTempDir = tempfile::Builder::new()
        .prefix("coda-science-fig-")
        .tempdir()
        .map_err(|err| ScienceError::internal(format!("创建隔离临时目录失败：{err}")))?;
    let interpreter =
        resolveInterpreter(&root, request.language, scratchTempDir.path(), cancel).await?;

    // 2. 读取既有 manifest 并分配只增版本号 vNNN
    let manifestRel = format!("figures/{figId}/manifest.json");
    let existingManifest: Option<FigureManifest> =
        match readWorkspaceText(&root, &manifestRel, maxJsonReadBytes) {
            Ok(raw) => Some(serde_json::from_str(&raw)?),
            Err(err) if err.code == "NOT_FOUND" => None,
            Err(err) => return Err(err),
        };
    let figDir = root.join("figures").join(&figId);
    let nextNum = nextFigureVersionNumber(&figDir, existingManifest.as_ref());
    let versionTag = format!("v{nextNum:03}");
    let versionRelDir = format!("figures/{figId}/{versionTag}");
    ensureWorkspaceDirs(&root, clientId, &[&versionRelDir])?;

    let scriptRelPath = format!("{versionRelDir}/{}", request.language.scriptFileName());
    writeWorkspaceText(
        &root,
        clientId,
        &scriptRelPath,
        &request.script,
        WriteMode::Exclusive,
        None,
    )?;

    if !inputBytesForSnapshot.is_empty() {
        let inputsDirRel = format!("{versionRelDir}/inputs");
        ensureWorkspaceDirs(&root, clientId, &[&inputsDirRel])?;
        for (snapName, bytes) in inputBytesForSnapshot {
            let snapRel = format!("{inputsDirRel}/{snapName}");
            writeWorkspaceBytes(&root, clientId, &snapRel, &bytes, WriteMode::Exclusive, None)?;
        }
    }

    // 3. 受监管隔离子进程执行绘图脚本
    // ACT: 绘图脚本安全边界由四层共同保障：(1) 宿主 `reviewToolCall()` 授权审查；
    // (2) 只从排除工作区内部路径的系统 `PATH` 与平台常见安装位置解析并实测解释器，拒绝执行工作区内部可执行文件或 `uv run`；
    // (3) 受监督进程组 / Windows Job Object 超时强杀（macOS 上 `RLIMIT_AS` 会破坏 dyld/numpy 映射，故不加 `RLIMIT_AS`）；
    // (4) 独立 `TempDir` 隔离临时/缓存目录并启用 `PYTHONSAFEPATH=1` 与 R `--no-init-file`/`--no-site-file` 隔离，同时保留用户级包库路径。
    let absVersionDir = root.join("figures").join(&figId).join(&versionTag);
    let absScriptPath = absVersionDir.join(request.language.scriptFileName());

    let mut cmd = Command::new(&interpreter.exe);
    applyIsolatedFigureEnv(&mut cmd, &root, scratchTempDir.path(), &interpreter.exe);
    cmd.current_dir(&root)
        .env("CODA_SCIENCE_WORKSPACE", &root)
        .env("CODA_SCIENCE_OUTPUT_DIR", &absVersionDir)
        .env("CODA_SCIENCE_FIGURE_ID", &figId)
        .env("CODA_SCIENCE_FIGURE_VERSION", &versionTag);
    for arg in &interpreter.prefixArgs {
        cmd.arg(arg);
    }
    cmd.arg(&absScriptPath);

    let output = match runSupervisedProcess(
        cmd,
        Duration::from_secs(timeoutSecs),
        maxProcessOutputBytes,
        cancel,
    )
    .await
    {
        Ok(out) => out,
        Err(err) => {
            let _ = removeWorkspaceDir(&root, clientId, &versionRelDir);
            return Err(err);
        }
    };

    if !output.status.success() {
        let _ = removeWorkspaceDir(&root, clientId, &versionRelDir);
        return Err(ScienceError::bad(format!(
            "绘图脚本执行失败（退出码 {:?}）：{}",
            output.status.code(),
            output.stderr.trim()
        )));
    }

    let artifacts = collectVersionArtifacts(&root, &figId, &versionTag);
    if artifacts.svgRelPath.is_none()
        && artifacts.pdfRelPath.is_none()
        && artifacts.pngRelPath.is_none()
        && artifacts.extraRelPaths.is_empty()
    {
        let _ = removeWorkspaceDir(&root, clientId, &versionRelDir);
        return Err(ScienceError::bad(format!(
            "绘图脚本执行成功但未在 CODA_SCIENCE_OUTPUT_DIR（{versionRelDir}）产出任何图像文件（output.svg / output.pdf / preview.png）"
        )));
    }

    let environment = collectEnvFingerprint(
        &root,
        request.language,
        &interpreter,
        &request.script,
        scratchTempDir.path(),
        cancel,
    )
    .await;
    drop(scratchTempDir);

    // 4. 计算与上一版本的只读统一 diff
    let prevVersion = existingManifest
        .as_ref()
        .and_then(|m| {
            m.versions
                .iter()
                .find(|v| v.version == m.currentVersion)
                .or_else(|| m.versions.last())
        });
    let diffFromPrevious = prevVersion.and_then(|prev| {
        readWorkspaceText(&root, &prev.scriptRelPath, maxScriptBytes)
            .ok()
            .map(|oldScript| {
                computeUnifiedDiff(
                    &format!("{}/{}", prev.version, request.language.scriptFileName()),
                    &oldScript,
                    &format!("{versionTag}/{}", request.language.scriptFileName()),
                    &request.script,
                )
            })
    });

    // 为 snapshotInputs 更新正确的相对路径
    let normalizedInputs: Vec<FigureInputRecord> = inputRecords
        .into_iter()
        .map(|mut rec| {
            if let Some(name) = rec.snapshotRelPath {
                rec.snapshotRelPath = Some(format!("{versionRelDir}/inputs/{name}"));
            }
            rec
        })
        .collect();

    let now = nowIsoUtc();
    let versionRecord = FigureVersionRecord {
        version: versionTag.clone(),
        language: request.language,
        scriptRelPath,
        derivedFrom: request.derivedFrom,
        summary: request.summary,
        sessionId: request.sessionId,
        entryId: request.entryId,
        inputFiles: normalizedInputs,
        environment,
        artifacts,
        diffFromPrevious,
        exitCode: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
        createdAt: now.clone(),
    };

    let mut manifest = existingManifest.unwrap_or_else(|| FigureManifest {
        figId: figId.clone(),
        title: request
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&figId)
            .to_owned(),
        currentVersion: versionTag.clone(),
        versions: Vec::new(),
        createdAt: now.clone(),
        updatedAt: now.clone(),
    });
    if let Some(t) = request.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        manifest.title = t.to_owned();
    }
    manifest.currentVersion = versionTag;
    manifest.updatedAt = now;
    manifest.versions.push(versionRecord.clone());

    writeWorkspaceText(
        &root,
        clientId,
        &manifestRel,
        &serde_json::to_string_pretty(&manifest)?,
        WriteMode::Atomic,
        None,
    )?;

    Ok(versionRecord)
}

pub fn checkFigureDataIntegrity(
    workspace: &Path,
    inputs: &[FigureInputRecord],
) -> (DataIntegrityState, Vec<FigureInputCheck>) {
    let mut overall = DataIntegrityState::Verified;
    let mut checks = Vec::with_capacity(inputs.len());

    for input in inputs {
        let currentSha = resolveSafeWorkspacePath(workspace, &input.relPath, false)
            .ok()
            .and_then(|_| readWorkspaceBytes(workspace, &input.relPath, maxWorkspaceReadBytes).ok())
            .map(|b| sha256Hex(&b));
        let state = match currentSha.as_deref() {
            None => {
                overall = DataIntegrityState::Missing;
                DataIntegrityState::Missing
            }
            Some(sha) if sha == input.sha256 => DataIntegrityState::Verified,
            Some(_) => {
                if overall != DataIntegrityState::Missing {
                    overall = DataIntegrityState::Modified;
                }
                DataIntegrityState::Modified
            }
        };
        checks.push(FigureInputCheck {
            relPath: input.relPath.clone(),
            expectedSha256: input.sha256.clone(),
            currentSha256: currentSha,
            dataIntegrity: state,
        });
    }
    (overall, checks)
}

pub fn inspectFigure(
    workspace: &Path,
    figId: &str,
    version: Option<&str>,
    compareAgainst: Option<&str>,
) -> ScienceResult<FigureInspectResponse> {
    let root = resolveExistingDirectory(workspace)?;
    let figId = validateFigId(figId)?;
    let manifestRel = format!("figures/{figId}/manifest.json");
    let raw = readWorkspaceText(&root, &manifestRel, maxJsonReadBytes)?;
    let manifest: FigureManifest = serde_json::from_str(&raw)?;

    let targetVer = version
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&manifest.currentVersion);
    validateVersionTag(targetVer)?;

    let idx = manifest
        .versions
        .iter()
        .position(|v| v.version == targetVer)
        .ok_or_else(|| ScienceError::notFound(format!("图表 {figId} 不存在版本 {targetVer}")))?;
    let inspected = manifest.versions[idx].clone();
    let script = readWorkspaceText(&root, &inspected.scriptRelPath, maxScriptBytes)?;
    let (dataIntegrity, inputChecks) = checkFigureDataIntegrity(&root, &inspected.inputFiles);

    let compareVer = if let Some(base) = compareAgainst.map(str::trim).filter(|s| !s.is_empty()) {
        validateVersionTag(base)?;
        manifest.versions.iter().find(|v| v.version == base)
    } else if idx > 0 {
        manifest.versions.get(idx - 1)
    } else {
        None
    };

    let unifiedDiff = compareVer.and_then(|base| {
        readWorkspaceText(&root, &base.scriptRelPath, maxScriptBytes)
            .ok()
            .map(|baseScript| {
                computeUnifiedDiff(
                    &format!("{}/{}", base.version, base.language.scriptFileName()),
                    &baseScript,
                    &format!(
                        "{}/{}",
                        inspected.version,
                        inspected.language.scriptFileName()
                    ),
                    &script,
                )
            })
    });

    Ok(FigureInspectResponse {
        manifest,
        inspectedVersion: inspected,
        dataIntegrity,
        inputChecks,
        script,
        unifiedDiff,
    })
}

pub fn listFigures(workspace: &Path) -> ScienceResult<Vec<FigureManifest>> {
    let root = resolveExistingDirectory(workspace)?;
    let figuresDir = root.join("figures");
    if !figuresDir.exists() {
        return Ok(Vec::new());
    }
    let mut manifests = Vec::new();
    for entry in fs::read_dir(&figuresDir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if isSymlinkMeta(&meta) || !meta.is_dir() {
            continue;
        }
        let fileName = entry.file_name();
        let Some(figId) = fileName.to_str() else {
            continue;
        };
        if validateFigId(figId).is_err() {
            continue;
        }
        let manifestRel = format!("figures/{figId}/manifest.json");
        if let Ok(raw) = readWorkspaceText(&root, &manifestRel, maxJsonReadBytes)
            && let Ok(m) = serde_json::from_str::<FigureManifest>(&raw)
        {
            manifests.push(m);
        }
    }
    manifests.sort_by(|a, b| b.updatedAt.cmp(&a.updatedAt));
    Ok(manifests)
}

pub async fn rollbackFigure(
    workspace: &Path,
    clientId: Option<&str>,
    request: RollbackFigureRequest,
    cancel: &CancellationToken,
) -> ScienceResult<FigureManifest> {
    let root = resolveExistingDirectory(workspace)?;
    let _ = requireValidProjectManifest(&root)?;
    let figId = validateFigId(&request.figId)?;
    validateVersionTag(&request.targetVersion)?;

    let manifestRel = format!("figures/{figId}/manifest.json");
    let raw = readWorkspaceText(&root, &manifestRel, maxJsonReadBytes)?;
    let mut manifest: FigureManifest = serde_json::from_str(&raw)?;
    let target = manifest
        .versions
        .iter()
        .find(|v| v.version == request.targetVersion)
        .cloned()
        .ok_or_else(|| {
            ScienceError::notFound(format!("图表 {figId} 不存在历史版本 {}", request.targetVersion))
        })?;

    match request.mode {
        RollbackMode::Pointer => {
            manifest.currentVersion = target.version;
            manifest.updatedAt = nowIsoUtc();
            writeWorkspaceText(
                &root,
                clientId,
                &manifestRel,
                &serde_json::to_string_pretty(&manifest)?,
                WriteMode::Atomic,
                None,
            )?;
            Ok(manifest)
        }
        RollbackMode::Rerun => {
            let script = readWorkspaceText(&root, &target.scriptRelPath, maxScriptBytes)?;
            let inputFiles: Vec<String> = target
                .inputFiles
                .into_iter()
                .map(|i| i.relPath)
                .collect();
            let _newVer = runScienceFigure(
                &root,
                clientId,
                RunScienceFigureRequest {
                    figId: figId.clone(),
                    title: Some(manifest.title.clone()),
                    language: target.language,
                    script,
                    inputFiles,
                    snapshotInputs: true,
                    timeoutSecs: request.timeoutSecs,
                    summary: request.summary.or_else(|| {
                        Some(format!("基于 {} 回滚重跑派生", target.version))
                    }),
                    sessionId: request.sessionId,
                    entryId: request.entryId,
                    derivedFrom: Some(target.version),
                },
                cancel,
            )
            .await?;
            let refreshedRaw = readWorkspaceText(&root, &manifestRel, maxJsonReadBytes)?;
            Ok(serde_json::from_str(&refreshedRaw)?)
        }
    }
}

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

fn filteredSystemPath(workspace: &Path) -> Option<std::ffi::OsString> {
    let pathEnv = std::env::var_os("PATH")?;
    let canonRoot =
        coda_core::path::canonicalizePath(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let safeDirs: Vec<PathBuf> = std::env::split_paths(&pathEnv)
        .filter(|dir| dir.is_absolute() && !isInsideDir(dir, workspace, &canonRoot))
        .collect();
    std::env::join_paths(safeDirs).ok()
}

fn applyIsolatedFigureEnv(cmd: &mut Command, workspace: &Path, scratchDir: &Path) {
    applySanitizedBaseEnv(cmd);
    if let Some(safePath) = filteredSystemPath(workspace) {
        cmd.env("PATH", safePath);
    } else {
        cmd.env_remove("PATH");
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

fn resolveInterpreter(workspace: &Path, lang: FigureLanguage) -> ScienceResult<(PathBuf, Vec<String>)> {
    match lang {
        FigureLanguage::Python => {
            if let Some(py3) = findInPath(workspace, "python3") {
                return Ok((py3, Vec::new()));
            }
            if let Some(py) = findInPath(workspace, "python") {
                return Ok((py, Vec::new()));
            }
            Err(ScienceError::unavailable("未找到可用的系统 Python 解释器（python3 / python）"))
        }
        FigureLanguage::R => {
            if let Some(rscript) = findInPath(workspace, "Rscript") {
                return Ok((
                    rscript,
                    vec![
                        "--no-save".to_owned(),
                        "--no-restore".to_owned(),
                        "--no-init-file".to_owned(),
                        "--no-site-file".to_owned(),
                    ],
                ));
            }
            Err(ScienceError::unavailable("未找到可用的 Rscript 解释器"))
        }
    }
}

fn findInPath(workspace: &Path, binName: &str) -> Option<PathBuf> {
    let pathEnv = std::env::var_os("PATH")?;
    let canonRoot =
        coda_core::path::canonicalizePath(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    for dir in std::env::split_paths(&pathEnv) {
        if !dir.is_absolute() || isInsideDir(&dir, workspace, &canonRoot) {
            continue;
        }
        let candidate = dir.join(binName);
        if candidate.is_file() && !isInsideDir(&candidate, workspace, &canonRoot) {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{binName}.exe"));
            if exe.is_file() && !isInsideDir(&exe, workspace, &canonRoot) {
                return Some(exe);
            }
        }
    }
    None
}

async fn collectEnvFingerprint(
    workspace: &Path,
    lang: FigureLanguage,
    exe: &Path,
    prefixArgs: &[String],
    script: &str,
    scratchDir: &Path,
    cancel: &CancellationToken,
) -> FigureEnvFingerprint {
    let uvLockSha256 = readWorkspaceBytes(workspace, "uv.lock", 16 * 1024 * 1024)
        .ok()
        .map(|b| sha256Hex(&b));

    let mut verCmd = Command::new(exe);
    applyIsolatedFigureEnv(&mut verCmd, workspace, scratchDir);
    for a in prefixArgs {
        verCmd.arg(a);
    }
    verCmd.arg("--version");
    let verOut = runSupervisedProcess(verCmd, Duration::from_secs(10), 8192, cancel).await;
    let interpreterVersion = match verOut {
        Ok(out) => {
            let combined = if out.stdout.trim().is_empty() {
                out.stderr.trim()
            } else {
                out.stdout.trim()
            };
            combined.lines().next().unwrap_or("unknown").to_owned()
        }
        Err(_) => "unknown".to_owned(),
    };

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
                applyIsolatedFigureEnv(&mut pkgCmd, workspace, scratchDir);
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
                applyIsolatedFigureEnv(&mut pkgCmd, workspace, scratchDir);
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
        interpreterVersion,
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
    // (2) 仅从系统 `PATH` 解析可信解释器，拒绝执行工作区内部可执行文件或 `uv run`；
    // (3) 受监督进程组 / Windows Job Object 超时强杀（macOS 上 `RLIMIT_AS` 会破坏 dyld/numpy 映射，故不加 `RLIMIT_AS`）；
    // (4) 独立 `TempDir` 隔离临时/缓存目录并启用 `PYTHONSAFEPATH=1` 与 R `--no-init-file`/`--no-site-file` 隔离，同时保留用户级包库路径。
    let (exe, prefixArgs) = resolveInterpreter(&root, request.language)?;
    let absVersionDir = root.join("figures").join(&figId).join(&versionTag);
    let absScriptPath = absVersionDir.join(request.language.scriptFileName());
    let scratchTempDir = tempfile::Builder::new()
        .prefix("coda-science-fig-")
        .tempdir()
        .map_err(|err| {
            let _ = removeWorkspaceDir(&root, clientId, &versionRelDir);
            ScienceError::internal(format!("创建隔离临时目录失败：{err}"))
        })?;

    let mut cmd = Command::new(&exe);
    applyIsolatedFigureEnv(&mut cmd, &root, scratchTempDir.path());
    cmd.current_dir(&root)
        .env("CODA_SCIENCE_WORKSPACE", &root)
        .env("CODA_SCIENCE_OUTPUT_DIR", &absVersionDir)
        .env("CODA_SCIENCE_FIGURE_ID", &figId)
        .env("CODA_SCIENCE_FIGURE_VERSION", &versionTag);
    for arg in &prefixArgs {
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
        &exe,
        &prefixArgs,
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

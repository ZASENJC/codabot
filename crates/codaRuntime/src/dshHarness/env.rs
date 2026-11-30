//! DSH 本机可执行文件探测、Node 包装启动、受管 `DSH_HOME` profile 准备与版本检查。
#![allow(non_snake_case, non_upper_case_globals)]

use super::protocol::Installation;
use crate::{executors::process::Owned, turn::TurnError};
use axum::http::StatusCode;
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::LazyLock,
    time::{Duration, Instant},
};

static versionPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d+\.\d+\.\d+(?:-[\w.-]+)?$").expect("static regex"));
static compatibleVersionPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^0\.2\.").expect("static regex"));
#[cfg(windows)]
static cmdShimPattern: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)%dp0%\\node_modules\\@deepseek-ai\\dsh\\lib\\bin\.js").expect("static regex")
});

pub struct LaunchCommand {
    pub executable: PathBuf,
    pub args: Vec<String>,
}

pub fn userHomeDir() -> PathBuf {
    #[cfg(windows)]
    {
        env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .or_else(|| {
                let drive = env::var_os("HOMEDRIVE")?;
                let path = env::var_os("HOMEPATH")?;
                let mut combined = PathBuf::from(drive);
                combined.push(path);
                Some(combined)
            })
            .unwrap_or_else(|| PathBuf::from("C:\\"))
    }
    #[cfg(not(windows))]
    {
        env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"))
    }
}

pub fn validateExecutable(raw: &str) -> Result<String, TurnError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || !Path::new(trimmed).is_absolute()
        || raw.len() > 4096
        || raw.bytes().any(|b| matches!(b, 0 | b'\r' | b'\n'))
    {
        return Err(TurnError::bad("DSH 程序路径必须是有效的绝对路径"));
    }
    Ok(trimmed.to_owned())
}

pub fn resolveDefaultDshHome() -> PathBuf {
    if let Ok(configured) = env::var("DSH_HOME") {
        let trimmed = configured.trim();
        if !trimmed.is_empty() {
            if trimmed == "~" {
                return userHomeDir();
            }
            if let Some(rest) = trimmed
                .strip_prefix("~/")
                .or_else(|| trimmed.strip_prefix("~\\"))
            {
                return userHomeDir().join(rest);
            }
            let path = PathBuf::from(trimmed);
            return if path.is_absolute() {
                path
            } else {
                env::current_dir().map_or(path.clone(), |cwd| cwd.join(path))
            };
        }
    }
    userHomeDir().join(".dsh")
}

pub fn resolveCandidatePath(inputPath: &str) -> Result<Vec<PathBuf>, TurnError> {
    let trimmed = validateExecutable(inputPath)?;
    let path = PathBuf::from(&trimmed);
    let Ok(meta) = fs::metadata(&path) else {
        return Ok(vec![path]);
    };
    if meta.is_file() {
        return Ok(vec![path]);
    }
    if meta.is_dir() {
        let extensions: &[&str] = if cfg!(windows) {
            &["dsh.cmd", "dsh.exe", "dsh"]
        } else {
            &["dsh"]
        };
        let mut out = Vec::with_capacity(extensions.len() * 2 + 1);
        for ext in extensions {
            out.push(path.join(ext));
        }
        for ext in extensions {
            out.push(path.join("bin").join(ext));
        }
        out.push(path.join("lib").join("bin.js"));
        return Ok(out);
    }
    Ok(vec![path])
}

fn findInPath(binaryName: &str) -> Option<PathBuf> {
    let pathVar = env::var_os("PATH")?;
    for dir in env::split_paths(&pathVar) {
        let candidate = dir.join(binaryName);
        if fs::metadata(&candidate).is_ok_and(|m| m.is_file()) {
            return Some(candidate);
        }
    }
    None
}

pub fn launchArgs(executable: &Path, args: &[&str]) -> Result<LaunchCommand, TurnError> {
    #[cfg(windows)]
    {
        if executable
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".cmd")
        {
            let shim = fs::read_to_string(executable)
                .map_err(|_| TurnError::bad("无法读取 DSH 的 npm 启动文件"))?;
            if !cmdShimPattern.is_match(&shim) {
                return Err(TurnError::bad(
                    "无法识别 DSH 的 npm 启动文件，请选择受支持的安装路径",
                ));
            }
            let baseDir = executable
                .parent()
                .ok_or_else(|| TurnError::bad("DSH 路径无效"))?;
            let script = baseDir
                .join("node_modules")
                .join("@deepseek-ai")
                .join("dsh")
                .join("lib")
                .join("bin.js");
            if !fs::metadata(&script).is_ok_and(|m| m.is_file()) {
                return Err(TurnError::bad("DSH 启动文件不存在"));
            }
            let localNode = baseDir.join("node.exe");
            let node = if fs::metadata(&localNode).is_ok_and(|m| m.is_file()) {
                localNode
            } else {
                findInPath("node.exe")
                    .ok_or_else(|| TurnError::bad("找不到 DSH 所需的 Node.js"))?
            };
            let mut fullArgs = Vec::with_capacity(args.len() + 1);
            fullArgs.push(script.to_string_lossy().into_owned());
            fullArgs.extend(args.iter().map(|s| (*s).to_owned()));
            return Ok(LaunchCommand {
                executable: node,
                args: fullArgs,
            });
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(canonical) = dunce::canonicalize(executable)
            && canonical.extension().is_some_and(|e| e == "js")
        {
            let localNode = executable.parent().map(|p| p.join("node"));
            let node = localNode
                .filter(|p| fs::metadata(p).is_ok_and(|m| m.is_file()))
                .or_else(|| findInPath("node"))
                .ok_or_else(|| TurnError::bad("找不到 DSH 所需的 Node.js"))?;
            let mut fullArgs = Vec::with_capacity(args.len() + 1);
            fullArgs.push(canonical.to_string_lossy().into_owned());
            fullArgs.extend(args.iter().map(|s| (*s).to_owned()));
            return Ok(LaunchCommand {
                executable: node,
                args: fullArgs,
            });
        }
    }
    Ok(LaunchCommand {
        executable: executable.to_path_buf(),
        args: args.iter().map(|s| (*s).to_owned()).collect(),
    })
}

fn proxyHasUserinfo(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains("://")
        && let Ok(parsed) = url::Url::parse(trimmed)
    {
        return !parsed.username().is_empty() || parsed.password().is_some();
    }
    // 兼容无协议前缀的 `user:pass@host:port` 与 `//user:pass@host:port` 写法（不经 Url::parse，避免把 `user:` 误判为 scheme）。
    let withoutScheme = trimmed
        .split_once("://")
        .map_or(trimmed, |(_, rest)| rest);
    let authority = withoutScheme
        .strip_prefix("//")
        .unwrap_or(withoutScheme)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    authority.contains('@')
}

/// 剥离宿主环境中的 `CODA_*`、含敏感关键词的变量及带 userinfo 的 `*_PROXY`，避免泄露给 `dsh` 子进程。
pub fn stripSensitiveEnv(cmd: &mut Command) {
    for (key, value) in env::vars_os() {
        let upper = key.to_string_lossy().to_ascii_uppercase();
        let isSensitiveName = upper.starts_with("CODA_")
            || upper.contains("TOKEN")
            || upper.contains("KEY")
            || upper.contains("SECRET")
            || upper.contains("CREDENTIAL")
            || upper.contains("PASS")
            || upper.contains("COOKIE")
            || upper.contains("AUTH");
        let isProxyWithCredentials =
            upper.ends_with("_PROXY") && proxyHasUserinfo(&value.to_string_lossy());
        if isSensitiveName || isProxyWithCredentials {
            cmd.env_remove(&key);
        }
    }
}

pub fn versionOfBlocking(executable: &Path) -> Result<String, TurnError> {
    let launch = launchArgs(executable, &["--version"])?;
    let (stdoutReader, stdoutWriter) = io::pipe()
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法探测 DSH 版本"))?;
    let mut cmd = Command::new(&launch.executable);
    stripSensitiveEnv(&mut cmd);
    cmd.args(&launch.args)
        .stdin(Stdio::null())
        .stdout(stdoutWriter)
        .stderr(Stdio::null());
    let mut child = Owned::spawn(cmd)
        .map_err(|_| TurnError::bad("无法启动 DeepSeek Harness 程序"))?;
    let readHandle = std::thread::spawn(move || {
        use io::Read;
        let mut reader = stdoutReader;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        while buf.len() < 4096 {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let take = n.min(4096 - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        buf
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child
            .exited()
            .map_err(|_| TurnError::bad("不是可用的 DeepSeek Harness 程序"))?
        {
            break;
        }
        if Instant::now() >= deadline {
            drop(child);
            return Err(TurnError::bad("检测 DeepSeek Harness 版本超时"));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let status = child
        .finish()
        .map_err(|_| TurnError::bad("不是可用的 DeepSeek Harness 程序"))?;
    let output = readHandle.join().unwrap_or_default();
    let version = String::from_utf8_lossy(&output).trim().to_owned();
    if !status.success() || !versionPattern.is_match(&version) {
        return Err(TurnError::bad("不是可用的 DeepSeek Harness 程序"));
    }
    Ok(version)
}

pub fn isCompatibleVersion(version: &str) -> bool {
    compatibleVersionPattern.is_match(version)
}

pub fn findInstallationsBlocking(custom: &[String]) -> (Vec<Installation>, Vec<Installation>) {
    let dshHome = resolveDefaultDshHome();
    let dshHomeStr = dshHome.to_string_lossy().into_owned();
    let homeDir = userHomeDir();
    let extensions: &[&str] = if cfg!(windows) {
        &["dsh.cmd", "dsh.exe"]
    } else {
        &["dsh"]
    };
    let mut directories: Vec<PathBuf> = env::var_os("PATH")
        .map(|p| env::split_paths(&p).collect())
        .unwrap_or_default();
    directories.extend([
        homeDir.join(".local/bin"),
        homeDir.join(".nvm/current/bin"),
        homeDir.join(".volta/bin"),
        homeDir.join(".fnm/current/bin"),
        homeDir.join(".bun/bin"),
        homeDir.join("Library/pnpm"),
        homeDir.join(".local/share/pnpm"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ]);
    #[cfg(windows)]
    {
        if let Some(appData) = env::var_os("APPDATA") {
            directories.push(PathBuf::from(appData).join("npm"));
        }
        if let Some(localAppData) = env::var_os("LOCALAPPDATA") {
            directories.push(PathBuf::from(localAppData).join("pnpm"));
        }
        let programFiles = env::var_os("ProgramFiles")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Program Files"));
        directories.push(programFiles.join("nodejs"));
    }

    let mut candidates = Vec::new();
    for item in custom {
        if let Ok(expanded) = resolveCandidatePath(item) {
            candidates.extend(expanded);
        }
    }
    for dir in directories {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for ext in extensions {
            candidates.push(dir.join(ext));
        }
    }

    let mut compatible = Vec::new();
    let mut incompatible = Vec::new();
    let mut seen = HashSet::new();
    for candidate in candidates {
        let Ok(meta) = fs::metadata(&candidate) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Ok(canonical) = dunce::canonicalize(&candidate) else {
            continue;
        };
        if !seen.insert(canonical) {
            continue;
        }
        let Ok(version) = versionOfBlocking(&candidate) else {
            continue;
        };
        let item = Installation {
            executable: candidate.to_string_lossy().into_owned(),
            version: version.clone(),
            home: dshHomeStr.clone(),
        };
        if isCompatibleVersion(&version) {
            compatible.push(item);
        } else {
            incompatible.push(item);
        }
    }
    (compatible, incompatible)
}

pub fn writeFileAtomic0600(path: &Path, bytes: &[u8]) -> Result<(), TurnError> {
    if let Some(parent) = path.parent() {
        createDir0700(parent)?;
    }
    let key = PathKey::resolve(path)
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法锁定目标路径"))?;
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], LockKind::Write, true, None, None)
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "文件正在写入中"))?;
    let parent = path
        .parent()
        .ok_or_else(|| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "文件路径无效"))?;
    let tmp = parent.join(format!(".tmp-{}", uuid::Uuid::new_v4().simple()));
    let writeRes = (|| -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            io::Write::write_all(&mut file, bytes)?;
            file.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)?;
            io::Write::write_all(&mut file, bytes)?;
            file.sync_all()?;
        }
        fs::rename(&tmp, path)
    })();
    if let Err(err) = writeRes {
        let _ = fs::remove_file(&tmp);
        return Err(TurnError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("写入文件失败：{err}"),
        ));
    }
    Ok(())
}

/// 仅当目标不存在时以 `create_new(true)` + 0600 + `sync_all` 独占新建；已存在返回 `Ok(false)` 且绝不覆盖。
pub fn writeFileExclusive0600(path: &Path, bytes: &[u8]) -> Result<bool, TurnError> {
    if let Some(parent) = path.parent() {
        createDir0700(parent)?;
    }
    let key = PathKey::resolve(path)
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法锁定目标路径"))?;
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], LockKind::Write, true, None, None)
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "文件正在写入中"))?;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = match opts.open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(err) => {
            return Err(TurnError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("创建文件失败：{err}"),
            ));
        }
    };
    let writeRes = (|| -> io::Result<()> {
        io::Write::write_all(&mut file, bytes)?;
        file.sync_all()
    })();
    if let Err(err) = writeRes {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(TurnError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("写入文件失败：{err}"),
        ));
    }
    Ok(true)
}

pub fn createDir0700(dir: &Path) -> Result<(), TurnError> {
    fs::create_dir_all(dir)
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法创建目录"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn copyTreeDereference(source: &Path, dest: &Path) -> io::Result<()> {
    let meta = fs::metadata(source)?;
    if meta.is_dir() {
        fs::create_dir_all(dest)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copyTreeDereference(&entry.path(), &dest.join(entry.file_name()))?;
        }
    } else if meta.is_file() {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let _ = fs::remove_file(dest);
        fs::copy(source, dest)?;
    }
    Ok(())
}

/// 准备受管 `<data>/deepseekHarness/home/profiles/web`：只读读取源 `DSH_HOME`（绝不修改 `~/.dsh`）。
pub fn makeProfileBlocking(sourceHome: &Path, targetHome: &Path) -> Result<(), TurnError> {
    let profile = targetHome.join("profiles").join("web");
    createDir0700(&profile)?;
    let source = sourceHome.join("profiles").join("web");
    let targetPkgPath = profile.join("package.json");
    let existing = fs::read_to_string(&targetPkgPath).ok();
    let packageText = existing
        .clone()
        .or_else(|| fs::read_to_string(source.join("package.json")).ok());

    if let Some(text) = packageText.filter(|t| !t.trim().is_empty()) {
        let mut metadata: Value = serde_json::from_str(&text)
            .map_err(|_| TurnError::bad("DSH 受管配置格式无效"))?;
        let Some(rootObj) = metadata.as_object_mut() else {
            return Err(TurnError::bad("DSH 受管配置格式无效"));
        };
        let dshObj = rootObj
            .entry("dsh")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| TurnError::bad("DSH 受管配置格式无效"))?;
        let profileObj = dshObj
            .entry("profile")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| TurnError::bad("DSH 受管配置格式无效"))?;
        profileObj.insert(
            "bundles".into(),
            json!(["@deepseek-ai/dsh-base", "@deepseek-ai/dsh-web-app"]),
        );
        writeFileAtomic0600(&profile.join("cordis.patch.yml"), b"[]\n")?;
        writeFileAtomic0600(&profile.join("cordis.yml"), b"[]\n")?;
        if existing.is_none() {
            let compatSrc = source.join("compatibility.json");
            if let Ok(bytes) = fs::read(&compatSrc) {
                writeFileAtomic0600(&profile.join("compatibility.json"), &bytes)?;
            }
            let modulesSrc = source.join("node_modules");
            match fs::read_dir(&modulesSrc) {
                Ok(entries) => {
                    let targetModules = profile.join("node_modules");
                    createDir0700(&targetModules)?;
                    for entryRes in entries {
                        let entry = entryRes.map_err(|err| {
                            TurnError::new(
                                StatusCode::SERVICE_UNAVAILABLE,
                                format!("读取 DSH profile 依赖目录失败：{err}"),
                            )
                        })?;
                        copyTreeDereference(&entry.path(), &targetModules.join(entry.file_name()))
                            .map_err(|err| {
                                TurnError::new(
                                    StatusCode::SERVICE_UNAVAILABLE,
                                    format!("复制 DSH profile 依赖失败：{err}"),
                                )
                            })?;
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(TurnError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        format!("读取 DSH profile 依赖目录失败：{err}"),
                    ));
                }
            }
        }
        let serialized = format!(
            "{}\n",
            serde_json::to_string_pretty(&metadata)
                .map_err(|_| TurnError::bad("无法序列化 DSH 受管配置"))?
        );
        writeFileAtomic0600(&targetPkgPath, serialized.as_bytes())?;
    }
    writeFileAtomic0600(&profile.join("cordis.patch.yml"), b"[]\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::proxyHasUserinfo;

    #[test]
    fn proxyUserinfoDetectionCoversSchemelessAndProtocolRelative() {
        assert!(proxyHasUserinfo("http://user:pass@proxy.local:8080"));
        assert!(proxyHasUserinfo("user:pass@proxy.local:8080"));
        assert!(proxyHasUserinfo("//user:pass@proxy.local:8080"));
        assert!(proxyHasUserinfo("//user@proxy.local:8080/path"));
        assert!(!proxyHasUserinfo("http://proxy.local:8080/a@b"));
        assert!(!proxyHasUserinfo("//proxy.local:8080/a@b"));
        assert!(!proxyHasUserinfo("proxy.local:8080"));
        assert!(!proxyHasUserinfo(""));
    }
}

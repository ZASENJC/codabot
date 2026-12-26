use super::ShellRequest;
use coda_core::supervisor::processGroup::ShellChild;
use std::{
    env,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

#[cfg(target_os = "linux")]
fn onPath(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let raw = coda_core::linuxEnv::augmentedPath(None);
    env::split_paths(&raw)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(name))
        .find(|path| {
            let Ok(meta) = path.metadata() else {
                return false;
            };
            meta.is_file() && meta.permissions().mode() & 0o111 != 0
        })
}

#[cfg(not(target_os = "linux"))]
fn onPath(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| {
            let Ok(meta) = path.metadata() else {
                return false;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                meta.is_file() && meta.permissions().mode() & 0o111 != 0
            }
            #[cfg(windows)]
            {
                meta.is_file()
            }
        })
}

fn resolveShell(custom: Option<&Path>) -> io::Result<PathBuf> {
    if let Some(path) = custom.filter(|p| !p.as_os_str().is_empty()) {
        if path.is_file() {
            return Ok(path.into());
        }
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Custom shell path not found: {}", path.display()),
        ));
    }
    #[cfg(unix)]
    {
        if Path::new("/bin/bash").is_file() {
            return Ok("/bin/bash".into());
        }
        Ok(onPath("bash").unwrap_or_else(|| "sh".into()))
    }
    #[cfg(windows)]
    {
        let paths: Vec<_> = ["ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(env::var_os)
            .map(|base| PathBuf::from(base).join("Git/bin/bash.exe"))
            .collect();
        paths.iter().find(|p| p.is_file()).cloned().or_else(|| onPath("bash.exe")).ok_or_else(|| {
            let searched = paths.iter().map(|path| format!("  {}", path.display())).collect::<Vec<_>>().join("\n");
            io::Error::new(io::ErrorKind::NotFound, format!("No bash shell found. Options:\n  1. Install Git for Windows: https://git-scm.com/download/win\n  2. Add your bash to PATH (Cygwin, MSYS2, etc.)\n  3. Set shellPath in settings.json\n\nSearched Git Bash in:\n{searched}"))
        })
    }
}

fn agentDirectory() -> io::Result<PathBuf> {
    let home = || env::home_dir().ok_or_else(|| io::Error::other("找不到用户主目录"));
    let Some(value) = env::var_os("PI_CODING_AGENT_DIR").filter(|v| !v.is_empty()) else {
        return Ok(home()?.join(".pi").join("agent"));
    };
    let path = PathBuf::from(&value);
    if let Ok(suffix) = path.strip_prefix("~") {
        return Ok(home()?.join(suffix));
    }
    if let Some(text) = value.to_str() {
        if text.starts_with("file://") {
            return url::Url::parse(text)
                .ok()
                .and_then(|url| url.to_file_path().ok())
                .ok_or_else(|| io::Error::other("无效的 PI_CODING_AGENT_DIR 文件地址"));
        }
        #[cfg(windows)]
        if !text.contains('\\') && text.starts_with('/') {
            let drivePath = text
                .strip_prefix("/mnt/")
                .or_else(|| text.strip_prefix("/cygdrive/"))
                .unwrap_or(&text[1..]);
            let (drive, rest) = drivePath.split_once('/').unwrap_or((drivePath, ""));
            if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
                return Ok(PathBuf::from(format!(
                    "{}:\\{}",
                    drive.to_ascii_uppercase(),
                    rest.replace('/', "\\")
                )));
            }
        }
    }
    Ok(path)
}

fn clearInternalEnv(command: &mut Command) {
    for key in [
        "PI_SESSION_ID",
        "PI_SESSION_FILE",
        "PI_PROVIDER",
        "PI_MODEL",
        "PI_REASONING_LEVEL",
        "CODA_TAURI_SHELL_GROUPS",
        "CODA_SHELL_JOB",
        "CODA_JOB_BASH",
        "CODA_JOB_STDIN",
        // Coda 自己的令牌与远程联调变量不交给本机命令（harnessRemoteLinkDesign §7.2）
        "CODA_HARNESS_REMOTE_TOKEN",
        "CODA_LINK_SOCKET",
        "CODA_LINK_TERMINAL",
        "CODA_LINK_BIN",
        "CODA_LINK_MCP",
        "CODA_LOCAL",
    ] {
        command.env_remove(key);
    }
}

fn environment(command: &mut Command) -> io::Result<()> {
    let bin = agentDirectory()?.join("bin");
    #[cfg(target_os = "linux")]
    {
        let augmented = coda_core::linuxEnv::augmentedPath(None);
        let mut dirs = Vec::new();
        if !env::split_paths(&augmented).any(|p| p == bin) {
            dirs.push(bin);
        }
        dirs.extend(env::split_paths(&augmented).filter(|p| !p.as_os_str().is_empty()));
        command.env("PATH", env::join_paths(dirs).map_err(io::Error::other)?);
        coda_core::linuxEnv::stripFlatpakLibraryPath(command);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let path = env::var_os("PATH").unwrap_or_default();
        if !env::split_paths(&path).any(|p| p == bin) {
            let mut dirs = vec![bin];
            if !path.is_empty() {
                dirs.extend(env::split_paths(&path));
            }
            command.env("PATH", env::join_paths(dirs).map_err(io::Error::other)?);
        }
    }
    clearInternalEnv(command);
    Ok(())
}

#[cfg(windows)]
fn resolveWslExe() -> io::Result<PathBuf> {
    let root = PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
    ["System32", "Sysnative"]
        .into_iter()
        .map(|dir| root.join(dir).join("wsl.exe"))
        .find(|p| p.is_file())
        .or_else(|| onPath("wsl.exe"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "WSL runner (wsl.exe) not found on Windows host.",
            )
        })
}

#[cfg(windows)]
fn startWsl(
    request: &ShellRequest<'_>,
    distro: &str,
    linuxCwd: &str,
) -> io::Result<(ShellChild, io::PipeReader)> {
    use std::io::{Seek, Write};
    let wslExe = resolveWslExe()?;
    let mut stdin = tempfile::tempfile()?;
    stdin.write_all(request.command.as_bytes())?;
    stdin.rewind()?;

    let (reader, writer) = io::pipe()?;
    let systemRoot =
        PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
    let hostCwd = if systemRoot.is_dir() {
        systemRoot
    } else {
        PathBuf::from("C:\\")
    };
    let mut command = Command::new(wslExe);
    clearInternalEnv(&mut command);
    command
        .arg("-d")
        .arg(distro)
        .arg("--cd")
        .arg(linuxCwd)
        .arg("--")
        .arg("sh")
        .arg("-c")
        .arg("if command -v bash >/dev/null 2>&1; then exec bash -s; else exec sh -s; fi")
        .stdin(stdin)
        .current_dir(hostCwd)
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let child = ShellChild::spawn(&mut command)?;
    super::windows::resumeShell(child.id())?;
    Ok((child, reader))
}

fn arguments(command: &mut Command, script: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::io::{Seek, Write};
        let root = PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let shell = Path::new(command.get_program())
            .components()
            .collect::<PathBuf>();
        if root.is_absolute()
            && ["System32", "Sysnative"].iter().any(|dir| {
                shell
                    .as_os_str()
                    .eq_ignore_ascii_case(root.join(dir).join("bash.exe").as_os_str())
            })
        {
            // 系统 bash.exe 通过标准输入传脚本；匿名文件避免写满管道阻塞监督循环。
            let mut stdin = tempfile::tempfile()?;
            stdin.write_all(script.as_bytes())?;
            stdin.rewind()?;
            command.arg("-s").stdin(stdin);
            return Ok(());
        }
    }
    command.arg("-c").arg(script).stdin(Stdio::null());
    Ok(())
}

pub(super) fn start(request: &ShellRequest<'_>) -> io::Result<(ShellChild, io::PipeReader)> {
    if !request.cwd.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "Working directory does not exist: {}\nCannot execute bash commands.",
                request.cwd.display()
            ),
        ));
    }
    #[cfg(windows)]
    if request
        .shellPath
        .filter(|p| !p.as_os_str().is_empty())
        .is_none()
        && let Some((distro, linuxCwd)) = coda_core::path::parseWslUncPath(request.cwd)
    {
        return startWsl(request, &distro, &linuxCwd);
    }
    let shell = resolveShell(request.shellPath)?;
    let (reader, writer) = io::pipe()?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let fd = reader.as_raw_fd();
        // SAFETY: 调用期间 fd 所属读端保持打开，写端仍阻塞以便 OS 正常施加背压。
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1
        {
            return Err(io::Error::last_os_error());
        }
    }
    let mut command = Command::new(shell);
    environment(&mut command)?;
    arguments(&mut command, request.command)?;
    command
        .current_dir(request.cwd)
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let child = ShellChild::spawn(&mut command)?;
    #[cfg(windows)]
    super::windows::resumeShell(child.id())?;
    Ok((child, reader))
}

pub(super) fn readOutput(reader: &mut io::PipeReader, buffer: &mut [u8]) -> io::Result<usize> {
    #[cfg(windows)]
    {
        let available = super::windows::available(reader)?.min(buffer.len());
        if available == 0 {
            return Ok(0);
        }
        reader.read(&mut buffer[..available])
    }
    #[cfg(unix)]
    {
        reader.read(buffer)
    }
}

pub(super) fn pause(reader: &io::PipeReader, eof: bool) -> io::Result<()> {
    wait(reader, eof, 10)
}

/// 等到管道可读、到达时限或被信号打断；Windows 管道不能轮询，固定睡眠。
pub(super) fn wait(reader: &io::PipeReader, eof: bool, millis: u16) -> io::Result<()> {
    #[cfg(unix)]
    if !eof {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd {
            fd: reader.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll 只读写当前栈上的一个 pollfd，reader 生命周期覆盖整个调用。
        if unsafe { libc::poll(&mut fd, 1, i32::from(millis)) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        return Ok(());
    }
    #[cfg(windows)]
    let _ = (reader, eof);
    thread::sleep(Duration::from_millis(u64::from(millis).min(100)));
    Ok(())
}

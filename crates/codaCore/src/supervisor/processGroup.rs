//! sidecar 与原生终端使用独立的 Unix 进程组或 Windows Job。
#![allow(non_snake_case, non_upper_case_globals)]
use std::{
    io,
    process::{Child, Command},
};

#[cfg(unix)]
pub struct Group(i32, tempfile::TempDir);
#[cfg(windows)]
pub struct Group(std::os::windows::io::OwnedHandle);

/// 每次命令独占一个进程组或 Job。Unix 守护群长同时负责宿主异常退出时的清理。
pub struct ShellChild {
    child: Child,
    reaped: bool,
    #[cfg(unix)]
    guard: Child,
    #[cfg(windows)]
    job: Group,
}

impl ShellChild {
    /// Windows 返回的主线程仍然挂起，调用方须在 Job 接管后恢复它。
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::{os::unix::process::CommandExt, process::Stdio};
            // 私有管道的唯一写端在宿主，正常收尾或宿主被 SIGKILL 都会触发 EOF。
            // 固定脚本只向自己的进程组发信号，既不解析用户命令，也不依赖 PID 文件。
            let mut guard = Command::new("/bin/sh")
                .args(["-c", "IFS= read -r line; kill -KILL 0"])
                .env_clear()
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()?;
            match command.process_group(guard.id() as i32).spawn() {
                Ok(child) => Ok(Self {
                    child,
                    guard,
                    reaped: false,
                }),
                Err(error) => {
                    // wait 先关闭 guard.stdin，启动失败也要回收群长。
                    guard.wait()?;
                    Err(error)
                }
            }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::CREATE_SUSPENDED;
            let (child, job) = Group::spawnInJob(command, CREATE_SUSPENDED)?;
            Ok(Self {
                child,
                reaped: false,
                job,
            })
        }
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn exited(&mut self) -> io::Result<bool> {
        Ok(self.child.try_wait()?.is_some())
    }

    fn stop(&mut self) -> io::Result<std::process::ExitStatus> {
        #[cfg(unix)]
        {
            // 群长仍由本次调用持有，PGID 不会复用。单次 SIGKILL 也不会让守护停在 SIGSTOP。
            let signal = Group::signal(self.guard.id() as i32, libc::SIGKILL);
            // Darwin 对仅剩僵尸的组回 EPERM。核实 Bash 和守护均已退出后，finish 仍只读探测整组。
            #[cfg(target_os = "macos")]
            if matches!(&signal, Err(error) if error.raw_os_error() == Some(libc::EPERM))
                && let Some(status) = self.child.try_wait()?
                && self.guard.try_wait()?.is_some()
            {
                self.reaped = true;
                return Ok(status);
            }
            signal?;
        }
        #[cfg(windows)]
        self.job.terminate()?;
        let status = self.child.wait()?;
        #[cfg(unix)]
        self.guard.wait()?;
        self.reaped = true;
        Ok(status)
    }

    /// 正常退出也清理后台后代；回收群长后仅探测，不再按数字 PID 发送终止信号。
    pub fn finish(mut self) -> io::Result<std::process::ExitStatus> {
        use std::time::{Duration, Instant};
        #[cfg(unix)]
        let id = self.guard.id() as i32;
        let status = self.stop()?;
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            #[cfg(unix)]
            let active = match Group::signal(id, 0) {
                Ok(active) => active,
                Err(e) if e.raw_os_error() == Some(libc::EPERM) => true,
                Err(e) => return Err(e),
            };
            #[cfg(windows)]
            let active = self.job.active()?;
            if !active {
                return Ok(status);
            }
            if Instant::now() >= until {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "终端命令或其后代尚未退出",
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for ShellChild {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.stop();
        }
    }
}

#[cfg(unix)]
impl Group {
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        use std::os::unix::{fs::PermissionsExt, process::CommandExt};
        let scope = tempfile::Builder::new()
            .prefix("codaShell")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let gate = scope.path().join("open");
        std::fs::create_dir(&gate)?;
        command.env("CODA_TAURI_SHELL_GROUPS", gate);
        command.process_group(0);
        #[cfg(target_os = "linux")]
        {
            let parentPid = unsafe { libc::getpid() };
            unsafe {
                command.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if libc::getppid() != parentPid {
                        libc::raise(libc::SIGKILL);
                    }
                    Ok(())
                });
            }
        }
        let child = command.spawn()?;
        let id = child.id() as i32;
        Ok((child, Self(id, scope)))
    }

    fn signal(id: i32, signal: i32) -> io::Result<bool> {
        if unsafe { libc::kill(-id, signal) } == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(false);
        }
        Err(error)
    }

    pub fn seal(&self) -> io::Result<()> {
        use std::{
            fs, thread,
            time::{Duration, Instant},
        };
        let open = self.1.path().join("open");
        let sealed = self.1.path().join("sealed");
        if !sealed.try_exists()? {
            fs::rename(open, &sealed)?;
        }
        // rename 之後已登記的命令全在這一份快照；沒登記的 shellJob 只能失敗，不能執行 Bash。
        let mut groups = Vec::new();
        for entry in fs::read_dir(sealed)? {
            let entry = entry?;
            let id = entry
                .file_name()
                .to_str()
                .and_then(|v| v.parse::<i32>().ok())
                .filter(|&v| v > 1)
                .ok_or_else(|| io::Error::other("無法辨識受管終端程序群"))?;
            if !entry.file_type()?.is_dir() {
                return Err(io::Error::other("終端程序群登記損壞"));
            }
            groups.push(id);
        }
        let until = Instant::now() + Duration::from_secs(4);
        for id in groups {
            // 即使群長已退出，背景後代可能仍在。記錄僅可用於探測，不能作為發送終止訊號的授權。
            while Self::signal(id, 0)? {
                if Instant::now() >= until {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "終端命令或其後代尚未退出",
                    ));
                }
                thread::sleep(Duration::from_millis(40));
            }
        }
        Ok(())
    }

    pub fn reopen(&self) -> io::Result<()> {
        std::fs::rename(self.1.path().join("sealed"), self.1.path().join("open"))
    }

    pub fn active(&self) -> io::Result<bool> {
        Self::signal(self.0, 0)
    }

    pub fn terminate(&self) -> io::Result<()> {
        Self::signal(self.0, libc::SIGKILL).map(|_| ())
    }
}

#[cfg(windows)]
impl Group {
    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        Self::spawnInJob(command, 0)
    }

    fn spawnInJob(command: &mut Command, flags: u32) -> io::Result<(Child, Self)> {
        use std::{
            mem::{size_of_val, zeroed},
            os::windows::{
                io::{AsRawHandle, FromRawHandle, OwnedHandle},
                process::CommandExt,
            },
            ptr,
        };
        use windows_sys::Win32::System::{JobObjects::*, Threading::CREATE_NO_WINDOW};
        let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if raw == 0 {
            return Err(io::Error::last_os_error());
        }
        let job = unsafe { OwnedHandle::from_raw_handle(raw as _) };
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                raw,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // sidecar 等待私有 boot 帧；原生 shell 以挂起状态加入 Job，随后才运行用户命令。
        let mut child = command.creation_flags(CREATE_NO_WINDOW | flags).spawn()?;
        if unsafe { AssignProcessToJobObject(raw, child.as_raw_handle() as _) } == 0 {
            let error = io::Error::last_os_error();
            child.kill()?;
            child.wait()?;
            return Err(error);
        }
        Ok((child, Self(job)))
    }

    pub fn active(&self) -> io::Result<bool> {
        use std::{
            mem::{size_of_val, zeroed},
            os::windows::io::AsRawHandle,
            ptr,
        };
        use windows_sys::Win32::System::JobObjects::*;
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        if unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle() as _,
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(info.ActiveProcesses != 0)
    }

    pub fn terminate(&self) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        if unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(
                self.0.as_raw_handle() as _,
                1,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

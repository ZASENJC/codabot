//! 原生终端与工作子进程使用独立的 Unix 进程组或 Windows Job。
#![allow(non_snake_case, non_upper_case_globals)]
use std::{
    io,
    process::{Child, Command},
};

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
            // 固定脚本只向自己的进程组发信号，既不解析用户命令，也不依赖 PID 文件；
            // 忽略 SIGTERM，整组优雅退出（interrupt）期间宿主若异常退出，仍由它收尾。
            let mut guard = Command::new("/bin/sh")
                .args(["-c", "trap '' TERM; IFS= read -r line; kill -KILL 0"])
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

    /// 请整组自行退出但不等待：Unix 向进程组发 SIGTERM（守护群长忽略它）。
    /// Windows 没有对应信号，直接返回，由随后的 `finish` 终止 Job。
    pub fn interrupt(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        if !self.reaped {
            // Darwin 对仅剩僵尸的组回 EPERM，等同已无需通知。
            match signalGroup(self.guard.id() as i32, libc::SIGTERM) {
                Err(error) if error.raw_os_error() == Some(libc::EPERM) => {}
                other => {
                    other?;
                }
            }
        }
        Ok(())
    }

    fn stop(&mut self) -> io::Result<std::process::ExitStatus> {
        #[cfg(unix)]
        {
            // 群长仍由本次调用持有，PGID 不会复用。单次 SIGKILL 也不会让守护停在 SIGSTOP。
            let signal = signalGroup(self.guard.id() as i32, libc::SIGKILL);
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
            let active = match signalGroup(id, 0) {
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

/// 向整个进程组发信号；`signal` 为 0 时只探测进程组是否仍有成员。
#[cfg(unix)]
fn signalGroup(id: i32, signal: i32) -> io::Result<bool> {
    if unsafe { libc::kill(-id, signal) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(false);
    }
    Err(error)
}

#[cfg(windows)]
impl Group {
    /// 创建带 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Job Object。
    pub fn create() -> io::Result<Self> {
        use std::{
            os::windows::io::{FromRawHandle, OwnedHandle},
            ptr,
        };
        use windows_sys::Win32::System::JobObjects::*;
        let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if raw == 0 {
            return Err(io::Error::last_os_error());
        }
        let group = Self(unsafe { OwnedHandle::from_raw_handle(raw as _) });
        group.setLimits(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
        Ok(group)
    }

    /// 关闭 Job 但放行组内仍在运行的进程。
    pub fn release(self) -> io::Result<()> {
        self.setLimits(0)
    }

    fn setLimits(&self, flags: u32) -> io::Result<()> {
        use std::{
            mem::{size_of_val, zeroed},
            os::windows::io::AsRawHandle,
        };
        use windows_sys::Win32::System::JobObjects::*;
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = flags;
        if unsafe {
            SetInformationJobObject(
                self.0.as_raw_handle() as _,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// 将已有进程句柄加入本 Job Object。
    pub fn assignHandle(&self, processHandle: std::os::windows::io::RawHandle) -> io::Result<()> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        if unsafe { AssignProcessToJobObject(self.0.as_raw_handle() as _, processHandle as _) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        Self::spawnInJob(command, 0)
    }

    /// 尽力把已启动、未挂起的子进程放进新 Job：建 Job 或加组失败时返回 `None`，子进程照常运行，
    /// 供 Job 只用于随宿主回收、不以隔离为前提的短命辅助命令使用。
    pub fn tryAdopt(processHandle: std::os::windows::io::RawHandle) -> Option<Self> {
        Self::create()
            .and_then(|group| {
                group.assignHandle(processHandle)?;
                Ok(group)
            })
            .inspect_err(|error| tracing::warn!("子进程未能加入 Job，照常运行：{error}"))
            .ok()
    }

    fn spawnInJob(command: &mut Command, flags: u32) -> io::Result<(Child, Self)> {
        use std::os::windows::{io::AsRawHandle, process::CommandExt};
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let group = Self::create()?;
        // 原生 shell 以挂起状态加入 Job，随后才运行用户命令。
        let mut child = command.creation_flags(CREATE_NO_WINDOW | flags).spawn()?;
        if let Err(error) = group.assignHandle(child.as_raw_handle()) {
            // 非挂起短命子进程若在 spawn 与 assignHandle 间已退出，Windows 句柄加组可能被拒，避免误判失败。
            if flags == 0 && matches!(child.try_wait(), Ok(Some(_))) {
                return Ok((child, group));
            }
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        Ok((child, group))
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

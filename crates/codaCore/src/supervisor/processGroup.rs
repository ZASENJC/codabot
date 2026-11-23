//! Cross-platform process group (Unix) and Job Object (Windows) containment for the Bun sidecar.
#![allow(non_snake_case, non_upper_case_globals)]
use std::{
    io,
    process::{Child, Command},
};

#[cfg(unix)]
pub struct Group(i32, tempfile::TempDir);
#[cfg(windows)]
pub struct Group(std::os::windows::io::OwnedHandle);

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
        // Bun 在讀到私有 boot 幀之前不啟動服務或執行工作。
        let mut child = command.creation_flags(CREATE_NO_WINDOW).spawn()?;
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

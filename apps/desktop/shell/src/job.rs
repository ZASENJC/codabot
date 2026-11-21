#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::{
        env,
        io::{self, Write},
        mem,
        os::windows::process::CommandExt,
        process::{self, Command, Stdio},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::{
            JobObjects::*,
            Threading::{CREATE_NO_WINDOW, GetCurrentProcess},
        },
    };
    let mut args = env::args().skip(1);
    let command = match (args.next().as_deref(), args.next(), args.next()) {
        (Some("-c"), Some(command), None) => command,
        _ => return Err(io::Error::other("Expected -c and a bash command")),
    };
    let bash =
        env::var_os("CODA_JOB_BASH").ok_or_else(|| io::Error::other("Missing Git Bash path"))?;
    // 非繼承 handle：包裝程序（含被取消時）一退出，OS 會連同 Bash 的所有後代一併結束。
    unsafe {
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(job, GetCurrentProcess()) == 0
        {
            let error = io::Error::last_os_error();
            CloseHandle(job);
            return Err(error);
        }
        // 成功後不得提前 CloseHandle，這個 Job 也包含自己。
    }
    let pipe = env::var_os("CODA_JOB_STDIN").as_deref() == Some("1".as_ref());
    let mut child = Command::new(bash);
    child.creation_flags(CREATE_NO_WINDOW);
    if pipe {
        child.arg("-s").stdin(Stdio::piped());
    } else {
        child.arg("-c").arg(&command).stdin(Stdio::null());
    }
    let mut child = child.spawn()?;
    if pipe {
        child.stdin.take().unwrap().write_all(command.as_bytes())?;
    }
    process::exit(child.wait()?.code().unwrap_or(1))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("coda-job 只支援 Windows");
    std::process::exit(1);
}

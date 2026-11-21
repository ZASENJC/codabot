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

#[cfg(unix)]
fn main() -> std::io::Result<()> {
    use std::{
        env, fs, io, os::unix::process::ExitStatusExt, path::PathBuf, process, thread,
        time::Duration,
    };
    let mut args = env::args_os().skip(1);
    let (Some(flag), Some(command), None) = (args.next(), args.next(), args.next()) else {
        return Err(io::Error::other("Expected -c and a shell command"));
    };
    let pid = process::id();
    if flag != "-c" || unsafe { libc::getpgrp() } != pid as i32 {
        return Err(io::Error::other("Shell must own its pi process group"));
    }
    let parent = unsafe { libc::getppid() };
    let gate = PathBuf::from(
        env::var_os("CODA_TAURI_SHELL_GROUPS")
            .ok_or_else(|| io::Error::other("Missing shell scope"))?,
    );
    let bash =
        env::var_os("CODA_JOB_BASH").ok_or_else(|| io::Error::other("Missing shell path"))?;
    // 建立項目本身就是登記；與宿主封存整個目錄的 rename 互斥。登記失敗絕不啟動實際命令。
    let marker = gate.join(pid.to_string());
    match fs::create_dir(&marker) {
        Ok(()) => (),
        // 同代中 PID 重用時，先前的記錄同樣涵蓋這個群。記錄由父宿主清理。
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && marker.is_dir() => (),
        Err(e) => return Err(e),
    }
    let mut child = process::Command::new(bash)
        .arg("-c")
        .arg(command)
        .env_remove("CODA_TAURI_SHELL_GROUPS")
        .env_remove("CODA_SHELL_JOB")
        .env_remove("CODA_JOB_BASH")
        .spawn()?;
    loop {
        if unsafe { libc::getppid() } != parent || !gate.is_dir() {
            // 只終止自己擔任群組長的這一群，不以檔案聲稱的 PID 殺任何程序。
            unsafe {
                libc::kill(0, libc::SIGKILL);
            }
            return Err(io::Error::last_os_error());
        }
        if let Some(status) = child.try_wait()? {
            process::exit(
                status
                    .code()
                    .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)),
            );
        }
        thread::sleep(Duration::from_millis(80));
    }
}

//! 只讀存活探測，不向舊進程送終止訊號。PID 重用至多導致本次交接逾時。
#[cfg(not(target_os = "linux"))]
use super::PathBuf;
use super::{Duration, Instant, Path, Result, fs, io, thread};

#[cfg(unix)]
pub struct Owner(i32);
#[cfg(windows)]
pub struct Owner(std::os::windows::io::OwnedHandle);

impl Owner {
    pub fn open(pid: &str, app: &Path) -> Result<Self> {
        let pid: i32 = pid.parse()?;
        if pid <= 1 {
            return Err("主程式識別碼無效".into());
        }
        #[cfg(target_os = "macos")]
        let path = {
            use std::{ffi::CStr, os::unix::ffi::OsStrExt};
            let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            if unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) } <= 0 {
                return Err(io::Error::last_os_error().into());
            }
            PathBuf::from(std::ffi::OsStr::from_bytes(
                CStr::from_bytes_until_nul(&buf)?.to_bytes(),
            ))
        };
        #[cfg(target_os = "linux")]
        let path = fs::read_link(format!("/proc/{pid}/exe"))?;
        #[cfg(windows)]
        let (path, handle) = {
            use std::os::windows::{
                ffi::OsStringExt,
                io::{FromRawHandle, OwnedHandle},
            };
            use windows_sys::Win32::System::Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                QueryFullProcessImageNameW,
            };
            let raw = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pid as u32,
                )
            };
            if raw == 0 {
                return Err(io::Error::last_os_error().into());
            }
            let handle = unsafe { OwnedHandle::from_raw_handle(raw as _) };
            let mut buf = vec![0u16; 32768];
            let mut size = buf.len() as u32;
            if unsafe { QueryFullProcessImageNameW(raw, 0, buf.as_mut_ptr(), &mut size) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
            (
                PathBuf::from(std::ffi::OsString::from_wide(&buf[..size as usize])),
                handle,
            )
        };
        if !fs::canonicalize(&path)?.starts_with(app) {
            return Err("主程式不屬於目前安裝".into());
        }
        #[cfg(unix)]
        return Ok(Self(pid));
        #[cfg(windows)]
        return Ok(Self(handle));
    }
    pub fn wait(&self) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            #[cfg(unix)]
            {
                if unsafe { libc::kill(self.0, 0) } != 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() == Some(libc::ESRCH) {
                        return Ok(());
                    }
                    return Err(error.into());
                }
                #[cfg(target_os = "linux")]
                if linuxPidExited(self.0) {
                    return Ok(());
                }
            }
            #[cfg(windows)]
            {
                use std::os::windows::io::AsRawHandle;
                use windows_sys::Win32::{
                    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
                    System::Threading::WaitForSingleObject,
                };
                match unsafe { WaitForSingleObject(self.0.as_raw_handle() as _, 0) } {
                    WAIT_OBJECT_0 => return Ok(()),
                    WAIT_TIMEOUT => (),
                    _ => return Err(io::Error::last_os_error().into()),
                }
            }
            if Instant::now() >= end {
                return Err("原主程式仍未退出，未更換應用程式".into());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(target_os = "linux")]
fn linuxStatExited(stat: &[u8]) -> bool {
    let Some(end) = stat.iter().rposition(|&b| b == b')') else {
        return false;
    };
    let Some(rest) = stat[end + 1..].strip_prefix(b" ") else {
        return false;
    };
    match rest.split_first() {
        Some((b'Z' | b'X' | b'x', tail)) => tail.first().is_none_or(u8::is_ascii_whitespace),
        _ => false,
    }
}

#[cfg(target_os = "linux")]
fn linuxPidExited(pid: i32) -> bool {
    // ACT: 讀取 /proc/<pid>/stat 將 zombie/dead 視為已退出，避免容器內 PID 1 不回收子進程時交接逾時；其他讀取錯誤保守視為仍存活直到逾時。
    match fs::read(format!("/proc/{pid}/stat")) {
        Ok(stat) => linuxStatExited(&stat),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

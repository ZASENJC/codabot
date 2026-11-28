use std::{
    io, mem,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
};
use windows_sys::Win32::{
    Foundation::{ERROR_BROKEN_PIPE, INVALID_HANDLE_VALUE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        },
        Pipes::PeekNamedPipe,
        Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
    },
};

pub(crate) fn resumeShell(pid: u32) -> io::Result<()> {
    // SAFETY: 快照和线程句柄只在此处拥有。目标是刚以 CREATE_SUSPENDED 创建、尚未运行且仍持有进程句柄的子进程。
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let snapshot = OwnedHandle::from_raw_handle(raw as _);
        let raw = snapshot.as_raw_handle() as _;
        let mut entry: THREADENTRY32 = mem::zeroed();
        entry.dwSize = mem::size_of_val(&entry) as u32;
        let mut found = Thread32First(raw, &mut entry);
        while found != 0 {
            if entry.th32OwnerProcessID == pid {
                let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                if thread == 0 {
                    return Err(io::Error::last_os_error());
                }
                let thread = OwnedHandle::from_raw_handle(thread as _);
                if ResumeThread(thread.as_raw_handle() as _) == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }
            found = Thread32Next(raw, &mut entry);
        }
        Err(io::Error::last_os_error())
    }
}

pub(super) fn available(reader: &io::PipeReader) -> io::Result<usize> {
    let mut count = 0;
    // SAFETY: 管道由本次调用独占，仅读取可用字节数，避免在无输出时阻塞取消。
    let ok = unsafe {
        PeekNamedPipe(
            reader.as_raw_handle() as _,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            &mut count,
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        if count == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        return Ok(count as usize);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
        Ok(0)
    } else {
        Err(error)
    }
}

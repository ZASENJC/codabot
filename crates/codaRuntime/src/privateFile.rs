//! 宿主私有文件的原子替换。目录与目标路径须由宿主确定，读改写的锁由调用方持有。
#![allow(non_snake_case)]
use std::{fs, io::Write, path::Path};
use uuid::Uuid;

/// 原子写文件（同目录临时文件 + 仅当前用户可读写：unix 0600、Windows 受保护 DACL + sync_all + rename）。
pub(crate) fn writeAtomicFile(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("目标路径缺少父目录"))?;
    fs::create_dir_all(parent)?;
    let fileName = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp = parent.join(format!(".{fileName}.{}.tmp", Uuid::new_v4()));
    {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        // Windows 没有 0o600：写入内容前先把临时文件改成只有当前用户可访问，改名就位后权限随文件保留。
        #[cfg(windows)]
        if let Err(err) = restrictToOwner(&tmp) {
            drop(file);
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Windows 上与 unix `0o600` 对应的私有文件权限：受保护的 DACL 只允许当前用户与 SYSTEM 访问，
/// 不继承上级目录（如安装目录旁的 `data/`）给 `Users` 的读取权限。
/// ACT: 卷本身不支持 ACL（FAT / exFAT 返回 ERROR_INVALID_FUNCTION 或 ERROR_NOT_SUPPORTED）时无权限可设，照常写入；
/// 其余失败一律报错，不写出其他本机用户可读的文件。
#[cfg(windows)]
fn restrictToOwner(path: &Path) -> std::io::Result<()> {
    use std::{io::Error, os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, HANDLE, LocalFree},
        Security::{
            Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            DACL_SECURITY_INFORMATION, GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            SetFileSecurityW, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    // SAFETY: 只调用 Win32 查询与设置接口；令牌信息缓冲区按返回长度分配并按 8 字节对齐，
    // 系统分配的 SID 字符串与安全描述符用完即以 LocalFree 释放。
    unsafe {
        let mut token: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(Error::last_os_error());
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
        let queried = GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), len, &mut len);
        let queryError = Error::last_os_error();
        CloseHandle(token);
        if queried == 0 {
            return Err(queryError);
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut sidText: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sidText) == 0 {
            return Err(Error::last_os_error());
        }
        let mut sidLen = 0;
        while *sidText.add(sidLen) != 0 {
            sidLen += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sidText, sidLen));
        LocalFree(sidText.cast());
        let sddl: Vec<u16> = format!("D:P(A;;FA;;;{sid})(A;;FA;;;SY)").encode_utf16().chain(Some(0)).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) == 0 {
            return Err(Error::last_os_error());
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let applied = SetFileSecurityW(wide.as_ptr(), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, descriptor);
        let applyError = Error::last_os_error();
        LocalFree(descriptor);
        if applied == 0 {
            let code = applyError.raw_os_error().unwrap_or_default() as u32;
            if code != ERROR_INVALID_FUNCTION && code != ERROR_NOT_SUPPORTED {
                return Err(applyError);
            }
        }
    }
    Ok(())
}

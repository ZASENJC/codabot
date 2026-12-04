//! Handle-relative Windows directory mutations and enumeration via NT kernel calls.
//! Never falls back to saved path strings when `GetFinalPathNameByHandleW` is unavailable
//! (such as on WSL 9P shares), preventing symlink/rename TOCTOU directory escapes.
#![allow(non_snake_case, non_upper_case_globals, unsafe_code)]

use cap_std::fs::Dir;
use std::{
    ffi::{OsString, c_void},
    fs::File as StdFile,
    io,
    mem::{self, offset_of, size_of},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    ptr::{null, null_mut},
    slice,
};

const statusSuccess: i32 = 0;
const statusNoMoreFiles: i32 = 0x8000_0006u32 as i32;
const statusAccessDenied: i32 = 0xC000_0022u32 as i32;
const statusObjectNameCollision: i32 = 0xC000_0035u32 as i32;
const statusDirectoryNotEmpty: i32 = 0xC000_0101u32 as i32;

const fileListDirectory: u32 = 0x0000_0001;
const fileReadAttributes: u32 = 0x0000_0080;
const deleteAccess: u32 = 0x0001_0000;
const synchronizeAccess: u32 = 0x0010_0000;

const fileAttributeNormal: u32 = 0x0000_0080;
const fileShareAll: u32 = 0x0000_0007;

const fileOpen: u32 = 0x0000_0001;
const fileCreate: u32 = 0x0000_0002;

const fileDirectoryFile: u32 = 0x0000_0001;
const fileSynchronousIoNonalert: u32 = 0x0000_0020;
const fileNonDirectoryFile: u32 = 0x0000_0040;
const fileOpenForBackupIntent: u32 = 0x0000_4000;
const fileOpenReparsePoint: u32 = 0x0020_0000;

const fileRenameInformationClass: u32 = 10;
const fileNamesInformationClass: u32 = 12;
const fileDispositionInformationClass: u32 = 13;
const fileDispositionInformationExClass: u32 = 64;
const fileDispositionDeleteAndPosix: u32 = 0x0000_0001 | 0x0000_0002;

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximumLength: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    rootDirectory: RawHandle,
    objectName: *mut UnicodeString,
    attributes: u32,
    securityDescriptor: *mut c_void,
    securityQualityOfService: *mut c_void,
}

#[repr(C)]
struct IoStatusBlock {
    statusOrPointer: *mut c_void,
    information: usize,
}

#[repr(C)]
struct FileRenameInfoPrefix {
    replaceIfExists: u8,
    rootDirectory: RawHandle,
    fileNameLength: u32,
    fileName: [u16; 1],
}

#[repr(C)]
struct FileNamesInformationHeader {
    nextEntryOffset: u32,
    fileIndex: u32,
    fileNameLength: u32,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        FileHandle: *mut RawHandle,
        DesiredAccess: u32,
        ObjectAttributes: *mut ObjectAttributes,
        IoStatusBlock: *mut IoStatusBlock,
        AllocationSize: *mut i64,
        FileAttributes: u32,
        ShareAccess: u32,
        CreateDisposition: u32,
        CreateOptions: u32,
        EaBuffer: *mut c_void,
        EaLength: u32,
    ) -> i32;

    fn NtSetInformationFile(
        FileHandle: RawHandle,
        IoStatusBlock: *mut IoStatusBlock,
        FileInformation: *const c_void,
        Length: u32,
        FileInformationClass: u32,
    ) -> i32;

    fn NtQueryDirectoryFile(
        FileHandle: RawHandle,
        Event: RawHandle,
        ApcRoutine: *const c_void,
        ApcContext: *const c_void,
        IoStatusBlock: *mut IoStatusBlock,
        FileInformation: *mut c_void,
        Length: u32,
        FileInformationClass: u32,
        ReturnSingleEntry: u8,
        FileName: *const UnicodeString,
        RestartScan: u8,
    ) -> i32;

    fn RtlNtStatusToDosError(Status: i32) -> u32;
}

fn ntStatusToIoError(status: i32) -> io::Error {
    match status {
        statusObjectNameCollision => io::Error::from_raw_os_error(183),
        statusAccessDenied => io::Error::from_raw_os_error(5),
        statusDirectoryNotEmpty => io::Error::from_raw_os_error(145),
        _ => {
            let dos = unsafe { RtlNtStatusToDosError(status) };
            if dos == 0 || dos == 317 {
                io::Error::other(format!("NTSTATUS 0x{:08x}", status as u32))
            } else {
                io::Error::from_raw_os_error(dos as i32)
            }
        }
    }
}

fn encodeSingleSegment(name: &str) -> io::Result<Vec<u16>> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
    {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "目录项名称无效"));
    }
    let wide: Vec<u16> = std::ffi::OsStr::new(name).encode_wide().collect();
    if wide.len().saturating_mul(2) > u16::MAX as usize {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "目录项名称过长"));
    }
    Ok(wide)
}

fn ntOpenRelative(
    dir: &Dir,
    wideName: &[u16],
    desiredAccess: u32,
    createDisposition: u32,
    createOptions: u32,
) -> io::Result<OwnedHandle> {
    let byteLen = u16::try_from(wideName.len().saturating_mul(2))
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "路径长度溢出"))?;
    let mut ustr = UnicodeString {
        length: byteLen,
        maximumLength: byteLen,
        buffer: if wideName.is_empty() {
            null_mut()
        } else {
            wideName.as_ptr() as *mut u16
        },
    };
    let mut oa = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        rootDirectory: dir.as_raw_handle(),
        objectName: &mut ustr,
        attributes: 0,
        securityDescriptor: null_mut(),
        securityQualityOfService: null_mut(),
    };
    let mut iosb = unsafe { mem::zeroed::<IoStatusBlock>() };
    let mut rawHandle: RawHandle = null_mut();
    let status = unsafe {
        NtCreateFile(
            &mut rawHandle,
            desiredAccess,
            &mut oa,
            &mut iosb,
            null_mut(),
            fileAttributeNormal,
            fileShareAll,
            createDisposition,
            createOptions,
            null_mut(),
            0,
        )
    };
    if status != statusSuccess {
        return Err(ntStatusToIoError(status));
    }
    if rawHandle.is_null() || rawHandle == (-1isize) as RawHandle {
        return Err(io::Error::other("NtCreateFile 返回无效句柄"));
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(rawHandle) })
}

fn ensureNotReparsePoint(handle: &OwnedHandle) -> io::Result<()> {
    let borrowed = handle.try_clone()?;
    let stdFile = StdFile::from(borrowed);
    let meta = stdFile.metadata()?;
    if crate::path::isSymlinkMeta(&meta) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "拒绝操作符号链接或重解析点",
        ));
    }
    Ok(())
}

pub(crate) fn winCreateDirAt(dir: &Dir, name: &str) -> io::Result<()> {
    let wide = encodeSingleSegment(name)?;
    let _created = ntOpenRelative(
        dir,
        &wide,
        fileListDirectory | synchronizeAccess,
        fileCreate,
        fileDirectoryFile | fileSynchronousIoNonalert | fileOpenReparsePoint,
    )?;
    Ok(())
}

pub(crate) fn winRemoveAt(dir: &Dir, name: &str, isDir: bool) -> io::Result<()> {
    let wide = encodeSingleSegment(name)?;
    let kindFlags = if isDir {
        fileDirectoryFile | fileOpenForBackupIntent
    } else {
        fileNonDirectoryFile
    };
    let handle = ntOpenRelative(
        dir,
        &wide,
        deleteAccess | synchronizeAccess | fileReadAttributes,
        fileOpen,
        kindFlags | fileOpenReparsePoint | fileSynchronousIoNonalert,
    )?;
    ensureNotReparsePoint(&handle)?;

    let mut iosb = unsafe { mem::zeroed::<IoStatusBlock>() };
    let dispoEx: u32 = fileDispositionDeleteAndPosix;
    let statusEx = unsafe {
        NtSetInformationFile(
            handle.as_raw_handle(),
            &mut iosb,
            (&raw const dispoEx).cast::<c_void>(),
            size_of::<u32>() as u32,
            fileDispositionInformationExClass,
        )
    };
    if statusEx == statusSuccess {
        return Ok(());
    }
    if statusEx == statusDirectoryNotEmpty || statusEx == statusAccessDenied {
        return Err(ntStatusToIoError(statusEx));
    }

    let deleteFlag: u8 = 1;
    let statusClassic = unsafe {
        NtSetInformationFile(
            handle.as_raw_handle(),
            &mut iosb,
            (&raw const deleteFlag).cast::<c_void>(),
            size_of::<u8>() as u32,
            fileDispositionInformationClass,
        )
    };
    if statusClassic != statusSuccess {
        return Err(ntStatusToIoError(statusClassic));
    }
    Ok(())
}

pub(crate) fn winRenameAt(
    fromDir: &Dir,
    fromName: &str,
    toDir: &Dir,
    toName: &str,
    replaceIfExists: bool,
) -> io::Result<()> {
    let fromWide = encodeSingleSegment(fromName)?;
    let toWide = encodeSingleSegment(toName)?;
    let srcHandle = ntOpenRelative(
        fromDir,
        &fromWide,
        deleteAccess | synchronizeAccess | fileReadAttributes,
        fileOpen,
        fileOpenForBackupIntent | fileOpenReparsePoint | fileSynchronousIoNonalert,
    )?;
    ensureNotReparsePoint(&srcHandle)?;

    let nameBytes = toWide.len() * size_of::<u16>();
    let nameOffset = offset_of!(FileRenameInfoPrefix, fileName);
    let totalBytes = (nameOffset + nameBytes).max(size_of::<FileRenameInfoPrefix>());
    let mut aligned = vec![0u64; totalBytes.div_ceil(size_of::<u64>())];
    let bufPtr = aligned.as_mut_ptr().cast::<u8>();
    unsafe {
        let headerPtr = bufPtr.cast::<FileRenameInfoPrefix>();
        (*headerPtr).replaceIfExists = u8::from(replaceIfExists);
        (*headerPtr).rootDirectory = toDir.as_raw_handle();
        (*headerPtr).fileNameLength = nameBytes as u32;
        std::ptr::copy_nonoverlapping(
            toWide.as_ptr().cast::<u8>(),
            bufPtr.add(nameOffset),
            nameBytes,
        );
    }

    let mut iosb = unsafe { mem::zeroed::<IoStatusBlock>() };
    let status = unsafe {
        NtSetInformationFile(
            srcHandle.as_raw_handle(),
            &mut iosb,
            bufPtr.cast::<c_void>(),
            totalBytes as u32,
            fileRenameInformationClass,
        )
    };
    if status != statusSuccess {
        return Err(ntStatusToIoError(status));
    }
    Ok(())
}

pub(crate) fn winReadDirNames(dir: &Dir) -> io::Result<Vec<OsString>> {
    let scanHandle = ntOpenRelative(
        dir,
        &[],
        fileListDirectory | synchronizeAccess,
        fileOpen,
        fileDirectoryFile | fileOpenForBackupIntent | fileSynchronousIoNonalert,
    )?;

    let mut out = Vec::new();
    let mut buf = vec![0u32; 4096];
    let bufBytes = buf.len() * size_of::<u32>();
    let headerSize = size_of::<FileNamesInformationHeader>();
    let mut restart: u8 = 1;

    loop {
        let mut iosb = unsafe { mem::zeroed::<IoStatusBlock>() };
        let status = unsafe {
            NtQueryDirectoryFile(
                scanHandle.as_raw_handle(),
                null_mut(),
                null(),
                null(),
                &mut iosb,
                buf.as_mut_ptr().cast::<c_void>(),
                bufBytes as u32,
                fileNamesInformationClass,
                0,
                null(),
                restart,
            )
        };
        restart = 0;
        if status == statusNoMoreFiles {
            break;
        }
        if status != statusSuccess {
            return Err(ntStatusToIoError(status));
        }
        let validBytes = iosb.information.min(bufBytes);
        if validBytes < headerSize {
            break;
        }

        let basePtr = buf.as_ptr().cast::<u8>();
        let mut offset = 0usize;
        loop {
            if offset + headerSize > validBytes {
                break;
            }
            let entry = unsafe {
                std::ptr::read_unaligned(basePtr.add(offset).cast::<FileNamesInformationHeader>())
            };
            let nameByteLen = entry.fileNameLength as usize;
            let nameStart = offset + headerSize;
            if nameByteLen.is_multiple_of(2)
                && nameByteLen > 0
                && nameStart.saturating_add(nameByteLen) <= validBytes
            {
                let u16Len = nameByteLen / 2;
                let wideSlice =
                    unsafe { slice::from_raw_parts(basePtr.add(nameStart).cast::<u16>(), u16Len) };
                let isDot = wideSlice == [u16::from(b'.')];
                let isDotDot = wideSlice == [u16::from(b'.'), u16::from(b'.')];
                if !isDot && !isDotDot {
                    out.push(OsString::from_wide(wideSlice));
                }
            }
            if entry.nextEntryOffset == 0 {
                break;
            }
            let next = offset.saturating_add(entry.nextEntryOffset as usize);
            if next <= offset || next >= validBytes {
                break;
            }
            offset = next;
        }
    }
    Ok(out)
}

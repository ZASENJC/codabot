//! 用系统默认应用打开文件或在文件管理器中显示，仅限电脑本机主人。
use super::{
    super::{Fail, text},
    Op, Out, Scope,
    fsPath::{forbidden, ioFail},
};
use serde_json::{Map, Value};
use std::{fs, path::Path, process::Command};

// 只把已知无宏文档和媒体交给系统关联程序；旧版可携宏格式（doc/xls/ppt/pps/pot）、含宏 OOXML（docm/xlsm/xlsb/pptm/ppsm）、
// 具备 OLE/DDE 外联风险的 rtf，以及快捷方式、脚本、无后缀与未知类型只能在文件夹中显示。
const documentExtensions: &[&str] = &[
    "txt", "md", "markdown", "json", "csv", "tsv", "log", "pdf", "png", "jpg", "jpeg", "gif",
    "webp", "avif", "bmp", "tif", "tiff", "ico", "mp3", "wav", "flac", "ogg", "m4a", "aac", "opus",
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "srt", "vtt", "docx", "dotx", "xlsx", "xltx",
    "pptx", "ppsx", "potx", "odt", "ods", "odp", "epub",
];

#[cfg(target_os = "linux")]
fn isExecutableMagic(head: &[u8]) -> bool {
    if head.starts_with(b"#!") {
        return true;
    }
    if head.len() < 4 {
        return false;
    }
    matches!(
        &head[..4],
        b"\x7fELF"
            | [0xfe, 0xed, 0xfa, 0xce]
            | [0xce, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe]
            | [0xbe, 0xba, 0xfe, 0xca]
            | [0xca, 0xfe, 0xba, 0xbf]
            | [0xbf, 0xba, 0xfe, 0xca]
    )
}

#[cfg(target_os = "linux")]
fn executable(path: &Path, info: &fs::Metadata) -> bool {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    if info.permissions().mode() & 0o111 == 0 {
        return false;
    }
    // NTFS/exFAT/CIFS 挂载卷常默认带 +x 位；仅当文件头为 ELF、Shebang 或 Mach-O，或无法读取头部时拒绝。
    let Ok(mut file) = fs::File::open(path) else {
        return true;
    };
    let mut head = [0u8; 4];
    let mut filled = 0;
    while filled < head.len() {
        match file.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return true,
        }
    }
    isExecutableMagic(&head[..filled])
}

#[cfg(all(unix, not(target_os = "linux")))]
fn executable(_: &Path, info: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    info.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &Path, _: &fs::Metadata) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn fileUrlForDbus(path: &Path) -> Option<String> {
    let url = url::Url::from_file_path(path).ok()?;
    let encoded = url
        .as_str()
        .replace('\\', "%5C")
        .replace('"', "%22")
        .replace('\'', "%27")
        .replace(',', "%2C");
    if encoded
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    Some(encoded)
}

/// Linux 上优先经 D-Bus `org.freedesktop.FileManager1.ShowItems` 高亮目标文件，参数数组直传不经 shell。
#[cfg(target_os = "linux")]
fn tryRevealViaDbus(path: &Path) -> bool {
    let Some(uri) = fileUrlForDbus(path) else {
        return false;
    };
    let gdbusArg = format!(r#"["{uri}"]"#);
    let mut gdbus = Command::new("gdbus");
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut gdbus);
    if let Ok(status) = gdbus
        .args([
            "call",
            "--session",
            "--timeout",
            "2",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &gdbusArg,
            r#""""#,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        return status.success();
    }

    let dbusArg = format!("array:string:{uri}");
    let mut dbusSend = Command::new("dbus-send");
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut dbusSend);
    dbusSend
        .args([
            "--session",
            "--print-reply",
            "--reply-timeout=2000",
            "--dest=org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
            &dbusArg,
            "string:",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// 参数数组直接启动系统程序，不经 shell。
fn opener(op: Op, path: &Path) -> Command {
    let reveal = op == Op::FileReveal;
    if cfg!(windows) {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        let mut command = Command::new(Path::new(&windows).join("explorer.exe"));
        command.current_dir(coda_core::path::windowsNeutralWorkingDir());
        if reveal {
            command.arg("/select,");
        }
        command.arg(path);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/bin/open");
        if reveal {
            command.arg("-R");
        }
        command.arg(path);
        command
    } else {
        let mut command = Command::new("xdg-open");
        #[cfg(target_os = "linux")]
        coda_core::linuxEnv::stripFlatpakLibraryPath(&mut command);
        command.arg(if reveal {
            path.parent().unwrap_or(path)
        } else {
            path
        });
        command
    }
}

/// 在电脑的默认浏览器里打开内核登录页（手机发起登录时用）。只接受 https 网址，参数直接交给系统程序，不经 shell。
pub(crate) fn openUrl(url: &str) -> std::io::Result<()> {
    if cfg!(target_os = "android")
        || !url.starts_with("https://")
        || url.len() > 4096
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(std::io::Error::other("不支持的网址"));
    }
    openDirectory(Path::new(url))
}

/// 在系统文件管理器中打开目录（诊断日志文件夹等宿主自有目录，调用方负责授权）。
pub(crate) fn openDirectory(path: &Path) -> std::io::Result<()> {
    let mut child = opener(Op::FileOpen, path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub(super) fn handle(op: Op, scope: &Scope, input: &Map<String, Value>) -> Result<Out, Fail> {
    if cfg!(target_os = "android") {
        return Err(forbidden("移动端不支持直接打开本地文件"));
    }
    let directory = text(input, "directory", 1, 4096)?;
    let requested = text(input, "path", 0, 4096)?;
    if !scope.caller.localOwner {
        return Err(forbidden(if op == Op::FileOpen {
            "仅支持桌面客户端或本机开发页面直接打开文件"
        } else {
            "仅支持桌面客户端或本机开发页面打开文件所在位置"
        }));
    }
    let (_, path) = scope.file(directory, requested, false)?;
    let info = fs::metadata(&path).map_err(ioFail)?;
    if op == Op::FileOpen {
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !info.is_file()
            || !documentExtensions.contains(&extension.as_str())
            || executable(&path, &info)
        {
            return Err(forbidden(
                "此文件类型不支持直接打开，请右键选择在文件夹中打开",
            ));
        }
    }
    #[cfg(target_os = "linux")]
    if op == Op::FileReveal && tryRevealViaDbus(&path) {
        return Ok(Out::Data(Value::Null));
    }
    let mut child = opener(op, &path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(ioFail)?;
    std::thread::spawn(move || child.wait());
    Ok(Out::Data(Value::Null))
}

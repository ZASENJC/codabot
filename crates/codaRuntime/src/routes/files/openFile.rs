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

#[cfg(unix)]
fn executable(info: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    info.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &fs::Metadata) -> bool {
    false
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
    // 定位工作目录本身：直接打开它，而不是在上一级里选中。macOS 上带扩展名的目录可能是应用，打开等于启动，仍只选中
    let package = cfg!(target_os = "macos") && path.extension().is_some();
    if op == Op::FileReveal && requested.is_empty() && !package {
        openDirectory(&path).map_err(ioFail)?;
        return Ok(Out::Data(Value::Null));
    }
    if op == Op::FileOpen {
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !info.is_file() || !documentExtensions.contains(&extension.as_str()) || executable(&info)
        {
            return Err(forbidden(
                "此文件类型不支持直接打开，请右键选择在文件夹中打开",
            ));
        }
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

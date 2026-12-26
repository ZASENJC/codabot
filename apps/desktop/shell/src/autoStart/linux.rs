use super::{
    AutoStartSpec, AutoStartState, sanitizeAppName, startHiddenArg, validateExePath,
    writeFileAtomic,
};
use std::{
    ffi::CString,
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

fn isFlatpak() -> bool {
    std::env::var_os("FLATPAK_ID").is_some_and(|v| !v.is_empty())
}

fn autostartDir() -> Result<PathBuf, String> {
    if let Some(raw) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(raw);
        if path.is_absolute() {
            return Ok(path.join("autostart"));
        }
    }
    let home =
        crate::layout::user_home_dir().map_err(|err| format!("无法获取用户主目录：{err}"))?;
    Ok(home.join(".config").join("autostart"))
}

fn desktopFilePath(safeId: &str) -> Result<PathBuf, String> {
    Ok(autostartDir()?.join(format!("{safeId}.desktop")))
}

fn escapeDesktopString(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            _ => out.push(ch),
        }
    }
    out
}

fn escapeDesktopExecArg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        match ch {
            '\\' => out.push_str(r"\\\\"),
            '"' => out.push_str(r#"\\""#),
            '`' => out.push_str(r"\\`"),
            '$' => out.push_str(r"\\$"),
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn unescapeDesktopString(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn splitDesktopExecArgs(execLine: &str) -> Vec<String> {
    let unescaped = unescapeDesktopString(execLine);
    let mut args = Vec::new();
    let mut current = String::new();
    let mut inToken = false;
    let mut inQuotes = false;
    let mut chars = unescaped.chars();

    while let Some(ch) = chars.next() {
        if inQuotes {
            if ch == '\\' {
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                }
            } else if ch == '"' {
                inQuotes = false;
            } else {
                current.push(ch);
            }
        } else if ch.is_whitespace() {
            if inToken {
                args.push(std::mem::take(&mut current));
                inToken = false;
            }
        } else if ch == '"' {
            inQuotes = true;
            inToken = true;
        } else if ch == '\\' {
            inToken = true;
            if let Some(escaped) = chars.next() {
                current.push(escaped);
            }
        } else {
            inToken = true;
            current.push(ch);
        }
    }
    if inToken {
        args.push(current);
    }
    args
}

fn desktopExecHasArg(execLine: &str, target: &str) -> bool {
    splitDesktopExecArgs(execLine)
        .into_iter()
        .skip(1)
        .any(|arg| arg == target)
}

fn isExecutableFile(path: &Path) -> bool {
    if !fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    let Ok(cPath) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(cPath.as_ptr(), libc::X_OK) == 0 }
}

/// 系统包安装（`/opt/<optDir>/bin/launcher`）时优先写入 `/usr/bin/<pkgSlug>` 包装脚本，
/// 保留其中的 `CODA_LINUX_PACKAGE_FORMAT=deb|rpm` 环境变量；开发态或便携解压目录照常指向当前可执行文件。
fn resolveAutostartExe(spec: &AutoStartSpec, currentExe: &Path) -> PathBuf {
    if !spec.isDev {
        let optPrefix = PathBuf::from("/opt").join(crate::native::linuxOptDirName());
        if currentExe.starts_with(&optPrefix) {
            let wrapper = PathBuf::from("/usr/bin").join(crate::native::linuxPkgSlug());
            if isExecutableFile(&wrapper) {
                return wrapper;
            }
        }
    }
    currentExe.to_path_buf()
}

fn buildDesktopEntry(appName: &str, exe: &str, icon: &str, startHidden: bool) -> String {
    let escapedName = escapeDesktopString(appName);
    let escapedIcon = escapeDesktopString(icon);
    let escapedExe = escapeDesktopExecArg(exe);
    let execLine = if startHidden {
        format!("{escapedExe} {startHiddenArg}")
    } else {
        escapedExe
    };
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName={escapedName}\nIcon={escapedIcon}\nExec={execLine}\nX-GNOME-Autostart-enabled=true\nHidden=false\nTerminal=false\n"
    )
}

pub(super) fn status(_spec: &AutoStartSpec, safeId: &str) -> Result<AutoStartState, String> {
    if isFlatpak() {
        return Ok(AutoStartState {
            supported: false,
            enabled: false,
            startHidden: false,
        });
    }
    let path = desktopFilePath(safeId)?;
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(AutoStartState {
                supported: true,
                enabled: false,
                startHidden: false,
            });
        }
        Err(err) => return Err(format!("检查开机自启配置失败：{err}")),
    };
    if !meta.is_file() {
        return Ok(AutoStartState {
            supported: true,
            enabled: false,
            startHidden: false,
        });
    }
    let content =
        fs::read_to_string(&path).map_err(|err| format!("读取开机自启配置失败：{err}"))?;

    let mut sawSection = false;
    let mut inDesktopEntry = false;
    let mut disabled = false;
    let mut execLine: Option<&str> = None;

    for rawLine in content.lines() {
        let line = rawLine.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            sawSection = true;
            inDesktopEntry = line == "[Desktop Entry]";
            continue;
        }
        if sawSection && !inDesktopEntry {
            continue;
        }
        let Some((rawKey, rawVal)) = line.split_once('=') else {
            continue;
        };
        let key = rawKey.trim();
        let val = rawVal.trim();
        if (key == "Hidden" && val.eq_ignore_ascii_case("true"))
            || (key == "X-GNOME-Autostart-enabled" && val.eq_ignore_ascii_case("false"))
        {
            disabled = true;
        } else if key == "Exec" {
            execLine = Some(val);
        }
    }

    if disabled {
        return Ok(AutoStartState {
            supported: true,
            enabled: false,
            startHidden: false,
        });
    }
    let Some(exec) = execLine.filter(|line| !line.trim().is_empty()) else {
        return Ok(AutoStartState {
            supported: true,
            enabled: false,
            startHidden: false,
        });
    };
    let startHidden = desktopExecHasArg(exec, startHiddenArg);
    Ok(AutoStartState {
        supported: true,
        enabled: true,
        startHidden,
    })
}

pub(super) fn apply(
    spec: &AutoStartSpec,
    safeId: &str,
    enabled: bool,
    startHidden: bool,
) -> Result<AutoStartState, String> {
    if isFlatpak() {
        if enabled {
            return Err("Flatpak 沙箱环境暂不支持直接配置 XDG 开机自启".to_owned());
        }
        return Ok(AutoStartState {
            supported: false,
            enabled: false,
            startHidden,
        });
    }
    let path = desktopFilePath(safeId)?;
    if enabled {
        let currentExe =
            std::env::current_exe().map_err(|err| format!("无法获取当前可执行文件路径：{err}"))?;
        let exePath = resolveAutostartExe(spec, &currentExe);
        let exe = validateExePath(&exePath)?;
        let appName = sanitizeAppName(&spec.appName, safeId);
        let icon = crate::native::linuxPkgSlug();
        let content = buildDesktopEntry(&appName, &exe, icon, startHidden);
        writeFileAtomic(&path, &content)?;
        return Ok(AutoStartState {
            supported: true,
            enabled: true,
            startHidden,
        });
    }
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("删除开机自启配置失败：{err}")),
    }
    Ok(AutoStartState {
        supported: true,
        enabled: false,
        startHidden,
    })
}

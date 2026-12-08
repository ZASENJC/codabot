use super::{AutoStartSpec, AutoStartState, sanitizeAppName, startHiddenArg, validateExePath};
use std::{io, path::PathBuf};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE},
};

const runKeyPath: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn valueName(spec: &AutoStartSpec, safeId: &str) -> String {
    let appName = sanitizeAppName(&spec.appName, safeId);
    if spec.isDev {
        format!("{appName} ({safeId})")
    } else {
        appName
    }
}

fn resolveExePath(spec: &AutoStartSpec) -> Result<String, String> {
    let path: PathBuf = if !spec.isDev {
        let launcher = spec
            .installDir
            .join("app")
            .join("Resources")
            .join("app")
            .join("startupLauncher.exe");
        if launcher.is_file() {
            launcher
        } else {
            std::env::current_exe().map_err(|err| format!("无法获取当前可执行文件路径：{err}"))?
        }
    } else {
        std::env::current_exe().map_err(|err| format!("无法获取当前可执行文件路径：{err}"))?
    };
    validateExePath(&path)
}

fn commandLineHasArg(command: &str, target: &str) -> bool {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return false;
    }
    let rest = if let Some(afterOpen) = trimmed.strip_prefix('"') {
        let Some(closeIdx) = afterOpen.find('"') else {
            return false;
        };
        &afterOpen[closeIdx + 1..]
    } else {
        match trimmed.find(char::is_whitespace) {
            Some(wsIdx) => &trimmed[wsIdx..],
            None => return false,
        }
    };
    rest.split_whitespace().any(|token| {
        let unquoted = token
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(token);
        unquoted == target
    })
}

pub(super) fn status(spec: &AutoStartSpec, safeId: &str) -> Result<AutoStartState, String> {
    let name = valueName(spec, safeId);
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let runKey = match hkcu.open_subkey_with_flags(runKeyPath, KEY_READ) {
        Ok(key) => key,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(AutoStartState {
                supported: true,
                enabled: false,
                startHidden: false,
            });
        }
        Err(err) => return Err(format!("读取开机自启注册表项失败：{err}")),
    };
    let rawValue: String = match runKey.get_value(&name) {
        Ok(value) => value,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Ok(AutoStartState {
                supported: true,
                enabled: false,
                startHidden: false,
            });
        }
        Err(err) => return Err(format!("读取开机自启注册表值失败：{err}")),
    };
    if rawValue.trim().is_empty() {
        return Ok(AutoStartState {
            supported: true,
            enabled: false,
            startHidden: false,
        });
    }
    let startHidden = commandLineHasArg(&rawValue, startHiddenArg);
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
    let name = valueName(spec, safeId);
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let exe = resolveExePath(spec)?;
        let command = if startHidden {
            format!("\"{exe}\" {startHiddenArg}")
        } else {
            format!("\"{exe}\"")
        };
        let (runKey, _) = hkcu
            .create_subkey(runKeyPath)
            .map_err(|err| format!("打开开机自启注册表项失败：{err}"))?;
        runKey
            .set_value(&name, &command)
            .map_err(|err| format!("写入开机自启注册表值失败：{err}"))?;
        return Ok(AutoStartState {
            supported: true,
            enabled: true,
            startHidden,
        });
    }
    match hkcu.open_subkey_with_flags(runKeyPath, KEY_WRITE) {
        Ok(runKey) => match runKey.delete_value(&name) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("删除开机自启注册表值失败：{err}")),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("打开开机自启注册表项失败：{err}")),
    }
    Ok(AutoStartState {
        supported: true,
        enabled: false,
        startHidden,
    })
}

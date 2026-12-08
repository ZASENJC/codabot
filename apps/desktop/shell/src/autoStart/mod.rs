#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use std::path::Path;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

pub(crate) const startHiddenArg: &str = "--start-hidden";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoStartSpec {
    pub identifier: String,
    pub appName: String,
    pub installDir: PathBuf,
    pub isDev: bool,
    pub isSmoke: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoStartState {
    pub supported: bool,
    pub enabled: bool,
    pub startHidden: bool,
}

pub fn status(spec: &AutoStartSpec) -> Result<AutoStartState, String> {
    if spec.isSmoke {
        return Ok(AutoStartState {
            supported: false,
            enabled: false,
            startHidden: false,
        });
    }
    let safeId = safeIdentifier(&spec.identifier)?;
    #[cfg(windows)]
    {
        windows::status(spec, safeId)
    }
    #[cfg(target_os = "macos")]
    {
        macos::status(spec, safeId)
    }
    #[cfg(target_os = "linux")]
    {
        linux::status(spec, safeId)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = safeId;
        Ok(AutoStartState {
            supported: false,
            enabled: false,
            startHidden: false,
        })
    }
}

pub fn apply(
    spec: &AutoStartSpec,
    enabled: bool,
    startHidden: bool,
) -> Result<AutoStartState, String> {
    if spec.isSmoke {
        if enabled {
            return Err("隔离启动检查模式不支持修改开机自启".to_owned());
        }
        return Ok(AutoStartState {
            supported: false,
            enabled: false,
            startHidden,
        });
    }
    let safeId = safeIdentifier(&spec.identifier)?;
    #[cfg(windows)]
    {
        windows::apply(spec, safeId, enabled, startHidden)
    }
    #[cfg(target_os = "macos")]
    {
        macos::apply(spec, safeId, enabled, startHidden)
    }
    #[cfg(target_os = "linux")]
    {
        linux::apply(spec, safeId, enabled, startHidden)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = safeId;
        if enabled {
            return Err("当前平台不支持开机自启".to_owned());
        }
        Ok(AutoStartState {
            supported: false,
            enabled: false,
            startHidden,
        })
    }
}

fn safeIdentifier(id: &str) -> Result<&str, String> {
    if id.is_empty() || id.len() > 128 {
        return Err("应用标识长度无效，无法配置开机自启".to_owned());
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("应用标识包含非法字符，无法配置开机自启".to_owned());
    }
    if id == "." || id == ".." || id.contains("..") {
        return Err("应用标识包含非法路径段，无法配置开机自启".to_owned());
    }
    Ok(id)
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn validateExePath(path: &Path) -> Result<String, String> {
    if !path.is_absolute() {
        return Err("可执行文件路径必须为绝对路径".to_owned());
    }
    let Some(text) = path.to_str() else {
        return Err("可执行文件路径包含无效的 UTF-8 字符".to_owned());
    };
    if text.is_empty() {
        return Err("可执行文件路径为空".to_owned());
    }
    if text.chars().any(|c| c == '"' || c.is_control()) {
        return Err("可执行文件路径包含非法字符".to_owned());
    }
    Ok(text.to_owned())
}

#[cfg(any(windows, target_os = "linux"))]
fn sanitizeAppName(appName: &str, fallback: &str) -> String {
    let cleaned: String = appName.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn writeFileAtomic(path: &Path, content: &str) -> Result<(), String> {
    use std::{
        fs::{self, OpenOptions},
        io::{ErrorKind, Write},
        os::unix::fs::OpenOptionsExt,
        sync::atomic::{AtomicU64, Ordering},
    };

    static tmpSeq: AtomicU64 = AtomicU64::new(0);

    let parent = path
        .parent()
        .ok_or_else(|| "开机自启文件路径缺少父目录".to_owned())?;
    let fileName = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "开机自启文件名无效".to_owned())?;
    fs::create_dir_all(parent).map_err(|err| format!("创建开机自启目录失败：{err}"))?;

    let pid = std::process::id();
    let mut lastErr = None;
    let mut tmpPath = None;
    let mut file = None;
    for _ in 0..16 {
        let seq = tmpSeq.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{fileName}.tmp.{pid}.{seq}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&candidate)
        {
            Ok(opened) => {
                tmpPath = Some(candidate);
                file = Some(opened);
                break;
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                lastErr = Some(err);
            }
            Err(err) => {
                return Err(format!("创建开机自启临时文件失败：{err}"));
            }
        }
    }
    let (Some(tmpPath), Some(mut file)) = (tmpPath, file) else {
        let detail = lastErr
            .map(|err| err.to_string())
            .unwrap_or_else(|| "临时文件名冲突".to_owned());
        return Err(format!("创建开机自启临时文件失败：{detail}"));
    };

    let writeResult = file
        .write_all(content.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(err) = writeResult {
        let _ = fs::remove_file(&tmpPath);
        return Err(format!("写入开机自启文件失败：{err}"));
    }
    if let Err(err) = fs::rename(&tmpPath, path) {
        let _ = fs::remove_file(&tmpPath);
        return Err(format!("替换开机自启文件失败：{err}"));
    }
    Ok(())
}

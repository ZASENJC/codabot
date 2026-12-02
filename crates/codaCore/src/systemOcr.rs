//! 平台系统级离线 OCR 基础原语（语言规范化、辅助程序路径解析与只读状态探测）。
//! 桌面 macOS 复用 `coda_core::supervisor::processGroup` 在受监管进程组中探测 `systemOcr`，
//! 其余平台与移动端返回 `supported: false`。
#![allow(non_snake_case, non_upper_case_globals)]

use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(all(target_os = "macos", feature = "supervisor"))]
const probeTimeout: std::time::Duration = std::time::Duration::from_secs(15);
#[cfg(all(target_os = "macos", feature = "supervisor"))]
const maxProbeOutputBytes: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemOcrStatus {
    pub supported: bool,
    pub engine: String,
    pub platform: String,
    pub label: String,
    pub languages: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binaryPath: Option<String>,
}

#[cfg(all(target_os = "macos", feature = "supervisor"))]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStatusOutput {
    supported: bool,
    #[serde(default)]
    engine: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    error: Option<String>,
}

pub fn applySanitizedBaseEnv(command: &mut Command) {
    command.env_clear();
    for key in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "TMPDIR",
        "TEMP",
        "TMP",
        "LANG",
        "LC_ALL",
        "SYSTEMROOT",
        "SystemRoot",
        "WINDIR",
        "COMSPEC",
    ] {
        if let Some(val) = std::env::var_os(key) {
            command.env(key, val);
        }
    }
}

fn isExecutableFile(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

pub fn currentPlatformName() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        std::env::consts::OS
    }
}

pub fn normalizeOcrLanguage(raw: Option<&str>) -> String {
    let trimmed = raw.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return "auto".to_owned();
    }
    match trimmed {
        "auto" | "zh-Hans" | "zh-Hant" | "en-US" | "ja-JP" | "ko-KR" | "fr-FR" | "ru-RU" => {
            trimmed.to_owned()
        }
        "zh" | "zh-CN" => "zh-Hans".to_owned(),
        "zh-TW" | "zh-HK" => "zh-Hant".to_owned(),
        "en" => "en-US".to_owned(),
        "ja" => "ja-JP".to_owned(),
        "ko" => "ko-KR".to_owned(),
        "fr" => "fr-FR".to_owned(),
        "ru" => "ru-RU".to_owned(),
        _ => "auto".to_owned(),
    }
}

/// 解析本机系统 OCR 辅助程序路径（只从宿主受信资产目录或包内资源查找，不接受页面任意路径）。
pub fn resolveSystemOcrBinary(hint: Option<&Path>) -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(h) = hint {
        if isExecutableFile(h) {
            return Some(h.to_path_buf());
        }
        candidates.push(h.join("systemOcr"));
        candidates.push(h.join("desktop/native/systemOcr"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(macosDir) = exe.parent()
        && let Some(contentsDir) = macosDir.parent()
    {
        candidates.push(contentsDir.join("Resources/app/systemOcr"));
    }
    candidates.into_iter().find(|cand| isExecutableFile(cand))
}

#[cfg(all(target_os = "macos", feature = "supervisor"))]
fn spawnBoundedReader(
    mut reader: std::io::PipeReader,
    limit: usize,
) -> std::thread::JoinHandle<Vec<u8>> {
    use std::io::{self, Read};
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let keep = n.min(limit.saturating_sub(buf.len()));
                    buf.extend_from_slice(&chunk[..keep]);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        buf
    })
}

#[cfg(all(target_os = "macos", feature = "supervisor"))]
fn runProbeBlocking(binary: &Path) -> Result<String, String> {
    use crate::supervisor::processGroup::ShellChild;
    use std::{
        io,
        process::Stdio,
        time::{Duration, Instant},
    };

    let mut command = Command::new(binary);
    command.arg("--status");
    applySanitizedBaseEnv(&mut command);
    command.stdin(Stdio::null());

    let (stdoutReader, stdoutWriter) =
        io::pipe().map_err(|err| format!("创建探针管道失败：{err}"))?;
    let (stderrReader, stderrWriter) =
        io::pipe().map_err(|err| format!("创建探针管道失败：{err}"))?;
    command.stdout(stdoutWriter).stderr(stderrWriter);

    let mut child = ShellChild::spawn(&mut command)
        .map_err(|err| format!("启动系统 OCR 探针失败：{err}"))?;
    drop(command);
    let stdoutHandle = spawnBoundedReader(stdoutReader, maxProbeOutputBytes);
    let stderrHandle = spawnBoundedReader(stderrReader, maxProbeOutputBytes);

    let deadline = Instant::now() + probeTimeout;
    loop {
        match child.exited() {
            Ok(true) => break,
            Ok(false) => {}
            Err(err) => {
                drop(child);
                let _ = stdoutHandle.join();
                let _ = stderrHandle.join();
                return Err(format!("读取系统 OCR 探针状态失败：{err}"));
            }
        }
        if Instant::now() >= deadline {
            drop(child);
            let _ = stdoutHandle.join();
            let _ = stderrHandle.join();
            return Err(format!(
                "探测系统 OCR 引擎超时（{} 秒）",
                probeTimeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    let _status = child
        .finish()
        .map_err(|err| format!("回收系统 OCR 探针失败：{err}"))?;
    let stdoutBytes = stdoutHandle
        .join()
        .map_err(|_| "读取系统 OCR 探针输出失败".to_owned())?;
    let _ = stderrHandle.join();
    Ok(String::from_utf8_lossy(&stdoutBytes).into_owned())
}

pub async fn probeSystemOcr(hint: Option<&Path>) -> SystemOcrStatus {
    let platform = currentPlatformName().to_owned();
    #[cfg(not(all(target_os = "macos", feature = "supervisor")))]
    {
        let _ = hint;
        SystemOcrStatus {
            supported: false,
            engine: "unsupported".to_owned(),
            platform,
            label: "系统 OCR".to_owned(),
            languages: vec!["auto".to_owned()],
            reason: Some("当前平台暂未接入系统级 OCR，可使用多模态大模型 OCR。".to_owned()),
            binaryPath: None,
        }
    }
    #[cfg(all(target_os = "macos", feature = "supervisor"))]
    {
        let Some(binary) = resolveSystemOcrBinary(hint) else {
            return SystemOcrStatus {
                supported: false,
                engine: "macosVision".to_owned(),
                platform,
                label: "macOS 实况文本 (Vision)".to_owned(),
                languages: vec!["auto".to_owned()],
                reason: Some(
                    "未找到内置 systemOcr 辅助程序（开发模式请先执行构建生成 build/desktop/native/systemOcr）。"
                        .to_owned(),
                ),
                binaryPath: None,
            };
        };

        let binaryForTask = binary.clone();
        let probeResult = tokio::task::spawn_blocking(move || runProbeBlocking(&binaryForTask))
            .await
            .map_err(|err| format!("探测任务异常：{err}"))
            .and_then(|res| res);

        match probeResult {
            Ok(stdout) => match serde_json::from_str::<RawStatusOutput>(&stdout) {
                Ok(parsed) => SystemOcrStatus {
                    supported: parsed.supported,
                    engine: if parsed.engine.is_empty() {
                        "macosVision".to_owned()
                    } else {
                        parsed.engine
                    },
                    platform: if parsed.platform.is_empty() {
                        platform
                    } else {
                        parsed.platform
                    },
                    label: if parsed.label.is_empty() {
                        "macOS 实况文本 (Vision)".to_owned()
                    } else {
                        parsed.label
                    },
                    languages: if parsed.languages.is_empty() {
                        vec!["auto".to_owned(), "zh-Hans".to_owned(), "en-US".to_owned()]
                    } else {
                        parsed.languages
                    },
                    reason: parsed.error,
                    binaryPath: Some(binary.to_string_lossy().to_string()),
                },
                Err(_) => SystemOcrStatus {
                    supported: false,
                    engine: "macosVision".to_owned(),
                    platform,
                    label: "macOS 实况文本 (Vision)".to_owned(),
                    languages: vec!["auto".to_owned()],
                    reason: Some("无法解析系统 OCR 探针输出。".to_owned()),
                    binaryPath: Some(binary.to_string_lossy().to_string()),
                },
            },
            Err(reason) => SystemOcrStatus {
                supported: false,
                engine: "macosVision".to_owned(),
                platform,
                label: "macOS 实况文本 (Vision)".to_owned(),
                languages: vec!["auto".to_owned()],
                reason: Some(format!("探测系统 OCR 引擎失败：{reason}")),
                binaryPath: Some(binary.to_string_lossy().to_string()),
            },
        }
    }
}

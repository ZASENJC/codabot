//! 专用音频结果写入前的校验：文件头、`ffprobe` 解析出的容器与流。对照 `routes/workspaces/files/write.ts`。
//! ACT: 只用受限的一次性子进程（固定参数、`pipe` 协议、30 秒期限），不依赖 N2 的执行器。
use super::{
    super::Fail,
    fsPath::{badRequest, coded},
};
use crate::settings::readJson;
use axum::http::StatusCode;
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub(super) const ffmpegRequired: &str = "FFMPEG_REQUIRED";
const versionTimeout: Duration = Duration::from_secs(15);
const probeTimeout: Duration = Duration::from_secs(30);
const outputLimit: u64 = 4 * 1024 * 1024;

fn signatureMatches(bytes: &[u8], extension: &str) -> bool {
    let head = &bytes[..bytes.len().min(16)];
    let second = head.get(1).copied().unwrap_or(0);
    let first = head.first().copied().unwrap_or(0);
    match extension {
        "wav" => head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WAVE"),
        "flac" => head.starts_with(b"fLaC"),
        "ogg" | "opus" => head.starts_with(b"OggS"),
        "aac" => first == 0xff && second & 0xf6 == 0xf0,
        "mp3" => {
            head.starts_with(b"ID3")
                || (first == 0xff
                    && second & 0xf6 != 0xf0
                    && second & 0xe0 == 0xe0
                    && second & 0x06 != 0)
        }
        // `audio/mp4` 与 `video/mp4` 都接受；avif 与 QuickTime 不算。
        "m4a" => {
            head.get(4..8) == Some(b"ftyp")
                && !head[8..].windows(4).any(|w| w == b"avif" || w == b"avis")
                && head.get(8..12) != Some(b"qt  ")
        }
        _ => false,
    }
}

/// 固定参数启动，超时即杀；继承环境时去掉会让 FFmpeg 落日志文件的 `FFREPORT`。
fn run(program: &Path, args: &[&str], input: Vec<u8>, timeout: Duration) -> Option<Vec<u8>> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "linux")]
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut command);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().eq_ignore_ascii_case("FFREPORT") {
            command.env_remove(key);
        }
    }
    #[cfg(windows)]
    {
        // 工作目录切离安装目录，免得占住目录挡住更新换包。
        command.current_dir(coda_core::path::windowsNeutralWorkingDir());
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    }
    let mut child = command.spawn().ok()?;
    #[cfg(windows)]
    let job = coda_core::supervisor::processGroup::Group::tryAdopt(
        std::os::windows::io::AsRawHandle::as_raw_handle(&child),
    );
    let stdin = child.stdin.take();
    let writer = std::thread::spawn(move || stdin.map(|mut pipe| pipe.write_all(&input)));
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        stdout.map(|pipe| pipe.take(outputLimit).read_to_end(&mut output));
        output
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                #[cfg(windows)]
                if let Some(job) = &job {
                    let _ = job.terminate();
                }
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    #[cfg(windows)]
    if let Some(job) = job {
        let _ = job.terminate();
    }
    let _ = writer.join();
    let output = reader.join().ok()?;
    status?.success().then_some(output)
}

#[cfg(target_os = "linux")]
fn isExecutable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

#[cfg(target_os = "linux")]
fn onPath(name: &str) -> Option<PathBuf> {
    let paths = coda_core::linuxEnv::augmentedPath(None);
    std::env::split_paths(&paths)
        .filter(|directory| !directory.as_os_str().is_empty())
        .map(|directory| directory.join(name))
        .find(|path| isExecutable(path))
}

#[cfg(not(target_os = "linux"))]
fn onPath(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(name))
        .find(|path| path.is_file())
}

/// 与 `@coda/ffmpeg` 的 `getToolStatus` 同一查找顺序：已下载版本优先，其次 `PATH`，按设置的模式取舍。
fn tool(data: &Path, mode: &str, name: &str) -> Option<PathBuf> {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let downloaded = data
        .join("ffmpeg")
        .join(format!("{platform}-{arch}"))
        .join(&file);
    let path = if mode != "system" && downloaded.is_file() {
        downloaded
    } else if mode == "download" {
        return None;
    } else {
        onPath(&file)?
    };
    let version = run(&path, &["-version"], Vec::new(), versionTimeout)?;
    version
        .starts_with(format!("{name} version ").as_bytes())
        .then_some(path)
}

pub(super) fn validate(data: &Path, bytes: &[u8], extension: &str) -> Result<(), Fail> {
    if bytes.is_empty() || !signatureMatches(bytes, extension) {
        return Err(badRequest("音频结果内容与格式不符"));
    }
    let settings = readJson(data, "settings.json").map_err(|_| super::super::unavailable())?;
    let mode = settings["settings"]["ffmpeg"]["mode"]
        .as_str()
        .unwrap_or("auto");
    let (Some(_), Some(ffprobe)) = (tool(data, mode, "ffmpeg"), tool(data, mode, "ffprobe")) else {
        return Err(coded(
            StatusCode::FAILED_DEPENDENCY,
            "当前操作需要 FFmpeg，请在插件管理下载安装或配置可用版本后重试。",
            ffmpegRequired,
        ));
    };
    let args = [
        "-v",
        "error",
        "-protocol_whitelist",
        "pipe",
        "-show_entries",
        "format=format_name:stream=codec_type,codec_name",
        "-of",
        "json",
        "-i",
        "pipe:0",
    ];
    let output = run(&ffprobe, &args, bytes.to_vec(), probeTimeout);
    let invalid = || badRequest("音频结果不包含有效的受支持音频流");
    let result: Value = serde_json::from_slice(&output.ok_or_else(invalid)?)
        .map_err(|_| badRequest("音频结果无法解析"))?;
    let format = match extension {
        "m4a" => "mov",
        "opus" => "ogg",
        other => other,
    };
    let formatMatches = result["format"]["format_name"]
        .as_str()
        .is_some_and(|names| names.split(',').any(|name| name == format));
    let streams = result["streams"].as_array().filter(|s| !s.is_empty());
    let audioOnly = streams.is_some_and(|streams| {
        streams.iter().all(|stream| {
            stream["codec_type"] == "audio"
                && (extension != "opus" || stream["codec_name"] == "opus")
        })
    });
    if !formatMatches || !audioOnly {
        return Err(invalid());
    }
    Ok(())
}

//! 只在 Codex 音频通道转换容器。使用已有 FFmpeg 和固定参数，不接收命令、URL 或用户路径。
use super::*;
use crate::{executors::process, routes::resolveFfmpegPrograms, settings::SettingsStore};
use coda_core::storage::WriteMode;
use std::{path::Path, process::Command, time::Duration};

fn container(mut bytes: &[u8]) -> Option<&'static str> {
    // ID3v2 是可选标签，并非音频容器。AAC 和 MP3 都可能把它放在真实首帧之前。
    while bytes.starts_with(b"ID3") {
        let tag = bytes.get(..10)?;
        if !(2..=4).contains(&tag[3]) || tag[6..].iter().any(|b| b & 0x80 != 0) {
            return None;
        }
        let size = tag[6..].iter().fold(0usize, |n, b| (n << 7) + *b as usize);
        let footer = if tag[3] == 4 && tag[5] & 0x10 != 0 {
            10
        } else {
            0
        };
        bytes = bytes.get((10 + size + footer)..)?;
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        return Some("wav");
    }
    if bytes.starts_with(b"FORM") && matches!(bytes.get(8..12), Some(b"AIFF" | b"AIFC")) {
        return Some("aiff");
    }
    if bytes.get(4..8) == Some(b"ftyp") {
        return Some("mov");
    }
    if bytes.starts_with(b"OggS") {
        return Some("ogg");
    }
    if bytes.starts_with(b"fLaC") {
        return Some("flac");
    }
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        return Some("matroska");
    }
    if bytes.starts_with(b"caff") {
        return Some("caf");
    }
    if bytes.len() > 1 && bytes[0] == 0xff && bytes[1] & 0xf6 == 0xf0 {
        return Some("aac");
    }
    if bytes.len() > 2
        && bytes[0] == 0xff
        && bytes[1] & 0xe6 == 0xe2
        && bytes[1] & 0x18 != 0x08
        && bytes[2] & 0xf0 != 0xf0
        && bytes[2] & 0x0c != 0x0c
    {
        return Some("mp3");
    }
    None
}

pub(super) async fn codex(
    data: &Path,
    bytes: Vec<u8>,
    limit: usize,
    cancel: &CancellationToken,
) -> Result<(Vec<u8>, String)> {
    let format = container(&bytes).context("无法识别音频格式，请改用 WAV 或 MP3")?;
    if format == "wav" || format == "mp3" {
        return Ok((
            bytes,
            if format == "wav" {
                "audio/wav"
            } else {
                "audio/mpeg"
            }
            .to_owned(),
        ));
    }
    ensure!(!cancel.is_cancelled(), "发送已取消");
    let root = data.to_owned();
    let (dir, program) = tokio::task::spawn_blocking(move || -> Result<_> {
        let settings = SettingsStore::open(&root)?;
        let programs = resolveFfmpegPrograms(&root, &settings)
            .context("此音频需在电脑安装 FFmpeg，或直接选择 WAV 或 MP3")?;
        let mut builder = tempfile::Builder::new();
        builder.prefix("botAudio");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(&root)?;
        ScopedFiles::openUnleased(dir.path())?.write(
            "input",
            &bytes,
            WriteMode::Exclusive,
            None,
        )?;
        Ok((dir, programs.ffmpeg))
    })
    .await??;
    // 只解码指定容器的第一条音轨，禁用网络与 MOV 外部引用。用可定位临时文件兼容索引在文件尾的录音。
    let mut command = Command::new(program.canonicalize()?);
    command.current_dir(dir.path()).args([
        "-nostdin",
        "-n",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-threads",
        "1",
        "-f",
        format,
    ]);
    if format == "mov" {
        command.args(["-enable_drefs", "0", "-use_absolute_path", "0"]);
    }
    command
        .args([
            "-i",
            "input",
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-map_metadata",
            "-1",
            "-ac",
            "1",
            "-ar",
            "24000",
            "-c:a",
            "pcm_s16le",
            "-fs",
        ])
        .arg((limit + 1).to_string())
        .args(["-f", "wav", "audio.wav"]);
    let result = tokio::select! {biased;
        _=cancel.cancelled()=>bail!("发送已取消"),
        result=process::run(command,1024,Duration::from_secs(45))=>result.map_err(|_|anyhow!("无法完成本机音频转换，请检查 FFmpeg 或改用 WAV、MP3"))?,
    };
    ensure!(
        result.status.success(),
        "电脑无法解码音频，请检查文件或改用 WAV、MP3"
    );
    let output = tokio::task::spawn_blocking(move || -> Result<_> {
        let files = ScopedFiles::openUnleased(dir.path())?;
        ensure!(
            files.stat("audio.wav")?.size <= limit as u64,
            "音频转为 WAV 后过大，请发送较短的片段或 MP3 文件"
        );
        let bytes = files.read("audio.wav", limit)?;
        ensure!(
            bytes.len() > 80 && container(&bytes) == Some("wav"),
            "音频中没有可读取的声音"
        );
        Ok(bytes)
    })
    .await??;
    Ok((output, "audio/wav".to_owned()))
}

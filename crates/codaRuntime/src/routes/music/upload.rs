//! 音乐直连来源上传、状态查询与删除（`/api/ai/music/uploads/{create,content,status,remove}`）。
//! 复用工作区边界、配对来源内部文件保护、WriteQueue 独占写锁与账号模型网关受信代发（`aud="codaGateway"`），
//! 不经过伙伴音乐通道，不暴露访问令牌，支持按 `requestId` 幂等重入。
use super::service::sourceError;
use super::{
    super::{
        Caller, Control, Fail,
        files::fsPath::{self, coded, fail, forbidden, ioFail},
        invalidField, text,
    },
    manifest::{
        ProjectOrigin, accountFail, conflict, isValidUuid, parseTenant, readManifestAllowOffline,
    },
};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use crate::executors::ffmpeg::FfmpegPrograms;
use crate::{builtinTools::mediaGeneration::bilibili, media::MediaTaskEngine, routes::SettingsStore};
use axum::http::StatusCode;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, GatewayMediaResponse, GatewayPayer, LinkedModel, SourceLink},
    modelId::isLinked,
    oidc::Tenant,
    storage::{LockKind, PathKey, WriteQueue},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

const maxDirectUploadBytes: u64 = 20 * 1024 * 1024;
const maxDirectDurationMs: u64 = 600_000;
const maxGatewayReplyBytes: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UploadReceipt {
    directory: String,
    projectId: String,
    siteId: Tenant,
    userId: String,
    requestId: String,
    path: String,
    sha256: String,
    state: ReceiptState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sourceId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fileName: Option<String>,
    /// 音源由关联账号保管时，记下上传时选的模型，续查和删除据此找回同一条关联。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modelId: Option<String>,
}

impl UploadReceipt {
    fn source(&self) -> Result<Option<SourceLink>, Fail> {
        sourceOf(self.modelId.as_deref())
    }
}

/// 关联账号的模型对应哪一条关联，其他模型由主账号付费。
fn sourceOf(modelId: Option<&str>) -> Result<Option<SourceLink>, Fail> {
    let linked = LinkedModel::parse(modelId.unwrap_or_default()).map_err(accountFail)?;
    Ok(linked.map(|model| model.source))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ReceiptState {
    #[serde(alias = "creating")]
    Uploading,
    Created,
}

fn isDirectSourceId(raw: &str) -> bool {
    raw.len() == 37
        && raw.starts_with("msrc_")
        && raw.as_bytes()[5..]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

fn validReceipt(receipt: &UploadReceipt) -> bool {
    isValidUuid(&receipt.projectId)
        && isValidUuid(&receipt.requestId)
        && receipt.sha256.len() == 64
        && receipt
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && receipt
            .sourceId
            .as_deref()
            .is_none_or(isDirectSourceId)
        && receipt.source().is_ok()
}

fn extensionMime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "m4a" => "audio/mp4",
        "opus" => "audio/opus",
        _ => "application/octet-stream",
    }
}

fn normalizeAudioMime(raw: &str) -> String {
    let base = raw.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    match base.as_str() {
        "audio/mp3" => "audio/mpeg".to_owned(),
        "audio/x-wav" | "audio/wave" => "audio/wav".to_owned(),
        "audio/x-flac" => "audio/flac".to_owned(),
        _ => base,
    }
}

fn isSupportedMusicSourceMime(mime: &str) -> bool {
    matches!(
        mime,
        "audio/mpeg"
            | "audio/wav"
            | "audio/ogg"
            | "audio/opus"
            | "audio/flac"
            | "audio/aac"
            | "audio/mp4"
    )
}

fn detectAudioMime(bytes: &[u8], fallback: &str) -> String {
    let header = &bytes[..bytes.len().min(32)];
    let mime = normalizeAudioMime(fallback);
    if header.len() >= 12 && header.starts_with(b"RIFF") && &header[8..12] == b"WAVE" {
        return "audio/wav".to_owned();
    }
    if header.starts_with(b"fLaC") {
        return "audio/flac".to_owned();
    }
    if header.starts_with(b"OggS") {
        return if mime == "audio/opus" {
            "audio/opus"
        } else {
            "audio/ogg"
        }
        .to_owned();
    }
    if header.len() >= 2 && header[0] == 0xff && (header[1] & 0xf6) == 0xf0 {
        return "audio/aac".to_owned();
    }
    if header.starts_with(b"ID3")
        || (header.len() >= 2
            && header[0] == 0xff
            && (header[1] & 0xe0) == 0xe0
            && (header[1] & 0x06) != 0)
    {
        return "audio/mpeg".to_owned();
    }
    if header.len() >= 12 && &header[4..8] == b"ftyp" {
        let brand = &header[8..12];
        if matches!(brand, b"avif" | b"avis" | b"heic" | b"qt  ") {
            return "application/octet-stream".to_owned();
        }
        return "audio/mp4".to_owned();
    }
    mime
}

fn u16le(b: &[u8], o: usize) -> Option<u16> {
    let s = b.get(o..o + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn u32le(b: &[u8], o: usize) -> Option<u32> {
    let s = b.get(o..o + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u32be(b: &[u8], o: usize) -> Option<u32> {
    let s = b.get(o..o + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn u64be(b: &[u8], o: usize) -> Option<u64> {
    let s = b.get(o..o + 8)?;
    Some(u64::from_be_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn probeWavDurationMs(bytes: &[u8]) -> Option<u64> {
    let mut offset = 12usize;
    let mut byteRate = 0u64;
    let mut dataLen = 0u64;
    for _ in 0..1024 {
        let id = bytes.get(offset..offset + 4)?;
        let size = u32le(bytes, offset + 4)? as usize;
        let body = offset + 8;
        if id == b"fmt " && size >= 16 {
            byteRate = u32le(bytes, body + 8)? as u64;
        } else if id == b"data" {
            dataLen = (size as u64).min(bytes.len().saturating_sub(body) as u64);
        }
        let next = body.checked_add(size)?.checked_add(size & 1)?;
        if next <= offset || next > bytes.len() {
            break;
        }
        offset = next;
    }
    if byteRate == 0 || dataLen == 0 {
        return None;
    }
    Some(dataLen.saturating_mul(1000) / byteRate)
}

fn probeFlacDurationMs(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 42 || (bytes[4] & 0x7f) != 0 {
        return None;
    }
    let s = &bytes[8..42];
    let sampleRate = ((s[10] as u64) << 12) | ((s[11] as u64) << 4) | ((s[12] as u64) >> 4);
    let totalSamples =
        (((s[13] & 0x0f) as u64) << 32) | (u32be(s, 14)? as u64);
    if sampleRate == 0 || totalSamples == 0 {
        return None;
    }
    Some(totalSamples.saturating_mul(1000) / sampleRate)
}

fn probeMp4(bytes: &[u8]) -> Result<Option<u64>, Fail> {
    let mut offset = 0usize;
    let mut moovRange = None;
    for _ in 0..256 {
        if offset.checked_add(8).is_none_or(|end| end > bytes.len()) {
            break;
        }
        let rawSize = u32be(bytes, offset).unwrap_or(0) as u64;
        let boxType = &bytes[offset + 4..offset + 8];
        let (size, dataStart) = if rawSize == 1 {
            let ext = u64be(bytes, offset + 8)
                .and_then(|v| usize::try_from(v).ok())
                .ok_or_else(|| fail(StatusCode::UNPROCESSABLE_ENTITY, "M4A 音频容器结构损坏"))?;
            let ds = offset
                .checked_add(16)
                .ok_or_else(|| fail(StatusCode::UNPROCESSABLE_ENTITY, "M4A 音频容器结构损坏"))?;
            (ext, ds)
        } else if rawSize == 0 {
            (bytes.len() - offset, offset + 8)
        } else {
            let sz = usize::try_from(rawSize)
                .map_err(|_| fail(StatusCode::UNPROCESSABLE_ENTITY, "M4A 音频容器结构损坏"))?;
            (sz, offset + 8)
        };
        let boxEnd = offset
            .checked_add(size)
            .ok_or_else(|| fail(StatusCode::UNPROCESSABLE_ENTITY, "M4A 音频容器结构损坏"))?;
        if size < dataStart - offset || boxEnd > bytes.len() {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "M4A 音频容器结构损坏"));
        }
        if boxType == b"moov" {
            moovRange = Some((dataStart, boxEnd));
            break;
        }
        offset = boxEnd;
    }
    let Some((mut cur, moovEnd)) = moovRange else {
        return Ok(None);
    };
    let mut durationMs = None;
    for _ in 0..256 {
        if cur.checked_add(8).is_none_or(|end| end > moovEnd) {
            break;
        }
        let size = u32be(bytes, cur)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let boxType = &bytes[cur + 4..cur + 8];
        let Some(childEnd) = cur.checked_add(size) else {
            return Err(fail(StatusCode::UNPROCESSABLE_ENTITY, "M4A 音频容器结构损坏"));
        };
        if size < 8 || childEnd > moovEnd {
            break;
        }
        let body = cur + 8;
        if boxType == b"mvhd" && size >= 28 {
            let version = bytes[body];
            if version == 0 {
                if let (Some(ts), Some(dur)) = (u32be(bytes, body + 12), u32be(bytes, body + 16))
                    && ts > 0
                    && dur > 0
                {
                    durationMs = Some((dur as u64).saturating_mul(1000) / (ts as u64));
                }
            } else if version == 1 && size >= 40
                && let (Some(ts), Some(dur)) = (u32be(bytes, body + 20), u64be(bytes, body + 24))
                && ts > 0
                && dur > 0
            {
                durationMs = Some(dur.saturating_mul(1000) / (ts as u64));
            }
        } else if boxType == b"trak" {
            // 扫描 trak 内是否含视频轨 hdlr("vide")，本地预检即提前拦截视频 MP4。
            let slice = &bytes[body..childEnd];
            if slice.windows(4).any(|w| w == b"vide") {
                return Err(fail(
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "不支持视频文件作为音乐来源，请先提取音频",
                ));
            }
        }
        cur = childEnd;
    }
    Ok(durationMs)
}

fn probeOggDurationMs(bytes: &[u8]) -> Result<Option<u64>, Fail> {
    if bytes.len() < 28 || &bytes[0..4] != b"OggS" || bytes[4] != 0 {
        return Ok(None);
    }
    let segCount = bytes[26] as usize;
    let payloadStart = 27 + segCount;
    if payloadStart > bytes.len() {
        return Ok(None);
    }
    let payloadLen: usize = bytes[27..payloadStart].iter().map(|&n| n as usize).sum();
    let payload = bytes.get(payloadStart..payloadStart + payloadLen).unwrap_or(&[]);
    let (sampleRate, preSkip) = if payload.len() >= 30 && payload[0] == 1 && &payload[1..7] == b"vorbis" {
        (u32le(payload, 12).unwrap_or(0) as u64, 0u64)
    } else if payload.len() >= 19 && &payload[0..8] == b"OpusHead" {
        (48_000u64, u16le(payload, 10).unwrap_or(0) as u64)
    } else {
        return Err(fail(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "仅支持单音轨 OGG Vorbis 或 Opus 音频",
        ));
    };
    if sampleRate == 0 {
        return Ok(None);
    }
    let serial = u32le(bytes, 14).unwrap_or(0);
    let scanStart = bytes.len().saturating_sub(65536);
    for pos in (scanStart..=bytes.len().saturating_sub(27)).rev() {
        if &bytes[pos..pos + 4] == b"OggS"
            && bytes[pos + 4] == 0
            && u32le(bytes, pos + 14) == Some(serial)
        {
            let lo = u32le(bytes, pos + 6).unwrap_or(u32::MAX);
            let hi = u32le(bytes, pos + 10).unwrap_or(u32::MAX);
            if lo == u32::MAX && hi == u32::MAX {
                continue;
            }
            let granule = ((hi as u64) << 32) | (lo as u64);
            let samples = granule.saturating_sub(preSkip);
            return Ok(Some(samples.saturating_mul(1000) / sampleRate));
        }
    }
    Ok(None)
}

fn precheckAudioDuration(mimeType: &str, bytes: &[u8]) -> Result<(), Fail> {
    let durationMs = match mimeType {
        "audio/wav" => probeWavDurationMs(bytes),
        "audio/flac" => probeFlacDurationMs(bytes),
        "audio/mp4" => probeMp4(bytes)?,
        "audio/ogg" | "audio/opus" => probeOggDurationMs(bytes)?,
        _ => None,
    };
    if let Some(ms) = durationMs
        && ms > maxDirectDurationMs
    {
        return Err(fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "来源音频时长不能超过 600 秒（10 分钟）",
        ));
    }
    Ok(())
}

fn hexLower(bytes: &[u8]) -> String {
    const digits: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(digits[(byte >> 4) as usize] as char);
        out.push(digits[(byte & 0x0f) as usize] as char);
    }
    out
}

fn digestFile(path: &Path) -> Result<String, Fail> {
    let before = fs::symlink_metadata(path).map_err(ioFail)?;
    if !before.is_file() || before.is_symlink() {
        return Err(forbidden("只能上传工作区内的普通文件"));
    }
    let mut file = File::open(path).map_err(ioFail)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(ioFail)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let after = fs::symlink_metadata(path).map_err(ioFail)?;
    if !after.is_file()
        || after.is_symlink()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(conflict("来源文件发生变化"));
    }
    Ok(hexLower(&hasher.finalize()))
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
/// 用一次完整解码测量立体声差分声道（L−R）的最高电平（volumedetect），
/// 供伪立体声（声道数为 2 但左右完全一致）判定；ffmpeg 失败或输出无法解析时返回 `None`。
async fn measureSideMaxVolumeDb(programs: &FfmpegPrograms, input: &Path) -> Option<f64> {
    use crate::executors::process;
    use std::{process::Command, time::Duration};

    let mut command = Command::new(&programs.ffmpeg);
    command
        .arg("-v")
        .arg("info")
        .arg("-i")
        .arg(input)
        .arg("-af")
        .arg("pan=mono|c0=c0-c1,volumedetect")
        .arg("-f")
        .arg("null")
        .arg("-");
    let result = process::run(command, 64 * 1024, Duration::from_secs(120))
        .await
        .ok()?;
    if !result.status.success() {
        return None;
    }
    // volumedetect 在结尾打印 `max_volume: -91.0 dB`（静音时为 -inf）；进度行以 \r 分隔，逐段扫描取最后一个。
    let mut maxVolume: Option<f64> = None;
    for segment in result.stderrTail.split(['\n', '\r']) {
        let Some(pos) = segment.find("max_volume:") else {
            continue;
        };
        let token = segment[pos + "max_volume:".len()..]
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if token.starts_with("-inf") {
            maxVolume = Some(f64::NEG_INFINITY);
        } else if let Ok(value) = token.parse::<f64>() {
            maxVolume = Some(value);
        }
    }
    maxVolume
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
/// 「司凤化」翻唱模板上传预处理（对照原翻唱工作室 `src/media.js` 的 `preprocessForCover`）：
/// 把原曲立体声差信号以反相写入左右声道，并在同相中置叠加干净和弦载波；单声道和中原曲指纹严格
/// 抵消为 0 且非静音，立体声差声道完整保留原曲伴奏。输出 44.1 kHz 立体声 192 kbps MP3。
/// 原模板只按声道数分流：单声道输入把全部内容按 ±0.55·M 反相编码，立体声输入只保留 0.75(L−R)
/// 伴奏差分；此处补充原模板遗漏的伪立体声边界——声道数为 2 但左右完全一致（AI 生成/转制音频
/// 常见）时 stereo 差分等于纯静音、原曲全部丢失，按差分电平实测改走单声道等效分支。
/// FFmpeg 不可用、探测失败或转码失败时返回 `None`，调用方按原始字节上传（与未预处理行为一致）。
async fn preprocessCoverAudio(
    programs: &FfmpegPrograms,
    input: &Path,
    uploadDir: &Path,
) -> Option<Vec<u8>> {
    use crate::executors::process;
    use std::{process::Command, time::Duration};

    fn jsonSeconds(value: &Value) -> Option<f64> {
        match value {
            Value::String(text) => text.trim().parse::<f64>().ok(),
            Value::Number(number) => number.as_f64(),
            _ => None,
        }
    }

    // 对照原实现 `probeAudio`：时长必须有效，声道只接受单/双声道。
    let mut probeCommand = Command::new(&programs.ffprobe);
    probeCommand
        .arg("-v")
        .arg("error")
        .arg("-select_streams")
        .arg("a:0")
        .arg("-show_entries")
        .arg("stream=codec_name,sample_rate,channels,duration:format=duration")
        .arg("-of")
        .arg("json")
        .arg(input);
    let probe = process::run(probeCommand, 256 * 1024, Duration::from_secs(30))
        .await
        .ok()?;
    if !probe.status.success() {
        return None;
    }
    let parsed: Value = serde_json::from_slice(&probe.stdout).ok()?;
    let stream = parsed.get("streams")?.as_array()?.first()?;
    let channels = stream.get("channels")?.as_u64()?;
    if channels != 1 && channels != 2 {
        return None;
    }
    let durationSeconds = stream
        .get("duration")
        .and_then(jsonSeconds)
        .or_else(|| parsed.get("format")?.get("duration").and_then(jsonSeconds))?;
    if !durationSeconds.is_finite() || durationSeconds <= 0.0 {
        return None;
    }
    // 超过上传上限的输入即使预处理也会被网关拒绝，跳过以节省转码。
    if durationSeconds * 1000.0 > maxDirectDurationMs as f64 {
        return None;
    }
    // 对照原实现 `dur = min(上限, max(10, ceil(时长)))`；原站 480 秒上限对应其 8 分钟上传限制，
    // 本站直连来源上限为 600 秒（10 分钟），载波时长随之收口。
    let dur = durationSeconds.ceil().clamp(10.0, 600.0);
    // 声道数为 2 但左右声道完全一致（差分电平贴近静音地板）时，stereo 差分表达式会得到纯静音、
    // 原曲全部丢失；此类伪立体声与单声道一样按 ±0.55·M 反相编码中置内容（0.275(L+R) 与单声道
    // 输入的 0.55·M 完全等价），与原模板单声道分支同一设计。检测失败时按原 stereo 分支处理。
    let sideMaxDb = if channels == 2 {
        measureSideMaxVolumeDb(programs, input).await
    } else {
        None
    };
    let pseudoStereo = channels == 2 && matches!(sideMaxDb, Some(db) if db < -40.0);
    let sideExpr = if channels == 1 {
        "pan=stereo|c0=0.55*c0|c1=-0.55*c0"
    } else if pseudoStereo {
        "pan=stereo|c0=0.275*c0+0.275*c1|c1=-0.275*c0-0.275*c1"
    } else {
        "pan=stereo|c0=0.75*c0-0.75*c1|c1=-0.75*c0+0.75*c1"
    };
    tracing::info!(
        "音乐来源上传预处理：{}分支（channels={channels}{}）",
        if channels == 1 {
            "单声道"
        } else if pseudoStereo {
            "伪立体声"
        } else {
            "立体声"
        },
        sideMaxDb.map_or(String::new(), |db| format!("，差分峰值 {db:.1} dB")),
    );
    let carrier = format!(
        "aevalsrc=0.14*sin(2*PI*220*t)*(0.8+0.2*sin(2*PI*0.4*t))+0.09*sin(2*PI*277.18*t)+0.07*sin(2*PI*329.63*t):s=44100:d={dur}"
    );
    let filterComplex = format!(
        "[0:a]aresample=44100,{sideExpr}[side];[1:a]pan=stereo|c0=c0|c1=c0[mid];[side][mid]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.95[out]"
    );
    let outputPath = uploadDir.join(format!(".coverPrep-{}.mp3", Uuid::new_v4().simple()));
    struct TempOutput(PathBuf);
    impl Drop for TempOutput {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let temp = TempOutput(outputPath);
    let mut command = Command::new(&programs.ffmpeg);
    command
        .arg("-v")
        .arg("error")
        .arg("-i")
        .arg(input)
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg(&carrier)
        .arg("-filter_complex")
        .arg(&filterComplex)
        .arg("-map")
        .arg("[out]")
        .arg("-ac")
        .arg("2")
        .arg("-ar")
        .arg("44100")
        .arg("-c:a")
        .arg("libmp3lame")
        .arg("-b:a")
        .arg("192k")
        .arg("-map_metadata")
        .arg("-1")
        .arg("-y")
        .arg(&temp.0);
    let result = process::run(command, 64 * 1024, Duration::from_secs(180))
        .await
        .ok()?;
    if !result.status.success() {
        let detail: String = result.stderrTail.trim().chars().take(300).collect();
        tracing::warn!("音乐来源上传预处理转码失败，按原始字节上传：{detail}");
        return None;
    }
    let readPath = temp.0.clone();
    let bytes = blocking(move || fs::read(&readPath).map_err(ioFail))
        .await
        .ok()?;
    if bytes.is_empty()
        || bytes.len() as u64 > maxDirectUploadBytes
        || detectAudioMime(&bytes, "audio/mpeg") != "audio/mpeg"
    {
        return None;
    }
    Some(bytes)
}

struct PreparedUpload {
    fileName: String,
    mimeType: String,
    bytes: Vec<u8>,
}

fn prepareUpload(target: &Path) -> Result<PreparedUpload, Fail> {
    let before = fs::symlink_metadata(target).map_err(ioFail)?;
    if !before.is_file() || before.is_symlink() {
        return Err(forbidden("只能上传工作区内的普通文件"));
    }
    if before.len() == 0 {
        return Err(fail(StatusCode::BAD_REQUEST, "不能上传空音频文件"));
    }
    if before.len() > maxDirectUploadBytes {
        return Err(fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            "来源音频大小不能超过 20 MiB",
        ));
    }
    let mut file = File::open(target).map_err(ioFail)?;
    let mut bytes = Vec::with_capacity(before.len() as usize);
    file.read_to_end(&mut bytes).map_err(ioFail)?;
    if bytes.is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "不能上传空音频文件"));
    }
    if bytes.len() as u64 > maxDirectUploadBytes {
        return Err(fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            "来源音频大小不能超过 20 MiB",
        ));
    }
    let mimeType = normalizeAudioMime(&detectAudioMime(&bytes, extensionMime(target)));
    if !isSupportedMusicSourceMime(&mimeType) {
        return Err(fail(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "仅支持 MP3、WAV、FLAC、M4A、AAC、OGG 音频文件",
        ));
    }
    precheckAudioDuration(&mimeType, &bytes)?;
    let after = fs::symlink_metadata(target).map_err(ioFail)?;
    if !after.is_file()
        || after.is_symlink()
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
    {
        return Err(conflict("文件在上传准备期间发生变化，请重试"));
    }
    let fileName = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "audio".to_owned());
    Ok(PreparedUpload {
        fileName,
        mimeType,
        bytes,
    })
}

fn safeExtensionForMime(mime: &str) -> &'static str {
    match mime {
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "audio/flac" => "flac",
        "audio/mp4" => "m4a",
        "audio/aac" => "aac",
        "audio/opus" => "opus",
        _ => "ogg",
    }
}

fn buildMultipartUpload(requestId: &str, mimeType: &str, bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = format!("codaMusicSrc{}", Uuid::new_v4().simple());
    let ext = safeExtensionForMime(mimeType);
    let mut body = Vec::with_capacity(bytes.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"request_id\"\r\n\r\n{requestId}\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"source.{ext}\"\r\n\
             Content-Type: {mimeType}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// 逐段确保 `.coda/musicUploads` 存在，仅对尚不存在的目录加写锁并拒绝软链接。
fn ensureUploadDir(root: &Path) -> Result<(), Fail> {
    let mut current = root.to_path_buf();
    for segment in [".coda", "musicUploads"] {
        let next = current.join(segment);
        match fsPath::lstat(&next)? {
            Some(info) => {
                if info.is_symlink() {
                    return Err(coded(
                        StatusCode::FORBIDDEN,
                        "不能通过符号链接操作文件",
                        "ELOOP",
                    ));
                }
                if !info.is_dir() {
                    return Err(ioFail(io::ErrorKind::NotADirectory.into()));
                }
            }
            None => {
                let key = PathKey::resolve(&next).map_err(|_| super::super::unavailable())?;
                let _guard = WriteQueue::global()
                    .acquireLocal(&[key], LockKind::Write, false, None, None)
                    .map_err(|_| {
                        coded(
                            StatusCode::CONFLICT,
                            "文件正在使用，请等待操作完成",
                            "EBUSY",
                        )
                    })?;
                if let Err(error) = fs::create_dir(&next)
                    && error.kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(ioFail(error));
                }
            }
        }
        current = fsPath::canonical(&next)?;
        if !fsPath::isWithin(root, &current) {
            return Err(forbidden("只能操作当前工作区内的文件"));
        }
    }
    fsPath::resolve(root, ".coda/musicUploads", false)?;
    Ok(())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Fail> + Send + 'static,
) -> Result<T, Fail> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| super::super::unavailable())?
}

struct AccountUploadContext<'a> {
    project: super::manifest::DesktopProject,
    effectiveSiteId: Tenant,
    userId: String,
    payer: GatewayPayer,
    account: &'a Arc<DesktopAccountAuthority>,
}

async fn resolveAccountContext<'a>(
    directory: &Path,
    requestedSite: Option<Tenant>,
    accountOpt: Option<&'a Arc<DesktopAccountAuthority>>,
    modelId: Option<&str>,
) -> Result<AccountUploadContext<'a>, Fail> {
    let project = readManifestAllowOffline(directory).await?;
    if project.origin == ProjectOrigin::Cloud
        && (project.boundSiteId.is_none() || project.userId.is_none())
    {
        return Err(conflict("工程尚未完成站点绑定，不能进行联网生产"));
    }
    if project.origin == ProjectOrigin::Cloud
        && requestedSite.is_some()
        && requestedSite != Some(project.siteId)
    {
        return Err(conflict("工程已绑定其他站点"));
    }
    let account = accountOpt.ok_or_else(|| {
        fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "客户端 SSO 服务地址不能为空",
        )
    })?;
    let current = account.currentAccount().await.map_err(accountFail)?;
    let Some(user) = current.user.filter(|_| current.signedIn) else {
        return Err(fail(StatusCode::UNAUTHORIZED, "尚未登录账号"));
    };
    let Some(snapshot) = current.snapshot else {
        return Err(fail(StatusCode::UNAUTHORIZED, "尚未登录账号"));
    };
    let effectiveSiteId = if project.origin == ProjectOrigin::Cloud {
        if snapshot.tenant != project.siteId {
            return Err(forbidden("当前登录账号不属于所选租户，请切换租户重新登录"));
        }
        if project.userId.as_deref() != Some(user.id.as_str()) {
            return Err(conflict("工程绑定的账号已切换，请切回原账号"));
        }
        project.siteId
    } else {
        let effective = requestedSite.unwrap_or(snapshot.tenant);
        if snapshot.tenant != effective {
            return Err(forbidden("当前登录账号不属于所选租户，请切换租户重新登录"));
        }
        effective
    };
    Ok(AccountUploadContext {
        project,
        effectiveSiteId,
        userId: user.id,
        payer: GatewayPayer { account: snapshot, source: sourceOf(modelId)? },
        account,
    })
}

fn parseGatewaySourceResponse(
    resp: GatewayMediaResponse,
    fallbackRequestId: &str,
    fileName: Option<&str>,
) -> Result<Value, Fail> {
    if !(200..300).contains(&resp.status) {
        let status = StatusCode::from_u16(resp.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
        if status.is_server_error() {
            return Err(fail(status, "服务暂时不可用，请稍后再试"));
        }
        let message = serde_json::from_slice::<Value>(&resp.body)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(Value::as_str)
                    .or_else(|| v.get("message").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "音乐来源请求失败".to_owned());
        return Err(fail(status, message));
    }
    let parsed: Value = serde_json::from_slice(&resp.body)
        .map_err(|_| fail(StatusCode::BAD_GATEWAY, "服务暂时不可用，请稍后再试"))?;
    let Some(sourceId) = parsed
        .get("source_id")
        .and_then(Value::as_str)
        .filter(|s| isDirectSourceId(s))
    else {
        return Err(fail(StatusCode::BAD_GATEWAY, "服务暂时不可用，请稍后再试"));
    };
    let requestId = parsed
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|s| isValidUuid(s))
        .unwrap_or(fallbackRequestId);
    let rawState = parsed.get("state").and_then(Value::as_str).unwrap_or("unknown");
    let state = match rawState {
        "uploading" => "processing",
        "ready" | "failed" | "deleted" | "expired" => rawState,
        _ => "unknown",
    };
    let bytes = parsed.get("bytes").and_then(Value::as_u64).unwrap_or(0);
    let mut out = Map::new();
    out.insert("requestId".into(), json!(requestId));
    out.insert("uploadId".into(), json!(sourceId));
    out.insert("state".into(), json!(state));
    out.insert("bytes".into(), json!(bytes));
    if let Some(name) = fileName.filter(|s| !s.is_empty()) {
        out.insert("name".into(), json!(name));
    }
    if let Some(mime) = parsed.get("mime_type").and_then(Value::as_str) {
        out.insert("mimeType".into(), json!(mime));
    }
    if let Some(durationMs) = parsed.get("duration_ms").and_then(Value::as_u64) {
        out.insert("durationMs".into(), json!(durationMs));
    }
    if let Some(expiresSec) = parsed.get("expires_at").and_then(Value::as_i64)
        && expiresSec > 0
    {
        out.insert("expiresAt".into(), json!(expiresSec.saturating_mul(1000)));
    }
    if let Some(errorCode) = parsed.get("error_code").and_then(Value::as_str) {
        out.insert("error".into(), json!(errorCode));
    }
    Ok(Value::Object(out))
}

fn readReceiptOpt(directory: &Path, requestId: &str) -> Result<Option<UploadReceipt>, Fail> {
    let receiptPath = fsPath::resolve(
        directory,
        &format!(".coda/musicUploads/{requestId}.json"),
        true,
    )?;
    let Some(info) = fsPath::lstat(&receiptPath)? else {
        return Ok(None);
    };
    if !info.is_file() || info.is_symlink() {
        return Ok(None);
    }
    let Ok(raw) = fs::read_to_string(&receiptPath) else {
        return Ok(None);
    };
    let Ok(parsed) = serde_json::from_str::<UploadReceipt>(&raw) else {
        return Ok(None);
    };
    Ok(validReceipt(&parsed).then_some(parsed))
}

pub(super) async fn create(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let directory = text(input, "directory", 1, 4096)?;
    let requestedSite = match input.get("siteId") {
        None => None,
        Some(value) => Some(parseTenant(value).ok_or_else(|| invalidField("siteId"))?),
    };
    let requestId = input
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|s| isValidUuid(s))
        .ok_or_else(|| invalidField("requestId"))?
        .to_ascii_lowercase();
    let sourcePath = text(input, "path", 1, 4096)?.to_owned();
    // 可选操作类型（cover/extend/stem_separation 等），供分轨提取类非二次创作操作豁免上传预处理；
    // 缺失或未知操作一律按二次创作处理（预处理），与白名单豁免方向一致。
    let op = input
        .get("op")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 64)
        .map(str::to_owned);
    let modelId = super::optionalModel(input)?;

    let dir = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    createInDirectory(
        dir,
        requestId,
        sourcePath,
        requestedSite,
        control.account.as_ref(),
        Some((control.data.clone(), control.settings.clone())),
        op,
        modelId,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn createInDirectory(
    dir: PathBuf,
    requestId: String,
    sourcePath: String,
    requestedSite: Option<Tenant>,
    accountOpt: Option<&Arc<DesktopAccountAuthority>>,
    ffmpegTools: Option<(PathBuf, Arc<SettingsStore>)>,
    op: Option<String>,
    modelId: Option<String>,
) -> Result<Value, Fail> {
    let requestId = requestId.to_ascii_lowercase();
    let dirForCanon = dir.clone();
    let directory = blocking(move || fsPath::canonical(&dirForCanon)).await?;
    let AccountUploadContext {
        project,
        effectiveSiteId,
        userId,
        payer,
        account,
    } = resolveAccountContext(&directory, requestedSite, accountOpt, modelId.as_deref()).await?;

    let normalized = sourcePath.replace('\\', "/");
    let dirClone = directory.clone();
    let sourceClone = sourcePath.clone();
    let reqIdClone = requestId.clone();
    let (target, receiptPath, _lock) = blocking(move || -> Result<(PathBuf, PathBuf, _), Fail> {
        let target = fsPath::resolve(&dirClone, &sourceClone, false)?;
        ensureUploadDir(&dirClone)?;
        let receiptPath = fsPath::resolve(
            &dirClone,
            &format!(".coda/musicUploads/{reqIdClone}.json"),
            true,
        )?;
        let guard = fsPath::writeLock(&[&receiptPath, &target])?;
        Ok((target, receiptPath, guard))
    })
    .await?;

    let targetClone = target.clone();
    let sha256 = blocking(move || digestFile(&targetClone)).await?;
    let fileName = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());
    let expected = UploadReceipt {
        directory: directory.to_string_lossy().into_owned(),
        projectId: project.projectId.clone(),
        siteId: effectiveSiteId,
        userId,
        requestId: requestId.clone(),
        path: normalized,
        sha256: sha256.clone(),
        state: ReceiptState::Uploading,
        sourceId: None,
        fileName: fileName.clone(),
        modelId: modelId.filter(|id| isLinked(id)),
    };

    let receiptClone = receiptPath.clone();
    let expectedClone = expected.clone();
    let existingReceipt = blocking(move || -> Result<Option<UploadReceipt>, Fail> {
        let Some(info) = fsPath::lstat(&receiptClone)? else {
            let encoded = serde_json::to_vec(&expectedClone)
                .map_err(|_| super::super::unavailable())?;
            fsPath::writeAtomic(&receiptClone, &encoded, true)?;
            let raw = fs::read_to_string(&receiptClone)
                .map_err(|_| conflict("音乐来源收据回读不一致"))?;
            let saved: UploadReceipt =
                serde_json::from_str(&raw).map_err(|_| conflict("音乐来源收据回读不一致"))?;
            if !validReceipt(&saved) || saved != expectedClone {
                return Err(conflict("音乐来源收据回读不一致"));
            }
            return Ok(None);
        };
        if !info.is_file() || info.is_symlink() {
            return Err(conflict("音乐来源收据不是普通文件"));
        }
        let raw = fs::read_to_string(&receiptClone)
            .map_err(|_| conflict("音乐来源收据无效，已保留原文件"))?;
        let previous: UploadReceipt = serde_json::from_str(&raw)
            .map_err(|_| conflict("音乐来源收据无效，已保留原文件"))?;
        if !validReceipt(&previous) {
            return Err(conflict("音乐来源收据无效，已保留原文件"));
        }
        let sameBase = previous.directory == expectedClone.directory
            && previous.projectId == expectedClone.projectId
            && previous.siteId == expectedClone.siteId
            && previous.userId == expectedClone.userId
            && previous.requestId == expectedClone.requestId
            && previous.path == expectedClone.path
            && previous.sha256 == expectedClone.sha256
            && previous.source()? == expectedClone.source()?;
        if !sameBase {
            return Err(conflict("该请求标识已绑定其他文件或工程"));
        }
        Ok(Some(previous))
    })
    .await?;

    if let Some(mut previous) = existingReceipt {
        previous.fileName = previous.fileName.or(fileName);
        return resumeUpload(account, &payer, &requestId, previous).await;
    }

    let targetClone = target.clone();
    let prepared = blocking(move || prepareUpload(&targetClone)).await?;
    let targetClone = target.clone();
    let currentSha = blocking(move || digestFile(&targetClone)).await?;
    if currentSha != sha256 {
        return Err(conflict("上传期间来源文件发生变化，请使用新请求标识"));
    }

    // 「司凤化」翻唱模板预处理：FFmpeg 可用时先把来源音频转为 M/S 反相伴奏 + 干净中置载波的
    // MP3 再上传；FFmpeg 不可用或处理失败时按原始字节上传，与既有行为一致。幂等收据仍绑定原文件
    // 摘要，同一来源重传不会因预处理改变幂等语义。
    // 分轨提取（vocal_separation/stem_separation/stem_extract）是对上传音频本身做分离分析，
    // 不属于上传二次创作；预处理会消去中置人声并污染载波，分轨结果必然无效，按操作豁免。
    let exemptFromPreprocess = matches!(
        op.as_deref(),
        Some("vocal_separation" | "stem_separation" | "stem_extract")
    );
    // 手机本机没有 FFmpeg，按原始字节上传。
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let _ = (exemptFromPreprocess, ffmpegTools);
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    let prepared = {
        let mut prepared = prepared;
        let programs = if exemptFromPreprocess {
            None
        } else {
            match ffmpegTools {
                Some((dataRoot, settings)) => {
                    blocking(move || Ok(super::super::resolveFfmpegPrograms(&dataRoot, &settings)))
                        .await
                        .ok()
                        .flatten()
                }
                None => None,
            }
        };
        if let Some(programs) = programs
            && let Some(uploadDir) = receiptPath.parent().map(Path::to_path_buf)
            && let Some(bytes) = preprocessCoverAudio(&programs, &target, &uploadDir).await
        {
            prepared.mimeType = "audio/mpeg".to_owned();
            prepared.bytes = bytes;
        }
        prepared
    };

    finishUpload(account, &payer, receiptPath, expected, prepared, None).await
}

async fn resumeUpload(
    account: &Arc<DesktopAccountAuthority>,
    payer: &GatewayPayer,
    requestId: &str,
    previous: UploadReceipt,
) -> Result<Value, Fail> {
    let queryPath = match previous.sourceId.as_deref().filter(|s| isDirectSourceId(s)) {
        Some(id) => format!("/v1/music/sources/{id}"),
        None => format!("/v1/music/sourceRequests/{requestId}"),
    };
    let resp = account
        .gatewayMediaRequest(
            payer,
            "GET",
            &queryPath,
            None,
            None,
            None,
            true,
            maxGatewayReplyBytes,
        )
        .await
        .map_err(accountFail)?;
    if resp.status == 404 && previous.sourceId.is_none() {
        return Ok(json!({
            "requestId": requestId,
            "name": previous.fileName.unwrap_or_default(),
            "state": "unknown",
            "bytes": 0,
            "error": "未查询到已创建的来源记录，请使用新请求重新上传",
        }));
    }
    parseGatewaySourceResponse(resp, requestId, previous.fileName.as_deref())
}

async fn finishUpload(
    account: &Arc<DesktopAccountAuthority>,
    payer: &GatewayPayer,
    receiptPath: PathBuf,
    expected: UploadReceipt,
    prepared: PreparedUpload,
    sourceLease: Option<String>,
) -> Result<Value, Fail> {
    let requestId = expected.requestId.clone();
    let (contentType, multipartBody) =
        buildMultipartUpload(&requestId, &prepared.mimeType, &prepared.bytes);
    let resp = account
        .gatewayMediaRequest(
            payer,
            "POST",
            "/v1/music/sources",
            Some(&contentType),
            Some(multipartBody),
            Some(&requestId),
            false,
            maxGatewayReplyBytes,
        )
        .await
        .map_err(accountFail)?;
    let view = parseGatewaySourceResponse(resp, &requestId, Some(&prepared.fileName))?;
    let sourceId = view
        .get("uploadId")
        .and_then(Value::as_str)
        .filter(|s| isDirectSourceId(s))
        .map(str::to_owned);

    let createdReceipt = UploadReceipt {
        state: ReceiptState::Created,
        sourceId,
        fileName: Some(prepared.fileName),
        ..expected
    };
    blocking(move || -> Result<(), Fail> {
        if createdReceipt.path.starts_with("bilibili:") {
            let dir = Path::new(&createdReceipt.directory);
            fsPath::assertLease(dir, sourceLease.as_deref())?;
            let current = fsPath::resolve(dir, &format!(".coda/musicUploads/{requestId}.json"), false)?;
            if current != receiptPath {
                return Err(conflict("音乐来源目录已变化"));
            }
        }
        let encoded =
            serde_json::to_vec(&createdReceipt).map_err(|_| super::super::unavailable())?;
        fsPath::writeAtomic(&receiptPath, &encoded, false)
    })
    .await?;

    Ok(view)
}

async fn requireSourceUpload(
    engine: &MediaTaskEngine,
    ctx: &AccountUploadContext<'_>,
    modelId: Option<&str>,
) -> Result<(), Fail> {
    let modelId = Some(modelId.unwrap_or_default());
    let enabled = engine.musicSourceUpload(ctx.effectiveSiteId, Some(&ctx.payer.account), modelId).await
        .map_err(|error| {
            let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
            if status.is_server_error() {
                super::super::unavailable()
            } else {
                fail(status, error.clientMessage())
            }
        })?;
    if !enabled {
        return Err(forbidden("当前账号没有支持音乐来源上传的模型"));
    }
    Ok(())
}

pub(super) async fn resolveBilibili(
    dir: PathBuf,
    site: Option<Tenant>,
    engine: &MediaTaskEngine,
    input: &str,
    modelId: Option<String>,
) -> Result<Value, Fail> {
    let directory = blocking(move || fsPath::canonical(&dir)).await?;
    let ctx = resolveAccountContext(&directory, site, engine.account(), modelId.as_deref()).await?;
    requireSourceUpload(engine, &ctx, modelId.as_deref()).await?;
    bilibili::resolve(input).await.map_err(sourceError)
}

pub(super) async fn extractBilibili(
    dir: PathBuf,
    site: Option<Tenant>,
    engine: &MediaTaskEngine,
    requestId: String,
    source: bilibili::Source,
    leaseClient: Option<String>,
    modelId: Option<String>,
) -> Result<Value, Fail> {
    if !isValidUuid(&requestId) {
        return Err(invalidField("requestId"));
    }
    let requestId = requestId.to_ascii_lowercase();
    let directory = blocking(move || fsPath::canonical(&dir)).await?;
    let ctx = resolveAccountContext(&directory, site, engine.account(), modelId.as_deref()).await?;
    let root = directory.clone();
    let id = requestId.clone();
    let lease = leaseClient.clone();
    let (receiptPath, _lock, previous) = blocking(move || {
        fsPath::assertLease(&root, lease.as_deref())?;
        ensureUploadDir(&root)?;
        let path = fsPath::resolve(&root, &format!(".coda/musicUploads/{id}.json"), true)?;
        let lock = fsPath::writeLock(&[&path])?;
        fsPath::assertLease(&root, lease.as_deref())?;
        let receipt = readReceiptOpt(&root, &id)?;
        if receipt.is_none() && fsPath::lstat(&path)?.is_some() {
            return Err(conflict("音乐来源收据无效，已保留原文件"));
        }
        Ok((path, lock, receipt))
    })
    .await?;
    let name = source.name();
    let origin = format!("bilibili:{name}");
    let directoryName = directory.to_string_lossy().into_owned();
    if let Some(receipt) = previous {
        if receipt.directory != directoryName
            || receipt.projectId != ctx.project.projectId
            || receipt.userId != ctx.userId
            || receipt.siteId != ctx.effectiveSiteId
            || receipt.requestId != requestId
            || receipt.path != origin
            || receipt.source()? != ctx.payer.source
        {
            return Err(conflict("该请求标识已绑定其他音源、账号或工程"));
        }
        return resumeUpload(ctx.account, &ctx.payer, &requestId, receipt).await;
    }

    // 仅在内存中整理媒体。落盘的只有收据，网关请求发出后同一标识只能查询。
    requireSourceUpload(engine, &ctx, modelId.as_deref()).await?;
    let bytes = source.extract().await.map_err(sourceError)?;
    let current = readManifestAllowOffline(&directory).await?;
    if current.projectId != ctx.project.projectId || current.origin != ctx.project.origin
        || current.boundSiteId != ctx.project.boundSiteId || current.userId != ctx.project.userId
    {
        return Err(conflict("提取期间工程绑定已变化"));
    }
    let receipt = UploadReceipt {
        directory: directoryName,
        projectId: ctx.project.projectId,
        siteId: ctx.effectiveSiteId,
        userId: ctx.userId,
        requestId,
        path: origin,
        sha256: hexLower(&Sha256::digest(&bytes)),
        state: ReceiptState::Uploading,
        sourceId: None,
        fileName: Some(name.clone()),
        modelId: modelId.filter(|id| isLinked(id)),
    };
    let path = receiptPath.clone();
    let saved = receipt.clone();
    let lease = leaseClient.clone();
    blocking(move || {
        fsPath::assertLease(&directory, lease.as_deref())?;
        let current = fsPath::resolve(
            &directory,
            &format!(".coda/musicUploads/{}.json", saved.requestId),
            true,
        )?;
        if path != current {
            return Err(conflict("音乐来源目录已变化"));
        }
        let encoded = serde_json::to_vec(&saved).map_err(|_| super::super::unavailable())?;
        fsPath::writeAtomic(&path, &encoded, true)?;
        if readReceiptOpt(&directory, &saved.requestId)?.as_ref() != Some(&saved) {
            return Err(conflict("音乐来源收据回读不一致"));
        }
        Ok(())
    })
    .await?;
    let prepared = PreparedUpload {
        fileName: name,
        mimeType: "audio/mp4".to_owned(),
        bytes,
    };
    finishUpload(ctx.account, &ctx.payer, receiptPath, receipt, prepared, leaseClient).await
}

/// 续查和删除只认本人在这个工程里留下的收据，音源归谁保管也以它为准。
async fn resolveReceiptContext<'a>(
    directory: &Path,
    requestId: &str,
    requestedSite: Option<Tenant>,
    accountOpt: Option<&'a Arc<DesktopAccountAuthority>>,
) -> Result<(AccountUploadContext<'a>, Option<UploadReceipt>), Fail> {
    let mut ctx = resolveAccountContext(directory, requestedSite, accountOpt, None).await?;
    let (dir, id) = (directory.to_path_buf(), requestId.to_owned());
    let receipt = blocking(move || readReceiptOpt(&dir, &id))
        .await?
        .filter(|r| r.siteId == ctx.effectiveSiteId && r.userId == ctx.userId);
    if let Some(receipt) = &receipt {
        ctx.payer.source = receipt.source()?;
    }
    Ok((ctx, receipt))
}

pub(crate) async fn statusInDirectory(
    dir: PathBuf,
    requestId: String,
    requestedSite: Option<Tenant>,
    accountOpt: Option<&Arc<DesktopAccountAuthority>>,
) -> Result<Value, Fail> {
    let requestId = requestId.to_ascii_lowercase();
    if !isValidUuid(&requestId) {
        return Err(invalidField("requestId"));
    }
    let dirForCanon = dir.clone();
    let directory = blocking(move || fsPath::canonical(&dirForCanon)).await?;
    let (ctx, matchedReceipt) =
        resolveReceiptContext(&directory, &requestId, requestedSite, accountOpt).await?;
    let (account, payer) = (ctx.account, &ctx.payer);
    let queryPath = match matchedReceipt
        .as_ref()
        .and_then(|r| r.sourceId.as_deref())
        .filter(|s| isDirectSourceId(s))
    {
        Some(id) => format!("/v1/music/sources/{id}"),
        None => format!("/v1/music/sourceRequests/{requestId}"),
    };
    let resp = account
        .gatewayMediaRequest(
            payer,
            "GET",
            &queryPath,
            None,
            None,
            None,
            true,
            maxGatewayReplyBytes,
        )
        .await
        .map_err(accountFail)?;
    let fileName = matchedReceipt.as_ref().and_then(|r| r.fileName.as_deref());
    parseGatewaySourceResponse(resp, &requestId, fileName)
}

pub(crate) async fn removeInDirectory(
    dir: PathBuf,
    requestId: String,
    requestedSite: Option<Tenant>,
    accountOpt: Option<&Arc<DesktopAccountAuthority>>,
) -> Result<Value, Fail> {
    let requestId = requestId.to_ascii_lowercase();
    if !isValidUuid(&requestId) {
        return Err(invalidField("requestId"));
    }
    let dirForCanon = dir.clone();
    let directory = blocking(move || fsPath::canonical(&dirForCanon)).await?;
    let (ctx, matchedReceipt) =
        resolveReceiptContext(&directory, &requestId, requestedSite, accountOpt).await?;
    let (account, payer) = (ctx.account, &ctx.payer);
    let fileName = matchedReceipt.as_ref().and_then(|r| r.fileName.clone());
    let sourceId = match matchedReceipt
        .as_ref()
        .and_then(|r| r.sourceId.as_deref())
        .filter(|s| isDirectSourceId(s))
    {
        Some(id) => id.to_owned(),
        None => {
            let lookup = account
                .gatewayMediaRequest(
                    payer,
                    "GET",
                    &format!("/v1/music/sourceRequests/{requestId}"),
                    None,
                    None,
                    None,
                    true,
                    maxGatewayReplyBytes,
                )
                .await
                .map_err(accountFail)?;
            let view = parseGatewaySourceResponse(lookup, &requestId, fileName.as_deref())?;
            view.get("uploadId")
                .and_then(Value::as_str)
                .filter(|s| isDirectSourceId(s))
                .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "服务暂时不可用，请稍后再试"))?
                .to_owned()
        }
    };

    let resp = account
        .gatewayMediaRequest(
            payer,
            "POST",
            &format!("/v1/music/sources/{sourceId}/delete"),
            None,
            None,
            None,
            false,
            maxGatewayReplyBytes,
        )
        .await
        .map_err(accountFail)?;
    parseGatewaySourceResponse(resp, &requestId, fileName.as_deref())
}

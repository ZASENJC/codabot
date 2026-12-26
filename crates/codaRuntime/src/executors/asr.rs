//! `AsrBridge` 的原生实现。`auto` / `native` / `whisper` 三种选择沿用旧实现；
//! Whisper 路径依次调用 ffprobe、ffmpeg、whisper-cli，固定解码器与协议并验证时长。
use super::{
    Caller, Root, RootResolver, failure, forbidden, internal, invalid, normalize, process,
};
use coda_contracts::{HostAsrInput, HostFailure};
use coda_host::{
    AsrBridge, AsrContext, BoxFuture, defaultAsrTimeout, maxAsrInputBytes, maxAsrOutputTextBytes,
    maxPendingAsrCalls,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;

const maxSeconds: f64 = 1200.0;
const probeTimeout: Duration = Duration::from_secs(30);
#[cfg(target_os = "linux")]
const maxStderrSummaryChars: usize = 300;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AsrEngine {
    #[default]
    Auto,
    Native,
    Whisper,
}

#[derive(Clone, Debug, Default)]
pub struct AsrSettings {
    pub engine: AsrEngine,
    /// 主人在设置里填写的路径；空值按数据目录与 PATH 查找。
    pub executablePath: Option<PathBuf>,
    pub modelPath: Option<PathBuf>,
    /// 本机数据目录下的 `asr`，放默认模型与临时文件。
    pub directory: PathBuf,
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
}

pub trait AsrSettingsProvider: Send + Sync {
    fn settings(&self) -> AsrSettings;
}

/// 平台系统转写，由外壳实现；丢弃 future 必须取消转写。
pub trait SystemTranscriber: Send + Sync {
    fn supported<'a>(&'a self, lang: &'a str) -> BoxFuture<'a, bool>;
    fn transcribe<'a>(
        &'a self,
        path: &'a Path,
        lang: &'a str,
    ) -> BoxFuture<'a, Result<String, HostFailure>>;
}

pub struct NativeAsrBridge {
    roots: Arc<dyn RootResolver>,
    settings: Arc<dyn AsrSettingsProvider>,
    system: Option<Arc<dyn SystemTranscriber>>,
    slots: Semaphore,
}

fn unavailable(message: &'static str) -> HostFailure {
    failure(409, "ASR_UNAVAILABLE", message)
}

fn demuxer(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "wav" => "wav",
        "mp3" => "mp3",
        "m4a" => "mov",
        "aac" => "aac",
        "aif" | "aiff" => "aiff",
        "caf" => "caf",
        "flac" => "flac",
        "ogg" | "opus" => "ogg",
        "webm" => "matroska",
        _ => return None,
    })
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn whisperProgram(settings: &AsrSettings) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };
    let configured = settings
        .executablePath
        .clone()
        .or_else(|| std::env::var_os("CODA_WHISPER_BIN").map(PathBuf::from));
    let found = configured.or_else(|| {
        let installed = settings.directory.join("bin").join(name);
        if installed.exists() {
            return Some(installed);
        }
        #[cfg(target_os = "linux")]
        {
            let paths = coda_core::linuxEnv::augmentedPath(None);
            std::env::split_paths(&paths)
                .filter(|directory| !directory.as_os_str().is_empty())
                .map(|directory| directory.join(name))
                .find(|path| executable(path))
        }
        #[cfg(not(target_os = "linux"))]
        {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|directory| directory.join(name))
                .find(|path| executable(path))
        }
    })?;
    (found.is_absolute() && executable(&found)).then_some(found)
}

#[cfg(target_os = "linux")]
fn summarizeStderr(raw: &str) -> String {
    let redacted = coda_core::redact::redactTokens(raw);
    let compact = redacted
        .lines()
        .map(|line| line.replace(char::is_control, " "))
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");
    if compact.is_empty() {
        return String::new();
    }
    let total = compact.chars().count();
    if total <= maxStderrSummaryChars {
        compact
    } else {
        let tail: String = compact
            .chars()
            .skip(total - maxStderrSummaryChars)
            .collect();
        format!("…{tail}")
    }
}

fn whisperModel(settings: &AsrSettings) -> Option<PathBuf> {
    let model = settings
        .modelPath
        .clone()
        .or_else(|| std::env::var_os("CODA_WHISPER_MODEL").map(PathBuf::from))
        .unwrap_or_else(|| settings.directory.join("ggml-small-q5_1.bin"));
    let valid = model.is_absolute()
        && std::fs::metadata(&model).is_ok_and(|meta| meta.is_file() && meta.len() > 0);
    valid.then_some(model)
}

async fn duration(ffprobe: &Path, path: &Path, format: &str) -> Result<(), HostFailure> {
    let mut command = Command::new(ffprobe);
    #[cfg(target_os = "linux")]
    coda_core::linuxEnv::stripFlatpakLibraryPath(&mut command);
    command
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-f",
            format,
        ])
        .args(["-show_entries", "format=duration", "-of", "json"])
        .arg(path);
    let output = process::run(command, 1024 * 1024, probeTimeout).await?;
    let seconds = output
        .status
        .success()
        .then(|| serde_json::from_slice::<Value>(&output.stdout).ok())
        .flatten()
        .and_then(|data| data["format"]["duration"].as_str()?.parse::<f64>().ok());
    match seconds {
        Some(seconds) if seconds > 0.0 && seconds <= maxSeconds => Ok(()),
        _ => Err(invalid("音频必须具有有效时长，且不能超过 20 分钟")),
    }
}

impl NativeAsrBridge {
    pub fn new(
        roots: Arc<dyn RootResolver>,
        settings: Arc<dyn AsrSettingsProvider>,
        system: Option<Arc<dyn SystemTranscriber>>,
    ) -> Self {
        Self {
            roots,
            settings,
            system,
            slots: Semaphore::new(maxPendingAsrCalls),
        }
    }

    pub(crate) fn systemTranscriber(&self) -> Option<&Arc<dyn SystemTranscriber>> {
        self.system.as_ref()
    }

    /// 供 HTTP `POST /api/workspaces/audio/transcribe` 直接复用：HTTP 转写自身单并发（与 Bun 插件路径暂不共用），
    /// 600 秒具名期限、临时目录清理与进程组/Windows Job 回收。
    pub(crate) async fn transcribePath(
        &self,
        path: &Path,
        lang: &str,
        settings: AsrSettings,
    ) -> Result<String, HostFailure> {
        let _slot = self
            .slots
            .try_acquire()
            .map_err(|_| failure(409, "BUSY", "已有音频正在转写，请稍后再试"))?;
        tokio::time::timeout(defaultAsrTimeout, self.transcribeFile(path, lang, settings))
            .await
            .map_err(|_| failure(504, "TIMEOUT", "语音转写超时"))?
    }

    pub(crate) fn isBusy(&self) -> bool {
        self.slots.available_permits() == 0
    }

    async fn transcribe(
        &self,
        context: &AsrContext,
        input: &HostAsrInput,
    ) -> Result<String, HostFailure> {
        let caller = Caller {
            instanceId: &context.instanceId,
            pluginId: &context.pluginId,
            callId: &context.callId,
            workspaceId: context.workspaceId.as_deref(),
        };
        let directory = self
            .roots
            .root(&caller, input.input.root)
            .ok_or_else(|| forbidden("未授权访问该文件系统根目录"))?;
        let relative = normalize(input.input.relative.as_str(), false)?;
        let (path, meta) = Root::open(&directory)?.file(&relative)?;
        if meta.len() == 0 {
            return Err(invalid("音频文件不能为空"));
        }
        if meta.len() > maxAsrInputBytes {
            return Err(failure(413, "EFBIG", "音频文件超过 100 MiB 大小限制"));
        }
        let lang = input.lang.as_deref().unwrap_or("zh-CN");
        let settings = self.settings.settings();
        self.transcribeFile(&path, lang, settings).await
    }

    async fn transcribeFile(
        &self,
        path: &Path,
        lang: &str,
        settings: AsrSettings,
    ) -> Result<String, HostFailure> {
        let extension = path
            .extension()
            .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let format = demuxer(&extension).ok_or_else(|| invalid("请选择支持的音频文件"))?;

        if settings.engine != AsrEngine::Whisper {
            let system = match &self.system {
                Some(system) if system.supported(lang).await => Some(system),
                _ => None,
            };
            if let Some(system) = system {
                if matches!(extension.as_str(), "ogg" | "opus" | "webm") {
                    return Err(invalid("系统转写不支持此格式，请选择 Whisper"));
                }
                return system.transcribe(path, lang).await;
            }
            if settings.engine == AsrEngine::Native {
                return Err(unavailable("当前设备未提供系统转写，请选择 Whisper"));
            }
        }

        let (Some(program), Some(model)) = (whisperProgram(&settings), whisperModel(&settings))
        else {
            return Err(unavailable(
                "请在设置 → 设备与工具 → 音频转写配置 whisper-cli 程序和多语言模型",
            ));
        };
        let (Some(ffmpeg), Some(ffprobe)) = (&settings.ffmpeg, &settings.ffprobe) else {
            return Err(super::ffmpeg::missingFfmpeg());
        };
        duration(ffprobe, path, format).await?;
        std::fs::create_dir_all(&settings.directory).map_err(|_| internal("无法创建转写目录"))?;
        // 返回、出错或取消时随 TempDir 删除。
        let temporary = tempfile::Builder::new()
            .prefix("transcription")
            .tempdir_in(&settings.directory)
            .map_err(|_| internal("无法创建转写临时目录"))?;
        let wave = temporary.path().join("audio.wav");
        let transcript = temporary.path().join("transcript");
        // 固定解码器和协议，避免伪装成音频的播放列表访问其他地址；
        // 多转一秒再校验实际时长。各步骤只受整次调用的 600 秒期限约束。
        let mut convert = Command::new(ffmpeg);
        #[cfg(target_os = "linux")]
        coda_core::linuxEnv::stripFlatpakLibraryPath(&mut convert);
        convert
            .args([
                "-nostdin",
                "-v",
                "error",
                "-protocol_whitelist",
                "file,pipe",
            ])
            .args(["-f", format, "-i"])
            .arg(path)
            .args(["-map", "0:a:0", "-vn", "-t", "1201"])
            .args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
            .arg(&wave);
        if !process::run(convert, 64 * 1024, defaultAsrTimeout)
            .await?
            .status
            .success()
        {
            return Err(invalid("无法解码音频文件"));
        }
        duration(ffprobe, &wave, "wav").await?;
        let language = lang.split('-').next().unwrap_or("zh").to_ascii_lowercase();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        let mut whisper = Command::new(program);
        #[cfg(target_os = "linux")]
        coda_core::linuxEnv::stripFlatpakLibraryPath(&mut whisper);
        whisper
            .arg("--model")
            .arg(model)
            .arg("--file")
            .arg(&wave)
            .args(["--language", &language, "--threads", &threads.to_string()])
            .args(["--no-gpu", "--output-txt", "--output-file"])
            .arg(&transcript);
        let output = process::run(whisper, 64 * 1024, defaultAsrTimeout).await?;
        if !output.status.success() {
            #[cfg(target_os = "linux")]
            {
                let detail = summarizeStderr(&output.stderrTail);
                if !detail.is_empty() {
                    tracing::warn!(
                        exitCode = ?output.status.code(),
                        stderr = %detail,
                        "Whisper 转写子进程执行失败"
                    );
                }
                let message = if detail.is_empty() {
                    "Whisper 转写失败".to_owned()
                } else {
                    format!("Whisper 转写失败：{detail}")
                };
                return Err(failure(502, "ASR_FAILED", message));
            }
            #[cfg(not(target_os = "linux"))]
            {
                return Err(failure(502, "ASR_FAILED", "Whisper 转写失败"));
            }
        }
        let result = transcript.with_extension("txt");
        let size = std::fs::metadata(&result)
            .map_err(|_| failure(502, "ASR_FAILED", "Whisper 没有生成转写结果"))?
            .len();
        if size > maxAsrOutputTextBytes as u64 {
            return Err(failure(502, "EFBIG", "转写结果超过允许大小"));
        }
        let text = std::fs::read_to_string(&result)
            .map_err(|_| failure(502, "ASR_FAILED", "无法读取转写结果"))?;
        match text.trim() {
            "" => Err(invalid("音频中未识别到清晰的人声")),
            text => Ok(text.to_owned()),
        }
    }
}

impl AsrBridge for NativeAsrBridge {
    fn call<'a>(
        &'a self,
        context: &'a AsrContext,
        input: HostAsrInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            if context.restricted {
                return Err(forbidden("当前宿主回合未开放语音转写能力"));
            }
            let _slot = self
                .slots
                .try_acquire()
                .map_err(|_| failure(429, "BUSY", "已有音频正在转写，请稍后再试"))?;
            let text = tokio::time::timeout(defaultAsrTimeout, self.transcribe(context, &input))
                .await
                .map_err(|_| failure(504, "TIMEOUT", "语音转写超时"))??;
            Ok(json!({ "text": text }))
        })
    }
}

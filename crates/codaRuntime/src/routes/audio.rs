//! N4-E2：工作区音频转写能力探测与转写路由（2 条）。
//! 执行复用 N2-C `NativeAsrBridge`。
use super::{
    Caller, Control, Fail, Reply,
    ffmpeg::{
        FfmpegManager,
        catalog::currentPlatform,
        download::{isExecutableFile, whichOnPath},
    },
    files::{fsPath, pairedGuard},
    guard, invalidField, text,
};
use crate::{
    executors::{
        Caller as ExecutorCaller, RootResolver,
        asr::{AsrEngine, AsrSettings, AsrSettingsProvider, NativeAsrBridge, SystemTranscriber},
    },
    routes::settings::SettingsStore,
    turn::TurnError,
};
use axum::http::{Method, StatusCode};
use coda_contracts::{FileRoot, HostFailure};
use coda_host::{isValidAsrLang, maxAsrInputBytes};
use serde_json::{Map, Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Capabilities,
    Transcribe,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/workspaces/audio/capabilities" if get => Self::Capabilities,
            "/api/workspaces/audio/transcribe" if post => Self::Transcribe,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        matches!(self, Self::Capabilities)
    }
}

struct EmptyRoots;
impl RootResolver for EmptyRoots {
    fn root(&self, _caller: &ExecutorCaller<'_>, _root: FileRoot) -> Option<PathBuf> {
        None
    }
}

struct StaticAsrProvider(PathBuf);

impl AsrSettingsProvider for StaticAsrProvider {
    fn settings(&self) -> AsrSettings {
        AsrSettings {
            directory: self.0.clone(),
            ..AsrSettings::default()
        }
    }
}

/// 进程级音频转写权威：读取 `SettingsStore` 中的 `audioTranscription`，复用 N2-C `NativeAsrBridge`。
pub(crate) struct AudioManager {
    data: PathBuf,
    settings: Arc<SettingsStore>,
    ffmpeg: Arc<FfmpegManager>,
    bridge: Arc<NativeAsrBridge>,
}

#[derive(Clone, Debug)]
struct AudioConfig {
    engine: &'static str,
    executablePath: String,
    modelPath: String,
}

fn readAudioConfig(store: &SettingsStore) -> Result<AudioConfig, Fail> {
    let map = store.read().map_err(|_| super::unavailable())?;
    let raw = map.get("audioTranscription").and_then(Value::as_object);
    let engine = match raw.and_then(|o| o.get("engine")).and_then(Value::as_str) {
        Some("native") => "native",
        Some("whisper") => "whisper",
        _ => "auto",
    };
    let cleanPath = |key: &str| -> String {
        let Some(val) = raw.and_then(|o| o.get(key)).and_then(Value::as_str) else {
            return String::new();
        };
        let trimmed = val.trim();
        if trimmed.is_empty()
            || trimmed.encode_utf16().count() > 4096
            || !Path::new(trimmed).is_absolute()
            || trimmed.chars().any(|c| (c as u32) < 0x20)
        {
            return String::new();
        }
        trimmed.to_owned()
    };
    Ok(AudioConfig {
        engine,
        executablePath: cleanPath("executablePath"),
        modelPath: cleanPath("modelPath"),
    })
}

struct DescribedStatus {
    status: Value,
    supported: bool,
    reason: Option<String>,
    asrSettings: AsrSettings,
}

impl AudioManager {
    pub(crate) fn new(
        data: PathBuf,
        settings: Arc<SettingsStore>,
        ffmpeg: Arc<FfmpegManager>,
        system: Option<Arc<dyn SystemTranscriber>>,
    ) -> Arc<Self> {
        let provider = Arc::new(StaticAsrProvider(data.join("asr")));
        let bridge = Arc::new(NativeAsrBridge::new(
            Arc::new(EmptyRoots),
            provider,
            system,
        ));
        Arc::new(Self {
            data,
            settings,
            ffmpeg,
            bridge,
        })
    }

    async fn describe(&self, lang: Option<&str>) -> Result<DescribedStatus, Fail> {
        let store = self.settings.clone();
        let data = self.data.clone();
        let config = tokio::task::spawn_blocking(move || readAudioConfig(&store))
            .await
            .map_err(|_| super::unavailable())??;

        let platform = currentPlatform();
        let browserFallback = config.engine == "auto";
        let configJson = json!({
            "engine": config.engine,
            "executablePath": config.executablePath,
            "modelPath": config.modelPath,
        });
        let engineEnum = match config.engine {
            "native" => AsrEngine::Native,
            "whisper" => AsrEngine::Whisper,
            _ => AsrEngine::Auto,
        };
        let asrDir = data.join("asr");

        if config.engine != "whisper"
            && let Some(system) = self.bridge.systemTranscriber()
        {
            let supported = system.supported(lang.unwrap_or("zh-CN")).await;
            if supported || config.engine == "native" {
                let reason = (!supported)
                    .then(|| "当前设备未提供系统转写，请选择 Whisper".to_owned());
                let mut status = json!({
                    "config": configJson,
                    "platform": platform,
                    "browserFallback": browserFallback,
                    "supported": supported,
                    "engine": "native",
                    "label": "本机系统转写，首次使用时可能下载语言模型",
                });
                if let Some(ref r) = reason {
                    status["reason"] = json!(r);
                }
                return Ok(DescribedStatus {
                    status,
                    supported,
                    reason,
                    asrSettings: AsrSettings {
                        engine: engineEnum,
                        executablePath: None,
                        modelPath: None,
                        directory: asrDir,
                        ffmpeg: None,
                        ffprobe: None,
                    },
                });
            }
        }

        if config.engine == "native" {
            let reason = "当前设备未提供系统转写，请选择 Whisper".to_owned();
            return Ok(DescribedStatus {
                status: json!({
                    "config": configJson,
                    "platform": platform,
                    "browserFallback": browserFallback,
                    "supported": false,
                    "engine": "native",
                    "label": "系统本机转写",
                    "reason": reason,
                }),
                supported: false,
                reason: Some(reason),
                asrSettings: AsrSettings {
                    engine: AsrEngine::Native,
                    executablePath: None,
                    modelPath: None,
                    directory: asrDir,
                    ffmpeg: None,
                    ffprobe: None,
                },
            });
        }

        let program = if cfg!(windows) {
            "whisper-cli.exe"
        } else {
            "whisper-cli"
        };
        let asrDirProbe = asrDir.clone();
        let cfgExe = config.executablePath.clone();
        let cfgModel = config.modelPath.clone();
        let (executablePath, modelPath, diskCheck) = tokio::task::spawn_blocking(move || {
            let installed = asrDirProbe.join("bin").join(program);
            let envBin = std::env::var("CODA_WHISPER_BIN")
                .ok()
                .filter(|s| !s.is_empty());
            let exe = if !cfgExe.is_empty() {
                cfgExe
            } else if let Some(bin) = envBin {
                bin
            } else {
                match fs::symlink_metadata(&installed) {
                    Ok(_) => installed.to_string_lossy().into_owned(),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        let found = whichOnPath(program);
                        #[cfg(target_os = "linux")]
                        let found = found.or_else(|| {
                            let paths = coda_core::linuxEnv::augmentedPath(None);
                            std::env::split_paths(&paths)
                                .filter(|dir| !dir.as_os_str().is_empty())
                                .map(|dir| dir.join(program))
                                .find(|candidate| isExecutableFile(candidate))
                        });
                        found
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    }
                    Err(e) => return Err(fsPath::ioFail(e)),
                }
            };
            let envModel = std::env::var("CODA_WHISPER_MODEL")
                .ok()
                .filter(|s| !s.is_empty());
            let model = if !cfgModel.is_empty() {
                cfgModel
            } else if let Some(m) = envModel {
                m
            } else {
                asrDirProbe
                    .join("ggml-small-q5_1.bin")
                    .to_string_lossy()
                    .into_owned()
            };

            let diskCheck: Result<(), String> = if exe.is_empty()
                || !Path::new(&exe).is_absolute()
                || !Path::new(&model).is_absolute()
            {
                Ok(())
            } else {
                (|| {
                    let realExe = dunce::canonicalize(&exe).map_err(|e| e.to_string())?;
                    let exeMeta = fs::symlink_metadata(&realExe).map_err(|e| e.to_string())?;
                    if !exeMeta.is_file() {
                        return Err("程序不是普通文件".to_owned());
                    }
                    if !isExecutableFile(&realExe) {
                        return Err("程序不可执行".to_owned());
                    }
                    #[cfg(target_os = "linux")]
                    let modelMeta = fs::metadata(&model).map_err(|e| e.to_string())?;
                    #[cfg(not(target_os = "linux"))]
                    let modelMeta = fs::symlink_metadata(&model).map_err(|e| e.to_string())?;
                    if !modelMeta.is_file() || modelMeta.len() == 0 {
                        return Err("模型不是有效文件".to_owned());
                    }
                    Ok(())
                })()
            };
            Ok((exe, model, diskCheck))
        })
        .await
        .map_err(|_| super::unavailable())??;

        let mut base = json!({
            "config": configJson,
            "platform": platform,
            "browserFallback": browserFallback,
            "supported": false,
            "engine": "whisper",
            "label": "Whisper 本机转写（CPU）",
            "executablePath": executablePath,
            "modelPath": modelPath,
        });
        let makeSettings = |ffmpeg: Option<PathBuf>, ffprobe: Option<PathBuf>| AsrSettings {
            engine: engineEnum,
            executablePath: (!executablePath.is_empty()).then(|| PathBuf::from(&executablePath)),
            modelPath: (!modelPath.is_empty()).then(|| PathBuf::from(&modelPath)),
            directory: asrDir.clone(),
            ffmpeg,
            ffprobe,
        };

        if platform == "ohos" {
            let reason = "当前执行设备不支持 Whisper 本机转写".to_owned();
            base["reason"] = json!(reason);
            return Ok(DescribedStatus {
                status: base,
                supported: false,
                reason: Some(reason),
                asrSettings: makeSettings(None, None),
            });
        }
        if executablePath.is_empty()
            || !Path::new(&executablePath).is_absolute()
            || !Path::new(&modelPath).is_absolute()
        {
            let reason =
                "请在设置 → 设备与工具 → 音频转写配置 whisper-cli 程序和多语言模型".to_owned();
            base["reason"] = json!(reason);
            return Ok(DescribedStatus {
                status: base,
                supported: false,
                reason: Some(reason),
                asrSettings: makeSettings(None, None),
            });
        }
        if let Err(cause) = diskCheck {
            let reason = format!("Whisper 程序或模型不可用：{cause}");
            base["reason"] = json!(reason);
            return Ok(DescribedStatus {
                status: base,
                supported: false,
                reason: Some(reason),
                asrSettings: makeSettings(None, None),
            });
        }

        let tools = self.ffmpeg.probeTools().await;
        let Some(programs) = tools.programs() else {
            let reason = "Whisper 需要 FFmpeg，请先在设置 → 设备与工具 → FFmpeg 配置可用程序".to_owned();
            base["reason"] = json!(reason);
            return Ok(DescribedStatus {
                status: base,
                supported: false,
                reason: Some(reason),
                asrSettings: makeSettings(None, None),
            });
        };

        base["supported"] = json!(true);
        Ok(DescribedStatus {
            status: base,
            supported: true,
            reason: None,
            asrSettings: makeSettings(Some(programs.ffmpeg), Some(programs.ffprobe)),
        })
    }
}

fn optionalLang(input: &Map<String, Value>) -> Result<Option<&str>, Fail> {
    match input.get("lang") {
        None => Ok(None),
        Some(Value::String(lang)) if isValidAsrLang(lang) => Ok(Some(lang.as_str())),
        Some(_) => Err(invalidField("lang")),
    }
}

fn mapHostFailure(error: HostFailure) -> Fail {
    let status = StatusCode::from_u16(error.status as u16).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    if status.is_server_error() && status != StatusCode::GATEWAY_TIMEOUT {
        return TurnError::new(status, "服务暂时不可用，请稍后再试").into();
    }
    TurnError::new(status, error.message).into()
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    match op {
        Op::Capabilities => {
            guard::appRequest(caller)?;
            let lang = optionalLang(input)?;
            let mut described = control.audio.describe(lang).await?;
            if let Some(obj) = described.status.as_object_mut() {
                obj.insert("canConfigure".into(), json!(caller.localOwner));
            }
            Ok((described.status, "成功"))
        }
        Op::Transcribe => {
            let directory = text(input, "directory", 1, 4096)?.to_owned();
            let requested = text(input, "path", 1, 4096)?.to_owned();
            let lang = optionalLang(input)?.unwrap_or("zh-CN").to_owned();

            // 配对设备的内部文件保护先于文件访问执行（对照 restrictedDevice.ts）。
            {
                let bots = control.bots.clone();
                let data = control.data.clone();
                let callerClone = caller.clone();
                let inputClone = input.clone();
                tokio::task::spawn_blocking(move || {
                    pairedGuard::checkAudioTranscribe(&bots, &data, &callerClone, &inputClone)
                })
                .await
                .map_err(|_| super::unavailable())??;
            }

            let filePath = {
                let data = control.data.clone();
                let bots = control.bots.clone();
                let callerClone = caller.clone();
                tokio::task::spawn_blocking(move || -> Result<PathBuf, Fail> {
                    let root = fsPath::workspaceRoot(&data, &bots, &callerClone, &directory)?;
                    let path = fsPath::resolve(&root, &requested, false)?;
                    let meta = fs::symlink_metadata(&path).map_err(fsPath::ioFail)?;
                    if !meta.is_file() {
                        return Err(fsPath::badRequest("请选择支持的音频文件"));
                    }
                    if meta.len() == 0 || meta.len() > maxAsrInputBytes {
                        return Err(fsPath::fail(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            "音频不能为空且不能超过 100 MB",
                        ));
                    }
                    Ok(path)
                })
                .await
                .map_err(|_| super::unavailable())??
            };

            let ext = filePath
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(
                ext.as_str(),
                "wav" | "mp3" | "m4a" | "aac" | "aif" | "aiff" | "caf" | "flac" | "ogg" | "opus" | "webm"
            ) {
                return Err(fsPath::badRequest("请选择支持的音频文件"));
            }

            if control.audio.bridge.isBusy() {
                return Err(TurnError::new(StatusCode::CONFLICT, "已有音频正在转写，请稍后再试").into());
            }
            let described = control.audio.describe(Some(&lang)).await?;
            if !described.supported {
                let reason = described
                    .reason
                    .unwrap_or_else(|| "本机转写未配置".to_owned());
                return Err(TurnError::new(StatusCode::CONFLICT, reason).into());
            }

            // 客户端断开连接时 axum 会丢弃当前 future，NativeAsrBridge 内的子进程组/Job 与临时目录同步清理。
            let text = control
                .audio
                .bridge
                .transcribePath(&filePath, &lang, described.asrSettings)
                .await
                .map_err(mapHostFailure)?;
            Ok((json!({ "text": text }), "成功"))
        }
    }
}

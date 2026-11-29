//! Trusted FFmpeg / FFprobe capability gate and bridge (`HostCall::Ffmpeg`).
//!
//! `Invocation::new` leaves FFmpeg disabled (always 403). Callers that want to expose
//! FFmpeg/FFprobe attach an `FfmpegAttachment` (via `Invocation::withFfmpeg` or
//! `Invocation::attachFfmpeg`) with a trusted `FfmpegContext` and an `FfmpegBridge`
//! implementation (such as `BunFfmpegBridge`). Every file path, option, and filter graph
//! is preflighted in Rust against mounted `FsAttachment` roots before forwarding to Bun.
use crate::{
    failure, forbidden,
    fs::{FsAttachment, isValidNumberedSequence},
    service::{BoxFuture, fallbackCodeForStatus, sanitizeFailure},
};
use coda_contracts::{
    FileRoot, HostCapabilities, HostFailure, HostFfmpegInput, HostFfmpegInputOperation, HostId,
    JsonValue, ScopedPath, ScopedPathRelative,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};

// ACT: 單一 BunFfmpegBridge 並發在途上限預設 4；超過立即回 429 BUSY。
pub const maxPendingFfmpegCalls: usize = 4;
pub const defaultFfmpegProbeTimeout: Duration = Duration::from_secs(30);
pub const defaultFfmpegRunTimeout: Duration = Duration::from_secs(600);

const maxFfmpegSteps: usize = 128;
const maxProbeArgs: usize = 256;
const maxRelativePathChars: usize = 4096;

pub const forbiddenInputExtensions: &[&str] = &[
    "avs", "vpy", "ffconcat", "m3u", "m3u8", "mpd", "sdp", "asx", "smil",
];

const probeFlags: &[&str] = &[
    "-hide_banner",
    "-pretty",
    "-unit",
    "-prefix",
    "-byte_binary_prefix",
    "-sexagesimal",
    "-bitexact",
    "-count_frames",
    "-count_packets",
    "-show_format",
    "-show_streams",
    "-show_stream_groups",
    "-show_programs",
    "-show_chapters",
    "-show_frames",
    "-show_packets",
    "-show_data",
    "-show_error",
    "-show_private_data",
    "-private",
    "-show_program_version",
    "-show_library_versions",
    "-show_versions",
    "-show_pixel_formats",
];

const probeFormatOptions: &[&str] = &["-of", "-print_format", "-output_format"];

const probeValueOptions: &[&str] = &[
    "-v",
    "-loglevel",
    "-select_streams",
    "-show_entries",
    "-read_intervals",
    "-show_data_hash",
    "-show_optional_fields",
    "-analyzeduration",
    "-probesize",
];

// 對齊 packages/ffmpeg/src/browserTypes.ts 的全部 chainMethods。
const chainMethods: &[&str] = &[
    "input",
    "addInput",
    "mergeAdd",
    "withInputFormat",
    "inputFormat",
    "fromFormat",
    "withInputFps",
    "withInputFPS",
    "withFpsInput",
    "withFPSInput",
    "inputFPS",
    "inputFps",
    "fpsInput",
    "FPSInput",
    "nativeFramerate",
    "withNativeFramerate",
    "native",
    "setStartTime",
    "seekInput",
    "loop",
    "withNoAudio",
    "noAudio",
    "withAudioCodec",
    "audioCodec",
    "withAudioBitrate",
    "audioBitrate",
    "withAudioChannels",
    "audioChannels",
    "withAudioFrequency",
    "audioFrequency",
    "withAudioQuality",
    "audioQuality",
    "withAudioFilter",
    "withAudioFilters",
    "audioFilter",
    "audioFilters",
    "withNoVideo",
    "noVideo",
    "withVideoCodec",
    "videoCodec",
    "withVideoBitrate",
    "videoBitrate",
    "withVideoFilter",
    "withVideoFilters",
    "videoFilter",
    "videoFilters",
    "withOutputFps",
    "withOutputFPS",
    "withFpsOutput",
    "withFPSOutput",
    "withFps",
    "withFPS",
    "outputFPS",
    "outputFps",
    "fpsOutput",
    "FPSOutput",
    "fps",
    "FPS",
    "takeFrames",
    "withFrames",
    "frames",
    "keepPixelAspect",
    "keepDisplayAspect",
    "keepDisplayAspectRatio",
    "keepDAR",
    "withSize",
    "setSize",
    "size",
    "withAspect",
    "withAspectRatio",
    "setAspect",
    "setAspectRatio",
    "aspect",
    "aspectRatio",
    "applyAutopadding",
    "applyAutoPadding",
    "applyAutopad",
    "applyAutoPad",
    "withAutopadding",
    "withAutoPadding",
    "withAutopad",
    "withAutoPad",
    "autoPad",
    "autopad",
    "addOutput",
    "output",
    "seekOutput",
    "seek",
    "withDuration",
    "setDuration",
    "duration",
    "toFormat",
    "withOutputFormat",
    "outputFormat",
    "format",
    "map",
    "addInputOption",
    "addInputOptions",
    "withInputOption",
    "withInputOptions",
    "inputOption",
    "inputOptions",
    "addOutputOption",
    "addOutputOptions",
    "addOption",
    "addOptions",
    "withOutputOption",
    "withOutputOptions",
    "withOption",
    "withOptions",
    "outputOption",
    "outputOptions",
    "filterGraph",
    "complexFilter",
    "clone",
    "renice",
];

const runMethods: &[&str] = &[
    "run",
    "save",
    "saveToFile",
    "takeScreenshots",
    "thumbnail",
    "thumbnails",
    "screenshot",
    "screenshots",
    "mergeToFile",
    "concatenate",
    "concat",
];

const queryMethods: &[&str] = &[
    "ffprobe",
    "availableFilters",
    "getAvailableFilters",
    "availableCodecs",
    "getAvailableCodecs",
    "availableEncoders",
    "getAvailableEncoders",
    "availableFormats",
    "getAvailableFormats",
];

const pureQueryMethods: &[&str] = &[
    "availableFilters",
    "getAvailableFilters",
    "availableCodecs",
    "getAvailableCodecs",
    "availableEncoders",
    "getAvailableEncoders",
    "availableFormats",
    "getAvailableFormats",
];

pub const inputFormats: &[&str] = &[
    "mov",
    "mp4",
    "m4a",
    "3gp",
    "3g2",
    "mj2",
    "matroska",
    "webm",
    "avi",
    "mpeg",
    "mpegts",
    "mpegvideo",
    "h264",
    "hevc",
    "av1",
    "obu",
    "aac",
    "mp3",
    "wav",
    "aiff",
    "caf",
    "flac",
    "ogg",
    "opus",
    "ac3",
    "eac3",
    "dts",
    "au",
    "wv",
    "ape",
    "amr",
    "asf",
    "flv",
    "rawvideo",
    "s16le",
    "s24le",
    "s32le",
    "f32le",
    "f64le",
    "u8",
    "image2",
    "image2pipe",
    "png_pipe",
    "jpeg_pipe",
    "webp_pipe",
    "bmp_pipe",
    "tiff_pipe",
    "gif",
    "apng",
    "ico",
    "srt",
    "ass",
    "webvtt",
];

pub const outputFormats: &[&str] = &[
    "mp4",
    "mov",
    "ipod",
    "matroska",
    "webm",
    "avi",
    "mpeg",
    "mpegts",
    "mpeg1video",
    "mpeg2video",
    "h264",
    "hevc",
    "obu",
    "adts",
    "mp3",
    "wav",
    "aiff",
    "caf",
    "flac",
    "ogg",
    "opus",
    "ac3",
    "eac3",
    "dts",
    "au",
    "wv",
    "ape",
    "amr",
    "asf",
    "flv",
    "rawvideo",
    "s16le",
    "s24le",
    "s32le",
    "f32le",
    "f64le",
    "u8",
    "image2",
    "image2pipe",
    "gif",
    "apng",
    "srt",
    "ass",
    "webvtt",
    "null",
    "segment",
];

// 精確對齊 packages/ffmpeg/src/arguments.ts 的無值旗標與帶值選項白名單。
pub const optionFlags: &[&str] = &[
    "y",
    "n",
    "an",
    "vn",
    "sn",
    "dn",
    "re",
    "copyts",
    "start_at_zero",
    "shortest",
    "hide_banner",
    "nostdin",
    "bitexact",
    "benchmark",
    "stats",
    "nostats",
    "autorotate",
    "noautorotate",
];

pub const optionValues: &[&str] = &[
    "c",
    "codec",
    "vcodec",
    "acodec",
    "scodec",
    "b",
    "ab",
    "vb",
    "q",
    "qscale",
    "aq",
    "vq",
    "crf",
    "preset",
    "tune",
    "profile",
    "level",
    "compression_level",
    "pix_fmt",
    "sample_fmt",
    "r",
    "s",
    "aspect",
    "ar",
    "ac",
    "channel_layout",
    "frames",
    "vframes",
    "aframes",
    "ss",
    "sseof",
    "t",
    "to",
    "itsoffset",
    "itsscale",
    "threads",
    "filter_threads",
    "filter_complex_threads",
    "movflags",
    "strict",
    "max_muxing_queue_size",
    "muxdelay",
    "muxpreload",
    "avoid_negative_ts",
    "vsync",
    "fps_mode",
    "copytb",
    "map",
    "map_metadata",
    "map_chapters",
    "metadata",
    "disposition",
    "streamid",
    "tag",
    "vtag",
    "atag",
    "loglevel",
    "v",
    "analyzeduration",
    "probesize",
    "loop",
    "stream_loop",
    "framerate",
    "video_size",
    "pixel_format",
    "start_number",
    "update",
    "err_detect",
    "max_interleave_delta",
    "maxrate",
    "minrate",
    "bufsize",
    "segment_time",
    "segment_frames",
    "segment_start_number",
    "reset_timestamps",
    "break_non_keyframes",
    "segment_time_delta",
];

pub const filterOptionBaseNames: &[&str] = &["vf", "af", "filter", "filter_complex", "lavfi"];

const dangerousProtocols: &[&str] = &[
    "file", "http", "https", "pipe", "concat", "concatf", "tcp", "udp", "rtmp", "rtmps", "rtmpt",
    "rtsp", "rtsps", "srt", "rist", "ftp", "ftps", "sftp", "data", "crypto", "subfile", "async",
    "cache", "tee", "fd", "hls", "lavfi", "mmsh", "mmst", "rtp", "srtp", "smb", "gopher", "tls",
    "sctp", "unix",
];

/// Trusted caller identity constructed by the host for a single FFmpeg invocation.
/// Never derived from guest JS or `coda-plugin-host`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FfmpegContext {
    pub instanceId: String,
    pub pluginId: String,
    pub callId: String,
    pub workspaceId: Option<String>,
    pub isOwner: bool,
    pub restricted: bool,
}

/// Transport-agnostic async bridge used by `Invocation::call` to forward validated
/// `HostCall::Ffmpeg` requests to the Bun FFmpeg runtime.
pub trait FfmpegBridge: Send + Sync {
    fn call<'a>(
        &'a self,
        context: &'a FfmpegContext,
        input: HostFfmpegInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>>;
}

/// Outbound frames emitted by `BunFfmpegBridge` over the private control channel to Bun.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum FfmpegWireOut {
    Call {
        requestId: String,
        context: Box<FfmpegContext>,
        operation: HostFfmpegInputOperation,
        inputs: Vec<ScopedPath>,
        outputs: Vec<ScopedPath>,
        options: HashMap<String, JsonValue>,
    },
    Cancel {
        requestId: String,
    },
}

/// Inbound reply frames delivered from Bun back to `BunFfmpegBridge::complete`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum FfmpegWireIn {
    Ok {
        requestId: String,
        value: Value,
    },
    Error {
        requestId: String,
        status: i64,
        code: String,
        message: String,
    },
}

type PendingResult = Result<Value, HostFailure>;

struct BridgeState {
    pending: Mutex<HashMap<String, oneshot::Sender<PendingResult>>>,
    outTx: Mutex<Option<mpsc::Sender<FfmpegWireOut>>>,
    closed: AtomicBool,
    nextSeq: AtomicU64,
    maxConcurrent: usize,
    probeTimeout: Duration,
    runTimeout: Duration,
}

impl BridgeState {
    fn sendOut(&self, frame: FfmpegWireOut) -> Result<(), HostFailure> {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        let Some(tx) = tx else {
            return Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "FFmpeg bridge disconnected",
            ));
        };
        match tx.try_send(frame) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(failure(429, "BUSY", "FFmpeg bridge queue is full"))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(failure(
                503,
                "SERVICE_UNAVAILABLE",
                "FFmpeg bridge disconnected",
            )),
        }
    }

    fn sendCancelBestEffort(&self, requestId: String) {
        let tx = {
            let guard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if let Some(tx) = tx {
            let _ = tx.try_send(FfmpegWireOut::Cancel { requestId });
        }
    }

    fn failAll(&self, err: HostFailure) {
        self.closed.store(true, Ordering::Release);
        {
            let mut txGuard = self.outTx.lock().unwrap_or_else(|e| e.into_inner());
            *txGuard = None;
        }
        let waiters: Vec<oneshot::Sender<PendingResult>> = {
            let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.drain().map(|(_, tx)| tx).collect()
        };
        for tx in waiters {
            let _ = tx.send(Err(err.clone()));
        }
    }
}

struct CancelGuard {
    state: Arc<BridgeState>,
    requestId: String,
    completed: bool,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        let removed = {
            let mut map = self.state.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&self.requestId).is_some()
        };
        if removed {
            self.state.sendCancelBestEffort(self.requestId.clone());
        }
    }
}

/// Concrete `FfmpegBridge` forwarding validated calls to the Bun FFmpeg runtime over a
/// bounded private control channel. Dropping an in-flight call future (or revoking the
/// owning `InstanceSession`) immediately removes the waiter and emits `FfmpegWireOut::Cancel`.
#[derive(Clone)]
pub struct BunFfmpegBridge {
    state: Arc<BridgeState>,
}

impl BunFfmpegBridge {
    pub fn channel(queueCapacity: usize) -> (Self, mpsc::Receiver<FfmpegWireOut>) {
        Self::channelWithLimits(
            queueCapacity,
            maxPendingFfmpegCalls,
            defaultFfmpegProbeTimeout,
            defaultFfmpegRunTimeout,
        )
    }

    pub fn channelWithTimeouts(
        queueCapacity: usize,
        probeTimeout: Duration,
        runTimeout: Duration,
    ) -> (Self, mpsc::Receiver<FfmpegWireOut>) {
        Self::channelWithLimits(
            queueCapacity,
            maxPendingFfmpegCalls,
            probeTimeout,
            runTimeout,
        )
    }

    pub fn channelWithLimits(
        queueCapacity: usize,
        maxConcurrent: usize,
        probeTimeout: Duration,
        runTimeout: Duration,
    ) -> (Self, mpsc::Receiver<FfmpegWireOut>) {
        let limit = maxConcurrent.max(1);
        let cap = queueCapacity.max(limit.saturating_mul(4).max(8));
        let (tx, rx) = mpsc::channel(cap);
        let state = Arc::new(BridgeState {
            pending: Mutex::new(HashMap::new()),
            outTx: Mutex::new(Some(tx)),
            closed: AtomicBool::new(false),
            nextSeq: AtomicU64::new(1),
            maxConcurrent: limit,
            probeTimeout,
            runTimeout,
        });
        (Self { state }, rx)
    }

    pub fn complete(&self, frame: FfmpegWireIn) -> bool {
        let (requestId, outcome) = match frame {
            FfmpegWireIn::Ok { requestId, value } => (requestId, Ok(value)),
            FfmpegWireIn::Error {
                requestId,
                status,
                code,
                message,
            } => {
                let normalizedStatus = if (400..=599).contains(&status) {
                    status
                } else {
                    502
                };
                let rawCode = HostId::try_from(code.trim())
                    .unwrap_or_else(|_| fallbackCodeForStatus(normalizedStatus));
                let err = sanitizeFailure(HostFailure {
                    status: normalizedStatus,
                    code: rawCode,
                    message,
                });
                (requestId, Err(err))
            }
        };
        let waiter = {
            let mut map = self.state.pending.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&requestId)
        };
        match waiter {
            Some(tx) => tx.send(outcome).is_ok(),
            None => false,
        }
    }

    pub fn pendingCount(&self) -> usize {
        self.state
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn close(&self) {
        self.state.failAll(failure(
            503,
            "SERVICE_UNAVAILABLE",
            "FFmpeg bridge disconnected",
        ));
    }
}

impl FfmpegBridge for BunFfmpegBridge {
    fn call<'a>(
        &'a self,
        context: &'a FfmpegContext,
        input: HostFfmpegInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        let state = self.state.clone();
        let context = context.clone();
        Box::pin(async move {
            if state.closed.load(Ordering::Acquire) {
                return Err(failure(
                    503,
                    "SERVICE_UNAVAILABLE",
                    "FFmpeg bridge disconnected",
                ));
            }
            let timeout = match input.operation {
                HostFfmpegInputOperation::Probe => state.probeTimeout,
                HostFfmpegInputOperation::Run => state.runTimeout,
            };
            let seq = state.nextSeq.fetch_add(1, Ordering::Relaxed);
            let requestId = format!("ffm-{seq}");
            let (tx, rx) = oneshot::channel();
            {
                let mut map = state.pending.lock().unwrap_or_else(|e| e.into_inner());
                if state.closed.load(Ordering::Acquire) {
                    return Err(failure(
                        503,
                        "SERVICE_UNAVAILABLE",
                        "FFmpeg bridge disconnected",
                    ));
                }
                if map.len() >= state.maxConcurrent {
                    return Err(failure(429, "BUSY", "Too many concurrent FFmpeg calls"));
                }
                map.insert(requestId.clone(), tx);
            }

            let mut guard = CancelGuard {
                state: state.clone(),
                requestId: requestId.clone(),
                completed: false,
            };

            let frame = FfmpegWireOut::Call {
                requestId,
                context: Box::new(context),
                operation: input.operation,
                inputs: input.inputs,
                outputs: input.outputs,
                options: input.options,
            };
            if let Err(err) = state.sendOut(frame) {
                let mut map = state.pending.lock().unwrap_or_else(|e| e.into_inner());
                map.remove(&guard.requestId);
                guard.completed = true;
                return Err(err);
            }

            match tokio::time::timeout(timeout, rx).await {
                Ok(Ok(result)) => {
                    guard.completed = true;
                    result.map_err(sanitizeFailure)
                }
                Ok(Err(_)) => {
                    guard.completed = true;
                    Err(failure(
                        503,
                        "SERVICE_UNAVAILABLE",
                        "FFmpeg bridge disconnected",
                    ))
                }
                Err(_) => Err(failure(504, "TIMEOUT", "FFmpeg call timed out")),
            }
        })
    }
}

/// Host attachment pairing a trusted `FfmpegContext`, capability gate, and `FfmpegBridge`.
pub struct FfmpegAttachment {
    context: FfmpegContext,
    bridge: Arc<dyn FfmpegBridge>,
    allowed: bool,
}

impl FfmpegAttachment {
    pub fn new(
        declared: &HostCapabilities,
        granted: &HostCapabilities,
        context: FfmpegContext,
        bridge: Arc<dyn FfmpegBridge>,
    ) -> Self {
        let allowed = declared.ffmpeg == Some(true) && granted.ffmpeg == Some(true);
        Self {
            context,
            bridge,
            allowed,
        }
    }

    pub fn context(&self) -> &FfmpegContext {
        &self.context
    }

    pub fn isAllowed(&self) -> bool {
        self.allowed && !self.context.restricted
    }

    pub(crate) async fn execute(
        &self,
        fs: Option<&FsAttachment>,
        mut revokeRx: watch::Receiver<bool>,
        input: HostFfmpegInput,
    ) -> Result<Value, HostFailure> {
        if !self.isAllowed() || fs.is_some_and(FsAttachment::isRestricted) {
            return Err(forbidden());
        }
        match input.operation {
            HostFfmpegInputOperation::Probe => {
                let Some(fs) = fs else {
                    return Err(forbidden());
                };
                preflightProbe(fs, &input).await?;
            }
            HostFfmpegInputOperation::Run => {
                preflightRun(fs, &input).await?;
            }
        }
        if *revokeRx.borrow() {
            return Err(failure(
                409,
                "INSTANCE_REVOKED",
                "Plugin instance has been unloaded",
            ));
        }
        let callFut = self.bridge.call(&self.context, input);
        tokio::select! {
            biased;
            _ = revokeRx.wait_for(|revoked| *revoked) => {
                Err(failure(
                    409,
                    "INSTANCE_REVOKED",
                    "Plugin instance has been unloaded",
                ))
            }
            result = callFut => result.map_err(sanitizeFailure),
        }
    }
}

fn invalidInput(message: &'static str) -> HostFailure {
    failure(400, "INVALID_INPUT", message)
}

fn hasControlChar(s: &str) -> bool {
    s.chars().any(char::is_control)
}

fn hasGlobChar(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '?' | '*' | '[' | ']' | '{' | '}'))
}

fn hasForbiddenInputExtension(path: &str) -> bool {
    let fileName = match path.rfind('/') {
        Some(idx) => &path[idx + 1..],
        None => path,
    };
    let Some(dot) = fileName.rfind('.') else {
        return false;
    };
    let ext = &fileName[dot + 1..];
    forbiddenInputExtensions
        .iter()
        .any(|forbidden| forbidden.eq_ignore_ascii_case(ext))
}

fn containsDangerousProtocol(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let atBoundary = i == 0
            || matches!(
                bytes[i - 1],
                b' ' | b'\t' | b',' | b'=' | b'|' | b';' | b':'
            );
        if atBoundary && bytes[i].is_ascii_alphabetic() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b':' {
                let scheme = &s[start..i];
                if dangerousProtocols
                    .iter()
                    .any(|proto| proto.eq_ignore_ascii_case(scheme))
                {
                    return true;
                }
            }
            continue;
        }
        i += 1;
    }
    false
}

fn normalizeRelativePath(raw: &str, allowEmpty: bool) -> Result<String, HostFailure> {
    if raw.chars().count() > maxRelativePathChars
        || hasControlChar(raw)
        || raw.starts_with('/')
        || raw.contains('\\')
        || raw.contains(':')
        || containsDangerousProtocol(raw)
    {
        return Err(invalidInput("FFmpeg path must be a safe relative path"));
    }
    let mut parts = Vec::new();
    for segment in raw.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(invalidInput(
                "FFmpeg path cannot traverse parent directories",
            ));
        }
        parts.push(segment);
    }
    let normalized = parts.join("/");
    if !allowEmpty && normalized.is_empty() {
        return Err(invalidInput("FFmpeg path cannot be empty"));
    }
    Ok(normalized)
}

pub fn validateProbeArgs(args: &[String]) -> Result<(), HostFailure> {
    if args.len() > maxProbeArgs {
        return Err(invalidInput("Too many FFprobe options"));
    }
    let mut i = 0;
    while i < args.len() {
        let token = &args[i];
        if token.is_empty() || token.trim() != token || hasControlChar(token) {
            return Err(invalidInput("Invalid FFprobe option"));
        }
        if probeFlags.contains(&token.as_str()) {
            i += 1;
            continue;
        }
        if probeFormatOptions.contains(&token.as_str()) {
            let Some(val) = args.get(i + 1) else {
                return Err(invalidInput("FFprobe format option missing value"));
            };
            if val != "json" {
                return Err(invalidInput("FFprobe only allows json output format"));
            }
            i += 2;
            continue;
        }
        if probeValueOptions.contains(&token.as_str()) {
            let Some(val) = args.get(i + 1) else {
                return Err(invalidInput("FFprobe option missing value"));
            };
            if val.is_empty()
                || val.trim() != val
                || hasControlChar(val)
                || val.starts_with('-')
                || val.starts_with('/')
                || val.starts_with('@')
                || containsDangerousProtocol(val)
            {
                return Err(invalidInput("Invalid FFprobe option value"));
            }
            i += 2;
            continue;
        }
        return Err(invalidInput("Disallowed FFprobe option"));
    }
    Ok(())
}

async fn preflightProbe(fs: &FsAttachment, input: &HostFfmpegInput) -> Result<(), HostFailure> {
    if input.inputs.len() != 1 || !input.outputs.is_empty() {
        return Err(invalidInput(
            "FFprobe requires exactly one input and no outputs",
        ));
    }
    for key in input.options.keys() {
        if key != "probeArgs" {
            return Err(invalidInput("FFprobe options only allow probeArgs"));
        }
    }
    if let Some(rawArgs) = input.options.get("probeArgs") {
        let Value::Array(items) = &rawArgs.0 else {
            return Err(invalidInput("FFprobe probeArgs must be a string array"));
        };
        let mut parsed = Vec::with_capacity(items.len());
        for item in items {
            let Some(s) = item.as_str() else {
                return Err(invalidInput("FFprobe probeArgs must be a string array"));
            };
            parsed.push(s.to_owned());
        }
        validateProbeArgs(&parsed)?;
    }

    let source = &input.inputs[0];
    let normalized = normalizeRelativePath(source.relative.as_str(), false)?;
    if hasGlobChar(&normalized)
        || normalized.contains('%')
        || hasForbiddenInputExtension(&normalized)
    {
        return Err(invalidInput("Disallowed FFprobe input path"));
    }
    fs.verifyReadableFile(source).await?;
    Ok(())
}

struct ParsedStep<'a> {
    method: &'a str,
    args: Vec<Value>,
}

fn parseStep<'a>(
    raw: &'a Value,
    allowedMethods: &[&str],
    extraAllowed: Option<&[&str]>,
) -> Result<ParsedStep<'a>, HostFailure> {
    let Value::Object(obj) = raw else {
        return Err(invalidInput("FFmpeg step must be an object"));
    };
    for key in obj.keys() {
        if key != "method" && key != "args" && key != "undefinedArgs" {
            return Err(invalidInput("FFmpeg step contains unknown field"));
        }
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Err(invalidInput("FFmpeg step method must be a string"));
    };
    let inPrimary = allowedMethods.contains(&method);
    let inExtra = extraAllowed.is_some_and(|list| list.contains(&method));
    if !inPrimary && !inExtra {
        return Err(invalidInput("Unsupported FFmpeg method"));
    }
    let Some(Value::Array(args)) = obj.get("args") else {
        return Err(invalidInput("FFmpeg step args must be an array"));
    };
    let mut materializedArgs = args.clone();
    if let Some(undef) = obj.get("undefinedArgs") {
        let Value::Array(indices) = undef else {
            return Err(invalidInput(
                "FFmpeg step undefinedArgs must be a non-negative integer array",
            ));
        };
        for idxVal in indices {
            let Some(idx) = idxVal.as_u64().and_then(|v| usize::try_from(v).ok()) else {
                return Err(invalidInput(
                    "FFmpeg step undefinedArgs must be a non-negative integer array",
                ));
            };
            let Some(slot) = materializedArgs.get_mut(idx) else {
                return Err(invalidInput(
                    "FFmpeg step undefinedArgs index out of bounds",
                ));
            };
            *slot = Value::Null;
        }
    }
    Ok(ParsedStep {
        method,
        args: materializedArgs,
    })
}

fn isInputPathMethod(method: &str) -> bool {
    matches!(method, "input" | "addInput" | "mergeAdd")
}

fn isOutputPathMethod(method: &str) -> bool {
    matches!(
        method,
        "output" | "addOutput" | "save" | "saveToFile" | "mergeToFile" | "concat" | "concatenate"
    )
}

fn isConcatTempDirMethod(method: &str) -> bool {
    matches!(method, "mergeToFile" | "concat" | "concatenate")
}

fn isScreenshotMethod(method: &str) -> bool {
    matches!(
        method,
        "takeScreenshots" | "thumbnail" | "thumbnails" | "screenshot" | "screenshots"
    )
}

fn isInputFormatMethod(method: &str) -> bool {
    matches!(method, "withInputFormat" | "inputFormat" | "fromFormat")
}

fn isOutputFormatMethod(method: &str) -> bool {
    matches!(
        method,
        "toFormat" | "withOutputFormat" | "outputFormat" | "format"
    )
}

fn isInputOptionMethod(method: &str) -> bool {
    matches!(
        method,
        "addInputOption"
            | "addInputOptions"
            | "withInputOption"
            | "withInputOptions"
            | "inputOption"
            | "inputOptions"
    )
}

fn isOutputOptionMethod(method: &str) -> bool {
    matches!(
        method,
        "addOutputOption"
            | "addOutputOptions"
            | "addOption"
            | "addOptions"
            | "withOutputOption"
            | "withOutputOptions"
            | "withOption"
            | "withOptions"
            | "outputOption"
            | "outputOptions"
    )
}

fn isFilterMethod(method: &str) -> bool {
    matches!(
        method,
        "filterGraph"
            | "complexFilter"
            | "withVideoFilter"
            | "withVideoFilters"
            | "videoFilter"
            | "videoFilters"
            | "withAudioFilter"
            | "withAudioFilters"
            | "audioFilter"
            | "audioFilters"
    )
}

// 精確鏡像 packages/ffmpeg/src/filters.ts 的白名單濾鏡與其參數。
pub fn filterAllowedOptions(name: &str) -> Option<&'static [&'static str]> {
    let list: &'static [&'static str] = match name {
        "scale" => &[
            "w",
            "h",
            "flags",
            "interl",
            "in_color_matrix",
            "out_color_matrix",
            "in_range",
            "out_range",
            "force_original_aspect_ratio",
            "force_divisible_by",
            "eval",
            "reset_sar",
            "width",
            "height",
        ],
        "scale2ref" => &[
            "w",
            "h",
            "flags",
            "force_original_aspect_ratio",
            "force_divisible_by",
            "eval",
            "width",
            "height",
        ],
        "pad" => &[
            "width", "height", "x", "y", "color", "eval", "aspect", "w", "h",
        ],
        "crop" => &["out_w", "out_h", "x", "y", "keep_aspect", "exact", "w", "h"],
        "setsar" => &["sar", "max", "ratio", "r"],
        "setdar" => &["dar", "max", "ratio", "r"],
        "fps" => &["fps", "start_time", "round", "eof_action"],
        "framerate" => &["fps", "interp_start", "interp_end", "scene", "flags"],
        "format" => &["pix_fmts", "color_spaces", "color_ranges"],
        "aformat" => &[
            "sample_fmts",
            "sample_rates",
            "channel_layouts",
            "f",
            "r",
            "cl",
        ],
        "setpts" | "asetpts" => &["expr"],
        "settb" | "asettb" => &["expr", "tb"],
        "trim" => &[
            "start",
            "end",
            "start_pts",
            "end_pts",
            "duration",
            "start_frame",
            "end_frame",
        ],
        "atrim" => &[
            "start",
            "end",
            "start_pts",
            "end_pts",
            "duration",
            "start_sample",
            "end_sample",
        ],
        "concat" => &["n", "v", "a", "unsafe"],
        "split" | "asplit" => &["outputs"],
        "overlay" => &[
            "x",
            "y",
            "eof_action",
            "eval",
            "shortest",
            "format",
            "repeatlast",
            "alpha",
        ],
        "amix" => &[
            "inputs",
            "duration",
            "dropout_transition",
            "weights",
            "normalize",
        ],
        "amerge" => &["inputs"],
        "hstack" | "vstack" => &["inputs", "shortest"],
        "xstack" => &[
            "inputs",
            "layout",
            "shortest",
            "fill",
            "grid",
            "grid_tile_size",
        ],
        "xfade" => &["transition", "duration", "offset", "expr"],
        "acrossfade" => &[
            "nb_samples",
            "duration",
            "overlap",
            "curve1",
            "curve2",
            "ns",
            "d",
            "o",
            "c1",
            "c2",
        ],
        "atempo" => &["tempo"],
        "volume" => &[
            "volume",
            "precision",
            "eval",
            "replaygain",
            "replaygain_preamp",
            "replaygain_noclip",
        ],
        "apad" => &[
            "packet_size",
            "pad_len",
            "whole_len",
            "pad_dur",
            "whole_dur",
        ],
        "adelay" => &["delays", "all"],
        "aresample" => &[
            "sample_rate",
            "osr",
            "isr",
            "osf",
            "isf",
            "ochl",
            "ichl",
            "async",
            "first_pts",
            "min_hard_comp",
            "resampler",
            "precision",
            "cutoff",
        ],
        "afade" => &[
            "type",
            "start_sample",
            "nb_samples",
            "start_time",
            "duration",
            "curve",
            "t",
            "ss",
            "ns",
            "st",
            "d",
        ],
        "fade" => &[
            "type",
            "start_frame",
            "nb_frames",
            "alpha",
            "start_time",
            "duration",
            "color",
            "t",
            "s",
            "n",
            "st",
            "d",
            "c",
        ],
        "eq" => &[
            "contrast",
            "brightness",
            "saturation",
            "gamma",
            "gamma_r",
            "gamma_g",
            "gamma_b",
            "gamma_weight",
            "eval",
        ],
        "transpose" => &["dir", "passthrough"],
        "rotate" => &[
            "angle",
            "out_w",
            "out_h",
            "fillcolor",
            "bilinear",
            "a",
            "ow",
            "oh",
            "c",
        ],
        "hflip" | "vflip" | "reverse" | "areverse" | "null" | "anull" | "ashowinfo" => &[],
        "select" | "aselect" => &["expr", "outputs", "e", "n"],
        "showinfo" => &["checksum", "udu_sei_as_ascii"],
        "drawbox" | "drawgrid" => &[
            "x",
            "y",
            "width",
            "height",
            "color",
            "thickness",
            "replace",
            "w",
            "h",
            "c",
            "t",
        ],
        "drawtext" => &[
            "font",
            "text",
            "textfile",
            "fontsize",
            "fontcolor",
            "fontcolor_expr",
            "box",
            "boxcolor",
            "boxborderw",
            "borderw",
            "bordercolor",
            "shadowx",
            "shadowy",
            "shadowcolor",
            "x",
            "y",
            "line_spacing",
            "text_align",
            "expansion",
            "reload",
            "timecode",
            "timecode_rate",
            "r",
            "rate",
            "tc24hmax",
            "alpha",
            "fix_bounds",
            "start_number",
            "text_shaping",
        ],
        "subtitles" => &[
            "filename",
            "original_size",
            "charenc",
            "stream_index",
            "force_style",
            "alpha",
            "wrap_unicode",
            "f",
            "si",
        ],
        "ass" => &["filename", "original_size", "shaping", "alpha", "f"],
        "color" => &[
            "color", "size", "rate", "duration", "sar", "c", "s", "r", "d",
        ],
        "anullsrc" => &[
            "channel_layout",
            "sample_rate",
            "nb_samples",
            "duration",
            "cl",
            "r",
            "n",
            "d",
        ],
        "sine" => &[
            "frequency",
            "beep_factor",
            "sample_rate",
            "duration",
            "samples_per_frame",
            "f",
            "b",
            "r",
            "d",
        ],
        "testsrc" => &[
            "size", "rate", "duration", "sar", "decimals", "s", "r", "d", "n",
        ],
        "testsrc2" => &["size", "rate", "duration", "sar", "alpha", "s", "r", "d"],
        "colorchannelmixer" => &[
            "rr", "rg", "rb", "ra", "gr", "gg", "gb", "ga", "br", "bg", "bb", "ba", "ar", "ag",
            "ab", "aa", "pc", "pa",
        ],
        "chromakey" => &["color", "similarity", "blend", "yuv"],
        "colorkey" => &["color", "similarity", "blend"],
        "boxblur" => &[
            "luma_radius",
            "luma_power",
            "chroma_radius",
            "chroma_power",
            "alpha_radius",
            "alpha_power",
            "lr",
            "lp",
            "cr",
            "cp",
            "ar",
            "ap",
        ],
        "gblur" => &["sigma", "steps", "planes", "sigmaV"],
        "unsharp" => &[
            "luma_msize_x",
            "luma_msize_y",
            "luma_amount",
            "chroma_msize_x",
            "chroma_msize_y",
            "chroma_amount",
            "alpha_msize_x",
            "alpha_msize_y",
            "alpha_amount",
        ],
        _ => return None,
    };
    Some(list)
}

fn isFilterFileKey(filterName: &str, key: &str) -> bool {
    (filterName == "drawtext" && key == "textfile")
        || (matches!(filterName, "subtitles" | "ass") && matches!(key, "filename" | "f"))
}

fn hasAllowedSubtitleExtension(path: &str) -> bool {
    let fileName = match path.rfind('/') {
        Some(idx) => &path[idx + 1..],
        None => path,
    };
    let Some(dot) = fileName.rfind('.') else {
        return false;
    };
    let ext = &fileName[dot + 1..];
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ass" | "ssa" | "srt" | "vtt"
    )
}

fn validateFilterFileArg(
    filterName: &str,
    rawPath: &str,
    allowedInputs: &HashSet<String>,
) -> Result<(), HostFailure> {
    if rawPath.is_empty()
        || rawPath.chars().any(|c| {
            c.is_whitespace() || matches!(c, ':' | '\'' | '"' | '\\' | ',' | ';' | '[' | ']')
        })
        || hasGlobChar(rawPath)
        || rawPath.contains('%')
    {
        return Err(invalidInput("FFmpeg filter file path is invalid"));
    }
    let normalized = normalizeRelativePath(rawPath, false)?;
    if matches!(filterName, "subtitles" | "ass") && !hasAllowedSubtitleExtension(&normalized) {
        return Err(invalidInput(
            "FFmpeg subtitle filter only allows .ass, .ssa, .srt, or .vtt files",
        ));
    }
    if !allowedInputs.contains(&normalized) {
        return Err(invalidInput(
            "FFmpeg filter file path must be listed in authorized inputs",
        ));
    }
    Ok(())
}

fn isPadLabelChar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'?' | b'+' | b'-')
}

fn validateSinglePadLabel(raw: &str) -> Result<(), HostFailure> {
    if hasControlChar(raw) {
        return Err(invalidInput("Invalid FFmpeg filter pad name"));
    }
    let inner = match raw.strip_prefix('[') {
        Some(rest) => rest
            .strip_suffix(']')
            .ok_or_else(|| invalidInput("Invalid FFmpeg filter pad name"))?,
        None => {
            if raw.ends_with(']') {
                return Err(invalidInput("Invalid FFmpeg filter pad name"));
            }
            raw
        }
    };
    if inner.is_empty() || !inner.bytes().all(isPadLabelChar) {
        return Err(invalidInput("Invalid FFmpeg filter pad name"));
    }
    Ok(())
}

fn hasDisallowedFilterOptionStrChar(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_control() || matches!(c, ',' | ';' | '[' | ']' | '\'' | '"' | '\\'))
}

fn hasDisallowedFilterValueChar(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_control() || matches!(c, ',' | ';' | ':' | '[' | ']' | '\'' | '"' | '\\'))
}

fn consumePadLabels(mut s: &str) -> Result<&str, HostFailure> {
    while let Some(rest) = s.strip_prefix('[') {
        let Some(end) = rest.find(']') else {
            return Err(invalidInput("Unclosed filter pad label"));
        };
        let label = &rest[..end];
        if label.is_empty() || !label.bytes().all(isPadLabelChar) {
            return Err(invalidInput("Invalid filter pad label"));
        }
        s = &rest[end + 1..];
    }
    Ok(s)
}

fn validateFilterOptionStr(
    filterName: &str,
    allowedKeys: &[&str],
    options: &str,
    allowedInputs: &HashSet<String>,
) -> Result<(), HostFailure> {
    let mut named = false;
    let mut seen: HashSet<&str> = HashSet::new();
    for (index, item) in options.split(':').enumerate() {
        let (key, value, isNamed) = match item.find('=') {
            Some(eq) => (&item[..eq], &item[eq + 1..], true),
            None => {
                if filterName == "drawtext" {
                    return Err(invalidInput(
                        "FFmpeg drawtext requires named parameters; fontfile is disallowed",
                    ));
                }
                if named {
                    return Err(invalidInput(
                        "FFmpeg filter positional parameters must precede named parameters",
                    ));
                }
                let Some(&posKey) = allowedKeys.get(index) else {
                    return Err(invalidInput("FFmpeg filter option is unregistered"));
                };
                (posKey, item, false)
            }
        };
        if isNamed {
            named = true;
        }
        if key.is_empty() || (!allowedKeys.contains(&key) && key != "enable") || !seen.insert(key) {
            return Err(invalidInput(
                "FFmpeg filter option is unregistered or duplicate",
            ));
        }
        if containsDangerousProtocol(value) {
            return Err(invalidInput(
                "FFmpeg filter option contains disallowed protocol",
            ));
        }
        if isFilterFileKey(filterName, key) {
            validateFilterFileArg(filterName, value, allowedInputs)?;
        }
    }
    Ok(())
}

fn validateFilterString(graph: &str, allowedInputs: &HashSet<String>) -> Result<(), HostFailure> {
    if graph.is_empty()
        || graph
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"' | '\\'))
    {
        return Err(invalidInput(
            "FFmpeg filter graph cannot contain quotes, escapes, or control characters",
        ));
    }
    for rawPart in graph.split([';', ',']) {
        let part = rawPart.trim();
        if part.is_empty() {
            return Err(invalidInput("FFmpeg filter graph contains empty clause"));
        }
        let afterInputs = consumePadLabels(part)?;
        let bytes = afterInputs.as_bytes();
        if bytes.is_empty() || !bytes[0].is_ascii_alphabetic() {
            return Err(invalidInput("FFmpeg filter name is invalid"));
        }
        let nameEnd = bytes
            .iter()
            .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_')
            .count();
        let filterName = &afterInputs[..nameEnd];
        let Some(allowedKeys) = filterAllowedOptions(filterName) else {
            return Err(invalidInput("Disallowed or unregistered FFmpeg filter"));
        };
        let mut rest = &afterInputs[nameEnd..];
        if let Some(afterAt) = rest.strip_prefix('@') {
            let idLen = afterAt
                .bytes()
                .take_while(|&b| b.is_ascii_alphanumeric() || b == b'_')
                .count();
            if idLen == 0 {
                return Err(invalidInput("Invalid FFmpeg filter instance identifier"));
            }
            rest = &afterAt[idLen..];
        }
        if let Some(afterEq) = rest.strip_prefix('=') {
            let optEnd = afterEq.find(['[', ']']).unwrap_or(afterEq.len());
            let optStr = &afterEq[..optEnd];
            validateFilterOptionStr(filterName, allowedKeys, optStr, allowedInputs)?;
            rest = &afterEq[optEnd..];
        }
        let trailing = consumePadLabels(rest)?;
        if !trailing.is_empty() {
            return Err(invalidInput("FFmpeg filter clause syntax is invalid"));
        }
    }
    Ok(())
}

fn primitiveToString(val: &Value) -> Result<String, HostFailure> {
    match val {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(b.to_string()),
        _ => Err(invalidInput(
            "FFmpeg argument must be a string, number, or boolean",
        )),
    }
}

fn validateFilterSpecObject(
    obj: &Map<String, Value>,
    allowedInputs: &HashSet<String>,
) -> Result<(), HostFailure> {
    for key in obj.keys() {
        if !matches!(key.as_str(), "filter" | "options" | "inputs" | "outputs") {
            return Err(invalidInput("FFmpeg filter spec contains unknown field"));
        }
    }
    let Some(filterName) = obj.get("filter").and_then(Value::as_str) else {
        return Err(invalidInput("FFmpeg filter spec requires filter name"));
    };
    let Some(allowedKeys) = filterAllowedOptions(filterName) else {
        return Err(invalidInput("Disallowed or unregistered FFmpeg filter"));
    };
    for padField in ["inputs", "outputs"] {
        if let Some(val) = obj.get(padField) {
            match val {
                Value::String(s) => {
                    validateSinglePadLabel(s)?;
                }
                Value::Array(items) => {
                    for item in items {
                        let Some(s) = item.as_str() else {
                            return Err(invalidInput("FFmpeg filter pad names must be strings"));
                        };
                        validateSinglePadLabel(s)?;
                    }
                }
                _ => return Err(invalidInput("Invalid FFmpeg filter pad specification")),
            }
        }
    }
    if let Some(opts) = obj.get("options") {
        match opts {
            Value::String(s) => {
                if hasDisallowedFilterOptionStrChar(s) {
                    return Err(invalidInput(
                        "FFmpeg filter options contain disallowed characters",
                    ));
                }
                if !s.is_empty() {
                    validateFilterOptionStr(filterName, allowedKeys, s, allowedInputs)?;
                }
            }
            Value::Array(items) => {
                let mut named = false;
                let mut seen: HashSet<&str> = HashSet::new();
                let mut texts = Vec::with_capacity(items.len());
                for item in items {
                    let text = primitiveToString(item)?;
                    if hasDisallowedFilterValueChar(&text) {
                        return Err(invalidInput(
                            "FFmpeg filter option contains disallowed characters",
                        ));
                    }
                    texts.push(text);
                }
                for (index, text) in texts.iter().enumerate() {
                    let (key, value, isNamed) = match text.find('=') {
                        Some(eq) => (&text[..eq], &text[eq + 1..], true),
                        None => {
                            if filterName == "drawtext" {
                                return Err(invalidInput(
                                    "FFmpeg drawtext requires named parameters; fontfile is disallowed",
                                ));
                            }
                            if named {
                                return Err(invalidInput(
                                    "FFmpeg filter positional parameters must precede named parameters",
                                ));
                            }
                            let Some(&posKey) = allowedKeys.get(index) else {
                                return Err(invalidInput("FFmpeg filter option is unregistered"));
                            };
                            (posKey, text.as_str(), false)
                        }
                    };
                    if isNamed {
                        named = true;
                    }
                    if key.is_empty()
                        || (!allowedKeys.contains(&key) && key != "enable")
                        || !seen.insert(key)
                    {
                        return Err(invalidInput(
                            "FFmpeg filter option is unregistered or duplicate",
                        ));
                    }
                    if containsDangerousProtocol(value) {
                        return Err(invalidInput(
                            "FFmpeg filter option contains disallowed protocol",
                        ));
                    }
                    if isFilterFileKey(filterName, key) {
                        validateFilterFileArg(filterName, value, allowedInputs)?;
                    }
                }
            }
            Value::Object(map) => {
                for (key, val) in map {
                    if !allowedKeys.contains(&key.as_str()) && key != "enable" {
                        return Err(invalidInput("FFmpeg filter option is unregistered"));
                    }
                    let text = primitiveToString(val)?;
                    if hasDisallowedFilterValueChar(&text) {
                        return Err(invalidInput(
                            "FFmpeg filter option contains disallowed characters",
                        ));
                    }
                    if containsDangerousProtocol(&text) {
                        return Err(invalidInput(
                            "FFmpeg filter option contains disallowed protocol",
                        ));
                    }
                    if isFilterFileKey(filterName, key) {
                        validateFilterFileArg(filterName, &text, allowedInputs)?;
                    }
                }
            }
            _ => return Err(invalidInput("Invalid FFmpeg filter options format")),
        }
    }
    Ok(())
}

fn validateFilterValue(val: &Value, allowedInputs: &HashSet<String>) -> Result<(), HostFailure> {
    match val {
        Value::String(s) => validateFilterString(s, allowedInputs),
        Value::Object(obj) => validateFilterSpecObject(obj, allowedInputs),
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(s) => validateFilterString(s, allowedInputs)?,
                    Value::Object(obj) => validateFilterSpecObject(obj, allowedInputs)?,
                    _ => return Err(invalidInput("Invalid FFmpeg filter entry")),
                }
            }
            Ok(())
        }
        _ => Err(invalidInput("Invalid FFmpeg filter argument")),
    }
}

fn validateFilterMethodArgs(
    method: &str,
    args: &[Value],
    allowedInputs: &HashSet<String>,
) -> Result<(), HostFailure> {
    if args.is_empty() {
        return Err(invalidInput("FFmpeg filter method requires an argument"));
    }
    if matches!(method, "filterGraph" | "complexFilter") {
        if args.len() > 2 {
            return Err(invalidInput(
                "FFmpeg complexFilter accepts at most two arguments",
            ));
        }
        validateFilterValue(&args[0], allowedInputs)?;
        if let Some(mapArg) = args.get(1)
            && !mapArg.is_null()
        {
            match mapArg {
                Value::String(s) => {
                    validateSinglePadLabel(s)?;
                    if containsDangerousProtocol(s) {
                        return Err(invalidInput("Invalid FFmpeg filter map argument"));
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        let Some(s) = item.as_str() else {
                            return Err(invalidInput("FFmpeg filter map entries must be strings"));
                        };
                        validateSinglePadLabel(s)?;
                        if containsDangerousProtocol(s) {
                            return Err(invalidInput("Invalid FFmpeg filter map argument"));
                        }
                    }
                }
                _ => return Err(invalidInput("Invalid FFmpeg filter map argument")),
            }
        }
        return Ok(());
    }
    for arg in args {
        validateFilterValue(arg, allowedInputs)?;
    }
    Ok(())
}

fn parseOptionFlag(flag: &str) -> Result<(&str, bool), HostFailure> {
    let Some(rest) = flag.strip_prefix('-') else {
        return Err(invalidInput("FFmpeg option must start with a single dash"));
    };
    let mut parts = rest.split(':');
    let name = parts.next().unwrap_or("");
    let nameBytes = name.as_bytes();
    if nameBytes.is_empty()
        || !(nameBytes[0].is_ascii_alphabetic() || nameBytes[0] == b'_')
        || !nameBytes[1..]
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(invalidInput("Invalid FFmpeg option syntax"));
    }
    let Some(spec1) = parts.next() else {
        return Ok((name, false));
    };
    let validSpec1 = (spec1.len() == 1
        && matches!(spec1.as_bytes()[0], b'v' | b'a' | b's' | b'd' | b't' | b'u'))
        || (!spec1.is_empty() && spec1.bytes().all(|b| b.is_ascii_digit()));
    if !validSpec1 {
        return Err(invalidInput("Invalid FFmpeg option stream specifier"));
    }
    if let Some(spec2) = parts.next() {
        if spec2.is_empty() || !spec2.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalidInput("Invalid FFmpeg option stream index"));
        }
        if parts.next().is_some() {
            return Err(invalidInput("Invalid FFmpeg option specifier depth"));
        }
    }
    Ok((name, true))
}

fn validateOptionValue(value: &str) -> Result<(), HostFailure> {
    if value.is_empty()
        || value.trim() != value
        || hasControlChar(value)
        || value.starts_with('@')
        || containsDangerousProtocol(value)
    {
        return Err(invalidInput("Invalid FFmpeg option value"));
    }
    if value.starts_with('-') && !value.as_bytes().get(1).is_some_and(u8::is_ascii_digit) {
        return Err(invalidInput("FFmpeg option value cannot look like a flag"));
    }
    Ok(())
}

enum OptionItem {
    Single(String),
    SplitPair(String, String),
}

// 精確鏡像 @renmu/fluent-ffmpeg/lib/options/custom.js 的 doSplit 詞法：
// - args.len() == 1（單值或單層陣列）時 doSplit = true：僅對剛好含 1 個 ASCII 空格（split(' ').len() == 2）的元素拆成兩段。
// - args.len() > 1 時 doSplit = false：不展平內層陣列，也不拆分空白。
fn expandOptionItems(args: &[Value]) -> Result<Vec<OptionItem>, HostFailure> {
    if args.is_empty() {
        return Err(invalidInput("FFmpeg option requires at least one argument"));
    }
    let doSplit = args.len() == 1;
    let mut rawItems = Vec::new();
    if doSplit {
        match &args[0] {
            Value::Array(items) => {
                for item in items {
                    rawItems.push(primitiveToString(item)?);
                }
            }
            other => rawItems.push(primitiveToString(other)?),
        }
    } else {
        for arg in args {
            rawItems.push(primitiveToString(arg)?);
        }
    }
    let mut expanded = Vec::with_capacity(rawItems.len());
    for item in rawItems {
        if item.is_empty() || item.trim() != item || hasControlChar(&item) {
            return Err(invalidInput(
                "FFmpeg option cannot be empty or contain surrounding whitespace or control characters",
            ));
        }
        if doSplit {
            let mut parts = item.split(' ');
            let first = parts.next();
            let second = parts.next();
            let third = parts.next();
            if let (Some(left), Some(right), None) = (first, second, third) {
                if left.is_empty()
                    || left.trim() != left
                    || right.is_empty()
                    || right.trim() != right
                {
                    return Err(invalidInput("Invalid FFmpeg inline option spacing"));
                }
                expanded.push(OptionItem::SplitPair(left.to_owned(), right.to_owned()));
                continue;
            }
        }
        expanded.push(OptionItem::Single(item));
    }
    Ok(expanded)
}

fn validateOptionArgs(
    args: &[Value],
    isInputOption: bool,
    allowedInputs: &HashSet<String>,
) -> Result<(), HostFailure> {
    let items = expandOptionItems(args)?;
    let mut i = 0;
    while i < items.len() {
        let (flagPart, inlineVal) = match &items[i] {
            OptionItem::SplitPair(left, right) => (left.as_str(), Some(right.as_str())),
            OptionItem::Single(raw) => (raw.as_str(), None),
        };
        let (name, hasSpecifier) = parseOptionFlag(flagPart)?;
        if optionFlags.contains(&name) && !hasSpecifier {
            if inlineVal.is_some() {
                return Err(invalidInput("FFmpeg flag option cannot take a value"));
            }
            i += 1;
            continue;
        }
        let isFilter = filterOptionBaseNames.contains(&name);
        let isFormat = name == "f" && !hasSpecifier;
        let isSegmentFormat = name == "segment_format" && !hasSpecifier;
        let isValue = optionValues.contains(&name);
        if !(isFilter || isFormat || isSegmentFormat || isValue) {
            return Err(invalidInput("Disallowed or unregistered FFmpeg option"));
        }
        let value = match inlineVal {
            Some(v) => {
                i += 1;
                v
            }
            None => {
                let Some(next) = items.get(i + 1) else {
                    return Err(invalidInput("FFmpeg option missing value"));
                };
                let OptionItem::Single(nextVal) = next else {
                    return Err(invalidInput(
                        "FFmpeg option value cannot be split by whitespace in single-argument mode",
                    ));
                };
                i += 2;
                nextVal.as_str()
            }
        };
        validateOptionValue(value)?;
        if isFilter {
            validateFilterString(value, allowedInputs)?;
        } else if isFormat {
            let valid = if isInputOption {
                inputFormats.contains(&value)
            } else {
                outputFormats.contains(&value)
            };
            if !valid {
                return Err(invalidInput("Disallowed FFmpeg format"));
            }
        } else if isSegmentFormat {
            if isInputOption {
                return Err(invalidInput(
                    "FFmpeg segment_format is only allowed on outputs",
                ));
            }
            if !outputFormats.contains(&value) || value == "null" || value == "segment" {
                return Err(invalidInput("Disallowed FFmpeg segment_format"));
            }
        }
    }
    Ok(())
}

fn validateGenericChainArgs(args: &[Value]) -> Result<(), HostFailure> {
    if args.len() > 4 {
        return Err(invalidInput("FFmpeg step has too many arguments"));
    }
    for arg in args {
        match arg {
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
            Value::String(s) => {
                if hasControlChar(s) || s.starts_with('@') || containsDangerousProtocol(s) {
                    return Err(invalidInput(
                        "FFmpeg step argument contains invalid characters or disallowed protocol",
                    ));
                }
            }
            Value::Array(_) | Value::Object(_) => {
                return Err(invalidInput(
                    "FFmpeg step argument must be a primitive value",
                ));
            }
        }
    }
    Ok(())
}

fn isNonNegativeSafeInt(val: &Value) -> bool {
    const maxSafeInt: u64 = (1u64 << 53) - 1;
    if let Some(n) = val.as_u64() {
        return n <= maxSafeInt;
    }
    if let Some(f) = val.as_f64() {
        return f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f <= maxSafeInt as f64;
    }
    false
}

fn validateProbeOptionsValue(val: &Value) -> Result<(), HostFailure> {
    let Value::Array(items) = val else {
        return Err(invalidInput("FFprobe options must be a string array"));
    };
    let mut parsed = Vec::with_capacity(items.len());
    for item in items {
        let Some(s) = item.as_str() else {
            return Err(invalidInput("FFprobe options must be a string array"));
        };
        parsed.push(s.to_owned());
    }
    validateProbeArgs(&parsed)
}

fn validateFfprobeOperationArgs(args: &[Value]) -> Result<(), HostFailure> {
    match args {
        [] => Ok(()),
        [arg0] => match arg0 {
            Value::Number(_) if isNonNegativeSafeInt(arg0) => Ok(()),
            Value::Array(_) => validateProbeOptionsValue(arg0),
            Value::Object(obj) => {
                for (key, value) in obj {
                    match key.as_str() {
                        "index" => {
                            if !isNonNegativeSafeInt(value) {
                                return Err(invalidInput(
                                    "FFprobe config index must be a non-negative safe integer",
                                ));
                            }
                        }
                        "options" => {
                            validateProbeOptionsValue(value)?;
                        }
                        "json" => {
                            if !value.is_boolean() {
                                return Err(invalidInput("FFprobe config json must be a boolean"));
                            }
                        }
                        _ => {
                            return Err(invalidInput("FFprobe config contains unknown field"));
                        }
                    }
                }
                Ok(())
            }
            _ => Err(invalidInput("Invalid FFprobe operation argument")),
        },
        [arg0, arg1] => {
            if !isNonNegativeSafeInt(arg0) {
                return Err(invalidInput(
                    "FFprobe index argument must be a non-negative safe integer",
                ));
            }
            validateProbeOptionsValue(arg1)
        }
        _ => Err(invalidInput("Too many arguments for FFprobe operation")),
    }
}

fn validateEndOptionObject(obj: &Map<String, Value>) -> Result<(), HostFailure> {
    for (key, value) in obj {
        if key != "end" || !value.is_boolean() {
            return Err(invalidInput(
                "FFmpeg output options object only allows boolean end field",
            ));
        }
    }
    Ok(())
}

fn resolveSingleRoot(
    inputs: &[ScopedPath],
    outputs: &[ScopedPath],
) -> Result<FileRoot, HostFailure> {
    let mut unique: Option<FileRoot> = None;
    for path in inputs.iter().chain(outputs.iter()) {
        match unique {
            None => unique = Some(path.root),
            Some(existing) if existing == path.root => {}
            Some(_) => {
                return Err(invalidInput(
                    "FFmpeg inputs and outputs cannot mix different filesystem roots",
                ));
            }
        }
    }
    Ok(unique.unwrap_or(FileRoot::Workspace))
}

fn validateFfmpegOptions(
    raw: &Value,
    allowedInputs: &HashSet<String>,
) -> Result<Option<String>, HostFailure> {
    let Value::Object(obj) = raw else {
        return Err(invalidInput("ffmpegOptions must be an object"));
    };
    let mut cwd: Option<String> = None;
    for (key, value) in obj {
        match key.as_str() {
            "source" => {
                let Some(src) = value.as_str() else {
                    return Err(invalidInput("ffmpegOptions.source must be a string"));
                };
                let normalized = normalizeRelativePath(src, false)?;
                if !allowedInputs.contains(&normalized) {
                    return Err(invalidInput(
                        "ffmpegOptions.source must be listed in authorized inputs",
                    ));
                }
            }
            "cwd" => {
                let Some(rawCwd) = value.as_str() else {
                    return Err(invalidInput("ffmpegOptions.cwd must be a string"));
                };
                let normalized = normalizeRelativePath(rawCwd, true)?;
                if hasGlobChar(&normalized) || normalized.contains('%') {
                    return Err(invalidInput(
                        "ffmpegOptions.cwd cannot contain globs or sequences",
                    ));
                }
                cwd = Some(normalized);
            }
            "niceness" | "priority" => {
                let Some(num) = value.as_f64().filter(|n| n.is_finite()) else {
                    return Err(invalidInput(
                        "ffmpegOptions priority must be a finite number",
                    ));
                };
                if !(-20.0..=20.0).contains(&num) {
                    return Err(invalidInput("ffmpegOptions priority out of range"));
                }
            }
            "stdoutLines" => {
                let Some(num) = value.as_f64().filter(|n| n.is_finite()) else {
                    return Err(invalidInput(
                        "ffmpegOptions.stdoutLines must be a finite number",
                    ));
                };
                if !(0.0..=100_000.0).contains(&num) {
                    return Err(invalidInput("ffmpegOptions.stdoutLines out of range"));
                }
            }
            "timeout" => {
                let Some(num) = value.as_f64().filter(|n| n.is_finite()) else {
                    return Err(invalidInput(
                        "ffmpegOptions.timeout must be a finite number",
                    ));
                };
                if !(0.0..=3600.0).contains(&num) {
                    return Err(invalidInput("ffmpegOptions.timeout out of range"));
                }
            }
            _ => return Err(invalidInput("ffmpegOptions contains unknown field")),
        }
    }
    Ok(cwd)
}

async fn preflightRun(
    fs: Option<&FsAttachment>,
    input: &HostFfmpegInput,
) -> Result<(), HostFailure> {
    for key in input.options.keys() {
        if !matches!(key.as_str(), "ffmpegOptions" | "steps" | "operation") {
            return Err(invalidInput(
                "FFmpeg run options only allow ffmpegOptions, steps, and operation",
            ));
        }
    }

    let Some(stepsRaw) = input.options.get("steps") else {
        return Err(invalidInput("FFmpeg run options require steps array"));
    };
    let Value::Array(rawSteps) = &stepsRaw.0 else {
        return Err(invalidInput("FFmpeg steps must be an array"));
    };
    if rawSteps.len() > maxFfmpegSteps {
        return Err(invalidInput("FFmpeg steps exceed maximum length of 128"));
    }

    let defaultRoot = resolveSingleRoot(&input.inputs, &input.outputs)?;

    let mut parsedSteps = Vec::with_capacity(rawSteps.len());
    for item in rawSteps {
        parsedSteps.push(parseStep(item, chainMethods, None)?);
    }

    let operation = match input.options.get("operation") {
        Some(rawOp) => parseStep(&rawOp.0, runMethods, Some(queryMethods))?,
        None => ParsedStep {
            method: "run",
            args: Vec::new(),
        },
    };

    // 正規化所有 inputs / outputs 以便做一致性比對與路徑預檢。
    let mut inputRelSet = HashSet::with_capacity(input.inputs.len());
    let mut normalizedInputs = Vec::with_capacity(input.inputs.len());
    for item in &input.inputs {
        let norm = normalizeRelativePath(item.relative.as_str(), false)?;
        if hasGlobChar(&norm) || hasForbiddenInputExtension(&norm) {
            return Err(invalidInput("Disallowed FFmpeg input path"));
        }
        if norm.contains('%') && !isValidNumberedSequence(&norm) {
            return Err(invalidInput("Invalid FFmpeg numbered input sequence"));
        }
        inputRelSet.insert(norm.clone());
        normalizedInputs.push((item, norm));
    }

    let mut outputRelSet = HashSet::with_capacity(input.outputs.len());
    for item in &input.outputs {
        let norm = normalizeRelativePath(item.relative.as_str(), true)?;
        if hasGlobChar(&norm) {
            return Err(invalidInput(
                "FFmpeg output path cannot contain glob characters",
            ));
        }
        if norm.contains('%') && !isValidNumberedSequence(&norm) {
            return Err(invalidInput("Invalid FFmpeg numbered output sequence"));
        }
        outputRelSet.insert(norm);
    }

    let cwd = match input.options.get("ffmpegOptions") {
        Some(rawOpts) => validateFfmpegOptions(&rawOpts.0, &inputRelSet)?,
        None => None,
    };

    // 校驗所有 steps 的路徑歸屬、格式、選項、濾鏡與一般鏈式方法參數安全。
    for step in &parsedSteps {
        if isInputPathMethod(step.method) {
            if step.args.len() > 1 && step.args[1..].iter().any(|v| !v.is_null()) {
                return Err(invalidInput("FFmpeg input step accepts a single path"));
            }
            let Some(rawPath) = step.args.first().and_then(Value::as_str) else {
                return Err(invalidInput("FFmpeg input step requires a string path"));
            };
            let norm = normalizeRelativePath(rawPath, false)?;
            if !inputRelSet.contains(&norm) {
                return Err(invalidInput(
                    "FFmpeg input step path must be listed in authorized inputs",
                ));
            }
        } else if isOutputPathMethod(step.method) {
            if step.args.len() > 2 {
                return Err(invalidInput("FFmpeg output step has too many arguments"));
            }
            let Some(rawPath) = step.args.first().and_then(Value::as_str) else {
                return Err(invalidInput("FFmpeg output step requires a string path"));
            };
            let norm = normalizeRelativePath(rawPath, false)?;
            if !outputRelSet.contains(&norm) {
                return Err(invalidInput(
                    "FFmpeg output step path must be listed in authorized outputs",
                ));
            }
            if let Some(optArg) = step.args.get(1)
                && !optArg.is_null()
            {
                let Value::Object(obj) = optArg else {
                    return Err(invalidInput(
                        "FFmpeg output step second argument must be { end?: boolean }",
                    ));
                };
                validateEndOptionObject(obj)?;
            }
        } else if isInputFormatMethod(step.method) {
            if step.args.len() != 1 {
                return Err(invalidInput(
                    "FFmpeg input format requires a single argument",
                ));
            }
            let Some(fmt) = step.args.first().and_then(Value::as_str) else {
                return Err(invalidInput("FFmpeg input format must be a string"));
            };
            if !inputFormats.contains(&fmt) {
                return Err(invalidInput("Disallowed FFmpeg input format"));
            }
        } else if isOutputFormatMethod(step.method) {
            if step.args.len() != 1 {
                return Err(invalidInput(
                    "FFmpeg output format requires a single argument",
                ));
            }
            let Some(fmt) = step.args.first().and_then(Value::as_str) else {
                return Err(invalidInput("FFmpeg output format must be a string"));
            };
            if !outputFormats.contains(&fmt) {
                return Err(invalidInput("Disallowed FFmpeg output format"));
            }
        } else if isInputOptionMethod(step.method) {
            validateOptionArgs(&step.args, true, &inputRelSet)?;
        } else if isOutputOptionMethod(step.method) {
            validateOptionArgs(&step.args, false, &inputRelSet)?;
        } else if isFilterMethod(step.method) {
            validateFilterMethodArgs(step.method, &step.args, &inputRelSet)?;
        } else {
            validateGenericChainArgs(&step.args)?;
        }
    }

    // 校驗 operation 的路徑歸屬與呼叫類型語意。
    let mut screenshotUsesDefaultDir = false;
    if isOutputPathMethod(operation.method) {
        let Some(rawPath) = operation.args.first().and_then(Value::as_str) else {
            return Err(invalidInput(
                "FFmpeg output operation requires a string path",
            ));
        };
        let norm = normalizeRelativePath(rawPath, false)?;
        if !outputRelSet.contains(&norm) {
            return Err(invalidInput(
                "FFmpeg output operation path must be listed in authorized outputs",
            ));
        }
        if isConcatTempDirMethod(operation.method) {
            if operation.args.len() > 2 {
                return Err(invalidInput("FFmpeg concat accepts at most two arguments"));
            }
            if let Some(secondVal) = operation.args.get(1)
                && !secondVal.is_null()
            {
                match secondVal {
                    Value::String(rawTmp) => {
                        let normTmp = normalizeRelativePath(rawTmp, true)?;
                        if !outputRelSet.contains(&normTmp) {
                            return Err(invalidInput(
                                "FFmpeg concat tempDir must be listed in authorized outputs",
                            ));
                        }
                    }
                    Value::Object(obj) => {
                        validateEndOptionObject(obj)?;
                    }
                    _ => {
                        return Err(invalidInput(
                            "FFmpeg concat second argument must be a tempDir string or { end?: boolean }",
                        ));
                    }
                }
            }
        } else if operation.args.len() > 1 && operation.args[1..].iter().any(|v| !v.is_null()) {
            return Err(invalidInput(
                "FFmpeg output operation accepts a single path argument",
            ));
        }
    } else if isScreenshotMethod(operation.method) {
        if operation.args.len() > 2 {
            return Err(invalidInput(
                "FFmpeg screenshot accepts at most two arguments",
            ));
        }
        let mut sawFolder = false;
        if let Some(firstArg) = operation.args.first() {
            match firstArg {
                Value::Object(cfg) => {
                    if let Some(filenameVal) = cfg.get("filename")
                        && !filenameVal.is_null()
                    {
                        let Some(fileName) = filenameVal.as_str() else {
                            return Err(invalidInput(
                                "FFmpeg screenshot filename must be a string",
                            ));
                        };
                        if fileName.is_empty()
                            || hasControlChar(fileName)
                            || fileName.contains(['/', '\\', ':'])
                            || fileName.contains("..")
                            || hasGlobChar(fileName)
                        {
                            return Err(invalidInput(
                                "FFmpeg screenshot filename must be a safe file name",
                            ));
                        }
                    }
                    if let Some(folderVal) = cfg.get("folder")
                        && !folderVal.is_null()
                    {
                        let Some(rawFolder) = folderVal.as_str() else {
                            return Err(invalidInput("FFmpeg screenshot folder must be a string"));
                        };
                        let normFolder = normalizeRelativePath(rawFolder, true)?;
                        if !outputRelSet.contains(&normFolder) {
                            return Err(invalidInput(
                                "FFmpeg screenshot folder must be listed in authorized outputs",
                            ));
                        }
                        sawFolder = true;
                    }
                }
                Value::Number(_) | Value::Null => {}
                _ => {
                    return Err(invalidInput(
                        "FFmpeg screenshot config must be an object or count",
                    ));
                }
            }
        }
        if let Some(folderArg) = operation.args.get(1)
            && !folderArg.is_null()
        {
            let Some(rawFolder) = folderArg.as_str() else {
                return Err(invalidInput("FFmpeg screenshot folder must be a string"));
            };
            let normFolder = normalizeRelativePath(rawFolder, true)?;
            if !outputRelSet.contains(&normFolder) {
                return Err(invalidInput(
                    "FFmpeg screenshot folder must be listed in authorized outputs",
                ));
            }
            sawFolder = true;
        }
        if !sawFolder {
            if !outputRelSet.contains("") {
                return Err(invalidInput(
                    "FFmpeg screenshot default directory must be listed in authorized outputs",
                ));
            }
            screenshotUsesDefaultDir = true;
        }
    } else if operation.method == "ffprobe" {
        if input.inputs.is_empty() {
            return Err(invalidInput("FFmpeg ffprobe operation requires an input"));
        }
        validateFfprobeOperationArgs(&operation.args)?;
    } else if pureQueryMethods.contains(&operation.method) {
        if !operation.args.is_empty() {
            return Err(invalidInput(
                "FFmpeg capability query does not accept arguments",
            ));
        }
    } else if operation.method == "run" && input.outputs.is_empty() && parsedSteps.is_empty() {
        return Err(invalidInput(
            "FFmpeg run operation requires at least one output or step",
        ));
    }

    let isPureQuery = pureQueryMethods.contains(&operation.method);
    let needsFs = !input.inputs.is_empty()
        || !input.outputs.is_empty()
        || cwd.is_some()
        || screenshotUsesDefaultDir
        || !isPureQuery;

    if !needsFs {
        return Ok(());
    }

    let Some(fs) = fs else {
        return Err(forbidden());
    };
    if fs.isRestricted() {
        return Err(forbidden());
    }

    if let Some(cwdRel) = &cwd {
        let relative = ScopedPathRelative::try_from(cwdRel.as_str())
            .map_err(|_| invalidInput("Invalid ffmpegOptions.cwd path"))?;
        fs.verifyReadableDirectory(&ScopedPath {
            root: defaultRoot,
            relative,
        })
        .await?;
    }

    for (scoped, norm) in normalizedInputs {
        if norm.contains('%') {
            let parentStr = match norm.rfind('/') {
                Some(idx) => &norm[..idx],
                None => "",
            };
            let parentRel = ScopedPathRelative::try_from(parentStr)
                .map_err(|_| invalidInput("Invalid FFmpeg input sequence parent"))?;
            fs.verifyReadableDirectory(&ScopedPath {
                root: scoped.root,
                relative: parentRel,
            })
            .await?;
        } else {
            fs.verifyReadableFile(scoped).await?;
        }
    }

    for scoped in &input.outputs {
        fs.verifyWritableTarget(scoped).await?;
    }

    if screenshotUsesDefaultDir {
        let relative = ScopedPathRelative::try_from("")
            .map_err(|_| invalidInput("Invalid screenshot output directory"))?;
        fs.verifyWritableTarget(&ScopedPath {
            root: defaultRoot,
            relative,
        })
        .await?;
    }

    Ok(())
}

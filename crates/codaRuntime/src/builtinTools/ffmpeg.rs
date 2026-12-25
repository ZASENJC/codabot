//! 原生内置工具 `ffmpeg`：提供 `ffprobe`、`ffmpeg` 与 `transcribeAudio` 三个工作区音视频处理与转写工具。
//! 所有路径、参数与滤镜图均经过 `coda_host::ffmpeg` / `coda_host::asr` 与 `NativeFfmpegBridge` / `NativeAsrBridge` 双重预检和白名单校验。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, badRequest,
    cancelledFailure, forbidden, makeSpec, textDetailsOutput,
};
use crate::{files::FilePolicySnapshot, plugins::WorkspaceAccess};
use coda_contracts::{
    FileRoot, HostAsrInput, HostCall, HostCapabilities, HostCapabilitiesFsItem,
    HostCapabilitiesFsItemAccessItem, HostFailure, HostFfmpegInput, HostFfmpegInputOperation,
    HostId, JsonValue, ScopedPath, ScopedPathRelative,
};
use coda_host::{AsrContext, BoxFuture, FfmpegContext, Invocation, ffmpeg::validateProbeArgs};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub struct FfmpegPlugin;
pub(super) static ffmpegPlugin: FfmpegPlugin = FfmpegPlugin;

const ffmpegPrompt: &str = "\
Before processing, use ffprobe as needed to get real media info, then call fluent methods in order via ffmpeg steps; use operation to run or query capabilities.
FFmpeg options and filters use native syntax and must pass the host allowlist and workspace checks. Unregistered options, code or network filters, script formats, playlists and concat list files are rejected; join with the concat method or filter. For drawtext use font= with a system font name, not fontfile; filtergraphs do not support quotes or escapes. The tool does not rewrite output locations and sets no processing timeout. Choose the output location per the user's request and use a new file name unless the user asks to overwrite.
Before composing fixed-length audio/video, confirm real stream info with ffprobe and derive a finite positive duration T (seconds) for each segment and the final output from the user's request and the timeline after trimming and speed changes; never guess durations. Set duration(T) or outputOptions -t T on every fixed-length output; this is media duration, not a processing timeout. Looped images, looped audio and silence sources also need an explicit end condition.
To pad with silence to a fixed length, use apad=whole_dur=T,atrim=duration=T,asetpts=PTS-STARTPTS with T replaced by that segment's target seconds; whole_dur only pads short audio, atrim cuts long audio. Before concat, every audio and video segment must have a finite, aligned duration and reset timestamps; never let an unbounded apad block later segments, and never rely on -shortest alone to terminate.
Use safe relative paths in the current workspace, as with the file tools. Inputs and outputs must share one authorized root. Deliver the verified paths in outputs. codecData describes the input. If FFmpeg is not ready, tell the user to configure it in plugin management.";

const ffmpegReadme: &str = "\
# FFmpeg 媒体处理（`ffmpeg`）

## 功能职责

使用本机 FFmpeg 处理工作区音视频与图片，通过 FFprobe 查询媒体流信息，并提供工作区音频转文字能力（`transcribeAudio`）。

## 接口与能力

- `ffprobe`：查询工作区媒体文件信息（仅允许只读白名单选项与 `json` 输出格式）。
- `ffmpeg`：顺序执行链式 `steps` 与 `operation`（`run`/`save`/`screenshots`/`concat`/能力查询），经过宿主选项与滤镜白名单及工作区保护写守卫。普通相对路径与文件工具共用当前工作区，一次调用限同一授权根。转码结果的 `outputs` 列出输出相对路径和字节数。
- `transcribeAudio`：顺序转写工作区音频文件（`wav`/`mp3`/`m4a`/`aac`/`aif`/`aiff`/`caf`/`flac`/`ogg`/`opus`/`webm`，最大 100 MB）。

## 配置规则

本工具无额外表单配置项（`configRules: []`）；FFmpeg 程序与语音转写引擎在宿主设置中统一管理。";

const chainMethods: &[&str] = &[
    "input", "addInput", "mergeAdd", "withInputFormat", "inputFormat", "fromFormat",
    "withInputFps", "withInputFPS", "withFpsInput", "withFPSInput", "inputFPS", "inputFps", "fpsInput", "FPSInput",
    "nativeFramerate", "withNativeFramerate", "native", "setStartTime", "seekInput", "loop",
    "withNoAudio", "noAudio", "withAudioCodec", "audioCodec", "withAudioBitrate", "audioBitrate",
    "withAudioChannels", "audioChannels", "withAudioFrequency", "audioFrequency", "withAudioQuality", "audioQuality",
    "withAudioFilter", "withAudioFilters", "audioFilter", "audioFilters", "withNoVideo", "noVideo",
    "withVideoCodec", "videoCodec", "withVideoBitrate", "videoBitrate", "withVideoFilter", "withVideoFilters", "videoFilter", "videoFilters",
    "withOutputFps", "withOutputFPS", "withFpsOutput", "withFPSOutput", "withFps", "withFPS", "outputFPS", "outputFps", "fpsOutput", "FPSOutput", "fps", "FPS",
    "takeFrames", "withFrames", "frames", "keepPixelAspect", "keepDisplayAspect", "keepDisplayAspectRatio", "keepDAR",
    "withSize", "setSize", "size", "withAspect", "withAspectRatio", "setAspect", "setAspectRatio", "aspect", "aspectRatio",
    "applyAutopadding", "applyAutoPadding", "applyAutopad", "applyAutoPad", "withAutopadding", "withAutoPadding", "withAutopad", "withAutoPad", "autoPad", "autopad",
    "addOutput", "output", "seekOutput", "seek", "withDuration", "setDuration", "duration", "toFormat", "withOutputFormat", "outputFormat", "format", "map",
    "addInputOption", "addInputOptions", "withInputOption", "withInputOptions", "inputOption", "inputOptions",
    "addOutputOption", "addOutputOptions", "addOption", "addOptions", "withOutputOption", "withOutputOptions", "withOption", "withOptions", "outputOption", "outputOptions",
    "filterGraph", "complexFilter", "clone", "renice",
];

const runMethods: &[&str] = &[
    "run", "save", "saveToFile", "takeScreenshots", "thumbnail", "thumbnails", "screenshot", "screenshots", "mergeToFile", "concatenate", "concat",
];

const queryMethods: &[&str] = &[
    "ffprobe", "availableFilters", "getAvailableFilters", "availableCodecs", "getAvailableCodecs",
    "availableEncoders", "getAvailableEncoders", "availableFormats", "getAvailableFormats",
];

const audioExtensions: &[&str] = &[
    "wav", "mp3", "m4a", "aac", "aif", "aiff", "caf", "flac", "ogg", "opus", "webm",
];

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

fn normalizeWorkspacePath(raw: Option<&Value>, allowEmpty: bool) -> Result<String, HostFailure> {
    let Some(rawStr) = raw.and_then(Value::as_str) else {
        return Err(badRequest("文件路径必须是字符串"));
    };
    let mut value = rawStr.trim();
    while let Some(rest) = value.strip_prefix("./") {
        value = rest;
    }
    if value == "." {
        value = "";
    }
    if value.len() > 1 && value.ends_with('/') {
        value = value.trim_end_matches('/');
    }
    if !allowEmpty && value.is_empty() {
        return Err(badRequest("文件路径不能为空"));
    }
    if value.chars().count() > 4096
        || value.starts_with('/')
        || value.contains(['\\', ':', '\0'])
        || value.split('/').any(|seg| seg == "..")
    {
        return Err(badRequest(format!(
            "路径必须位于当前工作区内且为安全相对路径：{rawStr}"
        )));
    }
    Ok(value.to_owned())
}

fn toScopedPath(relative: &str) -> Result<ScopedPath, HostFailure> {
    let rel = ScopedPathRelative::try_from(relative)
        .map_err(|_| badRequest("工作区路径格式无效"))?;
    Ok(ScopedPath {
        root: FileRoot::Workspace,
        relative: rel,
    })
}

fn isFiniteJson(value: &Value, depth: usize) -> bool {
    if depth > 20 {
        return false;
    }
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => true,
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::Array(items) => items.iter().all(|item| isFiniteJson(item, depth + 1)),
        Value::Object(map) => map.values().all(|item| isFiniteJson(item, depth + 1)),
    }
}

fn parseStep(
    raw: &Value,
    allowedMethods: &[&str],
    extraAllowed: Option<&[&str]>,
    label: &str,
) -> Result<Map<String, Value>, HostFailure> {
    let Some(record) = raw.as_object() else {
        return Err(badRequest(format!("{label} 格式无效")));
    };
    for key in record.keys() {
        if !matches!(key.as_str(), "method" | "args" | "undefinedArgs") {
            return Err(badRequest(format!("{label} 不接受字段 {key}")));
        }
    }
    let method = record
        .get("method")
        .and_then(Value::as_str)
        .filter(|m| {
            allowedMethods.contains(m) || extraAllowed.is_some_and(|extra| extra.contains(m))
        })
        .ok_or_else(|| {
            badRequest(format!(
                "{label} 不支持的方法：{}",
                record.get("method").cloned().unwrap_or(Value::Null)
            ))
        })?;
    let Some(argsArr) = record.get("args").and_then(Value::as_array) else {
        return Err(badRequest(format!("{label}.args 必须是有效的 JSON 数组")));
    };
    if !argsArr.iter().all(|item| isFiniteJson(item, 0)) {
        return Err(badRequest(format!("{label}.args 必须是有效的 JSON 数组")));
    }
    let mut step = Map::new();
    step.insert("method".into(), Value::String(method.to_owned()));
    step.insert("args".into(), Value::Array(argsArr.clone()));
    if let Some(undef) = record.get("undefinedArgs") {
        let Some(indices) = undef.as_array() else {
            return Err(badRequest(format!(
                "{label}.undefinedArgs 必须是非负整数数组"
            )));
        };
        if !indices
            .iter()
            .all(|v| v.as_u64().is_some() || v.as_i64().is_some_and(|n| n >= 0))
        {
            return Err(badRequest(format!(
                "{label}.undefinedArgs 必须是非负整数数组"
            )));
        }
        step.insert("undefinedArgs".into(), undef.clone());
    }
    Ok(step)
}

fn probeParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Workspace-relative media file path." },
            "options": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Read-only probe options as an argument array, e.g. -show_entries, -select_streams, -count_frames. Output format must be json; no file writes or extra inputs."
            }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

fn processParameters() -> Value {
    let stepSchema = json!({
        "type": "object",
        "properties": {
            "method": { "type": "string", "enum": chainMethods },
            "args": { "type": "array" },
            "undefinedArgs": { "type": "array", "items": { "type": "integer", "minimum": 0 } }
        },
        "required": ["method", "args"],
        "additionalProperties": false
    });
    let allOps: Vec<&str> = runMethods
        .iter()
        .chain(queryMethods.iter())
        .copied()
        .collect();
    let operationSchema = json!({
        "type": "object",
        "properties": {
            "method": { "type": "string", "enum": allOps },
            "args": { "type": "array" },
            "undefinedArgs": { "type": "array", "items": { "type": "integer", "minimum": 0 } }
        },
        "required": ["method", "args"],
        "additionalProperties": false,
        "description": "Final method. Default run; also save, screenshots, concat, or capability queries (encoders, formats, filters, etc.)."
    });
    json!({
        "type": "object",
        "properties": {
            "options": {
                "type": "object",
                "properties": {
                    "source": { "type": "string" },
                    "cwd": { "type": "string" },
                    "niceness": { "type": "number" },
                    "priority": { "type": "number" },
                    "stdoutLines": { "type": "number" },
                    "timeout": { "type": "number" }
                },
                "additionalProperties": false,
                "description": "Native fluent-ffmpeg constructor options; no fixed timeout is applied."
            },
            "steps": {
                "type": "array",
                "items": stepSchema,
                "description": "Chained fluent-ffmpeg calls in order. Options, filters and their file arguments are checked against the host workspace rules."
            },
            "operation": operationSchema
        },
        "additionalProperties": false
    })
}

fn asrParameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "path": { "type": "string", "minLength": 1, "maxLength": 4096, "description": "Workspace-relative audio file path." },
            "lang": { "type": "string", "minLength": 1, "maxLength": 32, "description": "Optional BCP-47 language tag, default zh-CN." }
        },
        "required": ["path"],
        "additionalProperties": false
    })
}

// 同一调用内将工具参数、C1 路径声明和执行器绑定到同一个已授权根。
#[derive(Default)]
struct MediaPaths<'a> {
    access: Option<&'a WorkspaceAccess>,
    root: Option<&'a Path>,
    policy: Option<FilePolicySnapshot>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    inputAliases: HashMap<String, String>,
}

enum MediaPath {
    Input,
    Output,
    WorkingDir,
    OutputDir,
}

impl MediaPaths<'_> {
    fn resolve(&mut self, raw: Option<&Value>, kind: MediaPath) -> Result<String, HostFailure> {
        let directory = matches!(kind, MediaPath::WorkingDir | MediaPath::OutputDir);
        let write = matches!(kind, MediaPath::Output | MediaPath::OutputDir);
        let path = normalizeWorkspacePath(raw, directory)?;
        let Some(access) = self.access else { return Ok(path) };
        if write && self.policy.is_none() {
            self.policy = Some((access.policy)().map_err(|_| forbidden("无法读取工作区文件策略"))?);
        }
        let policy = self.policy.as_ref().filter(|_| write).map(FilePolicySnapshot::asPolicy);
        let (root, relative) = access.files
            .mediaTarget(&path, directory, policy.as_ref())
            .map_err(forbidden)?;
        if self.root.is_some_and(|current| current != root) {
            return Err(badRequest("FFmpeg 不能跨工作区处理，请先将输入文件复制到当前绑定的工作区，再使用该工作区内的相对路径"));
        }
        self.root = Some(root);
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if matches!(kind, MediaPath::Input) && path != relative {
            self.inputAliases.insert(crate::executors::normalize(&path, false)?, relative.clone());
        }
        Ok(relative)
    }

    fn displayPath<'a>(&self, path: &'a str) -> &'a str {
        let (Some(access), Some(root)) = (self.access, self.root) else { return path };
        let cwd = access.files.cwd();
        let Ok(prefix) = cwd.strip_prefix(root) else { return path };
        Path::new(path).strip_prefix(prefix).ok().and_then(Path::to_str).unwrap_or(path)
    }
}

fn buildInvocation(ctx: &BuiltinCallContext<'_>, root: Option<&Path>) -> Result<Invocation, HostFailure> {
    let caps = HostCapabilities {
        fs: vec![HostCapabilitiesFsItem {
            root: FileRoot::Workspace,
            access: vec![
                HostCapabilitiesFsItemAccessItem::Read,
                HostCapabilitiesFsItemAccessItem::Write,
            ],
        }],
        ffmpeg: Some(true),
        asr: Some(true),
        ..Default::default()
    };
    let mut trusted = ctx.trusted.clone();
    if let Some(root) = root {
        trusted.workspace = Some(root.to_owned());
    }
    let mounts = ctx.runtime.workspaceMounts(&trusted, ctx.workspaceAccess, true)?;
    let instanceId = format!("builtin:ffmpeg:{}", ctx.trusted.sessionId);
    let workspaceId = trusted
        .workspace
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    Ok(Invocation::new(&caps, &caps)
        .attachFs(&caps, &caps, mounts, ctx.trusted.restricted)
        .attachFfmpeg(
            &caps,
            &caps,
            FfmpegContext {
                instanceId: instanceId.clone(),
                pluginId: "ffmpeg".to_owned(),
                callId: ctx.toolCallId.to_owned(),
                workspaceId: workspaceId.clone(),
                leaseClient: trusted.leaseClient.clone(),
                isOwner: ctx.trusted.isOwner,
                restricted: ctx.trusted.restricted,
            },
            ctx.services.ffmpeg.clone(),
        )
        .attachAsr(
            &caps,
            &caps,
            AsrContext {
                instanceId,
                pluginId: "ffmpeg".to_owned(),
                callId: ctx.toolCallId.to_owned(),
                workspaceId,
                isOwner: ctx.trusted.isOwner,
                restricted: ctx.trusted.restricted,
            },
            ctx.services.asr.clone(),
        ))
}

async fn callHost(invocation: &Invocation, call: HostCall, ctx: &BuiltinCallContext<'_>) -> Result<Value, HostFailure> {
    tokio::select! {
        biased;
        _ = ctx.cancel.cancelled() => Err(cancelledFailure()),
        res = invocation.call(call) => res.map(|out| out.value.0),
    }
}

async fn executeFfprobe(
    ctx: &BuiltinCallContext<'_>,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    for key in args.keys() {
        if key != "path" && key != "options" {
            return Err(badRequest(format!("ffprobe 不接受字段 {key}")));
        }
    }
    let mut paths = MediaPaths { access: ctx.workspaceAccess, ..Default::default() };
    let relative = paths.resolve(args.get("path"), MediaPath::Input)?;
    let mut probeArgs = Vec::new();
    if let Some(rawOpts) = args.get("options") {
        let Some(arr) = rawOpts.as_array() else {
            return Err(badRequest("ffprobe options 必须是字符串数组"));
        };
        for item in arr {
            let Some(s) = item.as_str() else {
                return Err(badRequest("ffprobe options 必须是字符串数组"));
            };
            probeArgs.push(s.to_owned());
        }
        validateProbeArgs(&probeArgs)
            .map_err(|_| badRequest("ffprobe 只支持只读探测选项，写文件请使用 ffmpeg"))?;
    }
    let invocation = buildInvocation(ctx, paths.root)?;
    let mut options = HashMap::new();
    options.insert("probeArgs".to_owned(), JsonValue(json!(probeArgs)));
    let call = HostCall::Ffmpeg {
        id: HostId::try_from(ctx.toolCallId).unwrap_or_else(|_| HostId::try_from("ffprobe").unwrap()),
        version: 1,
        input: HostFfmpegInput {
            operation: HostFfmpegInputOperation::Probe,
            inputs: vec![toScopedPath(&relative)?],
            outputs: Vec::new(),
            options,
        },
    };
    let value = callHost(&invocation, call, ctx).await?;
    let text = serde_json::to_string(&value).unwrap_or_else(|_| "null".to_owned());
    textDetailsOutput(text, value)
}

async fn executeFfmpeg(
    ctx: &BuiltinCallContext<'_>,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    for key in args.keys() {
        if !matches!(key.as_str(), "options" | "steps" | "operation") {
            return Err(badRequest(format!("ffmpeg 不接受字段 {key}")));
        }
    }

    let mut paths = MediaPaths { access: ctx.workspaceAccess, ..Default::default() };
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    let mut seenInputs = HashSet::new();
    let mut seenOutputs = HashSet::new();

    let mut addInput = |rel: &str| -> Result<(), HostFailure> {
        if seenInputs.insert(rel.to_owned()) {
            inputs.push(toScopedPath(rel)?);
        }
        Ok(())
    };
    let mut addOutput = |rel: &str| -> Result<(), HostFailure> {
        if seenOutputs.insert(rel.to_owned()) {
            outputs.push(toScopedPath(rel)?);
        }
        Ok(())
    };

    let mut ffmpegOptions: Option<Map<String, Value>> = None;
    if let Some(rawOpts) = args.get("options") {
        let Some(optRecord) = rawOpts.as_object() else {
            return Err(badRequest("ffmpeg options 必须是对象"));
        };
        let mut nextOpt = Map::new();
        for (key, value) in optRecord {
            if value.is_null() {
                continue;
            }
            match key.as_str() {
                "source" => {
                    let rel = paths.resolve(Some(value), MediaPath::Input)?;
                    addInput(&rel)?;
                    nextOpt.insert("source".into(), Value::String(rel));
                }
                "cwd" => {
                    let rel = paths.resolve(Some(value), MediaPath::WorkingDir)?;
                    nextOpt.insert("cwd".into(), Value::String(rel));
                }
                "niceness" | "priority" | "stdoutLines" | "timeout" => {
                    if !value.as_f64().is_some_and(f64::is_finite) {
                        return Err(badRequest(format!("ffmpeg options.{key} 必须是有效数字")));
                    }
                    nextOpt.insert(key.clone(), value.clone());
                }
                _ => return Err(badRequest(format!("ffmpeg options 不接受字段 {key}"))),
            }
        }
        ffmpegOptions = Some(nextOpt);
    }

    let rawSteps = match args.get("steps") {
        None => Vec::new(),
        Some(Value::Array(items)) if items.len() <= 128 => items.clone(),
        _ => return Err(badRequest("ffmpeg steps 必须是长度不超过 128 的数组")),
    };
    let mut steps = Vec::with_capacity(rawSteps.len());
    for (index, item) in rawSteps.iter().enumerate() {
        let mut step = parseStep(item, chainMethods, None, &format!("steps[{index}]"))?;
        let method = step["method"].as_str().unwrap_or_default().to_owned();
        if let Some(stepArgs) = step.get_mut("args").and_then(Value::as_array_mut)
            && stepArgs.first().is_some_and(Value::is_string)
        {
            if isInputPathMethod(&method) {
                let rel = paths.resolve(stepArgs.first(), MediaPath::Input)?;
                stepArgs[0] = Value::String(rel.clone());
                addInput(&rel)?;
            } else if isOutputPathMethod(&method) {
                let rel = paths.resolve(stepArgs.first(), MediaPath::Output)?;
                stepArgs[0] = Value::String(rel.clone());
                addOutput(&rel)?;
            }
        }
        steps.push(Value::Object(step));
    }
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    crate::executors::ffmpeg::mapFilterInputs(&mut steps, &paths.inputAliases)?;

    let mut operation = match args.get("operation") {
        None => {
            let mut op = Map::new();
            op.insert("method".into(), Value::String("run".into()));
            op.insert("args".into(), Value::Array(Vec::new()));
            op
        }
        Some(rawOp) => parseStep(rawOp, runMethods, Some(queryMethods), "operation")?,
    };
    let opMethod = operation["method"].as_str().unwrap_or_default().to_owned();
    if let Some(opArgs) = operation.get_mut("args").and_then(Value::as_array_mut) {
        if isOutputPathMethod(&opMethod) && opArgs.first().is_some_and(Value::is_string) {
            let rel = paths.resolve(opArgs.first(), MediaPath::Output)?;
            opArgs[0] = Value::String(rel.clone());
            addOutput(&rel)?;
            if isConcatTempDirMethod(&opMethod) && opArgs.get(1).is_some_and(Value::is_string) {
                let tmpRel = paths.resolve(opArgs.get(1), MediaPath::OutputDir)?;
                opArgs[1] = Value::String(tmpRel.clone());
                addOutput(&tmpRel)?;
            }
        } else if isScreenshotMethod(&opMethod) {
            let mut hasFolder = false;
            if let Some(first) = opArgs.first_mut().and_then(Value::as_object_mut)
                && let Some(folderVal) = first.get("folder").filter(|v| v.is_string())
            {
                let rel = paths.resolve(Some(folderVal), MediaPath::OutputDir)?;
                first.insert("folder".into(), Value::String(rel.clone()));
                addOutput(&rel)?;
                hasFolder = true;
            }
            if let Some(second) = opArgs.get(1).filter(|v| v.is_string()) {
                let rel = paths.resolve(Some(second), MediaPath::OutputDir)?;
                opArgs[1] = Value::String(rel.clone());
                addOutput(&rel)?;
                hasFolder = true;
            }
            if !hasFolder {
                let rel = paths.resolve(Some(&json!(".")), MediaPath::OutputDir)?;
                if !rel.is_empty() && opArgs.len() <= 2 && opArgs.get(1).is_none_or(Value::is_null) {
                    opArgs.resize(2, Value::Null);
                    opArgs[1] = Value::String(rel.clone());
                }
                addOutput(&rel)?;
            }
        }
    }

    let mut options = HashMap::new();
    if let Some(opts) = ffmpegOptions {
        options.insert("ffmpegOptions".to_owned(), JsonValue(Value::Object(opts)));
    }
    options.insert("steps".to_owned(), JsonValue(Value::Array(steps)));
    options.insert("operation".to_owned(), JsonValue(Value::Object(operation)));

    let invocation = buildInvocation(ctx, paths.root)?;
    let call = HostCall::Ffmpeg {
        id: HostId::try_from(ctx.toolCallId).unwrap_or_else(|_| HostId::try_from("ffmpeg").unwrap()),
        version: 1,
        input: HostFfmpegInput {
            operation: HostFfmpegInputOperation::Run,
            inputs,
            outputs,
            options,
        },
    };
    let mut value = callHost(&invocation, call, ctx).await?;
    if let Some(outputs) = value.get_mut("outputs").and_then(Value::as_array_mut) {
        for output in outputs {
            if let Some(path) = output["path"].as_str() {
                output["path"] = json!(paths.displayPath(path));
            }
        }
    }
    let text = serde_json::to_string(&value).unwrap_or_else(|_| "null".to_owned());
    textDetailsOutput(text, value)
}

async fn executeTranscribeAudio(
    ctx: &BuiltinCallContext<'_>,
    args: Map<String, Value>,
) -> Result<BuiltinToolOutput, HostFailure> {
    for key in args.keys() {
        if key != "path" && key != "lang" {
            return Err(badRequest(format!("transcribeAudio 不接受字段 {key}")));
        }
    }
    let mut paths = MediaPaths { access: ctx.workspaceAccess, ..Default::default() };
    let relative = paths.resolve(args.get("path"), MediaPath::Input)?;
    let fileName = relative.rsplit('/').next().unwrap_or(&relative);
    let ext = fileName
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if !audioExtensions.contains(&ext.as_str()) {
        let label = if ext.is_empty() { "未知" } else { ext.as_str() };
        return Err(badRequest(format!("不支持转写该音频格式：.{label}")));
    }
    let lang = match args.get("lang") {
        None => None,
        Some(rawLang) => {
            let Some(trimmed) = rawLang.as_str().map(str::trim) else {
                return Err(badRequest("lang 必须是 1 到 32 个字符的语言标识"));
            };
            if trimmed.is_empty() || trimmed.chars().count() > 32 {
                return Err(badRequest("lang 必须是 1 到 32 个字符的语言标识"));
            }
            Some(trimmed.to_owned())
        }
    };

    let invocation = buildInvocation(ctx, paths.root)?;
    let call = HostCall::Asr {
        id: HostId::try_from(ctx.toolCallId).unwrap_or_else(|_| HostId::try_from("asr").unwrap()),
        version: 1,
        input: HostAsrInput {
            input: toScopedPath(&relative)?,
            lang: lang.clone(),
        },
    };
    let result = callHost(&invocation, call, ctx).await?;
    let text = result
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    textDetailsOutput(
        &text,
        json!({
            "path": paths.displayPath(&relative),
            "lang": lang.as_deref().unwrap_or("zh-CN"),
            "text": text,
        }),
    )
}

impl BuiltinToolPlugin for FfmpegPlugin {
    fn id(&self) -> &'static str {
        "ffmpeg"
    }

    fn displayName(&self) -> &'static str {
        "FFmpeg 媒体处理"
    }

    fn description(&self) -> &'static str {
        "使用本机 FFmpeg 处理工作区音视频、图片，并通过 FFprobe 查询媒体信息。"
    }

    fn readme(&self) -> &'static str {
        ffmpegReadme
    }

    fn prompt(&self) -> &'static str {
        ffmpegPrompt
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        if !merged.is_empty() {
            return Err("FFmpeg 工具不接受额外配置字段".into());
        }
        Ok(Map::new())
    }

    fn describeTools(&self, _config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        vec![
            makeSpec(
                "ffprobe",
                Some("ffprobe"),
                "Read format, duration, dimensions, frame rate, audio tracks and other info of a workspace media file with the local FFprobe. Supports native probe options.",
                probeParameters(),
                Vec::new(),
                None,
            ),
            makeSpec(
                "ffmpeg",
                Some("ffmpeg"),
                "Process workspace media with the host fluent-ffmpeg. steps lists chained methods; final arguments must pass the host allowlist. Supports common transcode options, multiple inputs/outputs, labeled complex filters, numbered file sequences and segment output. Rejects indirect file lists, code or network filters, and unregistered options. operation defaults to run; also save, screenshots, concat and capability queries. Outputs are not renamed and runtime is not limited; output directories must exist; overwriting follows native rules.",
                processParameters(),
                Vec::new(),
                Some("sequential"),
            ),
            makeSpec(
                "transcribeAudio",
                Some("transcribeAudio"),
                "Transcribe a workspace audio file (wav, mp3, m4a, aac, aif, aiff, caf, flac, ogg, opus, webm; max 100 MB) to text, preferring the executing device's system speech recognition or a Whisper engine.",
                asrParameters(),
                Vec::new(),
                Some("sequential"),
            ),
        ]
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            if ctx.trusted.restricted {
                return Err(forbidden("受限回合不允许使用 FFmpeg 或音频转写"));
            }
            match toolName {
                "ffprobe" => executeFfprobe(&ctx, args).await,
                "ffmpeg" => executeFfmpeg(&ctx, args).await,
                "transcribeAudio" => executeTranscribeAudio(&ctx, args).await,
                _ => Err(badRequest("未知的 FFmpeg 工具")),
            }
        })
    }
}

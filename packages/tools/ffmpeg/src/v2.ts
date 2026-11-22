import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };
type ScopedPath = { root: "workspace"; relative: string };

const probeFlags = new Set([
  "-hide_banner", "-pretty", "-unit", "-prefix", "-byte_binary_prefix", "-sexagesimal", "-bitexact", "-count_frames", "-count_packets",
  "-show_format", "-show_streams", "-show_stream_groups", "-show_programs", "-show_chapters", "-show_frames", "-show_packets",
  "-show_data", "-show_error", "-show_private_data", "-private", "-show_program_version", "-show_library_versions", "-show_versions",
  "-show_pixel_formats",
]);

const probeValues = new Set([
  "-v", "-loglevel", "-of", "-print_format", "-output_format", "-select_streams", "-show_entries", "-read_intervals",
  "-show_data_hash", "-show_optional_fields", "-analyzeduration", "-probesize",
]);

const chainMethods = [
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
] as const;

const runMethods = [
  "run", "save", "saveToFile", "takeScreenshots", "thumbnail", "thumbnails", "screenshot", "screenshots", "mergeToFile", "concatenate", "concat",
] as const;

const queryMethods = [
  "ffprobe", "availableFilters", "getAvailableFilters", "availableCodecs", "getAvailableCodecs",
  "availableEncoders", "getAvailableEncoders", "availableFormats", "getAvailableFormats",
] as const;

const chainMethodSet = new Set<string>(chainMethods);
const operationMethodSet = new Set<string>([...runMethods, ...queryMethods]);
const inputPathMethods = new Set<string>(["input", "addInput", "mergeAdd"]);
const outputPathMethods = new Set<string>(["output", "addOutput", "save", "saveToFile", "mergeToFile", "concat", "concatenate"]);
const concatTempDirMethods = new Set<string>(["mergeToFile", "concat", "concatenate"]);
const screenshotMethods = new Set<string>(["takeScreenshots", "thumbnail", "thumbnails", "screenshot", "screenshots"]);
const audioExtensions = new Set(["wav", "mp3", "m4a", "aac", "aif", "aiff", "caf", "flac", "ogg", "opus", "webm"]);
const scopedPathPattern = /^(?!\/)(?!.*[\\:\x00])(?!.*(?:^|\/)\.\.(?:\/|$)).*$/;

function normalizeWorkspacePath(raw: unknown, allowEmpty = false): string {
  if (typeof raw !== "string") throw new Error("文件路径必须是字符串");
  let value = raw.trim();
  while (value.startsWith("./")) value = value.slice(2);
  if (value === ".") value = "";
  if (!allowEmpty && !value) throw new Error("文件路径不能为空");
  if (value.length > 4096 || !scopedPathPattern.test(value)) {
    throw new Error(`路径必须位于当前工作区内且为安全相对路径：${raw}`);
  }
  return value;
}

function isProbeOptions(options: string[]): boolean {
  for (let index = 0; index < options.length; index++) {
    const token = options[index]!;
    if (probeFlags.has(token)) continue;
    if (!probeValues.has(token) || index + 1 >= options.length) return false;
    if ((token === "-of" || token === "-print_format" || token === "-output_format") && options[index + 1] !== "json") {
      return false;
    }
    index++;
  }
  return true;
}

function isJsonValue(value: unknown, depth = 0): value is JsonValue {
  if (depth > 20) return false;
  if (value === null || typeof value === "string" || typeof value === "boolean") return true;
  if (typeof value === "number") return Number.isFinite(value);
  if (Array.isArray(value)) return value.every(item => isJsonValue(item, depth + 1));
  if (typeof value === "object") {
    return Object.values(value as Record<string, unknown>).every(item => isJsonValue(item, depth + 1));
  }
  return false;
}

function parseStep(raw: unknown, allowedMethods: Set<string>, label: string): JsonObject {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw new Error(`${label} 格式无效`);
  const record = raw as Record<string, unknown>;
  for (const key of Object.keys(record)) {
    if (key !== "method" && key !== "args" && key !== "undefinedArgs") {
      throw new Error(`${label} 不接受字段 ${key}`);
    }
  }
  if (typeof record.method !== "string" || !allowedMethods.has(record.method)) {
    throw new Error(`${label} 不支持的方法：${String(record.method)}`);
  }
  if (!Array.isArray(record.args) || !record.args.every(item => isJsonValue(item))) {
    throw new Error(`${label}.args 必须是有效的 JSON 数组`);
  }
  const step: JsonObject = { method: record.method, args: record.args as JsonValue[] };
  if (record.undefinedArgs !== undefined) {
    if (!Array.isArray(record.undefinedArgs) || !record.undefinedArgs.every(v => typeof v === "number" && Number.isInteger(v) && v >= 0)) {
      throw new Error(`${label}.undefinedArgs 必须是非负整数数组`);
    }
    step.undefinedArgs = record.undefinedArgs as number[];
  }
  return step;
}

function validateConfig(config: Record<string, unknown>) {
  if (Object.keys(config).length > 0) throw new Error("FFmpeg 工具不接受额外配置字段");
  return {};
}

const probeParameters: JsonObject = {
  type: "object",
  properties: {
    path: { type: "string", minLength: 1, maxLength: 4096, description: "Workspace-relative media file path." },
    options: {
      type: "array",
      items: { type: "string" },
      description: "Read-only probe options as an argument array, e.g. -show_entries, -select_streams, -count_frames. Output format must be json; no file writes or extra inputs.",
    },
  },
  required: ["path"],
  additionalProperties: false,
};

const stepSchema: JsonObject = {
  type: "object",
  properties: {
    method: { type: "string", enum: [...chainMethods] },
    args: { type: "array" },
    undefinedArgs: { type: "array", items: { type: "integer", minimum: 0 } },
  },
  required: ["method", "args"],
  additionalProperties: false,
};

const operationSchema: JsonObject = {
  type: "object",
  properties: {
    method: { type: "string", enum: [...runMethods, ...queryMethods] },
    args: { type: "array" },
    undefinedArgs: { type: "array", items: { type: "integer", minimum: 0 } },
  },
  required: ["method", "args"],
  additionalProperties: false,
};

const processParameters: JsonObject = {
  type: "object",
  properties: {
    options: {
      type: "object",
      properties: {
        source: { type: "string" },
        cwd: { type: "string" },
        niceness: { type: "number" },
        priority: { type: "number" },
        stdoutLines: { type: "number" },
        timeout: { type: "number" },
      },
      additionalProperties: false,
      description: "Native fluent-ffmpeg constructor options; no fixed timeout is applied.",
    },
    steps: {
      type: "array",
      items: stepSchema,
      description: "Chained fluent-ffmpeg calls in order. Options, filters and their file arguments are checked against the host workspace rules.",
    },
    operation: {
      ...operationSchema,
      description: "Final method. Default run; also save, screenshots, concat, or capability queries (encoders, formats, filters, etc.).",
    },
  },
  additionalProperties: false,
};

const asrParameters: JsonObject = {
  type: "object",
  properties: {
    path: { type: "string", minLength: 1, maxLength: 4096, description: "Workspace-relative audio file path." },
    lang: { type: "string", minLength: 1, maxLength: 32, description: "Optional BCP-47 language tag, default zh-CN." },
  },
  required: ["path"],
  additionalProperties: false,
};

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    validateConfig(config);
    return [{
      name: "ffprobe",
      description: "Read format, duration, dimensions, frame rate, audio tracks and other info of a workspace media file with the local FFprobe. Supports native probe options.",
      parameters: probeParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (key !== "path" && key !== "options") throw new Error(`ffprobe 不接受字段 ${key}`);
        }
        const relative = normalizeWorkspacePath(args.path);
        let probeArgs: string[] = [];
        if (args.options !== undefined) {
          if (!Array.isArray(args.options) || !args.options.every(item => typeof item === "string")) {
            throw new Error("ffprobe options 必须是字符串数组");
          }
          if (!isProbeOptions(args.options)) {
            throw new Error("ffprobe 只支持只读探测选项，写文件请使用 ffmpeg");
          }
          probeArgs = args.options;
        }
        const details = await call("ffmpeg", {
          operation: "probe",
          inputs: [{ root: "workspace", relative }],
          outputs: [],
          options: { probeArgs },
        }, signal);
        signal.throwIfAborted();
        const json = (isJsonValue(details) ? details : null) as JsonValue;
        return {
          content: [{ type: "text", text: JSON.stringify(json) }],
          details: json,
        };
      },
    }, {
      name: "ffmpeg",
      description: "Process workspace media with the host fluent-ffmpeg. steps lists chained methods; final arguments must pass the host allowlist. Supports common transcode options, multiple inputs/outputs, labeled complex filters, numbered file sequences and segment output. Rejects indirect file lists, code or network filters, and unregistered options. operation defaults to run; also save, screenshots, concat and capability queries. Outputs are not renamed and runtime is not limited; output directories must exist; overwriting follows native rules.",
      parameters: processParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (key !== "options" && key !== "steps" && key !== "operation") {
            throw new Error(`ffmpeg 不接受字段 ${key}`);
          }
        }

        const inputs: ScopedPath[] = [];
        const outputs: ScopedPath[] = [];
        const seenInputs = new Set<string>();
        const seenOutputs = new Set<string>();
        const addInput = (raw: unknown) => {
          const rel = normalizeWorkspacePath(raw);
          if (!seenInputs.has(rel)) { seenInputs.add(rel); inputs.push({ root: "workspace", relative: rel }); }
        };
        const addOutput = (raw: unknown, allowEmpty = false) => {
          const rel = normalizeWorkspacePath(raw, allowEmpty);
          if (!seenOutputs.has(rel)) { seenOutputs.add(rel); outputs.push({ root: "workspace", relative: rel }); }
        };

        let ffmpegOptions: JsonObject | undefined;
        if (args.options !== undefined) {
          if (!args.options || typeof args.options !== "object" || Array.isArray(args.options)) {
            throw new Error("ffmpeg options 必须是对象");
          }
          const optRecord = args.options as Record<string, unknown>;
          const nextOpt: JsonObject = {};
          for (const [key, value] of Object.entries(optRecord)) {
            if (value === undefined) continue;
            if (key === "source") {
              const rel = normalizeWorkspacePath(value);
              addInput(rel);
              nextOpt.source = rel;
            } else if (key === "cwd") {
              nextOpt.cwd = normalizeWorkspacePath(value, true);
            } else if (key === "niceness" || key === "priority" || key === "stdoutLines" || key === "timeout") {
              if (typeof value !== "number" || !Number.isFinite(value)) throw new Error(`ffmpeg options.${key} 必须是有效数字`);
              nextOpt[key] = value;
            } else {
              throw new Error(`ffmpeg options 不接受字段 ${key}`);
            }
          }
          ffmpegOptions = nextOpt;
        }

        const rawSteps = args.steps ?? [];
        if (!Array.isArray(rawSteps) || rawSteps.length > 128) throw new Error("ffmpeg steps 必须是长度不超过 128 的数组");
        const steps = rawSteps.map((item, index) => parseStep(item, chainMethodSet, `steps[${index}]`));
        for (const step of steps) {
          const method = step.method as string;
          const stepArgs = step.args as JsonValue[];
          if (inputPathMethods.has(method) && typeof stepArgs[0] === "string") {
            const rel = normalizeWorkspacePath(stepArgs[0]);
            stepArgs[0] = rel;
            addInput(rel);
          } else if (outputPathMethods.has(method) && typeof stepArgs[0] === "string") {
            const rel = normalizeWorkspacePath(stepArgs[0]);
            stepArgs[0] = rel;
            addOutput(rel);
          }
        }

        const operation = args.operation === undefined
          ? { method: "run", args: [] as JsonValue[] }
          : parseStep(args.operation, operationMethodSet, "operation");
        const opMethod = operation.method as string;
        const opArgs = operation.args as JsonValue[];
        if (outputPathMethods.has(opMethod) && typeof opArgs[0] === "string") {
          const rel = normalizeWorkspacePath(opArgs[0]);
          opArgs[0] = rel;
          addOutput(rel);
          if (concatTempDirMethods.has(opMethod) && typeof opArgs[1] === "string") {
            const tmpRel = normalizeWorkspacePath(opArgs[1], true);
            opArgs[1] = tmpRel;
            addOutput(tmpRel, true);
          }
        } else if (screenshotMethods.has(opMethod)) {
          const first = opArgs[0];
          if (first && typeof first === "object" && !Array.isArray(first) && typeof (first as Record<string, unknown>).folder === "string") {
            const rel = normalizeWorkspacePath((first as Record<string, unknown>).folder, true);
            (first as Record<string, unknown>).folder = rel;
            addOutput(rel, true);
          }
          if (typeof opArgs[1] === "string") {
            const rel = normalizeWorkspacePath(opArgs[1], true);
            opArgs[1] = rel;
            addOutput(rel, true);
          }
        }

        const details = await call("ffmpeg", {
          operation: "run",
          inputs,
          outputs,
          options: {
            ...(ffmpegOptions ? { ffmpegOptions } : {}),
            steps,
            operation,
          },
        }, signal);
        signal.throwIfAborted();
        const json = (isJsonValue(details) ? details : null) as JsonValue;
        return {
          content: [{ type: "text", text: JSON.stringify(json) }],
          details: json,
        };
      },
    }, {
      name: "transcribeAudio",
      description: "Transcribe a workspace audio file (wav, mp3, m4a, aac, aif, aiff, caf, flac, ogg, opus, webm; max 100 MB) to text, preferring the executing device's system speech recognition or a Whisper engine.",
      parameters: asrParameters,
      async execute(args, signal) {
        signal.throwIfAborted();
        for (const key of Object.keys(args)) {
          if (key !== "path" && key !== "lang") throw new Error(`transcribeAudio 不接受字段 ${key}`);
        }
        const relative = normalizeWorkspacePath(args.path);
        const dot = relative.lastIndexOf(".");
        const ext = dot > relative.lastIndexOf("/") ? relative.slice(dot + 1).toLowerCase() : "";
        if (!audioExtensions.has(ext)) {
          throw new Error(`不支持转写该音频格式：.${ext || "未知"}`);
        }
        let lang: string | undefined;
        if (args.lang !== undefined) {
          if (typeof args.lang !== "string" || !args.lang.trim() || args.lang.trim().length > 32) {
            throw new Error("lang 必须是 1 到 32 个字符的语言标识");
          }
          lang = args.lang.trim();
        }
        const result = await call("asr", {
          input: { root: "workspace", relative },
          ...(lang ? { lang } : {}),
        }, signal);
        signal.throwIfAborted();
        const text = typeof result?.text === "string" ? result.text : "";
        return {
          content: [{ type: "text", text }],
          details: { path: relative, lang: lang ?? "zh-CN", text },
        };
      },
    }];
  },
};

export default plugin;

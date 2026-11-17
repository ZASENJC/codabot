import { z } from "zod";
import { chainMethods, executeRemoteFfmpeg, queryMethods, runMethods } from "@coda/ffmpeg/remote";
import { asrRequestSchema, type ToolPlugin } from "@coda/tools-scaffold/runtime";

const configSchema = z.strictObject({});
// ffprobe 只做探测：只接受不写文件、不另指输入的选项（如 -o、-report、-i、-f 不在其中），需要写文件时用 ffmpeg。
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
function isProbeOptions(options: string[]) {
  for (let index = 0; index < options.length; index++) {
    if (probeFlags.has(options[index]!)) continue;
    if (!probeValues.has(options[index]!) || index + 1 >= options.length) return false;
    if (["-of", "-print_format", "-output_format"].includes(options[index]!) && options[index + 1] !== "json") return false;
    index++;
  }
  return true;
}
const probeSchema = z.strictObject({
  path: z.string().min(1).describe("Workspace media file: relative path or absolute path inside the workspace."),
  options: z.array(z.string()).optional().refine(options => !options || isProbeOptions(options), "ffprobe 只支持只读探测选项，写文件请使用 ffmpeg")
    .describe("Read-only probe options as an argument array, e.g. -show_entries, -select_streams, -count_frames. Output format must be json; no file writes or extra inputs."),
});
const processSchema = z.strictObject({
  options: z.strictObject({
    source: z.string().optional(),
    cwd: z.string().optional(),
    niceness: z.number().optional(),
    priority: z.number().optional(),
    stdoutLines: z.number().optional(),
    timeout: z.number().optional(),
  }).optional().describe("Native fluent-ffmpeg constructor options; no fixed timeout is applied."),
  steps: z.array(z.strictObject({
    method: z.enum(chainMethods),
    args: z.array(z.json()),
    undefinedArgs: z.array(z.number().int().nonnegative()).optional().describe("Argument indexes to pass as undefined; other args are passed as-is."),
  })).default([]).describe("Chained fluent-ffmpeg calls in order. Options, filters and their file arguments are checked against the host workspace rules."),
  operation: z.strictObject({
    method: z.enum([...runMethods, ...queryMethods]),
    args: z.array(z.json()),
    undefinedArgs: z.array(z.number().int().nonnegative()).optional(),
  }).default({ method: "run", args: [] }).describe("Final method. Default run; also save, screenshots, concat, or capability queries (encoders, formats, filters, etc.)."),
});

const plugin: ToolPlugin = {
  validateConfig: config => configSchema.parse(config),
  createTools(context) {
    async function execute(request: z.infer<typeof processSchema>, signal?: AbortSignal) {
      const ffmpeg = await context.ffmpeg(signal);
      let details: unknown;
      let error: Error | undefined;
      let filenames: unknown;
      // ACT: 复用节点已有的 JSON 调用桥接，不在工具层重写参数、输出位置或原生执行规则。
      await executeRemoteFfmpeg(ffmpeg, {
        directory: context.cwd,
        requestId: crypto.randomUUID(),
        options: request.options ?? {},
        calls: request.steps,
        operation: request.operation,
      }, event => {
        if (event.event === "error") {
          const failure = event.args[0] as { message?: string };
          error = Object.assign(new Error(failure.message ?? "FFmpeg 执行失败"), failure);
        } else if (event.event === "result") details = event.args[0];
        else if (event.event === "filenames") filenames = event.args[0];
        else if (event.event === "end") details = { stdout: event.args[0], stderr: event.args[1], ...(filenames ? { filenames } : {}) };
      }, signal ?? new AbortController().signal);
      signal?.throwIfAborted();
      if (error) throw error;
      return { content: [{ type: "text" as const, text: JSON.stringify(details) }], details };
    }

    return [{
      name: "ffprobe",
      label: "查询媒体信息",
      description: "Read format, duration, dimensions, frame rate, audio tracks and other info of a workspace media file with the local FFprobe. Supports native probe options.",
      parameters: z.toJSONSchema(probeSchema, { io: "input", target: "draft-07" }),
      execute(_id, params, signal) {
        const { path, options } = probeSchema.parse(params);
        return execute({ steps: [{ method: "input", args: [path] }], operation: { method: "ffprobe", args: options ? [options] : [] } }, signal);
      },
    }, {
      name: "ffmpeg",
      label: "处理媒体",
      description: "Process workspace media with the host fluent-ffmpeg. steps lists chained methods; final arguments must pass the host allowlist. Supports common transcode options, multiple inputs/outputs, labeled complex filters, numbered file sequences and segment output. Rejects indirect file lists, code or network filters, and unregistered options. operation defaults to run; also save, screenshots, concat and capability queries. Outputs are not renamed and runtime is not limited; output directories must exist; overwriting follows native rules.",
      promptSnippet: "Process local media with ffmpeg and inspect it with ffprobe; output location per user request.",
      promptGuidelines: [
        'Frame capture example: {"steps":[{"method":"input","args":["assets/input.mp4"]},{"method":"seekInput","args":[1]},{"method":"frames","args":[1]},{"method":"output","args":["assets/frame.png"]}]}。',
        'Pass inputOptions/outputOptions in native fluent syntax without extra space splitting. For metadata containing spaces use args:["-metadata","title=a b"], not a nested array. Query real capabilities first, e.g. operation={"method":"availableEncoders","args":[]}; never guess local encoders.',
        "Use a new file name unless the user asks to overwrite; file arguments must be inside the workspace. subtitles accepts only valid subtitle files in the workspace; drawtext uses font= with a system font name; fontfile and quotes or escapes in filtergraphs are unsupported. Join media with the concat method or filter, not list inputs.",
      ],
      parameters: z.toJSONSchema(processSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      execute(_id, params, signal) {
        return execute(processSchema.parse(params), signal);
      },
    }, {
      name: "transcribeAudio",
      label: "音频转文字",
      description: "Transcribe a workspace audio file (wav, mp3, m4a, aac, aif, aiff, caf, flac, ogg, opus, webm; max 100 MB) to text, preferring the executing device's system speech recognition or a Whisper engine.",
      promptSnippet: "Transcribe a workspace audio file to text.",
      parameters: z.toJSONSchema(asrRequestSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(toolCallId, params, signal) {
        void toolCallId;
        const { path, lang } = asrRequestSchema.parse(params);
        const text = await context.asr.transcribe(path, { lang, signal });
        return { content: [{ type: "text" as const, text }], details: { path, lang: lang ?? "zh-CN", text } };
      },
    }];
  },
};

export default plugin;

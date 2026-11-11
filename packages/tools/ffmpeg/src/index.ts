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
  path: z.string().min(1).describe("工作区媒体文件，相对路径或工作区内的绝对路径"),
  options: z.array(z.string()).optional().refine(options => !options || isProbeOptions(options), "ffprobe 只支持只读探测选项，写文件请使用 ffmpeg")
    .describe("只读探测选项，按参数数组传递，如 -show_entries、-select_streams、-count_frames；输出格式只支持 json，不支持写文件或另指输入"),
});
const processSchema = z.strictObject({
  options: z.strictObject({
    source: z.string().optional(),
    cwd: z.string().optional(),
    niceness: z.number().optional(),
    priority: z.number().optional(),
    stdoutLines: z.number().optional(),
    timeout: z.number().optional(),
  }).optional().describe("原生 fluent 构造选项；不设置固定超时"),
  steps: z.array(z.strictObject({
    method: z.enum(chainMethods),
    args: z.array(z.json()),
    undefinedArgs: z.array(z.number().int().nonnegative()).optional().describe("需要传 undefined 的参数位置，其他参数保持原值"),
  })).default([]).describe("按 fluent-ffmpeg 顺序配置；选项、滤镜及其文件参数统一接受宿主工作区安全校验"),
  operation: z.strictObject({
    method: z.enum([...runMethods, ...queryMethods]),
    args: z.array(z.json()),
    undefinedArgs: z.array(z.number().int().nonnegative()).optional(),
  }).default({ method: "run", args: [] }).describe("最后执行的方法，默认 run；也可 save、screenshots、concat 或查询编码器、格式、滤镜等"),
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
      description: "使用本机 FFprobe 读取工作区媒体的格式、时长、尺寸、帧率和音轨等信息，支持原生探测选项。",
      parameters: z.toJSONSchema(probeSchema, { io: "input", target: "draft-07" }),
      execute(_id, params, signal) {
        const { path, options } = probeSchema.parse(params);
        return execute({ steps: [{ method: "input", args: [path] }], operation: { method: "ffprobe", args: options ? [options] : [] } }, signal);
      },
    }, {
      name: "ffmpeg",
      label: "处理媒体",
      description: "通过宿主 fluent-ffmpeg 处理工作区媒体。steps 配置链式方法，最终参数统一接受宿主白名单校验；支持常用转码选项、多输入输出、带标签的复杂滤镜、数字文件序列及 segment 分片。拒绝间接文件清单、代码或网络滤镜、未登记选项。operation 默认 run，也支持 save、screenshots、concat 和能力查询。不自动重命名输出、不限制执行时长；输出目录需已存在，文件覆盖遵循原生规则。",
      promptSnippet: "使用 ffmpeg 处理本地媒体，ffprobe 查询媒体信息；按用户要求选择输出位置。",
      promptGuidelines: [
        '截帧示例：{"steps":[{"method":"input","args":["assets/input.mp4"]},{"method":"seekInput","args":[1]},{"method":"frames","args":[1]},{"method":"output","args":["assets/frame.png"]}]}。',
        'inputOptions/outputOptions 按 fluent 原生语法传参，不额外拆分空格。含空格的元数据使用 args:["-metadata","title=a b"]，不要再嵌套数组。先用 operation={"method":"availableEncoders","args":[]} 等查询实际能力，不猜测本机编码器。',
        "除非用户要求覆盖，否则使用新文件名；文件参数须位于工作区。subtitles 仅接收工作区内有效字幕，drawtext 用 font= 系统字体名称；不支持 fontfile、滤镜图引号或转义。拼接使用 concat 方法或滤镜，不使用清单输入。",
      ],
      parameters: z.toJSONSchema(processSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      execute(_id, params, signal) {
        return execute(processSchema.parse(params), signal);
      },
    }, {
      name: "transcribeAudio",
      label: "音频转文字",
      description: "将工作区内的音频文件（wav、mp3、m4a、aac、aif、aiff、caf、flac、ogg、opus、webm，不超过 100 MB）识别为文本，优先使用执行设备本机系统转写或 Whisper 引擎。",
      promptSnippet: "使用 transcribeAudio 将工作区音频文件转写为文字。",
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

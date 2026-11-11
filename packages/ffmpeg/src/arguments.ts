import { readdirSync } from "@coda/file";
import { basename, dirname, extname, join, relative } from "node:path";
import { validateFilterGraph } from "./filters";

// 不允许播放列表、脚本、设备及会再次打开其他文件的输入格式。
const inputFormats = new Set("mov mp4 m4a 3gp 3g2 mj2 matroska webm avi mpeg mpegts mpegvideo h264 hevc av1 obu aac mp3 wav aiff caf flac ogg opus ac3 eac3 dts au wv ape amr asf flv rawvideo s16le s24le s32le f32le f64le u8 image2 image2pipe png_pipe jpeg_pipe webp_pipe bmp_pipe tiff_pipe gif apng ico srt ass webvtt".split(" "));
const outputFormats = new Set("mp4 mov ipod matroska webm avi mpeg mpegts mpeg1video mpeg2video h264 hevc obu adts mp3 wav aiff caf flac ogg opus ac3 eac3 dts au wv amr asf flv rawvideo s16le s24le s32le f32le f64le u8 image2 image2pipe gif apng srt ass webvtt null".split(" "));
const extensionFormats: Record<string, string> = {
  mp4: "mp4", m4v: "mp4", m4b: "ipod", m4a: "ipod", mov: "mov", mkv: "matroska", mka: "matroska", mks: "matroska",
  webm: "webm", avi: "avi", ts: "mpegts", mts: "mpegts", m2ts: "mpegts", mpg: "mpeg", mpeg: "mpeg",
  aac: "adts", mp3: "mp3", wav: "wav", aif: "aiff", aiff: "aiff", caf: "caf", flac: "flac", ogg: "ogg", opus: "opus",
  png: "image2", jpg: "image2", jpeg: "image2", webp: "image2", bmp: "image2", tif: "image2", tiff: "image2", gif: "gif", apng: "apng",
  srt: "srt", ass: "ass", vtt: "webvtt", rgb: "rawvideo", yuv: "rawvideo", h264: "h264", h265: "hevc", hevc: "hevc", obu: "obu",
  wma: "asf", wmv: "asf", flv: "flv",
};
const flags = new Set("y n an vn sn dn re copyts start_at_zero shortest hide_banner nostdin bitexact benchmark stats nostats autorotate noautorotate".split(" "));
const values = new Set(("c codec vcodec acodec scodec b ab vb q qscale aq vq crf preset tune profile level compression_level pix_fmt sample_fmt " +
  "r s aspect ar ac channel_layout frames vframes aframes ss sseof t to itsoffset itsscale threads filter_threads filter_complex_threads " +
  "movflags strict max_muxing_queue_size muxdelay muxpreload avoid_negative_ts vsync fps_mode copytb " +
  "map map_metadata map_chapters metadata disposition streamid tag vtag atag loglevel v analyzeduration probesize " +
  "loop stream_loop framerate video_size pixel_format start_number update err_detect max_interleave_delta " +
  "maxrate minrate bufsize segment_time segment_frames segment_start_number reset_timestamps break_non_keyframes segment_time_delta").split(" "));
const filterNames = new Set(["vf", "af", "filter", "filter_complex", "lavfi"]);

export const inputRestrictions = ["-protocol_whitelist", "file,pipe", "-format_whitelist", [...inputFormats].join(",")];

/** 非字符串参数（数值、布尔）按 spawn 的字符串化语义处理，其余类型拒绝。 */
function argumentText(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  throw new Error("FFmpeg 参数无效");
}

/** 数字序列只在文件名中展开；逐个检查现有匹配项，防止序列命中工作区外的链接。 */
function sequencePath(path: string, resolvePath: (path: string) => string, root: string): string {
  const resolved = resolvePath(path);
  const local = relative(root, resolved);
  if (/[?*\[\]{}]/.test(local)) throw new Error("FFmpeg 文件路径不支持 glob 通配符");
  if (!local.includes("%")) return resolved;
  const folder = dirname(resolved);
  const name = basename(resolved);
  if (dirname(local).includes("%") || !/%(?:0?[1-9]\d*)?d/.test(name) || name.replace(/%(?:0?[1-9]\d*)?d/g, "").includes("%")) {
    throw new Error("FFmpeg 文件序列只允许文件名中的 %d 或 %0Nd 数字占位符");
  }
  const pattern = name.split(/%(?:0?[1-9]\d*)?d/).map(part => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("-?[0-9]+");
  const matcher = new RegExp(`^${pattern}$`);
  for (const entry of readdirSync(folder)) {
    if (matcher.test(entry)) resolvePath(join(folder, entry));
  }
  return resolved;
}

export function resolveInputPath(path: string, resolvePath: (path: string) => string, root: string): string {
  const source = sequencePath(path, resolvePath, root);
  if (/\.(?:avs|vpy|ffconcat|m3u8?|mpd|sdp|asx|smil)$/i.test(source)) {
    throw new Error("FFmpeg 不允许使用脚本、播放列表或间接文件清单作为输入，请逐个添加工作区媒体文件");
  }
  return source;
}

type ArgumentContext = {
  inputs: string[];
  outputs: string[];
  cwd: string;
  root: string;
  resolvePath: (path: string) => string;
};

/** 校验最终 argv 的选项、参数个数及输入输出归属，不根据斜线猜测文件路径。 */
export function validateArguments(args: string[], context: ArgumentContext): string[] {
  const result: string[] = [];
  let inputIndex = 0;
  let outputIndex = 0;
  let format: string | undefined;
  let segmentFormat: string | undefined;
  for (let index = 0; index < args.length; index++) {
    const argument = argumentText(args[index]);
    if (!argument || /[\x00-\x1f]/.test(argument)) throw new Error("FFmpeg 参数无效");
    if (argument === "-i") {
      const source = argumentText(args[++index]);
      if (!source || source !== context.inputs[inputIndex++]) throw new Error("FFmpeg 不允许通过原始选项增加或替换输入，请使用 input()");
      if (format && !inputFormats.has(format)) throw new Error(`FFmpeg 不允许使用此输入格式：${format}`);
      if (segmentFormat) throw new Error("FFmpeg 分片格式只能用于输出");
      result.push(...inputRestrictions, "-i", source === "pipe:0" ? source : resolveInputPath(source, context.resolvePath, context.root));
      format = undefined;
      continue;
    }
    if (!argument.startsWith("-")) {
      if (argument !== context.outputs[outputIndex++]) throw new Error("FFmpeg 原始选项不能包含额外输出路径，请使用 output()");
      const outputFormat = format ?? extensionFormats[extname(argument).slice(1).toLowerCase()];
      if (!outputFormat || (!outputFormats.has(outputFormat) && outputFormat !== "segment")) throw new Error(`FFmpeg 输出格式未登记：${outputFormat ?? argument}`);
      if (outputFormat === "segment" && (!segmentFormat || !outputFormats.has(segmentFormat) || segmentFormat === "null")) {
        throw new Error("FFmpeg 分片输出必须显式指定安全的 segment_format，不能使用清单或嵌套分片格式");
      }
      if (segmentFormat && outputFormat !== "segment") throw new Error("FFmpeg segment_format 只能用于 segment 输出");
      if ([outputFormat, segmentFormat].includes("image2") && !/\.(?:png|jpe?g|webp|bmp|tiff?)$/i.test(argument)) {
        throw new Error("FFmpeg image2 输出只支持已登记图片扩展名，不能创建隐式 Y/U/V 平面文件");
      }
      if (!format) result.push("-f", outputFormat);
      result.push(argument === "pipe:1" ? argument : sequencePath(argument, context.resolvePath, context.root));
      format = segmentFormat = undefined;
      continue;
    }
    const match = argument.match(/^-([a-zA-Z_][a-zA-Z0-9_]*)(?::([vasdtu]|\d+)(?::\d+)?)?$/);
    if (!match) throw new Error(`FFmpeg 选项语法不安全或不支持从文件读取参数：${argument}`);
    const name = match[1]!;
    if (flags.has(name) && !match[2]) { result.push(argument); continue; }
    if (!values.has(name) && !filterNames.has(name) && name !== "f" && name !== "segment_format") {
      throw new Error(`FFmpeg 不允许使用未登记或具有间接文件访问能力的选项：${argument}`);
    }
    const value = argumentText(args[++index]);
    if (!value || /[\x00-\x1f]/.test(value) || /^--?[a-zA-Z/]/.test(value)) throw new Error(`FFmpeg 选项缺少有效参数：${argument}`);
    if (name === "f") {
      if (format) throw new Error("FFmpeg 同一输入或输出不能重复指定格式");
      format = value;
    }
    if (name === "segment_format") segmentFormat = value;
    result.push(argument, filterNames.has(name) ? validateFilterGraph(value, context.resolvePath, context.cwd) : value);
  }
  if (inputIndex !== context.inputs.length || outputIndex !== context.outputs.length || format || segmentFormat) {
    throw new Error("FFmpeg 输入输出或参数归属不完整");
  }
  return result;
}

const probeFlags = new Set("-hide_banner -pretty -unit -prefix -byte_binary_prefix -sexagesimal -bitexact -count_frames -count_packets -show_format -show_streams -show_stream_groups -show_programs -show_chapters -show_frames -show_packets -show_data -show_error -show_private_data -private -show_program_version -show_library_versions -show_versions -show_pixel_formats".split(" "));
const probeValues = new Set("-v -loglevel -select_streams -show_entries -read_intervals -show_data_hash -show_optional_fields -analyzeduration -probesize".split(" "));
export function validateProbeOptions(options: unknown): string[] {
  if (!Array.isArray(options) || options.some(value => typeof value !== "string" || /[\x00-\x1f]/.test(value))) throw new Error("FFprobe 选项必须是参数数组");
  for (let index = 0; index < options.length; index++) {
    const option = options[index];
    if (probeFlags.has(option)) continue;
    if (["-of", "-print_format", "-output_format"].includes(option)) {
      if (options[++index] !== "json") throw new Error("FFprobe 只支持 JSON 结构化输出格式");
      continue;
    }
    if (!probeValues.has(option) || !options[++index] || /^--?[a-zA-Z/]/.test(options[index])) throw new Error(`FFprobe 不允许使用此选项：${option}`);
  }
  return options;
}

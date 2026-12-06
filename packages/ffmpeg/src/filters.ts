import { readFileSync, statSync } from "@coda/file";
import { extname, relative } from "node:path";

// ACT: 只登记已确认没有隐式文件访问的参数；新滤镜或新参数须先核对其 I/O 行为再加入。
const filterOptions: Record<string, string> = {
  scale: "w h flags interl in_color_matrix out_color_matrix in_range out_range force_original_aspect_ratio force_divisible_by eval reset_sar width height",
  scale2ref: "w h flags force_original_aspect_ratio force_divisible_by eval width height",
  pad: "width height x y color eval aspect w h",
  crop: "out_w out_h x y keep_aspect exact w h",
  setsar: "sar max ratio r", setdar: "dar max ratio r",
  fps: "fps start_time round eof_action", framerate: "fps interp_start interp_end scene flags",
  format: "pix_fmts color_spaces color_ranges", aformat: "sample_fmts sample_rates channel_layouts f r cl",
  setpts: "expr", asetpts: "expr", settb: "expr tb", asettb: "expr tb",
  trim: "start end start_pts end_pts duration start_frame end_frame",
  atrim: "start end start_pts end_pts duration start_sample end_sample",
  concat: "n v a unsafe", split: "outputs", asplit: "outputs",
  overlay: "x y eof_action eval shortest format repeatlast alpha",
  amix: "inputs duration dropout_transition weights normalize", amerge: "inputs",
  hstack: "inputs shortest", vstack: "inputs shortest", xstack: "inputs layout shortest fill grid grid_tile_size",
  xfade: "transition duration offset expr", acrossfade: "nb_samples duration overlap curve1 curve2 ns d o c1 c2",
  atempo: "tempo", asetrate: "sample_rate r", volume: "volume precision eval replaygain replaygain_preamp replaygain_noclip",
  apad: "packet_size pad_len whole_len pad_dur whole_dur", adelay: "delays all",
  aresample: "sample_rate osr isr osf isf ochl ichl async first_pts min_hard_comp resampler precision cutoff",
  afade: "type start_sample nb_samples start_time duration curve t ss ns st d",
  fade: "type start_frame nb_frames alpha start_time duration color t s n st d c",
  eq: "contrast brightness saturation gamma gamma_r gamma_g gamma_b gamma_weight eval",
  transpose: "dir passthrough", rotate: "angle out_w out_h fillcolor bilinear a ow oh c",
  hflip: "", vflip: "", reverse: "", areverse: "", null: "", anull: "",
  select: "expr outputs e n", aselect: "expr outputs e n",
  showinfo: "checksum udu_sei_as_ascii", ashowinfo: "", volumedetect: "",
  drawbox: "x y width height color thickness replace w h c t",
  drawgrid: "x y width height color thickness replace w h c t",
  drawtext: "font text textfile fontsize fontcolor fontcolor_expr box boxcolor boxborderw borderw bordercolor shadowx shadowy shadowcolor x y line_spacing text_align expansion reload timecode timecode_rate r rate tc24hmax alpha fix_bounds start_number text_shaping",
  subtitles: "filename original_size charenc stream_index force_style alpha wrap_unicode f si",
  ass: "filename original_size shaping alpha f",
  color: "color size rate duration sar c s r d", anullsrc: "channel_layout sample_rate nb_samples duration cl r n d",
  sine: "frequency beep_factor sample_rate duration samples_per_frame f b r d",
  testsrc: "size rate duration sar decimals s r d n", testsrc2: "size rate duration sar alpha s r d",
  colorchannelmixer: "rr rg rb ra gr gg gb ga br bg bb ba ar ag ab aa pc pa",
  chromakey: "color similarity blend yuv", colorkey: "color similarity blend",
  boxblur: "luma_radius luma_power chroma_radius chroma_power alpha_radius alpha_power lr lp cr cp ar ap",
  gblur: "sigma steps planes sigmaV", unsharp: "luma_msize_x luma_msize_y luma_amount chroma_msize_x chroma_msize_y chroma_amount alpha_msize_x alpha_msize_y alpha_amount",
};

function subtitleFile(path: string) {
  if (statSync(path).size > 16 * 1024 * 1024) throw new Error("FFmpeg 字幕文件不能超过 16 MB");
  const text = readFileSync(path, "utf8").replace(/^\uFEFF/, "");
  const extension = extname(path).toLowerCase();
  // 不把伪装成字幕的播放列表或脚本交给 subtitles 内部的自动格式探测。
  const valid = [".ass", ".ssa"].includes(extension) ? /^\s*\[Script Info\]\s*\r?\n/i.test(text)
    : extension === ".vtt" ? /^WEBVTT(?:[ \t].*)?\r?\n/.test(text)
      : extension === ".srt" && /^\s*\d+\r?\n\d{2,}:\d{2}:\d{2}[,.]\d{3}\s+-->\s+\d{2,}:\d{2}:\d{2}[,.]\d{3}/.test(text);
  if (!valid || text.includes("\0")) throw new Error("FFmpeg 只接受具有有效文件头的 ASS、SSA、SRT 或 WebVTT 字幕");
}

export function validateFilterGraph(graph: string, resolvePath: (path: string) => string, cwd: string): string {
  if (!graph || /['"\\\x00-\x1f]/.test(graph)) {
    throw new Error("FFmpeg 滤镜图不支持引号、转义或控制字符，请使用可明确解析的参数");
  }
  return graph.split(/([;,])/).map(part => {
    if (part === ";" || part === ",") return part;
    const match = part.trim().match(/^((?:\[[\w:.?+-]+\])*)([a-zA-Z][\w]*)(?:@([\w]+))?(?:=([^\[\]]*))?((?:\[[\w:.?+-]+\])*)$/);
    if (!match) throw new Error("FFmpeg 滤镜图语法无法安全解析");
    const [, inputs, name, id, options, outputs] = match;
    if (!Object.hasOwn(filterOptions, name!)) throw new Error(`FFmpeg 不允许使用未登记或具有文件、网络、代码加载能力的滤镜：${name}`);
    if (options === undefined) return part;
    const names = filterOptions[name!]!.split(" ").filter(Boolean);
    let named = false;
    const seen = new Set<string>();
    const values = options.split(":").map((option, index) => {
      const equal = option.indexOf("=");
      const key = equal < 0 ? names[index] : option.slice(0, equal);
      let value = equal < 0 ? option : option.slice(equal + 1);
      if (equal < 0 && named) throw new Error("FFmpeg 滤镜的位置参数必须在命名参数之前");
      named ||= equal >= 0;
      if (!key || (!names.includes(key) && key !== "enable") || seen.has(key)) {
        throw new Error(`FFmpeg 滤镜 ${name} 的参数未登记或重复：${key ?? option}`);
      }
      seen.add(key);
      const isFile = (name === "drawtext" && key === "textfile") || (["subtitles", "ass"].includes(name!) && ["filename", "f"].includes(key));
      if (isFile) {
        const path = resolvePath(value);
        if (name !== "drawtext") subtitleFile(path);
        // 只在 Windows 上把分隔符转成 FFmpeg 可用的斜线；POSIX 文件名中的反斜线必须原样保留并因此被拒绝。
        value = relative(cwd, path);
        if (process.platform === "win32") value = value.replaceAll("\\", "/");
        if (!value || /[\s:'"\\,;\[\]]/.test(value)) throw new Error("FFmpeg 滤镜文件路径含有需要转义的字符，请改用不含这些字符的工作区路径");
      }
      return isFile ? `${key}=${value}` : option;
    });
    // drawtext 的首个位置参数是 fontfile；禁止位置写法，字体统一按系统名称选择。
    if (name === "drawtext" && options.split(":").some(option => !option.includes("="))) {
      throw new Error("FFmpeg drawtext 请使用命名参数，系统字体请通过 font= 名称选择");
    }
    return `${inputs}${name}${id ? `@${id}` : ""}=${values.join(":")}${outputs}`;
  }).join("");
}

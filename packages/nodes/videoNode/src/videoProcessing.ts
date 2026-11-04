import type { BrowserFfmpegCommand, BrowserFfmpegFactory, FfprobeData } from "@coda/ffmpeg/browser";

/** 输出路径不含扩展名，由处理结果按实际封装格式补全。 */
export type VideoProcessingOptions = {
  action: "extractAudio" | "separate" | "trim";
  audioBase?: string;
  videoBase?: string;
  start?: number;
  end?: number;
};

type MediaTarget = { extension: string; format: string; mimeType: string };
const aacTarget: MediaTarget = { extension: "m4a", format: "ipod", mimeType: "audio/mp4" };
const wavTarget: MediaTarget = { extension: "wav", format: "wav", mimeType: "audio/wav" };
// ACT: 仅对 WKWebView 与 WebView2 都能直接播放的编码复制流，其余转码为 AAC / H.264；需要支持更多平台编码时在此扩充。
const audioCopyTargets: Record<string, MediaTarget> = {
  aac: aacTarget,
  mp3: { extension: "mp3", format: "mp3", mimeType: "audio/mpeg" },
  flac: { extension: "flac", format: "flac", mimeType: "audio/flac" },
  pcm_s16le: wavTarget,
  pcm_s24le: wavTarget,
};

function normalizePath(path: string) {
  if (!path || /[\x00-\x1f]/.test(path) || /^(?:[\\/]|[a-z][a-z\d+.-]*:)/i.test(path) || path.split(/[\\/]+/).includes("..")) {
    throw new Error("视频处理必须使用工作区相对路径");
  }
  return path.split(/[\\/]+/).filter(part => part && part !== ".").join("/").toLowerCase();
}

function probeMedia(ffmpeg: BrowserFfmpegFactory, path: string, signal?: AbortSignal) {
  signal?.throwIfAborted();
  const command = ffmpeg(path);
  const cancel = () => command.kill();
  signal?.addEventListener("abort", cancel, { once: true });
  return new Promise<FfprobeData>((resolve, reject) => {
    command.ffprobe((error, data) => {
      if (signal?.aborted) reject(signal.reason);
      else if (error) reject(error);
      else resolve(data);
    });
  }).finally(() => signal?.removeEventListener("abort", cancel));
}

function runCommand(command: BrowserFfmpegCommand, signal?: AbortSignal) {
  signal?.throwIfAborted();
  const cancel = () => command.kill();
  signal?.addEventListener("abort", cancel, { once: true });
  return new Promise<void>((resolve, reject) => {
    command.on("start", () => { if (signal?.aborted) command.kill(); });
    command.on("error", error => reject(signal?.aborted ? signal.reason : error));
    command.on("end", () => signal?.aborted ? reject(signal.reason) : resolve());
    command.run();
  }).finally(() => signal?.removeEventListener("abort", cancel));
}

/** 目录创建、唯一文件名和失败清理由调用方负责，原视频始终保留。 */
export async function processVideo(ffmpeg: BrowserFfmpegFactory, source: string, options: VideoProcessingOptions, signal?: AbortSignal) {
  signal?.throwIfAborted();
  const sourcePath = normalizePath(source);
  if (!["extractAudio", "separate", "trim"].includes(options.action)) throw new Error("未知的视频处理操作");
  const needsAudio = options.action !== "trim";
  const needsVideo = options.action !== "extractAudio";
  if (needsAudio && !options.audioBase) throw new Error("缺少音轨输出路径");
  if (needsVideo && !options.videoBase) throw new Error("缺少视频输出路径");

  const media = await probeMedia(ffmpeg, source, signal);
  const video = media.streams.find(stream => stream.codec_type === "video" && !stream.disposition?.attached_pic);
  if (!video) throw new Error("文件不包含视频画面");
  const duration = Number(media.format.duration ?? video.duration);
  if (!Number.isFinite(duration) || duration <= 0) throw new Error("无法读取有效的视频时长");
  const audioStream = media.streams.find(stream => stream.codec_type === "audio");
  if (needsAudio && !audioStream) throw new Error("该视频没有音轨");
  // 截取需要按帧精度重新编码；分离与提取在编码可直接播放时复制原始流，避免整段转码。
  const audioCopy = needsAudio ? audioCopyTargets[audioStream!.codec_name ?? ""] : undefined;
  const audioTarget = audioCopy ?? aacTarget;
  const videoCopy = options.action === "separate" && video.codec_name === "h264" && ["yuv420p", "yuvj420p"].includes(video.pix_fmt ?? "");
  const audio = needsAudio ? { path: `${options.audioBase}.${audioTarget.extension}`, mimeType: audioTarget.mimeType } : undefined;
  const output = needsVideo ? { path: `${options.videoBase}.mp4`, mimeType: "video/mp4" } : undefined;
  const outputs = [audio?.path, output?.path].filter((path): path is string => !!path).map(normalizePath);
  if (outputs.includes(sourcePath) || new Set(outputs).size !== outputs.length) throw new Error("输出文件不能覆盖原视频或彼此覆盖");
  if (options.action === "trim" && (!Number.isFinite(options.start) || !Number.isFinite(options.end)
    || options.start! < 0 || options.end! <= options.start! || options.end! > duration)) {
    throw new Error("截取范围须满足 0 ≤ 开始时间 < 结束时间 ≤ 视频时长");
  }

  const command = ffmpeg(source);
  if (options.action === "trim") command.seekInput(options.start!);
  if (audio) {
    command.output(audio.path).noVideo().format(audioTarget.format).outputOptions("-map", `0:${audioStream!.index}`);
    if (audioCopy) command.audioCodec("copy");
    else command.audioCodec("aac").audioBitrate(192);
    if (audioTarget.format === "ipod") command.outputOptions("-movflags", "+faststart");
  }
  if (output) {
    command.output(output.path).format("mp4").outputOptions("-map", `0:${video.index}`, "-movflags", "+faststart");
    if (videoCopy) command.videoCodec("copy");
    // ACT: 重编码到 H.264，按帧精度截取并兼容播放器；奇数边长只补齐到偶数，不拉伸画面。
    else command.videoCodec("libx264").videoFilters("pad=ceil(iw/2)*2:ceil(ih/2)*2").outputOptions("-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p");
    if (options.action === "separate") command.noAudio();
    else command.duration(options.end! - options.start!).audioCodec("aac").audioBitrate(192).outputOptions("-map", "0:a:0?");
  }
  await runCommand(command, signal);
  const result = await probeMedia(ffmpeg, (output ?? audio)!.path, signal);
  const resultVideo = result.streams.find(stream => stream.codec_type === "video");
  const resultDuration = Number(result.format.duration);
  if (!Number.isFinite(resultDuration) || resultDuration <= 0 || (output && !resultVideo)) throw new Error("生成的媒体文件无效");
  return { duration: resultDuration, width: resultVideo?.width ?? video.width, height: resultVideo?.height ?? video.height, audio, video: output };
}

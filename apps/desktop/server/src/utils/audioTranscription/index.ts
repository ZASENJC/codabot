import { execFile } from "node:child_process";
import { availableParallelism } from "node:os";
import { dirname, extname, isAbsolute, join, resolve } from "node:path";
import { promisify } from "node:util";
import { access, constants, lstat, mkdir, mkdtemp, readFile, realpath, rm } from "@coda/file";
import { z } from "zod";
import type { AudioTranscriptionStatus, DesktopRuntime } from "@coda/contracts/desktop";
import conf from "@/utils/conf";
import { getStatus as getFfmpegStatus } from "@/utils/ffmpeg";
import { getRuntimePlatform } from "@/lib/platform";

const localPath = z.string().trim().max(4096).refine(value => !value || isAbsolute(value) && !/[\u0000-\u001f]/.test(value), "请填写本机绝对路径");
export const configSchema = z.strictObject({
  engine: z.enum(["auto", "native", "whisper"]).default("auto"),
  executablePath: localPath.default(""),
  modelPath: localPath.default(""),
});
const execFileAsync = promisify(execFile);
const audioDemuxers: Record<string, string> = {
  ".wav": "wav", ".mp3": "mp3", ".m4a": "mov", ".aac": "aac", ".aif": "aiff",
  ".aiff": "aiff", ".caf": "caf", ".flac": "flac", ".ogg": "ogg", ".opus": "ogg", ".webm": "matroska",
};
const nativeExtensions = new Set([".wav", ".mp3", ".m4a", ".aac", ".aif", ".aiff", ".caf", ".flac"]);
const maxSeconds = 1200;
let busy = false;
let getDesktopRuntime: (() => DesktopRuntime | undefined) | undefined;

export function setDesktopRuntime(getter: () => DesktopRuntime | undefined) {
  getDesktopRuntime = getter;
}

function unavailable(message: string, status = 409) {
  return Object.assign(new Error(message), { status });
}

async function describe(runtime = getDesktopRuntime?.(), lang?: string): Promise<{ status: AudioTranscriptionStatus; ffmpeg?: string; ffprobe?: string }> {
  const config = configSchema.parse(conf.get("audioTranscription") ?? {});
  const base = { config, platform: getRuntimePlatform().os, browserFallback: config.engine === "auto" };
  if (config.engine !== "whisper" && runtime?.audioTranscription) {
    const native = await runtime.audioTranscription.status(lang);
    if (native.supported || config.engine === "native") {
      return { status: { ...base, ...native, engine: "native", label: "本机系统转写，首次使用时可能下载语言模型" } satisfies AudioTranscriptionStatus };
    }
  }
  if (config.engine === "native") {
    return { status: { ...base, supported: false, engine: "native", label: "系统本机转写", reason: "当前设备未提供系统转写，请选择 Whisper" } satisfies AudioTranscriptionStatus };
  }
  const directory = join(dirname(conf.path), "asr");
  const program = process.platform === "win32" ? "whisper-cli.exe" : "whisper-cli";
  const installed = join(directory, "bin", program);
  const executablePath = config.executablePath || process.env.CODA_WHISPER_BIN || (await lstat(installed).catch((error: NodeJS.ErrnoException) => {
    if (error.code !== "ENOENT") throw error;
    return null;
  }) ? installed : Bun.which(program)) || "";
  const modelPath = config.modelPath || process.env.CODA_WHISPER_MODEL || join(directory, "ggml-small-q5_1.bin");
  const status: AudioTranscriptionStatus = { ...base, supported: false, engine: "whisper", label: "Whisper 本机转写（CPU）", executablePath, modelPath };
  if (getRuntimePlatform().mobile || base.platform === "ohos") return { status: { ...status, reason: "当前执行设备不支持 Whisper 本机转写" } };
  if (!executablePath || !isAbsolute(executablePath) || !isAbsolute(modelPath)) return { status: { ...status, reason: "请在设置 → 扩展 → 音频转写配置 whisper-cli 程序和多语言模型" } };
  try {
    if (!(await lstat(await realpath(executablePath))).isFile()) throw new Error("程序不是普通文件");
    await access(executablePath, process.platform === "win32" ? constants.F_OK : constants.X_OK);
    const model = await lstat(modelPath);
    if (!model.isFile() || !model.size) throw new Error("模型不是有效文件");
  } catch (cause) {
    return { status: { ...status, reason: `Whisper 程序或模型不可用：${cause instanceof Error ? cause.message : "请检查路径"}` } };
  }
  const { tools } = await getFfmpegStatus();
  if (!tools.ffmpeg.path || tools.ffmpeg.error || !tools.ffprobe.path || tools.ffprobe.error) {
    return { status: { ...status, reason: "Whisper 需要 FFmpeg，请先在设置 → 扩展 → FFmpeg 配置可用程序" } };
  }
  return { status: { ...status, supported: true }, ffmpeg: tools.ffmpeg.path, ffprobe: tools.ffprobe.path };
}

export async function getStatus(runtime?: DesktopRuntime, lang?: string): Promise<AudioTranscriptionStatus> {
  return (await describe(runtime, lang)).status;
}

async function duration(ffprobe: string, path: string, demuxer: string, signal: AbortSignal) {
  const { stdout } = await execFileAsync(ffprobe, [
    "-v", "error", "-protocol_whitelist", "file,pipe", "-f", demuxer,
    "-show_entries", "format=duration", "-of", "json", path,
  ], { signal, timeout: 30000, windowsHide: true, maxBuffer: 1024 * 1024 });
  const seconds = Number(JSON.parse(stdout).format?.duration);
  if (!Number.isFinite(seconds) || seconds <= 0 || seconds > maxSeconds) throw unavailable("音频必须具有有效时长，且不能超过 20 分钟", 400);
}

export async function transcribe(path: string, lang = "zh-CN", signal?: AbortSignal, runtime = getDesktopRuntime?.()): Promise<string> {
  if (busy) throw unavailable("已有音频正在转写，请稍后再试");
  busy = true;
  let temporary: string | undefined;
  const requestSignal = AbortSignal.any([...(signal ? [signal] : []), AbortSignal.timeout(600000)]);
  try {
    requestSignal.throwIfAborted();
    const extension = extname(path).toLowerCase();
    const demuxer = audioDemuxers[extension];
    if (!demuxer) throw unavailable("请选择支持的音频文件", 400);
    const selected = await describe(runtime, lang);
    requestSignal.throwIfAborted();
    if (!selected.status.supported) throw unavailable(selected.status.reason || "本机转写未配置");
    if (selected.status.engine === "native") {
      if (!nativeExtensions.has(extension)) throw unavailable("系统转写不支持此格式，请选择 Whisper", 400);
      return await runtime!.audioTranscription!.transcribe(path, lang, requestSignal);
    }
    const { ffmpeg, ffprobe } = selected;
    if (!ffmpeg || !ffprobe) throw unavailable("FFmpeg 尚未配置");
    await duration(ffprobe, path, demuxer, requestSignal);
    const root = resolve(dirname(conf.path), "asr");
    await mkdir(root, { recursive: true });
    temporary = await mkdtemp(join(root, "transcription"));
    const wave = join(temporary, "audio.wav");
    const output = join(temporary, "transcript");
    // 固定解码器和协议，避免把伪装成音频的播放列表交给 FFmpeg 访问其他地址。
    // 多转换一秒再校验实际时长，防止损坏元数据造成无界输出或把截断内容当成全文。
    await execFileAsync(ffmpeg, [
      "-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-f", demuxer, "-i", path,
      "-map", "0:a:0", "-vn", "-t", String(maxSeconds + 1), "-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le", wave,
    ], { signal: requestSignal, timeout: 120000, windowsHide: true, maxBuffer: 1024 * 1024 });
    await duration(ffprobe, wave, "wav", requestSignal);
    await execFileAsync(selected.status.executablePath!, [
      "--model", selected.status.modelPath!, "--file", wave, "--language", lang.split("-")[0]!.toLowerCase(),
      "--threads", String(Math.min(4, availableParallelism())), "--no-gpu", "--output-txt", "--output-file", output,
    ], { signal: requestSignal, windowsHide: true, maxBuffer: 2 * 1024 * 1024 });
    requestSignal.throwIfAborted();
    const resultPath = `${output}.txt`;
    if ((await lstat(resultPath)).size > 2 * 1024 * 1024) throw new Error("转写结果超过允许大小");
    const text = (await readFile(resultPath, "utf8")).trim();
    if (!text) throw unavailable("音频中未识别到清晰的人声", 400);
    return text;
  } finally {
    busy = false;
    if (temporary) await rm(temporary, { recursive: true, force: true }).catch(cause => console.warn("转写临时文件清理失败", cause));
  }
}

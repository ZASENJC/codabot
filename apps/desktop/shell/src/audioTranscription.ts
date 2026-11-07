import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { existsSync } from "@coda/file";
import { resolve } from "node:path";
import type { DesktopRuntime } from "@coda/contracts/desktop";

const execFileAsync = promisify(execFile);

export default function createAudioTranscription(resources: string): DesktopRuntime["audioTranscription"] {
  const binary = resolve(resources, "app/audioTranscriber");
  if (process.platform !== "darwin" || !existsSync(binary)) return undefined;
  let busy = false;
  async function invoke(args: string[], signal?: AbortSignal) {
    let stdout: string;
    try {
      ({ stdout } = await execFileAsync(binary, args, { signal, timeout: 600000, maxBuffer: 2 * 1024 * 1024 }));
    } catch (cause) {
      signal?.throwIfAborted();
      const raw = (cause as { stdout?: string }).stdout;
      let message = "本机音频转写失败，请检查系统语言模型是否可用";
      if (raw) {
        try {
          const result = JSON.parse(raw);
          if (typeof result.error === "string") message = result.error.slice(0, 500);
        } catch { /* 系统错误保留在 cause，不把原始进程输出作为结果。 */ }
      }
      throw new Error(message, { cause });
    }
    const value = JSON.parse(stdout) as { supported?: boolean; text?: string; error?: string };
    if (typeof value.error === "string" && value.supported !== false) throw new Error(value.error.slice(0, 500));
    return value;
  }
  return {
    async status(lang = "zh-CN") {
      const value = await invoke(["--status", lang], AbortSignal.timeout(15000));
      return { supported: value.supported === true, ...(value.error ? { reason: value.error } : {}) };
    },
    async transcribe(path, lang = "zh-CN", signal) {
      if (busy) throw Object.assign(new Error("已有音频正在转写，请稍后再试"), { status: 409 });
      busy = true;
      try {
        const value = await invoke([path, lang], signal);
        if (typeof value.text !== "string" || !value.text.trim()) throw new Error(value.error || "音频中未识别到文字");
        return value.text;
      } finally { busy = false; }
    },
  };
}

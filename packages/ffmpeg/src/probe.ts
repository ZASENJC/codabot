import { execFile } from "node:child_process";
import { relative } from "node:path";
import { inputRestrictions, resolveInputPath, validateProbeOptions } from "./arguments";
import type { Readable } from "node:stream";

export const probeSignalKey = Symbol("coda.ffmpeg.probeSignal");

type ProbeCommand = {
  _inputs: { source: string | Readable }[];
  _getFfprobePath(callback: (error: Error | null, path: string) => void): void;
  [probeSignalKey]?: AbortSignal;
};

function probeCancelledError() {
  return Object.assign(new Error("FFprobe 已取消"), { name: "AbortError", code: "CANCELLED", status: 409 });
}

function isAbortFailure(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const candidate = error as { name?: unknown; code?: unknown };
  return candidate.name === "AbortError" || candidate.code === "ABORT_ERR";
}

function resolveProbeSignal(...candidates: unknown[]): AbortSignal | undefined {
  const unique: AbortSignal[] = [];
  for (const candidate of candidates) {
    if (candidate instanceof AbortSignal && !unique.includes(candidate)) unique.push(candidate);
  }
  if (unique.length === 0) return undefined;
  return unique.length === 1 ? unique[0] : AbortSignal.any(unique);
}

export function executionEnvironment(): NodeJS.ProcessEnv {
  // FFREPORT 即使没有 -report 也会在启动时写日志，不能继承到媒体子进程。
  return Object.fromEntries(Object.entries(process.env).filter(([key]) => key.toUpperCase() !== "FFREPORT"));
}

/** 所有 ffprobe 重载共用同一只读参数边界；原生查询不经过 _getArguments。 */
export function probe(
  command: ProbeCommand,
  args: unknown[],
  resolvePath: (path: string) => string,
  cwd: string,
  root: string,
  signal?: AbortSignal,
): void {
  const callback = args.at(-1);
  if (typeof callback !== "function") throw new Error("FFprobe 查询需要回调函数");
  const config = args.length === 2 && args[0] && typeof args[0] === "object" && !Array.isArray(args[0])
    ? args[0] as { index?: number; options?: unknown; json?: boolean; signal?: unknown } : undefined;
  const effectiveSignal = resolveProbeSignal(signal, command[probeSignalKey], config?.signal);
  if (effectiveSignal?.aborted) {
    callback(probeCancelledError());
    return;
  }
  let options: string[];
  let source: string;
  try {
    const index = config?.index ?? (typeof args[0] === "number" ? args[0] : command._inputs.length - 1);
    options = validateProbeOptions(config?.options ?? (Array.isArray(args[0]) ? args[0] : args.length === 3 ? args[1] : []));
    const input = command._inputs[index];
    if (!input || typeof input.source !== "string") throw new Error("FFprobe 必须使用工作区内的单个媒体文件");
    source = resolveInputPath(input.source, resolvePath, root);
    if (/[%?*\[\]{}]/.test(relative(root, source))) throw new Error("FFprobe 不接受文件序列或 glob 通配符，请选择单个文件");
  } catch (error) {
    callback(error);
    return;
  }
  command._getFfprobePath((error, path) => {
    if (effectiveSignal?.aborted) { callback(probeCancelledError()); return; }
    if (error || !path) { callback(error ?? new Error("未找到 FFprobe")); return; }
    try {
      source = resolvePath(source);
      execFile(path, ["-show_streams", "-show_format", ...options, "-of", "json", ...inputRestrictions, source], {
        cwd, env: executionEnvironment(), windowsHide: true, maxBuffer: 64 * 1024 * 1024,
        ...(effectiveSignal ? { signal: effectiveSignal } : {}),
      }, (failure, stdout, stderr) => {
        if (failure) {
          if (effectiveSignal?.aborted || isAbortFailure(failure)) {
            callback(probeCancelledError());
            return;
          }
          callback(new Error(`FFprobe 查询失败：${stderr || failure.message}`, { cause: failure }));
          return;
        }
        if (effectiveSignal?.aborted) { callback(probeCancelledError()); return; }
        let data: Record<string, unknown>;
        try {
          const parsed: unknown = JSON.parse(stdout);
          if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) throw new Error("FFprobe 返回的数据无效");
          data = parsed as Record<string, unknown>;
        } catch (parseError) {
          callback(parseError);
          return;
        }
        callback(null, { streams: [], format: {}, chapters: [], ...data });
      });
    } catch (spawnError) {
      callback(effectiveSignal?.aborted || isAbortFailure(spawnError) ? probeCancelledError() : spawnError);
    }
  });
}

import { lstatSync, readdirSync, realpathSync, type Stats } from "@coda/file";
import type { HostInput } from "@coda/contracts/hostApi";
import type { BrowserFfmpegRequest } from "@coda/ffmpeg";
import { chainMethods, executeRemoteFfmpeg, queryMethods, runMethods } from "@coda/ffmpeg/remote";
import type { AsrCallRequest, AsrHandler } from "@coda/host/asrBridge";
import type { FfmpegCallRequest, FfmpegHandler } from "@coda/host/ffmpegBridge";
import { isWithin } from "@coda/server-kit/files";
import { extname, join } from "node:path";
import { transcribe } from "@/utils/audioTranscription";
import { createWorkspaceFfmpeg } from "@/utils/ffmpeg";
import { withWorkspaceFileLock } from "@/utils/workspace/locks";

export type FileRoot = HostInput<"ffmpeg">["inputs"][number]["root"];
export type ScopedPath = HostInput<"ffmpeg">["inputs"][number];
export type FsRoots = Partial<Record<FileRoot, string>>;

export interface FfmpegCapabilityOptions {
  fsRoots: FsRoots;
  restricted?: boolean;
}

export interface AsrCapabilityOptions {
  fsRoots: FsRoots;
  restricted?: boolean;
}

interface ParsedStep {
  method: string;
  args: unknown[];
  undefinedArgs?: number[];
}

type FilterSpecObject = {
  filter: string;
  options?: unknown;
  inputs?: unknown;
  outputs?: unknown;
};

const maxRelativePathLength = 4096;
const maxProbeArgs = 256;
const maxFfmpegSteps = 128;
const maxAsrInputBytes = 100 * 1024 * 1024;

const allowedAudioExtensions = new Set([
  ".wav", ".mp3", ".m4a", ".aac", ".aif", ".aiff", ".caf", ".flac", ".ogg", ".opus", ".webm",
]);

const chainMethodSet = new Set<string>(chainMethods);
const queryMethodSet = new Set<string>(queryMethods);
const runMethodSet = new Set<string>(runMethods);
const inputPathMethods = new Set(["input", "addInput", "mergeAdd"]);
const outputPathMethods = new Set(["output", "addOutput", "save", "saveToFile", "mergeToFile", "concat", "concatenate"]);
const concatTempDirMethods = new Set(["mergeToFile", "concat", "concatenate"]);
const screenshotMethods = new Set(["takeScreenshots", "thumbnail", "thumbnails", "screenshot", "screenshots"]);
const filterMethods = new Set([
  "filterGraph", "complexFilter",
  "withVideoFilter", "withVideoFilters", "videoFilter", "videoFilters",
  "withAudioFilter", "withAudioFilters", "audioFilter", "audioFilters",
]);
const optionMethods = new Set([
  "addInputOption", "addInputOptions", "withInputOption", "withInputOptions", "inputOption", "inputOptions",
  "addOutputOption", "addOutputOptions", "addOption", "addOptions",
  "withOutputOption", "withOutputOptions", "withOption", "withOptions", "outputOption", "outputOptions",
]);
const filterOptionNames = new Set(["vf", "af", "filter", "filter_complex", "lavfi"]);

function createError(message: string, status: number, code: string) {
  return Object.assign(new Error(message), { status, code });
}

const forbidden = (message = "禁止访问该路径或能力") => createError(message, 403, "FORBIDDEN");
const invalidInput = (message: string) => createError(message, 400, "INVALID_INPUT");
const notFound = (message = "目标文件不存在") => createError(message, 404, "ENOENT");
const cancelledError = (message = "操作已取消") => Object.assign(createError(message, 409, "CANCELLED"), { name: "AbortError" });

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function hasControlChar(value: string): boolean {
  return /[\x00-\x1f\x7f]/.test(value);
}

function hasGlobChar(value: string): boolean {
  return /[*?[\]{}]/.test(value);
}

function escapeRegex(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function isValidNumberedSequence(normalized: string): boolean {
  const slashIndex = normalized.lastIndexOf("/");
  if (slashIndex >= 0 && normalized.slice(0, slashIndex).includes("%")) return false;
  const name = slashIndex >= 0 ? normalized.slice(slashIndex + 1) : normalized;
  if (!/%(?:0?[1-9]\d*)?d/.test(name)) return false;
  return !name.replace(/%(?:0?[1-9]\d*)?d/g, "").includes("%");
}

function buildSequenceMatcher(name: string): RegExp {
  const pattern = name.split(/%(?:0?[1-9]\d*)?d/).map(escapeRegex).join("-?[0-9]+");
  return new RegExp(`^${pattern}$`);
}

function buildScreenshotFilenameMatcher(filename?: string): RegExp {
  if (!filename) return /^tn(?:_.*)?\.png$/i;
  if (filename.includes("%")) {
    const ext = extname(filename);
    const pattern = filename.split(/%[0-9]*[a-zA-Z]/).map(escapeRegex).join(".*");
    return new RegExp(`^${pattern}${ext ? "" : "(?:\\.png)?"}$`, "i");
  }
  const ext = extname(filename);
  if (ext) {
    const stem = filename.slice(0, -ext.length);
    return new RegExp(`^${escapeRegex(stem)}(?:_.*)?${escapeRegex(ext)}$`, "i");
  }
  return new RegExp(`^${escapeRegex(filename)}(?:_.*)?(?:\\.png)?$`, "i");
}

function resolveAuthorizedRoot(fsRoots: FsRoots, root: FileRoot): string {
  const rawRoot = fsRoots[root];
  if (typeof rawRoot !== "string" || !rawRoot.trim()) {
    throw forbidden("未授权访问该文件系统根目录");
  }
  let rootReal: string;
  try {
    rootReal = realpathSync(rawRoot);
  } catch {
    throw forbidden("授权根目录不存在或不可访问");
  }
  const stats = lstatSync(rootReal, { throwIfNoEntry: false });
  if (!stats || !stats.isDirectory()) {
    throw forbidden("授权根目录必须是有效目录");
  }
  return rootReal;
}

function normalizeRelativePath(raw: unknown, allowEmpty: boolean): string {
  if (typeof raw !== "string" || raw.length > maxRelativePathLength || hasControlChar(raw)) {
    throw invalidInput("相对路径无效");
  }
  if (raw.startsWith("/") || raw.includes("\\") || raw.includes(":")) {
    throw invalidInput("路径必须为工作区内相对路径");
  }
  if (raw === "") {
    if (allowEmpty) return "";
    throw invalidInput("路径不能为空");
  }
  const segments = raw.split("/");
  for (const segment of segments) {
    if (segment === "" || segment === "." || segment === "..") {
      throw invalidInput("路径不能包含空段、. 或 ..");
    }
  }
  return segments.join("/");
}

function walkSegmentsNoSymlink(rootReal: string, normalized: string): { absPath: string; stats?: Stats } {
  if (normalized === "") {
    return { absPath: rootReal, stats: lstatSync(rootReal) };
  }
  const segments = normalized.split("/");
  let current = rootReal;
  let lastStats: Stats | undefined;
  for (let index = 0; index < segments.length; index++) {
    const next = join(current, segments[index]!);
    if (!isWithin(rootReal, next)) {
      throw forbidden("目标路径超出授权根目录边界");
    }
    const info = lstatSync(next, { throwIfNoEntry: false });
    if (!info) {
      const absPath = join(rootReal, ...segments);
      if (!isWithin(rootReal, absPath)) {
        throw forbidden("目标路径超出授权根目录边界");
      }
      return { absPath, stats: undefined };
    }
    if (info.isSymbolicLink()) {
      throw forbidden("禁止通过符号链接访问文件");
    }
    if (index < segments.length - 1 && !info.isDirectory()) {
      throw invalidInput("路径中间段必须是目录");
    }
    current = next;
    lastStats = info;
  }
  return { absPath: current, stats: lastStats };
}

function resolveReadableFile(rootReal: string, normalized: string): { absPath: string; stats: Stats } {
  if (!normalized) throw invalidInput("读取目标路径不能为空");
  const { absPath, stats } = walkSegmentsNoSymlink(rootReal, normalized);
  if (!stats) throw notFound("目标文件不存在");
  if (!stats.isFile()) throw invalidInput("目标路径必须是普通文件");
  return { absPath, stats };
}

function resolveReadableInput(rootReal: string, normalized: string): string {
  if (hasGlobChar(normalized)) throw invalidInput("输入路径不支持 glob 通配符");
  if (!normalized.includes("%")) {
    return resolveReadableFile(rootReal, normalized).absPath;
  }
  if (!isValidNumberedSequence(normalized)) {
    throw invalidInput("输入文件序列仅支持文件名中的 %d 或 %0Nd 占位符");
  }
  const slashIndex = normalized.lastIndexOf("/");
  const parentRel = slashIndex >= 0 ? normalized.slice(0, slashIndex) : "";
  const baseName = slashIndex >= 0 ? normalized.slice(slashIndex + 1) : normalized;
  const { absPath: parentAbs, stats: parentStats } = walkSegmentsNoSymlink(rootReal, parentRel);
  if (!parentStats) throw notFound("输入序列父目录不存在");
  if (!parentStats.isDirectory()) throw invalidInput("输入序列父路径必须是目录");
  const matcher = buildSequenceMatcher(baseName);
  for (const entry of readdirSync(parentAbs)) {
    if (!matcher.test(entry)) continue;
    const entryPath = join(parentAbs, entry);
    if (!isWithin(rootReal, entryPath)) throw forbidden("输入序列命中越界路径");
    const info = lstatSync(entryPath, { throwIfNoEntry: false });
    if (!info) continue;
    if (info.isSymbolicLink()) throw forbidden("输入序列命中符号链接");
    if (!info.isFile()) throw invalidInput("输入序列命中非普通文件");
  }
  return join(parentAbs, baseName);
}

function resolveWritableFile(rootReal: string, normalized: string): { absPath: string; lockPath: string } {
  if (!normalized) throw invalidInput("文件输出路径不能为空");
  if (hasGlobChar(normalized)) throw invalidInput("输出路径不支持 glob 通配符");
  if (normalized.includes("%")) {
    if (!isValidNumberedSequence(normalized)) {
      throw invalidInput("输出文件序列仅支持文件名中的 %d 或 %0Nd 占位符");
    }
    const slashIndex = normalized.lastIndexOf("/");
    const parentRel = slashIndex >= 0 ? normalized.slice(0, slashIndex) : "";
    const baseName = slashIndex >= 0 ? normalized.slice(slashIndex + 1) : normalized;
    const { absPath: parentAbs, stats: parentStats } = walkSegmentsNoSymlink(rootReal, parentRel);
    if (parentStats) {
      if (!parentStats.isDirectory()) throw invalidInput("输出序列父路径必须是目录");
      const matcher = buildSequenceMatcher(baseName);
      for (const entry of readdirSync(parentAbs)) {
        if (!matcher.test(entry)) continue;
        const entryPath = join(parentAbs, entry);
        if (!isWithin(rootReal, entryPath)) throw forbidden("输出序列命中越界路径");
        const info = lstatSync(entryPath, { throwIfNoEntry: false });
        if (!info) continue;
        if (info.isSymbolicLink()) throw forbidden("输出序列命中符号链接");
        if (info.isDirectory()) throw invalidInput("输出序列命中目录");
      }
    }
    return { absPath: join(parentAbs, baseName), lockPath: parentAbs };
  }
  const { absPath, stats } = walkSegmentsNoSymlink(rootReal, normalized);
  if (stats) {
    if (stats.isDirectory()) throw invalidInput("输出文件目标不能是目录");
    if (!stats.isFile()) throw invalidInput("输出文件目标必须是普通文件");
  }
  return { absPath, lockPath: absPath };
}

function resolveDirectoryTarget(rootReal: string, normalized: string, mustExist: boolean): { absPath: string; exists: boolean } {
  if (hasGlobChar(normalized) || normalized.includes("%")) {
    throw invalidInput("目录路径不支持通配符或序列占位符");
  }
  const { absPath, stats } = walkSegmentsNoSymlink(rootReal, normalized);
  if (stats) {
    if (!stats.isDirectory()) throw invalidInput("目录目标不是有效目录");
    return { absPath, exists: true };
  }
  if (mustExist) throw notFound("目标目录不存在");
  return { absPath, exists: false };
}

function verifyScreenshotDirectoryEntries(rootReal: string, folderAbs: string, filename?: string): void {
  const matcher = buildScreenshotFilenameMatcher(filename);
  for (const entry of readdirSync(folderAbs)) {
    if (!matcher.test(entry)) continue;
    const entryPath = join(folderAbs, entry);
    if (!isWithin(rootReal, entryPath)) throw forbidden("截图输出目标越界");
    const info = lstatSync(entryPath, { throwIfNoEntry: false });
    if (!info) continue;
    if (info.isSymbolicLink()) throw forbidden("截图输出目录命中符号链接");
    if (info.isDirectory()) throw invalidInput("截图输出目标命中目录");
  }
}

function resolveSingleRoot(inputs: ScopedPath[], outputs: ScopedPath[]): FileRoot {
  let unique: FileRoot | undefined;
  for (const item of [...inputs, ...outputs]) {
    if (unique === undefined) {
      unique = item.root;
    } else if (unique !== item.root) {
      throw invalidInput("FFmpeg 输入与输出不能混用不同的文件系统根目录");
    }
  }
  return unique ?? "workspace";
}

function parseStep(raw: unknown, allowedPrimary: ReadonlySet<string>, allowedSecondary?: ReadonlySet<string>): ParsedStep {
  if (!isPlainRecord(raw)) throw invalidInput("FFmpeg 步骤必须是对象");
  for (const key of Object.keys(raw)) {
    if (key !== "method" && key !== "args" && key !== "undefinedArgs") {
      throw invalidInput(`FFmpeg 步骤包含未知字段：${key}`);
    }
  }
  if (typeof raw.method !== "string" || (!allowedPrimary.has(raw.method) && !allowedSecondary?.has(raw.method))) {
    throw invalidInput("不支持的 FFmpeg 方法");
  }
  if (!Array.isArray(raw.args)) throw invalidInput("FFmpeg 步骤参数必须是数组");
  const args = [...raw.args];
  let undefinedArgs: number[] | undefined;
  if (raw.undefinedArgs !== undefined) {
    if (!Array.isArray(raw.undefinedArgs)) throw invalidInput("FFmpeg undefinedArgs 必须是整数数组");
    undefinedArgs = [];
    for (const idx of raw.undefinedArgs) {
      if (typeof idx !== "number" || !Number.isInteger(idx) || idx < 0 || idx >= args.length) {
        throw invalidInput("FFmpeg undefinedArgs 索引越界");
      }
      undefinedArgs.push(idx);
      args[idx] = undefined;
    }
  }
  return { method: raw.method, args, ...(undefinedArgs ? { undefinedArgs } : {}) };
}

function validateEndOptionObject(value: unknown): Record<string, unknown> {
  if (!isPlainRecord(value)) throw invalidInput("输出附加选项必须是对象");
  const out: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value)) {
    if (key !== "end" || typeof item !== "boolean") {
      throw invalidInput("输出附加选项只允许 boolean 类型的 end 字段");
    }
    out[key] = item;
  }
  return out;
}

function resolveAuthorizedFilterInput(rawPath: unknown, inputMap: ReadonlyMap<string, string>): string {
  const norm = normalizeRelativePath(rawPath, false);
  if (norm.includes("%") || !inputMap.has(norm)) {
    throw invalidInput("滤镜引用的文件必须在已授权的 inputs 中");
  }
  return norm;
}

function rewriteFilterOptionsString(filterName: string, options: string, inputMap: ReadonlyMap<string, string>): string {
  if (filterName !== "drawtext" && filterName !== "subtitles" && filterName !== "ass") {
    return options;
  }
  return options.split(":").map((part, index) => {
    const equal = part.indexOf("=");
    if (filterName === "drawtext") {
      if (equal < 0) throw invalidInput("FFmpeg drawtext 滤镜必须使用命名参数");
      const key = part.slice(0, equal);
      if (key === "textfile") {
        const trustedRel = resolveAuthorizedFilterInput(part.slice(equal + 1), inputMap);
        return `textfile=${trustedRel}`;
      }
      return part;
    }
    if (equal < 0) {
      if (index === 0) return resolveAuthorizedFilterInput(part, inputMap);
      return part;
    }
    const key = part.slice(0, equal);
    if (key === "filename" || key === "f") {
      const trustedRel = resolveAuthorizedFilterInput(part.slice(equal + 1), inputMap);
      return `${key}=${trustedRel}`;
    }
    return part;
  }).join(":");
}

function rewriteFilterGraphString(graph: string, inputMap: ReadonlyMap<string, string>): string {
  if (!graph || /['"\\\x00-\x1f]/.test(graph)) {
    throw invalidInput("FFmpeg 滤镜图包含不支持的引号、转义或控制字符");
  }
  return graph.split(/([;,])/).map(part => {
    if (part === ";" || part === ",") return part;
    const match = part.trim().match(/^((?:\[[\w:.?+-]+\])*)([a-zA-Z][\w]*)(?:@([\w]+))?(?:=([^\[\]]*))?((?:\[[\w:.?+-]+\])*)$/);
    if (!match) throw invalidInput("FFmpeg 滤镜图语法无法解析");
    const [, inputs, name, id, options, outputs] = match;
    if (options === undefined) return part;
    const rewritten = rewriteFilterOptionsString(name!, options, inputMap);
    return `${inputs}${name}${id ? `@${id}` : ""}=${rewritten}${outputs}`;
  }).join("");
}

function rewriteFilterSpecObject(spec: FilterSpecObject, inputMap: ReadonlyMap<string, string>): FilterSpecObject {
  const name = spec.filter;
  const cloned: FilterSpecObject = { ...spec };
  if ((name !== "drawtext" && name !== "subtitles" && name !== "ass") || spec.options === undefined) {
    return cloned;
  }
  const options = spec.options;
  if (typeof options === "string") {
    cloned.options = rewriteFilterOptionsString(name, options, inputMap);
    return cloned;
  }
  if (Array.isArray(options)) {
    cloned.options = options.map((entry, index) => {
      if (typeof entry !== "string") return entry;
      const equal = entry.indexOf("=");
      if (name === "drawtext") {
        if (equal >= 0 && entry.slice(0, equal) === "textfile") {
          return `textfile=${resolveAuthorizedFilterInput(entry.slice(equal + 1), inputMap)}`;
        }
        return entry;
      }
      if (equal < 0 && index === 0) {
        return resolveAuthorizedFilterInput(entry, inputMap);
      }
      if (equal >= 0) {
        const key = entry.slice(0, equal);
        if (key === "filename" || key === "f") {
          return `${key}=${resolveAuthorizedFilterInput(entry.slice(equal + 1), inputMap)}`;
        }
      }
      return entry;
    });
    return cloned;
  }
  if (isPlainRecord(options)) {
    const rewrittenOptions: Record<string, unknown> = { ...options };
    if (name === "drawtext" && rewrittenOptions.textfile !== undefined) {
      rewrittenOptions.textfile = resolveAuthorizedFilterInput(rewrittenOptions.textfile, inputMap);
    }
    if (name === "subtitles" || name === "ass") {
      if (rewrittenOptions.filename !== undefined) {
        rewrittenOptions.filename = resolveAuthorizedFilterInput(rewrittenOptions.filename, inputMap);
      }
      if (rewrittenOptions.f !== undefined) {
        rewrittenOptions.f = resolveAuthorizedFilterInput(rewrittenOptions.f, inputMap);
      }
    }
    cloned.options = rewrittenOptions;
  }
  return cloned;
}

function rewriteFilterValue(value: unknown, inputMap: ReadonlyMap<string, string>): unknown {
  if (typeof value === "string") return rewriteFilterGraphString(value, inputMap);
  if (Array.isArray(value)) return value.map(item => rewriteFilterValue(item, inputMap));
  if (isPlainRecord(value) && typeof value.filter === "string") {
    return rewriteFilterSpecObject(value as FilterSpecObject, inputMap);
  }
  return value;
}

function isFilterOptionFlag(flag: string): boolean {
  const match = flag.match(/^-([a-zA-Z_][a-zA-Z0-9_]*)(?::(?:[vasdtu]|\d+)(?::\d+)?)?$/);
  return Boolean(match && filterOptionNames.has(match[1]!));
}

function rewriteOptionList(items: unknown[], inputMap: ReadonlyMap<string, string>): unknown[] {
  const result: unknown[] = [];
  let expectFilterValue = false;
  for (const item of items) {
    if (typeof item !== "string") {
      expectFilterValue = false;
      result.push(item);
      continue;
    }
    if (expectFilterValue) {
      expectFilterValue = false;
      result.push(rewriteFilterGraphString(item, inputMap));
      continue;
    }
    const spaceIndex = item.indexOf(" ");
    if (spaceIndex > 0) {
      const flag = item.slice(0, spaceIndex);
      const rest = item.slice(spaceIndex + 1).trim();
      if (isFilterOptionFlag(flag)) {
        result.push(`${flag} ${rewriteFilterGraphString(rest, inputMap)}`);
        continue;
      }
    }
    if (isFilterOptionFlag(item)) {
      expectFilterValue = true;
    }
    result.push(item);
  }
  return result;
}

function rewriteOptionArgs(args: unknown[], inputMap: ReadonlyMap<string, string>): unknown[] {
  if (args.length === 1 && Array.isArray(args[0])) {
    return [rewriteOptionList(args[0], inputMap)];
  }
  return rewriteOptionList(args, inputMap);
}

function validateAndRewriteFfmpegOptions(
  raw: unknown,
  rootReal: string,
  inputMap: ReadonlyMap<string, string>,
): BrowserFfmpegRequest["options"] {
  if (!isPlainRecord(raw)) throw invalidInput("ffmpegOptions 必须是对象");
  const result: BrowserFfmpegRequest["options"] = {};
  for (const [key, value] of Object.entries(raw)) {
    switch (key) {
      case "source": {
        const norm = normalizeRelativePath(value, false);
        const trusted = inputMap.get(norm);
        if (!trusted) throw invalidInput("ffmpegOptions.source 必须在已授权的 inputs 中");
        result.source = trusted;
        break;
      }
      case "cwd": {
        const norm = normalizeRelativePath(value, true);
        const { absPath } = resolveDirectoryTarget(rootReal, norm, true);
        result.cwd = absPath;
        break;
      }
      case "niceness":
      case "priority": {
        if (typeof value !== "number" || !Number.isFinite(value) || value < -20 || value > 20) {
          throw invalidInput(`ffmpegOptions.${key} 必须在 [-20, 20] 范围内`);
        }
        result[key] = value;
        break;
      }
      case "stdoutLines": {
        if (typeof value !== "number" || !Number.isFinite(value) || value < 0 || value > 100_000) {
          throw invalidInput("ffmpegOptions.stdoutLines 超出允许范围");
        }
        result.stdoutLines = value;
        break;
      }
      case "timeout": {
        if (typeof value !== "number" || !Number.isFinite(value) || value < 0 || value > 3600) {
          throw invalidInput("ffmpegOptions.timeout 超出允许范围");
        }
        result.timeout = value;
        break;
      }
      default:
        throw invalidInput(`ffmpegOptions 包含未允许的字段：${key}`);
    }
  }
  return result;
}

function normalizeFfmpegError(error: unknown, signal: AbortSignal): Error {
  if (signal.aborted) return cancelledError("FFmpeg 已取消");
  const record = (error && typeof error === "object" ? error : {}) as {
    name?: unknown;
    code?: unknown;
    status?: unknown;
    message?: unknown;
  };
  const name = typeof record.name === "string" ? record.name : "";
  const code = typeof record.code === "string" ? record.code : "";
  const message = typeof record.message === "string" && record.message ? record.message : "FFmpeg 执行失败";
  if (name === "AbortError" || code === "ABORT_ERR" || code === "CANCELLED") {
    return cancelledError(message);
  }
  if (code === "FFMPEG_REQUIRED" || name === "FfmpegRequiredError" || /cannot find (?:ffmpeg|ffprobe)|未找到 ffprobe/i.test(message)) {
    return createError(message, 424, "FFMPEG_REQUIRED");
  }
  if (typeof record.status === "number" && Number.isInteger(record.status) && record.status >= 400 && record.status <= 599) {
    return error instanceof Error ? error : createError(message, record.status, code || "FFMPEG_ERROR");
  }
  if (
    /^(?:FFmpeg|FFprobe)\s/.test(message)
    && /(?:不允许|无效|不支持|未登记|不能|必须|缺少|语法|不可用|需要回调函数|超出)/.test(message)
  ) {
    return invalidInput(message);
  }
  return createError(message, 500, "FFMPEG_ERROR");
}

function validateScreenshotFilename(raw: unknown): string {
  if (
    typeof raw !== "string"
    || raw.length === 0
    || raw.length > 255
    || hasControlChar(raw)
    || raw.includes("/")
    || raw.includes("\\")
    || raw.includes(":")
    || raw.includes("..")
    || hasGlobChar(raw)
  ) {
    throw invalidInput("截图 filename 必须是安全纯文件名");
  }
  return raw;
}

async function handleProbe(request: FfmpegCallRequest, fsRoots: FsRoots, signal: AbortSignal): Promise<unknown> {
  if (request.inputs.length !== 1 || request.outputs.length !== 0) {
    throw invalidInput("FFprobe 仅接受单个输入且不允许输出");
  }
  for (const key of Object.keys(request.options)) {
    if (key !== "probeArgs") {
      throw invalidInput("FFprobe options 仅允许 probeArgs");
    }
  }
  let probeArgs: string[] = [];
  if (request.options.probeArgs !== undefined) {
    const rawArgs = request.options.probeArgs;
    if (
      !Array.isArray(rawArgs)
      || rawArgs.length > maxProbeArgs
      || rawArgs.some(item => typeof item !== "string" || hasControlChar(item))
    ) {
      throw invalidInput("FFprobe probeArgs 必须是长度不超过 256 的字符串数组");
    }
    probeArgs = [...rawArgs];
  }
  const source = request.inputs[0]!;
  const rootReal = resolveAuthorizedRoot(fsRoots, source.root);
  const norm = normalizeRelativePath(source.relative, false);
  if (hasGlobChar(norm) || norm.includes("%")) {
    throw invalidInput("FFprobe 不支持通配符或序列路径");
  }
  const { absPath } = resolveReadableFile(rootReal, norm);

  signal.throwIfAborted();
  const factory = await createWorkspaceFfmpeg(rootReal, signal);
  return await new Promise<unknown>((resolvePromise, rejectPromise) => {
    try {
      (factory.ffprobe as unknown as (
        file: string,
        config: { options: string[]; signal: AbortSignal },
        callback: (err: unknown, data: unknown) => void,
      ) => void)(absPath, { options: probeArgs, signal }, (err, data) => {
        if (err) {
          rejectPromise(normalizeFfmpegError(err, signal));
          return;
        }
        if (signal.aborted) {
          rejectPromise(cancelledError("FFprobe 已取消"));
          return;
        }
        resolvePromise(data ?? null);
      });
    } catch (err) {
      rejectPromise(normalizeFfmpegError(err, signal));
    }
  });
}

async function handleRun(request: FfmpegCallRequest, fsRoots: FsRoots, signal: AbortSignal): Promise<unknown> {
  for (const key of Object.keys(request.options)) {
    if (key !== "ffmpegOptions" && key !== "steps" && key !== "operation") {
      throw invalidInput("FFmpeg run options 仅允许 ffmpegOptions、steps 与 operation");
    }
  }
  if (!Array.isArray(request.options.steps)) {
    throw invalidInput("FFmpeg run 必须提供 steps 数组");
  }
  if (request.options.steps.length > maxFfmpegSteps) {
    throw invalidInput("FFmpeg steps 数量不能超过 128");
  }

  const singleRoot = resolveSingleRoot(request.inputs, request.outputs);
  const rootReal = resolveAuthorizedRoot(fsRoots, singleRoot);

  const parsedSteps = request.options.steps.map(step => parseStep(step, chainMethodSet));
  const parsedOp = request.options.operation !== undefined
    ? parseStep(request.options.operation, runMethodSet, queryMethodSet)
    : { method: "run", args: [] };

  const inputMap = new Map<string, string>();
  for (const item of request.inputs) {
    const norm = normalizeRelativePath(item.relative, false);
    const absPath = resolveReadableInput(rootReal, norm);
    inputMap.set(norm, absPath);
  }

  const outputRelSet = new Set<string>();
  for (const item of request.outputs) {
    const norm = normalizeRelativePath(item.relative, true);
    if (hasGlobChar(norm)) throw invalidInput("FFmpeg 输出路径不支持通配符");
    if (norm.includes("%") && !isValidNumberedSequence(norm)) {
      throw invalidInput("FFmpeg 输出文件序列仅支持文件名中的 %d 或 %0Nd 占位符");
    }
    outputRelSet.add(norm);
  }

  const rewrittenOptions = request.options.ffmpegOptions !== undefined
    ? validateAndRewriteFfmpegOptions(request.options.ffmpegOptions, rootReal, inputMap)
    : {};

  const lockPathSet = new Set<string>();
  const validatedOutputs = new Set<string>();
  let hasOutputStep = false;

  const rewrittenSteps = parsedSteps.map(step => {
    const args = [...step.args];
    if (inputPathMethods.has(step.method)) {
      if (args.length > 1 && args.slice(1).some(value => value !== undefined && value !== null)) {
        throw invalidInput("FFmpeg 输入步骤只接受单个文件路径");
      }
      const norm = normalizeRelativePath(args[0], false);
      const trusted = inputMap.get(norm);
      if (!trusted) throw invalidInput("FFmpeg 输入步骤路径必须在已授权的 inputs 中");
      args[0] = trusted;
    } else if (outputPathMethods.has(step.method)) {
      hasOutputStep = true;
      if (args.length > 2) throw invalidInput("FFmpeg 输出步骤参数过多");
      const norm = normalizeRelativePath(args[0], false);
      if (!outputRelSet.has(norm)) throw invalidInput("FFmpeg 输出步骤路径必须在已授权的 outputs 中");
      const { absPath, lockPath } = resolveWritableFile(rootReal, norm);
      validatedOutputs.add(norm);
      lockPathSet.add(lockPath);
      args[0] = absPath;
      if (args[1] !== undefined && args[1] !== null) {
        args[1] = validateEndOptionObject(args[1]);
      }
    } else if (filterMethods.has(step.method)) {
      if (step.method === "filterGraph" || step.method === "complexFilter") {
        if (args.length > 0) args[0] = rewriteFilterValue(args[0], inputMap);
      } else {
        for (let index = 0; index < args.length; index++) {
          args[index] = rewriteFilterValue(args[index], inputMap);
        }
      }
    } else if (optionMethods.has(step.method)) {
      return { ...step, args: rewriteOptionArgs(args, inputMap) };
    }
    return { ...step, args };
  });

  const opArgs = [...parsedOp.args];
  let opUndefinedArgs = parsedOp.undefinedArgs ? [...parsedOp.undefinedArgs] : undefined;
  const clearOpUndefinedIndex = (index: number) => {
    if (!opUndefinedArgs) return;
    opUndefinedArgs = opUndefinedArgs.filter(item => item !== index);
    if (opUndefinedArgs.length === 0) opUndefinedArgs = undefined;
  };
  if (outputPathMethods.has(parsedOp.method)) {
    const norm = normalizeRelativePath(opArgs[0], false);
    if (!outputRelSet.has(norm)) throw invalidInput("FFmpeg 输出操作路径必须在已授权的 outputs 中");
    const { absPath, lockPath } = resolveWritableFile(rootReal, norm);
    validatedOutputs.add(norm);
    lockPathSet.add(lockPath);
    opArgs[0] = absPath;
    clearOpUndefinedIndex(0);
    if (concatTempDirMethods.has(parsedOp.method)) {
      if (opArgs.length > 2) throw invalidInput("FFmpeg concat 操作最多接受两个参数");
      if (opArgs[1] !== undefined && opArgs[1] !== null) {
        if (typeof opArgs[1] === "string") {
          const normTmp = normalizeRelativePath(opArgs[1], true);
          if (!outputRelSet.has(normTmp)) throw invalidInput("FFmpeg concat 暂存目录必须在已授权的 outputs 中");
          const { absPath: tmpAbs } = resolveDirectoryTarget(rootReal, normTmp, false);
          validatedOutputs.add(normTmp);
          lockPathSet.add(tmpAbs);
          opArgs[1] = tmpAbs;
          clearOpUndefinedIndex(1);
        } else if (isPlainRecord(opArgs[1])) {
          opArgs[1] = validateEndOptionObject(opArgs[1]);
        } else {
          throw invalidInput("FFmpeg concat 第二参数必须是目录路径或 { end?: boolean }");
        }
      }
    } else if (opArgs.length > 1 && opArgs.slice(1).some(value => value !== undefined && value !== null)) {
      throw invalidInput("FFmpeg 输出操作只接受单个路径参数");
    }
  } else if (screenshotMethods.has(parsedOp.method)) {
    if (opArgs.length > 2) throw invalidInput("FFmpeg 截图操作最多接受两个参数");
    let filename: string | undefined;
    let configFolderNorm: string | undefined;
    let argFolderNorm: string | undefined;

    if (opArgs[0] !== undefined && opArgs[0] !== null) {
      if (isPlainRecord(opArgs[0])) {
        const configCopy: Record<string, unknown> = { ...opArgs[0] };
        if (configCopy.filename !== undefined && configCopy.filename !== null) {
          filename = validateScreenshotFilename(configCopy.filename);
          configCopy.filename = filename;
        }
        if (configCopy.folder !== undefined && configCopy.folder !== null) {
          configFolderNorm = normalizeRelativePath(configCopy.folder, true);
        }
        opArgs[0] = configCopy;
      } else if (typeof opArgs[0] !== "number") {
        throw invalidInput("FFmpeg 截图第一参数必须是配置对象或数量");
      }
    }
    if (opArgs[1] !== undefined && opArgs[1] !== null) {
      argFolderNorm = normalizeRelativePath(opArgs[1], true);
    }

    const resolveScreenshotFolder = (normFolder: string) => {
      if (!outputRelSet.has(normFolder)) {
        throw invalidInput("FFmpeg 截图输出目录必须在已授权的 outputs 中");
      }
      const resolved = resolveDirectoryTarget(rootReal, normFolder, false);
      validatedOutputs.add(normFolder);
      lockPathSet.add(resolved.absPath);
      return resolved;
    };

    const effectiveFolderNorm = configFolderNorm ?? argFolderNorm ?? "";
    const effectiveFolder = resolveScreenshotFolder(effectiveFolderNorm);
    if (effectiveFolder.exists) {
      verifyScreenshotDirectoryEntries(rootReal, effectiveFolder.absPath, filename);
    }

    if (configFolderNorm !== undefined && isPlainRecord(opArgs[0])) {
      opArgs[0] = { ...opArgs[0], folder: effectiveFolder.absPath };
      clearOpUndefinedIndex(0);
    }
    if (argFolderNorm !== undefined) {
      const argFolder = argFolderNorm === effectiveFolderNorm ? effectiveFolder : resolveScreenshotFolder(argFolderNorm);
      opArgs[1] = argFolder.absPath;
      clearOpUndefinedIndex(1);
    } else if (configFolderNorm === undefined) {
      if (opArgs.length === 0) {
        opArgs.push({ count: 1, folder: effectiveFolder.absPath });
      } else if (isPlainRecord(opArgs[0])) {
        opArgs[0] = { ...opArgs[0], folder: effectiveFolder.absPath };
        clearOpUndefinedIndex(0);
      } else {
        opArgs[1] = effectiveFolder.absPath;
        clearOpUndefinedIndex(1);
      }
    }
  }

  for (const norm of outputRelSet) {
    if (validatedOutputs.has(norm)) continue;
    if (norm === "") {
      const { absPath } = resolveDirectoryTarget(rootReal, "", false);
      lockPathSet.add(absPath);
    } else {
      const { lockPath } = resolveWritableFile(rootReal, norm);
      lockPathSet.add(lockPath);
    }
  }

  const rewrittenOp = {
    method: parsedOp.method,
    args: opArgs,
    ...(opUndefinedArgs ? { undefinedArgs: opUndefinedArgs } : {}),
  };
  const isPureReadOnlyQuery = request.outputs.length === 0 && !hasOutputStep && queryMethodSet.has(rewrittenOp.method);
  const lockPaths = [...lockPathSet];
  if (!isPureReadOnlyQuery && lockPaths.length === 0) {
    throw invalidInput("写入型 FFmpeg 操作必须至少包含一个有效输出目标");
  }

  const executeRun = async (): Promise<unknown> => {
    signal.throwIfAborted();
    const factory = await createWorkspaceFfmpeg(rootReal, signal);
    let queryResult: unknown;
    let filenames: string[] | undefined;
    let codecData: unknown;
    let failure: unknown;

    const remoteRequest: BrowserFfmpegRequest = {
      directory: rootReal,
      requestId: `plugin-${Date.now()}`,
      options: rewrittenOptions,
      calls: rewrittenSteps,
      operation: rewrittenOp,
    };

    await executeRemoteFfmpeg(
      factory,
      remoteRequest,
      event => {
        if (event.event === "result") {
          queryResult = event.args[0];
        } else if (event.event === "filenames" && Array.isArray(event.args[0])) {
          filenames = event.args[0].map(String);
        } else if (event.event === "codecData") {
          codecData = event.args[0];
        } else if (event.event === "error" && failure === undefined) {
          failure = event.args[0];
        }
      },
      signal,
    );

    if (signal.aborted) throw cancelledError("FFmpeg 已取消");
    if (failure !== undefined) throw normalizeFfmpegError(failure, signal);
    if (queryMethodSet.has(rewrittenOp.method)) {
      return queryResult ?? null;
    }
    return {
      ok: true,
      ...(filenames ? { filenames } : {}),
      ...(codecData !== undefined ? { codecData } : {}),
    };
  };

  if (isPureReadOnlyQuery) {
    return await executeRun();
  }
  return await withWorkspaceFileLock(lockPaths, executeRun);
}

/** 受信 Bun 宿主侧的 C1 `ffmpeg` 能力执行器。 */
export function createFfmpegCapabilityHandler(options: FfmpegCapabilityOptions): FfmpegHandler {
  const fsRoots = { ...options.fsRoots };
  const restricted = options.restricted === true;

  return async (request: FfmpegCallRequest, signal: AbortSignal): Promise<unknown> => {
    signal.throwIfAborted();
    if (restricted) throw forbidden("当前宿主回合未开放 FFmpeg 能力");
    if (request.operation === "probe") {
      return await handleProbe(request, fsRoots, signal);
    }
    if (request.operation === "run") {
      return await handleRun(request, fsRoots, signal);
    }
    throw invalidInput("不支持的 FFmpeg 操作类型");
  };
}

/** 受信 Bun 宿主侧的 C1 `asr` 能力执行器。 */
export function createAsrCapabilityHandler(options: AsrCapabilityOptions): AsrHandler {
  const fsRoots = { ...options.fsRoots };
  const restricted = options.restricted === true;

  return async (request: AsrCallRequest, signal: AbortSignal): Promise<{ text: string }> => {
    signal.throwIfAborted();
    if (restricted) throw forbidden("当前宿主回合未开放语音转写能力");

    const rootReal = resolveAuthorizedRoot(fsRoots, request.input.root);
    const norm = normalizeRelativePath(request.input.relative, false);
    if (hasGlobChar(norm) || norm.includes("%")) {
      throw invalidInput("音频路径不支持通配符或序列占位符");
    }
    const { absPath, stats } = resolveReadableFile(rootReal, norm);
    if (stats.size <= 0) {
      throw invalidInput("音频文件不能为空");
    }
    if (stats.size > maxAsrInputBytes) {
      throw createError("音频文件超过 100 MiB 大小限制", 413, "EFBIG");
    }
    const extension = extname(absPath).toLowerCase();
    if (!allowedAudioExtensions.has(extension)) {
      throw invalidInput("不支持的音频文件格式");
    }

    try {
      const text = await transcribe(absPath, request.lang ?? "zh-CN", signal);
      if (signal.aborted) throw cancelledError("语音转写已取消");
      return { text };
    } catch (error) {
      if (signal.aborted) throw cancelledError("语音转写已取消");
      const record = (error && typeof error === "object" ? error : {}) as { name?: unknown; code?: unknown };
      if (record.name === "AbortError" || record.code === "ABORT_ERR") {
        throw cancelledError("语音转写已取消");
      }
      throw error;
    }
  };
}

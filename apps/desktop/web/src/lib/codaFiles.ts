import axios from "axios";
import { botSharedDirectory, isBotStoreId } from "@coda/bot";
import { mentionAssetType } from "@coda/contracts/agent/mentionSources";
import { translate } from "@coda/i18n/vue";
import { toast } from "@/components/ui/toast";
import { writeClipboardText } from "./clipboard";
import { hostCapabilities } from "./host";
import useWorkspaceFiles from "./workspaceFiles";

export type DialogFileContext = {
  directory?: string;
  workspace?: string;
  storeId?: string;
};

export type ResolvedDialogFile = {
  directory: string;
  path: string;
  absolutePath: string;
  line?: number;
  endLine?: number;
  fallbackDirectory?: string;
  fallbackPath?: string;
};

export type ParsedMarkdownLink =
  | { kind: "external"; href: string }
  | { kind: "local"; path: string; line?: number; endLine?: number }
  | { kind: "hash"; href: string }
  | { kind: "unsafe" };

type LineRange = { line?: number; endLine?: number };

const windowsDrivePattern = /^[A-Za-z]:[\\/]/;
const uncNativePattern = /^\\\\([^\\/?*<>:"|]+)\\([^\\/?*<>:"|]+)(?:[\\/](.*))?$/;
const uncForwardPattern = /^\/\/([^\\/?*<>:"|]+)\/([^\\/?*<>:"|]+)(?:\/(.*))?$/;
const unsafeSchemePattern = /^(?:javascript|vbscript|data|blob):/i;
const externalSchemePattern = /^(?:https?:|mailto:)/i;
const anySchemePattern = /^[a-z][a-z\d+.-]*:/i;
const canonicalHomeRoots: Record<string, string> = {
  [botSharedDirectory.toLowerCase()]: botSharedDirectory,
  assets: "assets",
  skill: "skill",
  ".agent": ".agent",
};
const canonicalAssetFolders: Record<string, string> = {
  generated: "generated",
  chat: "chat",
  chatimages: "chatImages",
};

function separatorOf(baseDirectory: string): "/" | "\\" {
  return baseDirectory.includes("\\") || windowsDrivePattern.test(baseDirectory) || uncForwardPattern.test(baseDirectory) ? "\\" : "/";
}

function toForwardSlashes(value: string): string {
  return value.replaceAll("\\", "/");
}

function trimTrailingSlashes(value: string): string {
  const forward = toForwardSlashes(value);
  if (forward === "/") return "/";
  if (/^[A-Za-z]:\/+$/.test(forward)) return `${forward.slice(0, 2)}/`;
  const unc = uncForwardPattern.exec(forward);
  if (unc && !unc[3]?.replace(/\/+$/, "")) return `//${unc[1]}/${unc[2]}`;
  return forward.replace(/\/+$/, "");
}

function formatNativePath(forwardPath: string, referenceDir: string): string {
  const sep = separatorOf(referenceDir);
  return sep === "\\" ? forwardPath.replaceAll("/", "\\") : forwardPath;
}

export function joinNativePath(baseDirectory: string, relativePath: string): string {
  const cleanBase = trimTrailingSlashes(baseDirectory);
  const cleanRel = toForwardSlashes(relativePath).replace(/^\/+/, "");
  if (!cleanRel) return formatNativePath(cleanBase, baseDirectory);
  const joined = cleanBase.endsWith("/") ? `${cleanBase}${cleanRel}` : `${cleanBase}/${cleanRel}`;
  return formatNativePath(joined, baseDirectory);
}

function normalizeRelativeSegments(rawPath: string): string | undefined {
  const parts = toForwardSlashes(rawPath).split("/");
  const stack: string[] = [];
  for (const part of parts) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (!stack.length) return undefined;
      stack.pop();
      continue;
    }
    stack.push(part);
  }
  return stack.length ? stack.join("/") : undefined;
}

function foldSegments(rawSegments: string): string[] | undefined {
  const stack: string[] = [];
  for (const part of toForwardSlashes(rawSegments).split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (!stack.length) return undefined;
      stack.pop();
      continue;
    }
    stack.push(part);
  }
  return stack;
}

function normalizeAbsoluteForward(rawTarget: string): string | undefined {
  const unc = uncNativePattern.exec(rawTarget) ?? uncForwardPattern.exec(rawTarget);
  if (unc?.[1] && unc[2]) {
    const stack = foldSegments(unc[3] ?? "");
    if (!stack) return undefined;
    return stack.length ? `//${unc[1]}/${unc[2]}/${stack.join("/")}` : `//${unc[1]}/${unc[2]}`;
  }
  const forward = toForwardSlashes(rawTarget);
  if (/^[A-Za-z]:(?:\/|$)/.test(forward)) {
    const stack = foldSegments(forward.slice(2));
    if (!stack) return undefined;
    return stack.length ? `${forward.slice(0, 2)}/${stack.join("/")}` : `${forward.slice(0, 2)}/`;
  }
  if (forward.startsWith("/")) {
    const stack = foldSegments(forward);
    if (!stack) return undefined;
    return stack.length ? `/${stack.join("/")}` : "/";
  }
  return undefined;
}

function canonicalizeHomePath(cleanPath: string): string {
  const parts = cleanPath.split("/");
  const first = parts[0] ?? "";
  const mappedRoot = canonicalHomeRoots[first.toLowerCase()];
  if (mappedRoot) {
    parts[0] = mappedRoot;
    if (mappedRoot === "assets" && parts[1]) {
      const mappedSub = canonicalAssetFolders[parts[1].toLowerCase()];
      if (mappedSub) parts[1] = mappedSub;
    }
  } else if (isBotStoreId(first)) {
    parts[0] = first.toLowerCase();
  }
  return parts.join("/");
}

function stripWindowsPathWrappers(value: string): string {
  const uncExtended = /^\\\\\?\\UNC\\(.+)$/i.exec(value);
  if (uncExtended?.[1]) return `\\\\${uncExtended[1]}`;
  const driveExtended = /^\\\\[?.]\\([A-Za-z]:[\\/].*)$/.exec(value);
  if (driveExtended?.[1]) return driveExtended[1];
  const slashDrive = /^\/+([A-Za-z]:[\\/].*)$/.exec(value);
  if (slashDrive?.[1]) return slashDrive[1];
  return value;
}

function relativeInsideBase(baseDirectory: string, targetAbsolute: string): string | undefined {
  const base = trimTrailingSlashes(baseDirectory);
  const target = trimTrailingSlashes(targetAbsolute);
  const caseInsensitive = windowsDrivePattern.test(base) || windowsDrivePattern.test(target)
    || uncForwardPattern.test(base) || uncForwardPattern.test(target);
  const cmpBase = caseInsensitive ? base.toLowerCase() : base;
  const cmpTarget = caseInsensitive ? target.toLowerCase() : target;
  if (cmpTarget === cmpBase) return "";
  const prefix = cmpBase.endsWith("/") ? cmpBase : `${cmpBase}/`;
  if (!cmpTarget.startsWith(prefix)) return undefined;
  return target.slice(prefix.length);
}

export function isAncestorDirectory(directoryPath: string, filePath: string): boolean {
  const base = normalizeAbsoluteForward(stripWindowsPathWrappers(directoryPath)) ?? trimTrailingSlashes(directoryPath);
  const target = normalizeAbsoluteForward(stripWindowsPathWrappers(filePath)) ?? trimTrailingSlashes(filePath);
  return Boolean(relativeInsideBase(base, target));
}

function inferUserHome(codaHome?: string): string | undefined {
  if (!codaHome) return undefined;
  const normalized = trimTrailingSlashes(codaHome);
  const matched = /^(.*)\/\.coda$/i.exec(normalized);
  return matched?.[1] ? formatNativePath(matched[1], codaHome) : undefined;
}

function decodeUrlComponentSafe(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

function parsePositiveLine(value?: string): number | undefined {
  if (!value) return undefined;
  const parsed = Number.parseInt(value, 10);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function parseLineHash(rawHash?: string): LineRange {
  if (!rawHash) return {};
  const trimmed = rawHash.replace(/^#+/, "").trim();
  const matched = /^L?(\d+)(?:-L?(\d+))?$/i.exec(trimmed);
  if (!matched) return {};
  const line = parsePositiveLine(matched[1]);
  if (!line) return {};
  const endLine = parsePositiveLine(matched[2]);
  return endLine && endLine >= line ? { line, endLine } : { line };
}

function splitPathHashAndQuery(raw: string): { path: string; range: LineRange } {
  const hashIndex = raw.indexOf("#");
  const beforeHash = hashIndex >= 0 ? raw.slice(0, hashIndex) : raw;
  const hashPart = hashIndex >= 0 ? raw.slice(hashIndex + 1) : "";
  const queryIndex = beforeHash.indexOf("?");
  const pathPart = queryIndex >= 0 ? beforeHash.slice(0, queryIndex) : beforeHash;
  return { path: pathPart, range: parseLineHash(hashPart) };
}

function splitTrailingLineSuffix(rawPath: string): { path: string; range: LineRange } {
  // 跳过 Windows 盘符（如 D:\foo），只解析路径末尾的 `:行`、`:行:列` 或 `:行-行`。
  const prefixLength = windowsDrivePattern.test(rawPath) ? 2 : 0;
  const body = rawPath.slice(prefixLength);
  const matched = /^(.*[^:\\/]):(\d+)(?:(?::\d+)|(?:-(\d+)))?$/.exec(body);
  if (!matched?.[1]) return { path: rawPath, range: {} };
  const line = parsePositiveLine(matched[2]);
  if (!line) return { path: rawPath, range: {} };
  const endLine = parsePositiveLine(matched[3]);
  return {
    path: `${rawPath.slice(0, prefixLength)}${matched[1]}`,
    range: endLine && endLine >= line ? { line, endLine } : { line },
  };
}

function mergeLineRange(primary?: LineRange, secondary?: LineRange): LineRange {
  const line = primary?.line ?? secondary?.line;
  const endLine = primary?.endLine ?? (primary?.line ? undefined : secondary?.endLine);
  return line ? (endLine && endLine >= line ? { line, endLine } : { line }) : {};
}

function withLineRange<T extends { path: string }>(target: T, range: LineRange): T & LineRange {
  return {
    ...target,
    ...(range.line ? { line: range.line } : {}),
    ...(range.endLine ? { endLine: range.endLine } : {}),
  };
}

export function parseMarkdownLink(rawUrl: string): ParsedMarkdownLink {
  let trimmed = rawUrl.trim();
  if (!trimmed || unsafeSchemePattern.test(trimmed)) return { kind: "unsafe" };
  if (trimmed.startsWith("#")) return { kind: "hash", href: trimmed };
  trimmed = stripWindowsPathWrappers(trimmed);
  if (uncNativePattern.test(trimmed)) {
    const splitHash = splitPathHashAndQuery(trimmed);
    const splitSuffix = splitHash.range.line ? { path: splitHash.path, range: {} } : splitTrailingLineSuffix(splitHash.path);
    return withLineRange({ kind: "local" as const, path: splitSuffix.path }, mergeLineRange(splitHash.range, splitSuffix.range));
  }
  if (trimmed.startsWith("//")) return { kind: "external", href: `https:${trimmed}` };
  if (externalSchemePattern.test(trimmed)) return { kind: "external", href: trimmed };
  if (trimmed.toLowerCase().startsWith("file:")) {
    const afterScheme = trimmed.slice(5);
    if (afterScheme && !afterScheme.startsWith("/") && !afterScheme.startsWith("\\") && !windowsDrivePattern.test(afterScheme)) {
      const splitHash = splitPathHashAndQuery(afterScheme);
      const decoded = decodeUrlComponentSafe(splitHash.path).trim();
      const splitSuffix = splitHash.range.line ? { path: decoded, range: {} } : splitTrailingLineSuffix(decoded);
      return splitSuffix.path
        ? withLineRange({ kind: "local" as const, path: splitSuffix.path }, mergeLineRange(splitHash.range, splitSuffix.range))
        : { kind: "unsafe" };
    }
    try {
      const parsed = new URL(trimmed);
      const hashRange = parseLineHash(parsed.hash);
      let decoded = decodeUrlComponentSafe(parsed.pathname);
      if (parsed.host && parsed.host.toLowerCase() !== "localhost") {
        if (/^[A-Za-z]:$/.test(parsed.host)) {
          decoded = `${parsed.host}${decoded.startsWith("/") ? "" : "/"}${decoded}`;
        } else {
          const sharePath = decoded.replace(/^\/+/, "").replaceAll("/", "\\");
          if (!sharePath) return { kind: "unsafe" };
          const splitSuffix = hashRange.line ? { path: `\\\\${parsed.host}\\${sharePath}`, range: {} } : splitTrailingLineSuffix(`\\\\${parsed.host}\\${sharePath}`);
          return withLineRange({ kind: "local" as const, path: splitSuffix.path }, mergeLineRange(hashRange, splitSuffix.range));
        }
      } else if (/^\/+[A-Za-z]:(?:\/|$)/.test(decoded)) {
        decoded = decoded.replace(/^\/+/, "");
      }
      const splitSuffix = hashRange.line ? { path: decoded, range: {} } : splitTrailingLineSuffix(decoded);
      return splitSuffix.path
        ? withLineRange({ kind: "local" as const, path: splitSuffix.path }, mergeLineRange(hashRange, splitSuffix.range))
        : { kind: "unsafe" };
    } catch {
      return { kind: "unsafe" };
    }
  }
  if (!windowsDrivePattern.test(trimmed) && anySchemePattern.test(trimmed)) {
    return { kind: "unsafe" };
  }
  const splitHash = splitPathHashAndQuery(trimmed);
  const decoded = stripWindowsPathWrappers(decodeUrlComponentSafe(splitHash.path).trim());
  const splitSuffix = splitHash.range.line ? { path: decoded, range: {} } : splitTrailingLineSuffix(decoded);
  return splitSuffix.path
    ? withLineRange({ kind: "local" as const, path: splitSuffix.path }, mergeLineRange(splitHash.range, splitSuffix.range))
    : { kind: "unsafe" };
}

export function resolveDialogFile(rawPath: string, context: DialogFileContext, explicitRange?: LineRange): ResolvedDialogFile | undefined {
  let target = rawPath.trim();
  if (!target) return undefined;
  let parsedRange: LineRange = {};
  if (target.toLowerCase().startsWith("file:")) {
    const parsed = parseMarkdownLink(target);
    if (parsed.kind !== "local") return undefined;
    target = parsed.path;
    parsedRange = { line: parsed.line, endLine: parsed.endLine };
  } else {
    const splitHash = splitPathHashAndQuery(target);
    const splitSuffix = splitHash.range.line ? { path: splitHash.path, range: {} } : splitTrailingLineSuffix(splitHash.path);
    target = splitSuffix.path;
    parsedRange = mergeLineRange(splitHash.range, splitSuffix.range);
  }
  const lineRange = mergeLineRange(explicitRange, parsedRange);
  const finish = (resolved: ResolvedDialogFile): ResolvedDialogFile => withLineRange(resolved, lineRange);
  target = stripWindowsPathWrappers(target);
  // Windows 桌面版将 CODA_BOT_HOME 设在安装盘 data\coda，统一把 ~/.coda/... 映射到当前 Coda 顶层目录。
  const codaTildeMatch = /^~[\\/]\.coda(?:[\\/](.*))?$/i.exec(target);
  if (codaTildeMatch) {
    if (!context.directory) return undefined;
    const sub = codaTildeMatch[1] ? normalizeRelativeSegments(codaTildeMatch[1]) : undefined;
    if (!sub) return undefined;
    target = joinNativePath(context.directory, canonicalizeHomePath(sub));
  } else if (target === "~" || target.startsWith("~/") || target.startsWith("~\\")) {
    const userHome = inferUserHome(context.directory);
    if (!userHome || target.length === 1) return undefined;
    const sub = normalizeRelativeSegments(target.slice(2));
    if (!sub) return undefined;
    target = joinNativePath(userHome, sub);
  }

  const isAbsolute = target.startsWith("/") || windowsDrivePattern.test(target) || uncNativePattern.test(target);
  if (isAbsolute) {
    const forwardAbs = normalizeAbsoluteForward(target);
    if (!forwardAbs) return undefined;
    if (context.workspace) {
      const rel = relativeInsideBase(context.workspace, forwardAbs);
      if (rel === "") return undefined;
      if (rel) {
        return finish({
          directory: context.workspace,
          path: rel,
          absolutePath: formatNativePath(forwardAbs, context.workspace),
        });
      }
    }
    if (context.directory) {
      const rel = relativeInsideBase(context.directory, forwardAbs);
      if (rel === "") return undefined;
      if (rel) {
        const canonicalRel = context.storeId ? canonicalizeHomePath(rel) : rel;
        return finish({
          directory: context.directory,
          path: canonicalRel,
          absolutePath: joinNativePath(context.directory, canonicalRel),
        });
      }
    }
    const uncMatch = uncForwardPattern.exec(forwardAbs);
    if (uncMatch) {
      if (!uncMatch[3]) return undefined;
      const slashPos = forwardAbs.lastIndexOf("/");
      const parentForward = forwardAbs.slice(0, slashPos);
      const fileName = forwardAbs.slice(slashPos + 1);
      if (!fileName) return undefined;
      return finish({
        directory: parentForward.replaceAll("/", "\\"),
        path: fileName,
        absolutePath: forwardAbs.replaceAll("/", "\\"),
      });
    }
    const slashIndex = forwardAbs.lastIndexOf("/");
    if (slashIndex <= 0 && !/^[A-Za-z]:\//.test(forwardAbs)) return undefined;
    const parentForward = slashIndex === 0 ? "/" : /^[A-Za-z]:$/.test(forwardAbs.slice(0, slashIndex)) ? `${forwardAbs.slice(0, slashIndex)}/` : forwardAbs.slice(0, slashIndex);
    const fileName = forwardAbs.slice(slashIndex + 1);
    if (!fileName) return undefined;
    return finish({
      directory: formatNativePath(parentForward, target),
      path: fileName,
      absolutePath: formatNativePath(forwardAbs, target),
    });
  }

  const normalizedInput = toForwardSlashes(target).replace(/^(?:\.\/)+/, "");
  const siblingMatch = /^\.\.\/(shared|assets|cd-[0-9a-f-]{36})(?:\/(.*))?$/i.exec(normalizedInput);
  if (siblingMatch && context.directory) {
    const sub = normalizeRelativeSegments([siblingMatch[1], siblingMatch[2]].filter(Boolean).join("/"));
    if (!sub) return undefined;
    const canonicalSub = context.storeId ? canonicalizeHomePath(sub) : sub;
    return finish({
      directory: context.directory,
      path: canonicalSub,
      absolutePath: joinNativePath(context.directory, canonicalSub),
    });
  }

  const clean = normalizeRelativeSegments(normalizedInput);
  if (!clean) return undefined;

  if (!context.storeId) {
    const base = context.workspace ?? context.directory;
    if (!base) return undefined;
    return finish({
      directory: base,
      path: clean,
      absolutePath: joinNativePath(base, clean),
    });
  }

  const canonicalClean = canonicalizeHomePath(clean);
  const first = canonicalClean.split("/")[0] ?? "";
  const isHomeScoped = first === botSharedDirectory || first === "assets" || first === "skill" || first === ".agent" || isBotStoreId(first);
  const homeRel = isHomeScoped ? canonicalClean : `${context.storeId}/${clean}`;

  if (!context.workspace) {
    if (!context.directory) return undefined;
    return finish({
      directory: context.directory,
      path: homeRel,
      absolutePath: joinNativePath(context.directory, homeRel),
    });
  }

  if (first === ".agent" || isBotStoreId(first)) {
    if (!context.directory) return undefined;
    return finish({
      directory: context.directory,
      path: homeRel,
      absolutePath: joinNativePath(context.directory, homeRel),
    });
  }

  if (context.directory && /^assets\/(?:generated|chat|chatImages)(?:\/|$)/i.test(canonicalClean)) {
    return finish({
      directory: context.directory,
      path: homeRel,
      absolutePath: joinNativePath(context.directory, homeRel),
      fallbackDirectory: context.workspace,
      fallbackPath: clean,
    });
  }

  return finish({
    directory: context.workspace,
    path: clean,
    absolutePath: joinNativePath(context.workspace, clean),
    ...(context.directory ? { fallbackDirectory: context.directory, fallbackPath: homeRel } : {}),
  });
}

export function fileDataset(file?: ResolvedDialogFile): Record<string, string | undefined> {
  if (!file) return {};
  return {
    "data-file-dir": file.directory,
    "data-file-path": file.path,
    "data-file-abs": file.absolutePath,
    "data-file-line": file.line ? String(file.line) : undefined,
    "data-file-end-line": file.endLine ? String(file.endLine) : undefined,
    "data-file-fallback-dir": file.fallbackDirectory,
    "data-file-fallback-path": file.fallbackPath,
  };
}

export function readFileDataset(element: Element | null): ResolvedDialogFile | undefined {
  const host = element?.closest<HTMLElement>("[data-file-abs]");
  if (!host) return undefined;
  const directory = host.dataset.fileDir;
  const path = host.dataset.filePath;
  const absolutePath = host.dataset.fileAbs;
  if (!directory || !path || !absolutePath) return undefined;
  const line = parsePositiveLine(host.dataset.fileLine);
  const endLine = parsePositiveLine(host.dataset.fileEndLine);
  return {
    directory,
    path,
    absolutePath,
    ...(line ? { line } : {}),
    ...(endLine && line && endLine >= line ? { endLine } : {}),
    fallbackDirectory: host.dataset.fileFallbackDir || undefined,
    fallbackPath: host.dataset.fileFallbackPath || undefined,
  };
}

export function isDirectoryReadError(error: unknown): boolean {
  if (!axios.isAxiosError<{ code?: unknown; data?: { code?: unknown } | null; message?: unknown }>(error) || error.response?.status !== 400) return false;
  const body = error.response.data;
  if (body?.data?.code === "ENOTFILE" || body?.code === "ENOTFILE") return true;
  const localized = translate("只能读取文件");
  return body?.message === "只能读取文件" || body?.message === localized || error.message === "只能读取文件" || error.message === localized;
}

export function shouldTryFallbackFile(error: unknown): boolean {
  return (axios.isAxiosError(error) && error.response?.status === 404) || isDirectoryReadError(error);
}

async function resolveExistingTarget(file: ResolvedDialogFile): Promise<{ directory: string; path: string; absolutePath: string }> {
  if (!file.fallbackDirectory || !file.fallbackPath) return file;
  try {
    await useWorkspaceFiles(file.directory).stat(file.path);
    return file;
  } catch (error) {
    if (!shouldTryFallbackFile(error)) return file;
    try {
      await useWorkspaceFiles(file.fallbackDirectory).stat(file.fallbackPath);
      return {
        directory: file.fallbackDirectory,
        path: file.fallbackPath,
        absolutePath: joinNativePath(file.fallbackDirectory, file.fallbackPath),
      };
    } catch {
      return file;
    }
  }
}

export function dialogFileName(file: Pick<ResolvedDialogFile, "path" | "absolutePath">): string {
  const source = file.path || file.absolutePath;
  return source.split(/[\\/]/).filter(Boolean).at(-1) || source;
}

export async function copyDialogFileName(file: ResolvedDialogFile): Promise<void> {
  await writeClipboardText(dialogFileName(file));
  toast.success("已复制文件名");
}

export async function copyDialogFilePath(file: ResolvedDialogFile): Promise<void> {
  const resolved = await resolveExistingTarget(file);
  await writeClipboardText(resolved.absolutePath);
  toast.success("已复制绝对路径");
}

export async function revealDialogFile(file: ResolvedDialogFile): Promise<void> {
  try {
    await useWorkspaceFiles(file.directory).reveal(file.path);
  } catch (error) {
    if (shouldTryFallbackFile(error) && file.fallbackDirectory && file.fallbackPath) {
      try {
        await useWorkspaceFiles(file.fallbackDirectory).reveal(file.fallbackPath);
        return;
      } catch {
        throw error;
      }
    }
    throw error;
  }
}

export async function openDialogFile(file: ResolvedDialogFile): Promise<void> {
  if (hostCapabilities.revealFile) {
    try {
      await useWorkspaceFiles(file.directory).openFile(file.path);
      return;
    } catch (error) {
      if (shouldTryFallbackFile(error) && file.fallbackDirectory && file.fallbackPath) {
        try {
          await useWorkspaceFiles(file.fallbackDirectory).openFile(file.fallbackPath);
          return;
        } catch {
          throw error;
        }
      }
      throw error;
    }
  }
  const target = await resolveExistingTarget(file);
  const { mimeType } = mentionAssetType(target.path);
  const handle = useWorkspaceFiles(target.directory).acquireUrl(target.path, mimeType);
  try {
    const blobUrl = await handle.url;
    const anchor = document.createElement("a");
    anchor.href = blobUrl;
    anchor.download = target.path.split(/[\\/]/).pop() || "download";
    anchor.rel = "noopener noreferrer";
    document.body.append(anchor);
    anchor.click();
    anchor.remove();
  } finally {
    setTimeout(() => handle.release(), 10_000);
  }
}

export function workspaceDisplayName(directory?: string): string {
  if (!directory) return "";
  return directory.split(/[\\/]/).filter(Boolean).at(-1) || directory;
}

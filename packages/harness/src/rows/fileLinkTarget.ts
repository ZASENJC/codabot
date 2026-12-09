import type { HarnessDialogFileTarget } from "../host";

export type HarnessFileMenuTarget = {
  directory: string;
  path: string;
  absolutePath: string;
  fileName: string;
  /** 落在当前工程目录内时的正斜杠相对路径。 */
  relativePath?: string;
  line?: number;
  endLine?: number;
};

const windowsDrivePattern = /^[A-Za-z]:[\\/]/;
const uncForwardPattern = /^\/\/([^\\/?*<>:"|]+)\/([^\\/?*<>:"|]+)(?:\/(.*))?$/;
const knownBareFileNames = new Set([
  "Makefile",
  "Dockerfile",
  "Containerfile",
  "Jenkinsfile",
  "Procfile",
  "Gemfile",
  "Rakefile",
  "LICENSE",
  "README",
  "CHANGELOG",
  ".gitignore",
  ".gitattributes",
  ".editorconfig",
  ".env",
  ".npmrc",
]);
const fileExtPattern = /\.[a-zA-Z][a-zA-Z0-9]{0,11}$/;

function toForward(value: string): string {
  return value.replaceAll("\\", "/");
}

function trimTrailingSlashes(value: string): string {
  const forward = toForward(value);
  if (forward === "/") return "/";
  if (/^[A-Za-z]:\/+$/.test(forward)) return `${forward.slice(0, 2)}/`;
  const unc = uncForwardPattern.exec(forward);
  if (unc && !unc[3]?.replace(/\/+$/, "")) return `//${unc[1]}/${unc[2]}`;
  return forward.replace(/\/+$/, "");
}

function formatNativePath(forwardPath: string, referenceDir: string): string {
  const useBackslash = referenceDir.includes("\\") || windowsDrivePattern.test(referenceDir) || uncForwardPattern.test(referenceDir);
  return useBackslash ? forwardPath.replaceAll("/", "\\") : forwardPath;
}

export function joinHarnessPath(baseDirectory: string, relativePath: string): string {
  const cleanBase = trimTrailingSlashes(baseDirectory);
  const cleanRel = toForward(relativePath).replace(/^\/+/, "");
  if (!cleanRel) return formatNativePath(cleanBase, baseDirectory);
  const joined = cleanBase.endsWith("/") ? `${cleanBase}${cleanRel}` : `${cleanBase}/${cleanRel}`;
  return formatNativePath(joined, baseDirectory);
}

function normalizeRelative(raw: string): string | undefined {
  const stack: string[] = [];
  for (const part of toForward(raw).split("/")) {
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

function isCaseInsensitivePath(path: string): boolean {
  return windowsDrivePattern.test(path) || uncForwardPattern.test(path);
}

function pathsEqual(left: string, right: string): boolean {
  const a = trimTrailingSlashes(left);
  const b = trimTrailingSlashes(right);
  if (isCaseInsensitivePath(a) || isCaseInsensitivePath(b)) return a.toLowerCase() === b.toLowerCase();
  return a === b;
}

function relativeInsideBase(baseDirectory: string, targetAbsolute: string): string | undefined {
  const base = trimTrailingSlashes(baseDirectory);
  const target = trimTrailingSlashes(targetAbsolute);
  const insensitive = isCaseInsensitivePath(base) || isCaseInsensitivePath(target);
  const cmpBase = insensitive ? base.toLowerCase() : base;
  const cmpTarget = insensitive ? target.toLowerCase() : target;
  if (cmpTarget === cmpBase) return "";
  const prefix = cmpBase.endsWith("/") ? cmpBase : `${cmpBase}/`;
  if (!cmpTarget.startsWith(prefix)) return undefined;
  return normalizeRelative(target.slice(prefix.length));
}

function parsePositiveLine(value?: string): number | undefined {
  if (!value) return undefined;
  const parsed = Number.parseInt(value, 10);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function splitLineSuffix(raw: string): { path: string; line?: number; endLine?: number } {
  let path = raw.trim();
  let line: number | undefined;
  let endLine: number | undefined;
  const hashIndex = path.indexOf("#");
  if (hashIndex > 0) {
    const hash = path.slice(hashIndex + 1).trim();
    const matched = /^L?(\d+)(?:-L?(\d+))?$/i.exec(hash);
    if (matched) {
      line = parsePositiveLine(matched[1]);
      const end = parsePositiveLine(matched[2]);
      if (line && end && end >= line) endLine = end;
      path = path.slice(0, hashIndex);
    }
  }
  if (!line) {
    const prefixLength = windowsDrivePattern.test(path) ? 2 : 0;
    const body = path.slice(prefixLength);
    const matched = /^(.*[^:\\/]):(\d+)(?:(?::\d+)|(?:-(\d+)))?$/.exec(body);
    if (matched?.[1]) {
      const parsed = parsePositiveLine(matched[2]);
      if (parsed) {
        line = parsed;
        const end = parsePositiveLine(matched[3]);
        if (end && end >= parsed) endLine = end;
        path = `${path.slice(0, prefixLength)}${matched[1]}`;
      }
    }
  }
  return { path, line, endLine };
}

export function extractFileName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) || path;
}

/** 把对话文件链接映射回当前工程目录内的相对路径（含远端镜像目录自动回映到本机工程）。 */
export function resolveProjectRelativePath(
  file: Pick<HarnessDialogFileTarget, "directory" | "path" | "absolutePath">,
  projectDir?: string,
  remoteRoot?: string,
): string | undefined {
  if (!projectDir) return undefined;
  if (file.directory && pathsEqual(file.directory, projectDir)) {
    return normalizeRelative(file.path);
  }
  if (file.absolutePath) {
    const insideLocal = relativeInsideBase(projectDir, file.absolutePath);
    if (insideLocal) return insideLocal;
    if (remoteRoot) {
      const insideRemote = relativeInsideBase(remoteRoot, file.absolutePath);
      if (insideRemote) return insideRemote;
    }
  }
  return undefined;
}

export function normalizeHarnessFileTarget(
  raw: HarnessDialogFileTarget,
  projectDir?: string,
  remoteRoot?: string,
): HarnessFileMenuTarget {
  const relativePath = resolveProjectRelativePath(raw, projectDir, remoteRoot);
  if (relativePath && projectDir) {
    return {
      directory: projectDir,
      path: relativePath,
      absolutePath: joinHarnessPath(projectDir, relativePath),
      fileName: extractFileName(relativePath),
      relativePath,
      ...(raw.line ? { line: raw.line } : {}),
      ...(raw.endLine && raw.line && raw.endLine >= raw.line ? { endLine: raw.endLine } : {}),
    };
  }
  return {
    directory: raw.directory,
    path: raw.path,
    absolutePath: raw.absolutePath,
    fileName: extractFileName(raw.path || raw.absolutePath),
    ...(raw.line ? { line: raw.line } : {}),
    ...(raw.endLine && raw.line && raw.endLine >= raw.line ? { endLine: raw.endLine } : {}),
  };
}

function looksLikeInlineFilePath(raw: string): boolean {
  if (!raw || raw.length > 512 || /\s/.test(raw)) return false;
  if (/^(?:https?:|mailto:|javascript:|data:|--?)/i.test(raw)) return false;
  if (raw.startsWith("/") || windowsDrivePattern.test(raw) || raw.startsWith("\\\\")) return true;
  if (raw.includes("/") || raw.includes("\\")) {
    // 排除纯命令片段如 `a/b` 之外的明显非路径符号
    if (/[<>|"*?]/.test(raw)) return false;
    return true;
  }
  return knownBareFileNames.has(raw) || fileExtPattern.test(raw);
}

/** 从点击/右键目标元素读取文件信息：优先读取 `[data-file-abs]`，其次识别行内 `<code>` 中的路径。 */
export function readHarnessFileMenuTarget(
  element: Element | null,
  projectDir?: string,
  remoteRoot?: string,
): HarnessFileMenuTarget | undefined {
  if (!element) return undefined;
  const host = element.closest<HTMLElement>("[data-file-abs]");
  if (host) {
    const directory = host.dataset.fileDir;
    const path = host.dataset.filePath;
    const absolutePath = host.dataset.fileAbs;
    if (directory && path && absolutePath) {
      const line = parsePositiveLine(host.dataset.fileLine);
      const endLine = parsePositiveLine(host.dataset.fileEndLine);
      return normalizeHarnessFileTarget(
        {
          directory,
          path,
          absolutePath,
          ...(line ? { line } : {}),
          ...(endLine && line && endLine >= line ? { endLine } : {}),
        },
        projectDir,
        remoteRoot,
      );
    }
  }

  const inlineCode = element.closest("code");
  if (!inlineCode || inlineCode.closest("pre")) return undefined;
  const rawText = inlineCode.textContent?.trim() ?? "";
  if (!rawText || rawText.length > 512 || /\s/.test(rawText)) return undefined;
  const { path, line, endLine } = splitLineSuffix(rawText);
  if (!looksLikeInlineFilePath(path)) return undefined;

  const isAbsolute = path.startsWith("/") || windowsDrivePattern.test(path) || path.startsWith("\\\\");
  if (isAbsolute) {
    const forward = trimTrailingSlashes(path);
    const slash = forward.lastIndexOf("/");
    if (slash < 0) return undefined;
    const parent = slash === 0 ? "/" : /^[A-Za-z]:$/.test(forward.slice(0, slash)) ? `${forward.slice(0, slash)}/` : forward.slice(0, slash);
    const name = forward.slice(slash + 1);
    if (!name) return undefined;
    return normalizeHarnessFileTarget(
      {
        directory: formatNativePath(parent, path),
        path: name,
        absolutePath: formatNativePath(forward, path),
        ...(line ? { line } : {}),
        ...(endLine ? { endLine } : {}),
      },
      projectDir,
      remoteRoot,
    );
  }

  if (!projectDir) return undefined;
  const rel = normalizeRelative(path.replace(/^(?:\.\/)+/, ""));
  if (!rel) return undefined;
  return {
    directory: projectDir,
    path: rel,
    absolutePath: joinHarnessPath(projectDir, rel),
    fileName: extractFileName(rel),
    relativePath: rel,
    ...(line ? { line } : {}),
    ...(endLine ? { endLine } : {}),
  };
}

/** 为工具行里的 Diff 路径构造与 `messageMarkdown` 一致的 `data-file-*` 属性。 */
export function buildToolFileDataset(rawPath: string, directory?: string): Record<string, string | undefined> {
  const trimmed = rawPath.trim();
  if (!trimmed) return {};
  const isAbsolute = trimmed.startsWith("/") || windowsDrivePattern.test(trimmed) || trimmed.startsWith("\\\\");
  if (isAbsolute) {
    const rel = directory ? relativeInsideBase(directory, trimmed) : undefined;
    if (rel && directory) {
      return {
        "data-file-dir": directory,
        "data-file-path": rel,
        "data-file-abs": joinHarnessPath(directory, rel),
      };
    }
    const forward = trimTrailingSlashes(trimmed);
    const slash = forward.lastIndexOf("/");
    if (slash < 0) return {};
    const parent = slash === 0 ? "/" : /^[A-Za-z]:$/.test(forward.slice(0, slash)) ? `${forward.slice(0, slash)}/` : forward.slice(0, slash);
    const name = forward.slice(slash + 1);
    if (!name) return {};
    return {
      "data-file-dir": formatNativePath(parent, trimmed),
      "data-file-path": name,
      "data-file-abs": formatNativePath(forward, trimmed),
    };
  }
  if (!directory) return {};
  const rel = normalizeRelative(trimmed.replace(/^(?:\.\/)+/, ""));
  if (!rel) return {};
  return {
    "data-file-dir": directory,
    "data-file-path": rel,
    "data-file-abs": joinHarnessPath(directory, rel),
  };
}

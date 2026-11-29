import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };
type ScopedPath = { root: "workspace"; relative: string };
type ToolResult = {
  content: ({ type: "text"; text: string } | { type: "image"; data: string; mimeType: string })[];
  details: JsonValue;
  isError?: boolean;
};
type ToolItem = {
  name: string;
  description: string;
  parameters: JsonObject;
  execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult>;
};

const scopedPathPattern = /^(?!\/)(?!.*[\\:\x00])(?!.*(?:^|\/)\.\.(?:\/|$)).*$/;
const ignoredSegments = new Set([".git", "node_modules", ".agent"]);
const maxReadBytes = 20 * 1024 * 1024;
const maxTextOutputBytes = 50 * 1024;
const defaultReadLimit = 2000;
const maxGrepFileBytes = 2 * 1024 * 1024;
const maxGrepMatches = 100;
const maxGrepLineCheck = 4000;
const maxGrepLineDisplay = 300;
const base64Alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const publicHttpsUrlPattern = /^https:\/\/([a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+)(?::([1-9][0-9]{0,4}))?(?:\/[^\s#]*)?$/i;

function normalizeWorkspacePath(raw: unknown, allowEmpty = false): string {
  if (typeof raw !== "string") throw new Error("路径必须是字符串");
  let value = raw.trim();
  while (value.startsWith("./")) value = value.slice(2);
  if (value === ".") value = "";
  if (value.endsWith("/") && value.length > 1) value = value.replace(/\/+$/, "");
  if (!allowEmpty && !value) throw new Error("文件路径不能为空");
  if (value.length > 4096 || !scopedPathPattern.test(value)) {
    throw new Error(`路径必须位于当前工作区内且为安全相对路径：${raw}`);
  }
  return value;
}

function scoped(relative: string): ScopedPath {
  return { root: "workspace", relative };
}

function hasIgnoredSegment(relative: string): boolean {
  return relative.split("/").some(seg => ignoredSegments.has(seg));
}

function parentDir(relative: string): string {
  const idx = relative.lastIndexOf("/");
  return idx > 0 ? relative.slice(0, idx) : "";
}

function bytesToBase64(bytes: Uint8Array): string {
  let out = "";
  const len = bytes.length;
  for (let i = 0; i < len; i += 3) {
    const b0 = bytes[i]!;
    const has1 = i + 1 < len;
    const has2 = i + 2 < len;
    const b1 = has1 ? bytes[i + 1]! : 0;
    const b2 = has2 ? bytes[i + 2]! : 0;
    const triple = (b0 << 16) | (b1 << 8) | b2;
    out += base64Alphabet[(triple >> 18) & 63]!;
    out += base64Alphabet[(triple >> 12) & 63]!;
    out += has1 ? base64Alphabet[(triple >> 6) & 63]! : "=";
    out += has2 ? base64Alphabet[triple & 63]! : "=";
  }
  return out;
}

function utf8ToBase64(text: string): string {
  const bytes: number[] = [];
  for (let i = 0; i < text.length; i++) {
    let cp = text.charCodeAt(i);
    if (cp >= 0xd800 && cp <= 0xdbff) {
      if (i + 1 < text.length) {
        const low = text.charCodeAt(i + 1);
        if (low >= 0xdc00 && low <= 0xdfff) {
          cp = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);
          i++;
        } else {
          cp = 0xfffd;
        }
      } else {
        cp = 0xfffd;
      }
    } else if (cp >= 0xdc00 && cp <= 0xdfff) {
      cp = 0xfffd;
    }
    if (cp < 0x80) {
      bytes.push(cp);
    } else if (cp < 0x800) {
      bytes.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
    } else if (cp < 0x10000) {
      bytes.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
    } else {
      bytes.push(0xf0 | (cp >> 18), 0x80 | ((cp >> 12) & 0x3f), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
    }
  }
  return bytesToBase64(new Uint8Array(bytes));
}

function looksBinary(bytes: Uint8Array): boolean {
  const limit = Math.min(bytes.length, 8192);
  for (let i = 0; i < limit; i++) {
    if (bytes[i] === 0) return true;
  }
  return false;
}

function detectImageMime(bytes: Uint8Array): { mimeType: string; ext: string } | null {
  if (bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47
    && bytes[4] === 0x0d && bytes[5] === 0x0a && bytes[6] === 0x1a && bytes[7] === 0x0a) {
    return { mimeType: "image/png", ext: "png" };
  }
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return { mimeType: "image/jpeg", ext: "jpg" };
  }
  if (bytes.length >= 6 && bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38
    && (bytes[4] === 0x37 || bytes[4] === 0x39) && bytes[5] === 0x61) {
    return { mimeType: "image/gif", ext: "gif" };
  }
  if (bytes.length >= 12 && bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46
    && bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50) {
    return { mimeType: "image/webp", ext: "webp" };
  }
  if (bytes.length >= 2 && bytes[0] === 0x42 && bytes[1] === 0x4d) {
    return { mimeType: "image/bmp", ext: "bmp" };
  }
  if (bytes.length >= 12 && bytes[4] === 0x66 && bytes[5] === 0x74 && bytes[6] === 0x79 && bytes[7] === 0x70) {
    const brand = String.fromCharCode(bytes[8]!, bytes[9]!, bytes[10]!, bytes[11]!);
    if (brand === "avif" || brand === "avis" || brand === "mif1") {
      return { mimeType: "image/avif", ext: "avif" };
    }
  }
  return null;
}

function isPublicHttpsUrl(raw: string): boolean {
  if (raw.length < 1 || raw.length > 8192) return false;
  const match = publicHttpsUrlPattern.exec(raw);
  if (!match) return false;
  const host = match[1]!.toLowerCase();
  const portText = match[2];
  if (portText !== undefined) {
    const port = Number(portText);
    if (!Number.isInteger(port) || port < 1 || port > 65535) return false;
  }
  if (!host.includes(".") || host.endsWith(".") || host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local") || host.endsWith(".internal")) return false;
  if (/^[\d.]+$/.test(host) || /^0x[\da-f]+$/i.test(host)) return false;
  return true;
}

function assertOnlyKeys(args: Record<string, unknown>, allowed: ReadonlySet<string>, toolName: string) {
  for (const key of Object.keys(args)) {
    if (!allowed.has(key)) throw new Error(`${toolName} 不接受字段 ${key}`);
  }
}

function validateConfig(config: Record<string, unknown>) {
  for (const key of Object.keys(config)) {
    if (key !== "readOnly") throw new Error("工作区文件配置包含未知字段");
  }
  const readOnly = config.readOnly ?? false;
  if (typeof readOnly !== "boolean") throw new Error("readOnly 必须是布尔值");
  return { readOnly };
}

const readParameters: JsonObject = {
  type: "object",
  properties: {
    path: { type: "string", minLength: 1, maxLength: 4096, description: "Path to the file to read (relative or absolute)." },
    offset: { type: "integer", minimum: 1, description: "Line number to start reading from (1-indexed)." },
    limit: { type: "integer", minimum: 1, maximum: 5000, description: "Maximum number of lines to read." },
  },
  required: ["path"],
  additionalProperties: false,
};

const lsParameters: JsonObject = {
  type: "object",
  properties: {
    path: { type: "string", maxLength: 4096, description: "Directory to list (default: current directory)." },
    limit: { type: "integer", minimum: 1, maximum: 1000, description: "Maximum number of entries to return (default: 500)." },
  },
  additionalProperties: false,
};

const writeParameters: JsonObject = {
  type: "object",
  properties: {
    path: { type: "string", minLength: 1, maxLength: 4096, description: "Path to the file to write (relative or absolute)." },
    content: { type: "string", description: "Content to write to the file." },
  },
  required: ["path", "content"],
  additionalProperties: false,
};

const editParameters: JsonObject = {
  type: "object",
  properties: {
    path: { type: "string", minLength: 1, maxLength: 4096, description: "Path to the file to edit (relative or absolute)." },
    edits: {
      type: "array",
      items: {
        type: "object",
        required: ["oldText", "newText"],
        properties: {
          oldText: {
            type: "string",
            description: "Exact text for one targeted replacement. It must be unique in the original file and must not overlap with any other edits[].oldText in the same call.",
          },
          newText: {
            type: "string",
            description: "Replacement text for this targeted edit.",
          },
        },
        additionalProperties: false,
      },
      description: "One or more targeted replacements. Each edit is matched against the original file, not incrementally.",
    },
  },
  required: ["path", "edits"],
  additionalProperties: false,
};

const globParameters: JsonObject = {
  type: "object",
  properties: {
    pattern: { type: "string", minLength: 1, maxLength: 1000, description: "Glob pattern such as \"**/*.md\" or \"assets/*.png\". A pattern without \"/\" matches file names at any depth." },
    path: { type: "string", minLength: 1, maxLength: 4096, description: "Directory to search, relative to the workspace. Defaults to the workspace root." },
  },
  required: ["pattern"],
  additionalProperties: false,
};

const grepParameters: JsonObject = {
  type: "object",
  properties: {
    pattern: { type: "string", minLength: 1, maxLength: 1000, description: "JavaScript regular expression to search for." },
    path: { type: "string", minLength: 1, maxLength: 4096, description: "File or directory to search, relative to the workspace. Defaults to the workspace root." },
    include: { type: "string", minLength: 1, maxLength: 1000, description: "One glob filter for files to search, such as \"*.md\" or \"scripts/**/*.txt\"." },
    ignoreCase: { type: "boolean", description: "Case-insensitive search. Defaults to false." },
  },
  required: ["pattern"],
  additionalProperties: false,
};

const downloadImageParameters: JsonObject = {
  type: "object",
  properties: {
    url: { type: "string", minLength: 1, maxLength: 8192, description: "Public HTTP(S) direct image URL." },
  },
  required: ["url"],
  additionalProperties: false,
};

const readKeys = new Set(["path", "offset", "limit"]);
const lsKeys = new Set(["path", "limit"]);
const writeKeys = new Set(["path", "content"]);
const editKeys = new Set(["path", "edits", "oldText", "newText"]);
const globKeys = new Set(["pattern", "path"]);
const grepKeys = new Set(["pattern", "path", "include", "ignoreCase"]);
const downloadImageKeys = new Set(["url"]);

const plugin: ToolPluginV2 = {
  validateConfig,
  createTools({ config }) {
    const { readOnly } = validateConfig(config);
    const readOnlyNote = readOnly
      ? " Read-only mode: this session cannot write, edit or download files."
      : "";

    const tools: ToolItem[] = [{
      name: "read",
      description: `Read a file in the current workspace (text with line pagination or supported raster image).${readOnlyNote}`,
      parameters: readParameters,
      async execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
        signal.throwIfAborted();
        assertOnlyKeys(args, readKeys, "read");
        const relative = normalizeWorkspacePath(args.path);
        const offset = args.offset ?? 1;
        const limit = args.limit ?? defaultReadLimit;
        if (typeof offset !== "number" || !Number.isInteger(offset) || offset < 1) throw new Error("offset 必须是大于等于 1 的整数");
        if (typeof limit !== "number" || !Number.isInteger(limit) || limit < 1 || limit > 5000) throw new Error("limit 必须是 1 到 5000 的整数");

        const entry = await call("fs.stat", { path: scoped(relative) }, signal);
        if (entry.kind !== "file") throw new Error(`目标不是普通文件：${relative}`);
        if (entry.size > maxReadBytes) throw new Error(`文件过大（超过 20 MB）：${relative}`);

        const base64 = await call("fs.read", { path: scoped(relative) }, signal);
        signal.throwIfAborted();
        const bytes = Uint8Array.fromBase64(base64);
        const image = detectImageMime(bytes);
        if (image) {
          return {
            content: [
              { type: "text" as const, text: `Read image file [${image.mimeType}]` },
              { type: "image" as const, data: base64, mimeType: image.mimeType },
            ],
            details: { path: relative, mimeType: image.mimeType, bytes: bytes.length },
          };
        }
        if (looksBinary(bytes)) throw new Error(`不支持直接按文本读取二进制文件：${relative}`);

        const text = new TextDecoder("utf-8").decode(bytes);
        const allLines = text.split(/\r?\n/);
        const startIdx = offset - 1;
        if (startIdx >= allLines.length) {
          return {
            content: [{ type: "text" as const, text: `文件共 ${allLines.length} 行，offset=${offset} 超出范围。` }],
            details: { path: relative, totalLines: allLines.length, offset, returnedLines: 0, truncated: false },
          };
        }

        const outLines: string[] = [];
        let approxBytes = 0;
        let truncatedByBytes = false;
        const maxEnd = Math.min(allLines.length, startIdx + limit);
        for (let i = startIdx; i < maxEnd; i++) {
          const line = allLines[i]!;
          const lineBytes = line.length * 2 + 1;
          if (outLines.length === 0 && lineBytes > maxTextOutputBytes) {
            const maxChars = Math.max(1, Math.floor((maxTextOutputBytes - 1) / 2));
            outLines.push(line.slice(0, maxChars).replace(/[\uD800-\uDBFF]$/, ""));
            truncatedByBytes = true;
            break;
          }
          if (outLines.length > 0 && approxBytes + lineBytes > maxTextOutputBytes) {
            truncatedByBytes = true;
            break;
          }
          outLines.push(line);
          approxBytes += lineBytes;
        }
        const endLine = startIdx + outLines.length;
        const truncated = truncatedByBytes || endLine < allLines.length;
        const body = outLines.join("\n");
        const suffix = truncated
          ? `\n\n[Showing lines ${offset}-${endLine} of ${allLines.length}. Use offset=${endLine + 1} to continue.]`
          : "";
        return {
          content: [{ type: "text" as const, text: `${body}${suffix}` }],
          details: { path: relative, totalLines: allLines.length, offset, endLine, truncated },
        };
      },
    }, {
      name: "ls",
      description: `List directory contents in the current workspace.${readOnlyNote}`,
      parameters: lsParameters,
      async execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
        signal.throwIfAborted();
        assertOnlyKeys(args, lsKeys, "ls");
        const relative = args.path === undefined ? "" : normalizeWorkspacePath(args.path, true);
        const limit = args.limit ?? 500;
        if (typeof limit !== "number" || !Number.isInteger(limit) || limit < 1 || limit > 1000) {
          throw new Error("limit 必须是 1 到 1000 的整数");
        }
        const entries = await call("fs.list", { path: scoped(relative) }, signal);
        signal.throwIfAborted();
        const sorted = [...entries].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
        const sliced = sorted.slice(0, limit);
        const lines = sliced.map(item => (item.kind === "directory" ? `${item.name}/` : item.name));
        const truncated = sorted.length > limit;
        const text = lines.length
          ? `${lines.join("\n")}${truncated ? `\n\n[${limit} entries limit reached. Total: ${sorted.length}]` : ""}`
          : "(empty directory)";
        return {
          content: [{ type: "text" as const, text }],
          details: { path: relative, total: sorted.length, returned: sliced.length, truncated },
        };
      },
    }, {
      name: "glob",
      description: `Find files matching a glob pattern inside the current workspace, sorted by modification time.${readOnlyNote}`,
      parameters: globParameters,
      async execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
        signal.throwIfAborted();
        assertOnlyKeys(args, globKeys, "glob");
        if (typeof args.pattern !== "string" || !args.pattern.trim() || args.pattern.length > 1000) {
          throw new Error("pattern 必须是 1 到 1000 个字符");
        }
        const base = args.path === undefined ? "" : normalizeWorkspacePath(args.path, true);
        const matched = await call("fs.glob", { path: scoped(base), pattern: args.pattern.trim(), limit: 200 }, signal);
        signal.throwIfAborted();

        const filtered = matched.filter(item => item.root === "workspace" && !hasIgnoredSegment(item.relative));
        const withMtime: { relative: string; modifiedMs: number }[] = [];
        for (const item of filtered) {
          signal.throwIfAborted();
          try {
            const stat = await call("fs.stat", { path: item }, signal);
            withMtime.push({ relative: item.relative, modifiedMs: stat.modifiedMs });
          } catch {
            withMtime.push({ relative: item.relative, modifiedMs: 0 });
          }
        }
        withMtime.sort((a, b) => b.modifiedMs - a.modifiedMs || a.relative.localeCompare(b.relative));
        const paths = withMtime.map(item => item.relative);
        const truncated = matched.length >= 200;
        const text = paths.length
          ? `${paths.join("\n")}${truncated ? "\n\n（结果已达 200 条上限，可缩小目录或模式后重试。）" : ""}`
          : "未找到匹配的文件。";
        return {
          content: [{ type: "text" as const, text }],
          details: { pattern: args.pattern.trim(), path: base, count: paths.length, truncated },
        };
      },
    }, {
      name: "grep",
      description: `Search text file contents in the current workspace by regular expression.${readOnlyNote}`,
      parameters: grepParameters,
      async execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
        signal.throwIfAborted();
        assertOnlyKeys(args, grepKeys, "grep");
        if (typeof args.pattern !== "string" || !args.pattern || args.pattern.length > 1000) {
          throw new Error("pattern 必须是 1 到 1000 个字符");
        }
        const base = args.path === undefined ? "" : normalizeWorkspacePath(args.path, true);
        let include = "**/*";
        if (args.include !== undefined) {
          if (typeof args.include !== "string" || !args.include.trim() || args.include.length > 1000) {
            throw new Error("include 必须是 1 到 1000 个字符");
          }
          include = args.include.trim();
        }
        const ignoreCase = args.ignoreCase ?? false;
        if (typeof ignoreCase !== "boolean") throw new Error("ignoreCase 必须是布尔值");

        let regex: RegExp;
        try {
          regex = new RegExp(args.pattern, ignoreCase ? "i" : "");
        } catch {
          throw new Error("正则表达式语法无效");
        }

        const candidates = await call("fs.glob", { path: scoped(base), pattern: include, limit: 1000 }, signal);
        const matches: string[] = [];
        let truncated = false;
        const decoder = new TextDecoder("utf-8");

        for (const item of candidates) {
          signal.throwIfAborted();
          if (item.root !== "workspace" || hasIgnoredSegment(item.relative)) continue;
          let stat;
          try {
            stat = await call("fs.stat", { path: item }, signal);
          } catch {
            continue;
          }
          if (stat.kind !== "file" || stat.size > maxGrepFileBytes) continue;

          let base64: string;
          try {
            base64 = await call("fs.read", { path: item }, signal);
          } catch {
            continue;
          }
          const bytes = Uint8Array.fromBase64(base64);
          if (looksBinary(bytes)) continue;

          const lines = decoder.decode(bytes).split(/\r?\n/);
          for (let lineIdx = 0; lineIdx < lines.length; lineIdx++) {
            const line = lines[lineIdx]!;
            const sample = line.length > maxGrepLineCheck ? line.slice(0, maxGrepLineCheck) : line;
            if (!regex.test(sample)) continue;
            const preview = line.length > maxGrepLineDisplay ? `${line.slice(0, maxGrepLineDisplay)}…` : line;
            matches.push(`${item.relative}:${lineIdx + 1}: ${preview}`);
            if (matches.length >= maxGrepMatches) {
              truncated = true;
              break;
            }
          }
          if (truncated) break;
        }

        const text = matches.length
          ? `${matches.join("\n")}${truncated ? `\n\n（匹配已达 ${maxGrepMatches} 条上限，可缩小目录或模式后重试。）` : ""}`
          : "未找到匹配的内容。";
        return {
          content: [{ type: "text" as const, text }],
          details: { pattern: args.pattern, path: base, count: matches.length, truncated },
        };
      },
    }];

    if (!readOnly) {
      tools.splice(1, 0, {
        name: "write",
        description: "Write UTF-8 text content to a file in the current workspace, creating parent directories as needed.",
        parameters: writeParameters,
        async execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
          signal.throwIfAborted();
          assertOnlyKeys(args, writeKeys, "write");
          const relative = normalizeWorkspacePath(args.path);
          if (typeof args.content !== "string") throw new Error("content 必须是字符串");
          const dir = parentDir(relative);
          if (dir) {
            await call("fs.mkdir", { path: scoped(dir), recursive: true }, signal);
          }
          const body = utf8ToBase64(args.content);
          await call("fs.write", { path: scoped(relative), body, mode: "atomic" }, signal);
          signal.throwIfAborted();
          return {
            content: [{ type: "text" as const, text: `Successfully wrote ${args.content.length} characters to ${relative}` }],
            details: { path: relative, chars: args.content.length },
          };
        },
      }, {
        name: "edit",
        description: "Edit a single file using exact text replacement. Every edits[].oldText must match a unique, non-overlapping region of the original file.",
        parameters: editParameters,
        async execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
          signal.throwIfAborted();
          assertOnlyKeys(args, editKeys, "edit");
          const relative = normalizeWorkspacePath(args.path);
          const replacements: { oldText: string; newText: string }[] = [];
          if (Array.isArray(args.edits)) {
            for (const item of args.edits) {
              if (!item || typeof item !== "object" || Array.isArray(item)) throw new Error("edits 项必须是对象");
              const entry = item as Record<string, unknown>;
              if (typeof entry.oldText !== "string" || !entry.oldText) throw new Error("edits[].oldText 必须是非空字符串");
              if (typeof entry.newText !== "string") throw new Error("edits[].newText 必须是字符串");
              replacements.push({ oldText: entry.oldText, newText: entry.newText });
            }
          } else if (typeof args.oldText === "string" && typeof args.newText === "string") {
            if (!args.oldText) throw new Error("oldText 必须是非空字符串");
            replacements.push({ oldText: args.oldText, newText: args.newText });
          }
          if (!replacements.length) throw new Error("edits 至少需要包含一条替换");

          const base64 = await call("fs.read", { path: scoped(relative) }, signal);
          const bytes = Uint8Array.fromBase64(base64);
          if (looksBinary(bytes)) throw new Error(`不支持编辑二进制文件：${relative}`);
          const current = new TextDecoder("utf-8").decode(bytes);

          const spans: { start: number; end: number; newText: string }[] = [];
          for (const item of replacements) {
            const first = current.indexOf(item.oldText);
            if (first === -1) throw new Error(`在 ${relative} 中未找到要替换的 oldText`);
            if (current.indexOf(item.oldText, first + 1) !== -1) {
              throw new Error(`在 ${relative} 中找到多处匹配的 oldText，请补充更多上下文使其唯一`);
            }
            spans.push({ start: first, end: first + item.oldText.length, newText: item.newText });
          }
          spans.sort((a, b) => a.start - b.start);
          for (let i = 1; i < spans.length; i++) {
            if (spans[i]!.start < spans[i - 1]!.end) {
              throw new Error(`在 ${relative} 中存在重叠的编辑区域`);
            }
          }
          let updated = current;
          for (let i = spans.length - 1; i >= 0; i--) {
            const span = spans[i]!;
            updated = `${updated.slice(0, span.start)}${span.newText}${updated.slice(span.end)}`;
          }
          if (updated === current) throw new Error("替换后文件内容无变化");
          await call("fs.write", { path: scoped(relative), body: utf8ToBase64(updated), mode: "atomic" }, signal);
          signal.throwIfAborted();
          return {
            content: [{ type: "text" as const, text: `Successfully replaced text in ${relative}.` }],
            details: { path: relative, editCount: spans.length },
          };
        },
      });

      tools.push({
        name: "downloadImage",
        description: "Download a public HTTPS image into the current workspace and return its workspace-relative path and MIME type. Supports PNG, JPEG, WebP, GIF, AVIF and BMP up to 20 MB each; rejects images behind a login, SVG, or local and private-network addresses.",
        parameters: downloadImageParameters,
        async execute(args: Record<string, unknown>, signal: AbortSignal): Promise<ToolResult> {
          signal.throwIfAborted();
          assertOnlyKeys(args, downloadImageKeys, "downloadImage");
          if (typeof args.url !== "string") throw new Error("图片地址无效");
          const url = args.url.trim();
          if (!isPublicHttpsUrl(url)) {
            throw new Error("图片地址须为不含凭据与内网地址的公开 HTTPS 链接");
          }

          const abortSignalCtor = AbortSignal as unknown as {
            timeout(ms: number): AbortSignal;
            any?(signals: AbortSignal[]): AbortSignal;
          };
          const timeoutSignal = abortSignalCtor.timeout(20000);
          const fetchSignal = typeof abortSignalCtor.any === "function"
            ? abortSignalCtor.any([signal, timeoutSignal])
            : timeoutSignal;

          const response = await call("fetch", {
            url,
            method: "GET",
            headers: { accept: "image/png, image/jpeg, image/webp, image/gif, image/avif, image/bmp, */*;q=0.1" },
          }, fetchSignal);
          signal.throwIfAborted();
          if (response.status < 200 || response.status >= 300) {
            throw new Error(`下载图片失败（HTTP ${response.status}）`);
          }
          const bytes = Uint8Array.fromBase64(response.body);
          if (bytes.length === 0 || bytes.length > maxReadBytes) {
            throw new Error("图片为空或超过 20 MB 上限");
          }
          const image = detectImageMime(bytes);
          if (!image) {
            throw new Error("仅支持下载 PNG、JPEG、WebP、GIF、AVIF 或 BMP 图片，不支持 SVG 或其他格式");
          }

          const dir = "assets/chatImages";
          await call("fs.mkdir", { path: scoped(dir), recursive: true }, signal);
          let savedPath = "";
          for (let attempt = 0; attempt < 5; attempt++) {
            const candidate = `${dir}/img_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 10)}.${image.ext}`;
            try {
              await call("fs.write", { path: scoped(candidate), body: response.body, mode: "exclusive" }, signal);
              savedPath = candidate;
              break;
            } catch (error) {
              if (attempt === 4) throw error;
            }
          }
          signal.throwIfAborted();
          return {
            content: [{ type: "text" as const, text: `图片已保存到工作区：${savedPath}\nMIME 类型：${image.mimeType}\n![下载图片](<${savedPath}>)` }],
            details: { path: savedPath, mimeType: image.mimeType },
          };
        },
      });
    }

    return tools;
  },
};

export default plugin;

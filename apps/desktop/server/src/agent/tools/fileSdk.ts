import { access, constants, mkdir, readFile, readdir, stat } from "@coda/file";
import type { ToolResult, ToolSdk } from "@coda/tools-scaffold/runtime";
import { dirname, join } from "node:path";
import type { ResizeOptions } from "@/utils/image/codec";
import { lsDefinition, readDefinition, writeDefinition } from "./fileDefinitions";
import { createEditToolDefinition } from "./fileEdit";
import { detectSupportedImageMimeTypeFromFile, readImage } from "./fileImage";
import { formatSize, maxBytes, truncate } from "./fileOutput";
import { abortableRead, checkAbort, filePath, mutateFile, pathExists, readPath, writeFileSnapshot } from "./filePaths";

type ReadOptions = NonNullable<Parameters<ToolSdk["createReadToolDefinition"]>[1]> & { autoResizeImages?: boolean; resizeOptions?: ResizeOptions };

function page(text: string, path: string, offset?: number, limit?: number): ToolResult {
  const lines = text.split("\n");
  const start = Math.max(0, (offset || 1) - 1);
  if (start >= lines.length) throw new Error(`Offset ${offset} is beyond end of file (${lines.length} lines total)`);
  const end = limit === undefined ? lines.length : Math.min(start + limit, lines.length);
  const truncation = truncate(lines.slice(start, end).join("\n"), "head");
  let output = truncation.content;
  if (truncation.firstLineExceedsLimit) {
    const n = start + 1;
    output = `[Line ${n} is ${formatSize(Buffer.byteLength(lines[start]!))}, exceeds ${formatSize(maxBytes)} limit. Use bash: sed -n '${n}p' ${path} | head -c ${maxBytes}]`;
  } else if (truncation.truncated) {
    const last = start + truncation.outputLines;
    const suffix = truncation.truncatedBy === "bytes" ? ` (${formatSize(maxBytes)} limit)` : "";
    output += `\n\n[Showing lines ${start + 1}-${last} of ${lines.length}${suffix}. Use offset=${last + 1} to continue.]`;
  } else if (end < lines.length) {
    output += `\n\n[${lines.length - end} more lines in file. Use offset=${end + 1} to continue.]`;
  }
  return { content: [{ type: "text", text: output }], structuredContent: output, details: truncation.truncated ? { truncation } : undefined };
}

const createReadToolDefinition: ToolSdk["createReadToolDefinition"] = (cwd, options: ReadOptions = {}) => {
  const ops = options.operations ?? { readFile, access: (path: string) => access(path, constants.R_OK), detectImageMimeType: detectSupportedImageMimeTypeFromFile };
  return {
    ...readDefinition,
    execute: (_id, { path, offset, limit }, signal, _update, ctx) => abortableRead(signal, async () => {
      const target = await readPath(path, ctx?.cwd || cwd);
      checkAbort(signal);
      await ops.access(target);
      checkAbort(signal);
      const mime = await ops.detectImageMimeType?.(target);
      const bytes = await ops.readFile(target);
      return mime ? readImage(bytes, mime, !ctx?.model || ctx.model.input.includes("image"), options.autoResizeImages ?? true,
        ctx?.model?.inputLimits?.images?.resize ?? options.resizeOptions) : page(bytes.toString("utf8"), path, offset, limit);
    }),
  };
};

const createWriteToolDefinition: ToolSdk["createWriteToolDefinition"] = (cwd, options) => ({
  ...writeDefinition,
  async execute(_id, { path, content }, signal, _update, ctx) {
    const destination = filePath(path, ctx?.cwd || cwd);
    return mutateFile(destination, async canonical => {
      checkAbort(signal);
      const parent = dirname(destination);
      if (options?.operations) await options.operations.mkdir(parent);
      else await mkdir(parent, { recursive: true });
      checkAbort(signal);
      if (options?.operations) await options.operations.writeFile(destination, content);
      else await writeFileSnapshot(canonical, content);
      checkAbort(signal);
      return { content: [{ type: "text", text: `Successfully wrote to ${path}` }], details: undefined };
    });
  },
});

const createLsToolDefinition: ToolSdk["createLsToolDefinition"] = (cwd, options) => {
  const ops = options?.operations ?? { exists: pathExists, stat, readdir: (path: string) => readdir(path) };
  return {
    ...lsDefinition,
    execute: (_id, { path, limit = 500 }, signal, _update, ctx) => abortableRead(signal, async () => {
      const dir = filePath(path || ".", ctx?.cwd || cwd);
      if (!await ops.exists(dir)) throw new Error(`Path not found: ${dir}`);
      if (!(await ops.stat(dir)).isDirectory()) throw new Error(`Not a directory: ${dir}`);
      let entries: string[];
      try { entries = await ops.readdir(dir); } catch (e) { throw new Error(`Cannot read directory: ${(e as Error).message}`); }
      const names: string[] = [], notices: string[] = [];
      const details: { entryLimitReached?: number; truncation?: ReturnType<typeof truncate> } = {};
      for (const name of entries.toSorted((a, b) => a.toLowerCase().localeCompare(b.toLowerCase()))) {
        if (names.length >= limit) {
          notices.push(`${limit} entries limit reached. Use limit=${limit * 2} for more`);
          details.entryLimitReached = limit;
          break;
        }
        const entry = await Promise.resolve().then(() => ops.stat(join(dir, name))).catch(() => undefined);
        if (entry) names.push(entry.isDirectory() ? `${name}/` : name);
      }
      if (!names.length) return { content: [{ type: "text", text: "(empty directory)" }], details: undefined };
      const clipped = truncate(names.join("\n"), "head", Number.MAX_SAFE_INTEGER);
      if (clipped.truncated) { details.truncation = clipped; notices.push(`${formatSize(maxBytes)} limit reached`); }
      const text = clipped.content + (notices.length ? `\n\n[${notices.join(". ")}]` : "");
      return { content: [{ type: "text", text }], details: notices.length ? details : undefined };
    }),
  };
};

export function createFileToolSdk(): ToolSdk {
  return { defineTool: tool => tool, createReadToolDefinition, createWriteToolDefinition, createEditToolDefinition,
    createLsToolDefinition, detectSupportedImageMimeTypeFromFile };
}

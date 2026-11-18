import { once } from "node:events";
import { Worker } from "node:worker_threads";
import { posix } from "node:path";
import { z } from "zod";
import type { ToolDefinition, ToolFiles } from "@coda/tools-scaffold/runtime";

// 参照 DSH 的 glob / grep：只在当前工作区内按路径模式找文件、按正则搜内容，经宿主的 files 接口读取，越出工作区的路径由宿主拒绝。
// ACT: 纯 JS 遍历，不依赖 rg / fd 二进制；跳过 .git、node_modules 与 .agent，扫描条目、结果与单文件大小都有上限，超出时提示缩小范围。
const skippedDirectories = new Set([".git", "node_modules", ".agent"]);
const maxDepth = 32;
const maxScannedEntries = 20000;
const maxGlobResults = 200;
const maxGrepMatches = 100;
const maxGrepFileBytes = 2 * 1024 * 1024;
const maxLineLength = 300;
const maxTestedLineLength = 4000;

const globSchema = z.object({
  pattern: z.string().trim().min(1).max(1000).describe('Glob pattern such as "**/*.md" or "assets/*.png". A pattern without "/" matches file names at any depth.'),
  path: z.string().trim().min(1).max(4096).optional().describe("Directory to search, relative to the workspace. Defaults to the workspace root."),
}).strict();

const grepSchema = z.object({
  pattern: z.string().min(1).max(1000).describe("JavaScript regular expression to search for."),
  path: z.string().trim().min(1).max(4096).optional().describe("File or directory to search, relative to the workspace. Defaults to the workspace root."),
  include: z.string().trim().min(1).max(1000).optional().describe('One glob filter for files to search, such as "*.md" or "scripts/**/*.txt". A filter without "/" matches file names.'),
  ignoreCase: z.boolean().optional().describe("Case-insensitive search. Defaults to false."),
}).strict();

type FoundFile = { path: string; mtimeMs: number; size: number };

function matcher(pattern: string) {
  const glob = new Bun.Glob(pattern);
  const basenameOnly = !pattern.includes("/");
  return (path: string) => glob.match(basenameOnly ? posix.basename(path) : path);
}

function isSkippable(error: unknown) {
  const code = (error as NodeJS.ErrnoException)?.code;
  return code === "ENOENT" || code === "EACCES" || code === "EPERM" || code === "ELOOP" || code === "ENOTDIR";
}

// 从 root 开始广度遍历，root 本身是文件时只返回它。
async function collectFiles(files: ToolFiles, root: string, signal?: AbortSignal) {
  const found: FoundFile[] = [];
  const rootStat = await files.stat(root, true);
  if (rootStat.isFile()) return { found: [{ path: root, mtimeMs: rootStat.mtimeMs, size: rootStat.size }], truncated: false };
  if (!rootStat.isDirectory()) throw new Error(`不是文件或目录：${root}`);
  const queue: { path: string; depth: number }[] = [{ path: root, depth: 0 }];
  let scanned = 0;
  while (queue.length) {
    signal?.throwIfAborted();
    const directory = queue.shift()!;
    const names = await files.readdir(directory.path, true).catch(error => { if (isSkippable(error)) return [] as string[]; throw error; });
    for (const name of names.sort()) {
      if (++scanned > maxScannedEntries) return { found, truncated: true };
      const path = directory.path === "." ? name : posix.join(directory.path, name);
      const info = await files.stat(path, true).catch(error => { if (isSkippable(error)) return undefined; throw error; });
      if (!info) continue;
      if (info.isDirectory()) {
        if (!skippedDirectories.has(name) && directory.depth < maxDepth) queue.push({ path, depth: directory.depth + 1 });
      } else if (info.isFile()) {
        found.push({ path, mtimeMs: info.mtimeMs, size: info.size });
      }
    }
  }
  return { found, truncated: false };
}

const scanNote = (truncated: boolean) => truncated ? `\n[Stopped after scanning ${maxScannedEntries} entries; narrow path or pattern.]` : "";

// 保留 JavaScript 正则语义；文件授权、读取都留在宿主，worker 只接收已授权的文本。
const grepWorkerSource = String.raw`
  const { parentPort, workerData } = require("node:worker_threads");
  const regex = new RegExp(workerData.pattern, workerData.flags);
  parentPort.postMessage("ready");
  parentPort.on("message", ({ text, remaining }) => {
    const lines = text.split(/\r?\n/);
    const matches = [];
    let total = 0;
    for (let index = 0; index < lines.length; index++) {
      const line = lines[index];
      if (!regex.test(line.slice(0, workerData.maxTestedLineLength))) continue;
      total++;
      if (matches.length < remaining) {
        const shown = line.length > workerData.maxLineLength ? line.slice(0, workerData.maxLineLength) + "…" : line;
        matches.push((index + 1) + ": " + shown);
      }
    }
    parentPort.postMessage({ total, matches });
  });
`;

export function createSearchTools(files: ToolFiles): ToolDefinition[] {
  return [
    {
      name: "glob",
      label: "按路径查找文件",
      description: `Find files (not directories) in the workspace whose paths match a glob pattern. Returns up to ${maxGlobResults} workspace-relative paths, newest first. Skips .git, node_modules and .agent.`,
      promptSnippet: "Find workspace files by path pattern.",
      promptGuidelines: ["Use glob, not shell find or ls -R, to discover files by path pattern."],
      parameters: z.toJSONSchema(globSchema, { io: "input", target: "draft-07" }),
      executionMode: "parallel",
      async execute(_toolCallId, params, signal) {
        const { pattern, path = "." } = globSchema.parse(params);
        const matches = matcher(pattern);
        const { found, truncated } = await collectFiles(files, path, signal);
        const hits = found.filter(file => matches(path === "." ? file.path : posix.relative(path, file.path) || posix.basename(file.path)))
          .sort((a, b) => b.mtimeMs - a.mtimeMs);
        const shown = hits.slice(0, maxGlobResults);
        const text = shown.length
          ? `${shown.map(file => file.path).join("\n")}${hits.length > shown.length ? `\n[Showing ${shown.length} of ${hits.length} matches; narrow the pattern or path.]` : ""}${scanNote(truncated)}`
          : `No files found.${scanNote(truncated)}`;
        return { content: [{ type: "text", text }], details: { paths: shown.map(file => file.path), total: hits.length, truncated } };
      },
    },
    {
      name: "grep",
      label: "搜索文件内容",
      description: `Search workspace file contents with a JavaScript regular expression. Returns matching lines as path:line: text, up to ${maxGrepMatches} matches. Skips binary files, files over 2 MB, .git, node_modules and .agent.`,
      promptSnippet: "Search workspace file contents by regular expression.",
      promptGuidelines: ["Use grep, not shell grep or rg, to search file contents; use read on a matched file when you need surrounding context."],
      parameters: z.toJSONSchema(grepSchema, { io: "input", target: "draft-07" }),
      executionMode: "parallel",
      async execute(_toolCallId, params, signal) {
        const { pattern, path = ".", include, ignoreCase } = grepSchema.parse(params);
        const included = include ? matcher(include) : undefined;
        let truncated = false;
        signal?.throwIfAborted();
        const lines: string[] = [];
        let total = 0;
        const worker = new Worker(grepWorkerSource, {
          eval: true, workerData: { pattern, flags: ignoreCase ? "i" : "", maxTestedLineLength, maxLineLength },
        });
        // 每个文件有独立的匹配预算，目录遍历和文件读取不占用它。
        const nextResult = () => once(worker, "message", {
          signal: AbortSignal.any([AbortSignal.timeout(3000), ...(signal ? [signal] : [])]),
        });
        try {
          await nextResult();
          const scan = await collectFiles(files, path, signal);
          truncated = scan.truncated;
          for (const file of scan.found) {
            signal?.throwIfAborted();
            if (file.size > maxGrepFileBytes || (included && !included(path === "." ? file.path : posix.relative(path, file.path) || posix.basename(file.path)))) continue;
            const bytes = await files.readFile(file.path, true).catch(error => { if (isSkippable(error)) return undefined; throw error; });
            if (!bytes || bytes.subarray(0, 8192).includes(0)) continue;
            signal?.throwIfAborted();
            worker.postMessage({ text: bytes.toString("utf8"), remaining: maxGrepMatches - lines.length });
            const [result] = await nextResult() as [{ total: number; matches: string[] }];
            total += result.total;
            for (const match of result.matches) lines.push(file.path + ":" + match);
          }
        } catch (error) {
          signal?.throwIfAborted();
          if ((error as Error).name === "AbortError") throw new Error("正则匹配超时，请简化表达式或缩小搜索范围", { cause: error });
          throw error;
        } finally {
          void worker.terminate();
        }
        const body = lines.length
          ? `${lines.join("\n")}${total > lines.length ? `\n[Showing ${lines.length} of ${total} matches; narrow the pattern, path or include.]` : ""}`
          : "No matches found.";
        return { content: [{ type: "text", text: `${body}${scanNote(truncated)}` }], details: { total, truncated } };
      },
    },
  ];
}

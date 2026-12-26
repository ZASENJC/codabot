import type { AgentSubAgent, AgentToolCall } from "@coda/contracts/agent/types";
import { toolActionFromArgs, toolLabel } from "@/components/bot/botToolLabels";

export type DiffSegment = { text: string; strong?: boolean };

export type DiffLine = {
  kind: "context" | "add" | "del";
  segments: DiffSegment[];
  oldLine?: number;
  newLine?: number;
};

export type HarnessDiffData = {
  path: string;
  mode: "edit" | "write";
  added: number;
  removed: number;
  lines: DiffLine[];
  truncated: boolean;
  copyText: string;
};

export type HarnessTerminalData = {
  command: string;
  output: string;
  exitCode?: number;
  /** bash 以 background 启动的会话后台服务：成功只代表已经起来，没有退出码。 */
  background?: boolean;
};

const maxDiffPreviewLines = 240;
const maxLcsCells = 40_000;
// eslint-disable-next-line no-control-regex
const ansiEscapePattern = /\x1b\[[0-9;?]*[ -/]*[@-~]/g;
const exitCodeTailPattern = /\n*Command exited with code (\d+)\s*$/;

export function isDiffTool(name: string): boolean {
  const lowered = name.toLowerCase();
  return lowered === "edit" || lowered === "write";
}

export function isTerminalTool(name: string): boolean {
  const lowered = name.toLowerCase();
  return lowered === "bash" || lowered === "shell";
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  if (!value || typeof value !== "object") return undefined;
  return value as Record<string, unknown>;
}

function readString(record: Record<string, unknown> | undefined, keys: readonly string[]): string {
  if (!record) return "";
  for (const key of keys) {
    const val = record[key];
    if (typeof val === "string" && val.length > 0) return val;
  }
  return "";
}

function splitLines(text: string): string[] {
  if (!text) return [];
  const normalized = text.replace(/\r\n/g, "\n");
  const lines = normalized.split("\n");
  if (lines.length > 1 && lines.at(-1) === "") lines.pop();
  return lines;
}

function buildWordPairSegments(oldLine: string, newLine: string): { del: DiffSegment[]; add: DiffSegment[] } {
  let prefix = 0;
  const maxPrefix = Math.min(oldLine.length, newLine.length);
  while (prefix < maxPrefix && oldLine[prefix] === newLine[prefix]) prefix++;

  let suffix = 0;
  const maxSuffix = Math.min(oldLine.length - prefix, newLine.length - prefix);
  while (suffix < maxSuffix && oldLine[oldLine.length - 1 - suffix] === newLine[newLine.length - 1 - suffix]) suffix++;

  const oldMid = oldLine.slice(prefix, oldLine.length - suffix);
  const newMid = newLine.slice(prefix, newLine.length - suffix);
  const hasChange = oldMid.length > 0 || newMid.length > 0;
  const wholeLineChanged = prefix === 0 && suffix === 0;

  if (!hasChange || wholeLineChanged) {
    return { del: [{ text: oldLine }], add: [{ text: newLine }] };
  }

  const del: DiffSegment[] = [];
  if (prefix > 0) del.push({ text: oldLine.slice(0, prefix) });
  if (oldMid.length > 0) del.push({ text: oldMid, strong: true });
  if (suffix > 0) del.push({ text: oldLine.slice(oldLine.length - suffix) });

  const add: DiffSegment[] = [];
  if (prefix > 0) add.push({ text: newLine.slice(0, prefix) });
  if (newMid.length > 0) add.push({ text: newMid, strong: true });
  if (suffix > 0) add.push({ text: newLine.slice(newLine.length - suffix) });

  return { del, add };
}

function diffLinePair(oldLines: string[], newLines: string[]): DiffLine[] {
  const m = oldLines.length;
  const n = newLines.length;

  type RawOp = { kind: "context" | "add" | "del"; text: string };
  const ops: RawOp[] = [];

  if (m * n <= maxLcsCells && m > 0 && n > 0) {
    const dp = new Uint32Array((m + 1) * (n + 1));
    const stride = n + 1;
    for (let i = m - 1; i >= 0; i--) {
      for (let j = n - 1; j >= 0; j--) {
        if (oldLines[i] === newLines[j]) {
          dp[i * stride + j] = dp[(i + 1) * stride + (j + 1)]! + 1;
        } else {
          const down = dp[(i + 1) * stride + j]!;
          const right = dp[i * stride + (j + 1)]!;
          dp[i * stride + j] = down >= right ? down : right;
        }
      }
    }
    let i = 0;
    let j = 0;
    while (i < m && j < n) {
      if (oldLines[i] === newLines[j]) {
        ops.push({ kind: "context", text: oldLines[i]! });
        i++;
        j++;
      } else if (dp[(i + 1) * stride + j]! >= dp[i * stride + (j + 1)]!) {
        ops.push({ kind: "del", text: oldLines[i]! });
        i++;
      } else {
        ops.push({ kind: "add", text: newLines[j]! });
        j++;
      }
    }
    while (i < m) ops.push({ kind: "del", text: oldLines[i++]! });
    while (j < n) ops.push({ kind: "add", text: newLines[j++]! });
  } else {
    for (const text of oldLines) ops.push({ kind: "del", text });
    for (const text of newLines) ops.push({ kind: "add", text });
  }

  // 相邻成对的删改行计算词级高亮（--uiDiffDelStrong / --uiDiffAddStrong）
  const result: DiffLine[] = [];
  let idx = 0;
  while (idx < ops.length) {
    if (ops[idx]!.kind === "del") {
      const delStart = idx;
      while (idx < ops.length && ops[idx]!.kind === "del") idx++;
      const addStart = idx;
      while (idx < ops.length && ops[idx]!.kind === "add") idx++;
      const delCount = addStart - delStart;
      const addCount = idx - addStart;
      const pairCount = delCount === addCount && delCount <= 8 ? delCount : 0;
      const delLines: DiffLine[] = [];
      const addLines: DiffLine[] = [];
      for (let k = 0; k < delCount; k++) {
        if (k < pairCount) {
          const paired = buildWordPairSegments(ops[delStart + k]!.text, ops[addStart + k]!.text);
          delLines.push({ kind: "del", segments: paired.del });
          addLines.push({ kind: "add", segments: paired.add });
        } else {
          delLines.push({ kind: "del", segments: [{ text: ops[delStart + k]!.text }] });
        }
      }
      for (let k = pairCount; k < addCount; k++) {
        addLines.push({ kind: "add", segments: [{ text: ops[addStart + k]!.text }] });
      }
      result.push(...delLines, ...addLines);
    } else {
      result.push({ kind: ops[idx]!.kind, segments: [{ text: ops[idx]!.text }] });
      idx++;
    }
  }
  return result;
}

export function extractToolPath(tool: AgentToolCall): string {
  return readString(asRecord(tool.args), ["path", "file_path", "filePath", "target", "file"]);
}

const diffDataCache = new WeakMap<Record<string, unknown>, { name: string; value: HarnessDiffData | undefined }>();

export function extractDiffData(tool: AgentToolCall): HarnessDiffData | undefined {
  if (!isDiffTool(tool.name)) return undefined;
  const args = asRecord(tool.args);
  if (!args) return undefined;
  const lowered = tool.name.toLowerCase();
  const cached = diffDataCache.get(args);
  if (cached && cached.name === lowered) return cached.value;

  const computed = computeDiffData(tool, args, lowered);
  diffDataCache.set(args, { name: lowered, value: computed });
  return computed;
}

function computeDiffData(tool: AgentToolCall, args: Record<string, unknown>, lowered: string): HarnessDiffData | undefined {
  const path = extractToolPath(tool) || "未命名文件";

  if (lowered === "write") {
    const content = typeof args.content === "string" ? args.content : undefined;
    if (content === undefined) return undefined;
    const rawLines = splitLines(content);
    const added = rawLines.length;
    const truncated = rawLines.length > maxDiffPreviewLines;
    const preview = rawLines.slice(0, maxDiffPreviewLines).map((text, index): DiffLine => ({
      kind: "add",
      segments: [{ text }],
      newLine: index + 1,
    }));
    return { path, mode: "write", added, removed: 0, lines: preview, truncated, copyText: content };
  }

  // edit 工具：兼容 edits[] 以及单组 oldText/newText、old_string/new_string
  const pairs: { oldText: string; newText: string }[] = [];
  if (Array.isArray(args.edits)) {
    for (const item of args.edits) {
      const record = asRecord(item);
      if (!record) continue;
      const oldText = typeof record.oldText === "string"
        ? record.oldText
        : typeof record.old_text === "string"
          ? record.old_text
          : typeof record.old_string === "string"
            ? record.old_string
            : undefined;
      const newText = typeof record.newText === "string"
        ? record.newText
        : typeof record.new_text === "string"
          ? record.new_text
          : typeof record.new_string === "string"
            ? record.new_string
            : undefined;
      if (oldText !== undefined && newText !== undefined) pairs.push({ oldText, newText });
    }
  } else {
    const oldText = typeof args.oldText === "string"
      ? args.oldText
      : typeof args.old_text === "string"
        ? args.old_text
        : typeof args.old_string === "string"
          ? args.old_string
          : undefined;
    const newText = typeof args.newText === "string"
      ? args.newText
      : typeof args.new_text === "string"
        ? args.new_text
        : typeof args.new_string === "string"
          ? args.new_string
          : undefined;
    if (oldText !== undefined && newText !== undefined) pairs.push({ oldText, newText });
  }
  if (!pairs.length) return undefined;

  const allLines: DiffLine[] = [];
  let added = 0;
  let removed = 0;
  const copyChunks: string[] = [];

  for (const pair of pairs) {
    const chunk = diffLinePair(splitLines(pair.oldText), splitLines(pair.newText));
    for (const line of chunk) {
      if (line.kind === "add") added++;
      else if (line.kind === "del") removed++;
      allLines.push(line);
      const prefix = line.kind === "add" ? "+" : line.kind === "del" ? "-" : " ";
      copyChunks.push(`${prefix}${line.segments.map(seg => seg.text).join("")}`);
    }
  }

  const truncated = allLines.length > maxDiffPreviewLines;
  return {
    path,
    mode: "edit",
    added,
    removed,
    lines: truncated ? allLines.slice(0, maxDiffPreviewLines) : allLines,
    truncated,
    copyText: copyChunks.join("\n"),
  };
}

export function extractDiffCounts(tool: AgentToolCall): { added: number; removed: number } | undefined {
  const diff = extractDiffData(tool);
  return diff ? { added: diff.added, removed: diff.removed } : undefined;
}

export function extractTerminalData(tool: AgentToolCall): HarnessTerminalData | undefined {
  if (!isTerminalTool(tool.name)) return undefined;
  const args = asRecord(tool.args);
  const command = readString(args, ["command", "cmd", "script"]);
  let output = "";
  let exitCode: number | undefined;

  if (typeof tool.result === "string") {
    const raw = tool.result.replace(ansiEscapePattern, "");
    try {
      const parsed: unknown = JSON.parse(raw);
      const record = asRecord(parsed);
      if (record && (typeof record.output === "string" || typeof record.exit_code === "number" || typeof record.exitCode === "number")) {
        output = typeof record.output === "string" ? record.output.replace(ansiEscapePattern, "") : raw;
        if (typeof record.exit_code === "number") exitCode = record.exit_code;
        else if (typeof record.exitCode === "number") exitCode = record.exitCode;
      } else {
        output = raw;
      }
    } catch {
      output = raw;
    }
    const tailMatch = exitCodeTailPattern.exec(output);
    if (tailMatch) {
      if (exitCode === undefined) exitCode = Number(tailMatch[1]);
      output = output.replace(exitCodeTailPattern, "");
    }
  }

  const background = args?.background === true;
  if (exitCode === undefined) {
    if (tool.status === "success" && !background) exitCode = 0;
    else if (tool.status === "error") exitCode = 1;
  }

  if (!command && !output && exitCode === undefined) return undefined;
  return { command, output, exitCode, ...(background ? { background } : {}) };
}

export function formatDurationMs(durationMs?: number): string {
  if (durationMs === undefined || !Number.isFinite(durationMs) || durationMs < 0) return "";
  if (durationMs < 1000) return `${Math.round(durationMs)}ms`;
  if (durationMs < 60_000) return `${(durationMs / 1000).toFixed(1)}s`;
  const minutes = Math.floor(durationMs / 60_000);
  const seconds = Math.round((durationMs % 60_000) / 1000);
  return seconds > 0 ? `${minutes}m ${seconds}s` : `${minutes}m`;
}

export function formatToolStepTarget(tool: AgentToolCall): string {
  const args = asRecord(tool.args);
  if (!args) return "";
  if (isTerminalTool(tool.name)) {
    const command = readString(args, ["command", "cmd", "script"]);
    const firstLine = command.split(/\r?\n/)[0]?.trim() ?? "";
    return firstLine.length > 72 ? `${firstLine.slice(0, 72)}…` : firstLine;
  }
  if (tool.name === "bashOutput" || tool.name === "bashStop") return readString(args, ["id"]) || "全部后台服务";
  const pattern = readString(args, ["pattern", "query", "url"]);
  // 搜索先看检索式，目录是次要信息。
  const path = /^(?:grep|glob|find)$/i.test(tool.name) && pattern ? "" : extractToolPath(tool);
  if (path) return path;
  return pattern.length > 72 ? `${pattern.slice(0, 72)}…` : pattern;
}

/** 运行中的一次工具调用写成一句，给子代理小块当「当前动作」。 */
export function toolActivity(tool: AgentToolCall): string {
  return [toolLabel(tool.name, "running", toolActionFromArgs(tool.name, tool.args)), formatToolStepTarget(tool)].filter(Boolean).join(" ");
}

export type SubAgentTask = {
  name: string;
  task: string;
  /** 交给团队或远端 A2A 时的名称。 */
  team: string;
  fork: boolean;
  /** 这次调用只委派了这一个。 */
  only: boolean;
  /** 调用返回后才有。 */
  status: AgentSubAgent["status"] | "";
  result: string;
};

/** 一次 `subAgent` / `runTeam` 调用里的各个任务；结果按下达的次序返回，还没返回时 `status` 为空。 */
export function readSubAgentTasks(tool: AgentToolCall): SubAgentTask[] {
  if (tool.name !== "subAgent" && tool.name !== "runTeam") return [];
  const args = asRecord(tool.args);
  const tasks = Array.isArray(args?.tasks) ? args.tasks : args?.task ? [args] : [];
  let results: unknown;
  try {
    results = typeof tool.result === "string" ? asRecord(JSON.parse(tool.result))?.tasks : undefined;
  } catch {
    results = undefined;
  }
  return tasks.map((item, index) => {
    const task = asRecord(item);
    const output = Array.isArray(results) ? asRecord(results[index]) : undefined;
    // 整次调用没跑起来时，各任务都显示同一条原因。
    const result = output ? output.result : tool.status === "error" ? tool.result : undefined;
    return {
      name: readString(task, ["name", "team"]) || "子代理",
      task: readString(task, ["task"]),
      team: readString(task, ["team"]),
      fork: task?.context === "fork",
      only: tasks.length === 1,
      status: readString(output, ["status"]) as SubAgentTask["status"],
      result: typeof result === "string" ? result : result === undefined || result === null ? "" : JSON.stringify(result, null, 2),
    };
  });
}

export function extractThinkingSnippet(raw: string): { lineIndex: number; text: string } | null {
  if (!raw) return null;
  const lines = raw
    .split(/\r?\n/)
    .map(line =>
      line
        .trim()
        .replace(/^#{1,6}\s+/, "")
        .replace(/^[-*+]\s+/, "")
        .replace(/^\d+[.)]\s+/, "")
        .replace(/[*_`~]+/g, "")
        .replace(/\s+/g, " ")
        .trim(),
    )
    .filter(Boolean);
  if (!lines.length) return null;
  let pickedIndex = lines.length - 1;
  if (lines[pickedIndex]!.length < 4 && lines.length >= 2) {
    pickedIndex = lines.length - 2;
  }
  const picked = lines[pickedIndex]!;
  const text = picked.length > 72 ? `${picked.slice(0, 72)}…` : picked;
  return { lineIndex: pickedIndex, text };
}

export function formatHarnessMessageTime(value?: string | number, nowMs = Date.now()): { short: string; full: string; iso: string } | null {
  if (value === undefined || value === null || value === "") return null;
  const ms = typeof value === "number" ? value : Date.parse(value);
  if (!Number.isFinite(ms) || ms <= 0) return null;
  const date = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  const full = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
  // 与 Harness 左侧栏 formatShortTime 一致的紧凑相对时间（now / 5m / 2h / 3d / 2w / 3mo / 1y）。
  const diffSec = Math.max(0, Math.floor((nowMs - ms) / 1000));
  let short: string;
  if (diffSec < 60) {
    short = "now";
  } else {
    const diffMin = Math.floor(diffSec / 60);
    if (diffMin < 60) {
      short = `${diffMin}m`;
    } else {
      const diffHour = Math.floor(diffMin / 60);
      if (diffHour < 24) {
        short = `${diffHour}h`;
      } else {
        const diffDay = Math.floor(diffHour / 24);
        if (diffDay < 7) short = `${diffDay}d`;
        else if (diffDay < 30) short = `${Math.floor(diffDay / 7)}w`;
        else if (diffDay < 365) short = `${Math.floor(diffDay / 30)}mo`;
        else short = `${Math.floor(diffDay / 365)}y`;
      }
    }
  }
  return { short, full, iso: date.toISOString() };
}

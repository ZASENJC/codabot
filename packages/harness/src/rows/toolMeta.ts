// 外部内核会话（Antigravity、远程 Claude Code）的工具调用与思考如何成行：图标、名称、目标摘要、Diff 统计，以及把连续的
// 工具调用收成执行时间线（与内置内核 Harness 视图同一套规则：连续两个及以上的工具调用合成一条可展开的时间线）。
import type { Component } from "vue";
import {
  IconArrowsExchange,
  IconAtom,
  IconFileDiff,
  IconFileText,
  IconMessageQuestion,
  IconSearch,
  IconTerminal2,
  IconTool,
  IconTrash,
  IconWorld,
} from "@tabler/icons-vue";
import type { AcpDiffBlock, AcpMessage, AcpToolCall } from "@coda/contracts/harnessAcp";
import { collapseDiff, diffLines, type DiffRow } from "../remote/sync/lineDiff";

/** 消息列表的一项：ACP 消息，加上 CC 会话记录才有的分界 / 提示 / 打断（`note`）、排队送达、图片数与斜杠命令标记。 */
export type RowMessage = AcpMessage & {
  note?: { kind: "divider" | "notice" | "interrupted"; text: string; level?: string };
  queued?: boolean;
  images?: number;
  command?: boolean;
};

export type AcpToolState = "running" | "pending" | "completed" | "failed";

/** ACP 的 `ToolCallStatus`：`pending` / `in_progress` / `completed` / `failed`，其余按执行中看待。 */
export function toolState(status: string): AcpToolState {
  if (status === "completed" || status === "failed" || status === "pending") return status;
  return "running";
}

// ACP `ToolKind` 的中文名，工具没有独立名称（只有标题）时用它。
const kindLabels: Record<string, string> = {
  execute: "运行命令",
  edit: "编辑文件",
  read: "读取",
  search: "搜索",
  fetch: "获取网页",
  delete: "删除",
  move: "移动",
  think: "思考",
  switch_mode: "切换模式",
};

const kindIcons: Record<string, Component> = {
  execute: IconTerminal2,
  edit: IconFileDiff,
  read: IconFileText,
  search: IconSearch,
  fetch: IconWorld,
  delete: IconTrash,
  move: IconArrowsExchange,
  think: IconAtom,
};

export function isTerminalTool(tool: AcpToolCall): boolean {
  const name = tool.name.toLowerCase();
  return tool.kind === "execute" || name.includes("command") || name === "bash" || name === "shell";
}

const backgroundToolNames = new Set(["bashoutput", "taskoutput", "killshell", "taskstop", "monitor"]);

/** 后台命令启动或后台任务读写工具：在对话流里保持折叠，详细输出收进输入框上方的固定任务条。 */
export function isBackgroundTool(tool: AcpToolCall): boolean {
  if (backgroundToolNames.has(tool.name.toLowerCase())) return true;
  if (tool.args && typeof tool.args === "object" && (tool.args as Record<string, unknown>).run_in_background === true) return true;
  return typeof tool.output === "string" && /^Command running in background with ID:/i.test(tool.output.trim());
}

const imageGenToolNames = new Set([
  "generateimage",
  "imagegeneration",
  "createimage",
  "texttoimage",
  "makeimage",
]);

function normalizedToolSuffix(name: string): string {
  const leaf = name.split(/__|[:/]/).pop() ?? name;
  return leaf.replace(/[^a-z0-9]/gi, "").toLowerCase();
}

export function isImageGenTool(tool: AcpToolCall): boolean {
  return imageGenToolNames.has(normalizedToolSuffix(tool.name));
}

export function isActiveImageGenTool(tool: AcpToolCall): boolean {
  return isImageGenTool(tool) && toolState(tool.status) === "running";
}

export function imageGenAspectRatio(tool: AcpToolCall): string | undefined {
  const ratio = readString(tool.args, ["ratio", "aspectRatio", "aspect_ratio", "size"]);
  return ratio || undefined;
}

export function imageGenStatus(tool: AcpToolCall): string {
  const prompt = oneLine(readString(tool.args, ["prompt", "Prompt", "description", "Description"]));
  if (!prompt) return "正在生成图片";
  const snippet = prompt.length > 28 ? `${prompt.slice(0, 28)}…` : prompt;
  return `正在生成图片 · ${snippet}`;
}

export function toolIcon(tool: AcpToolCall): Component {
  if (questionItems(tool).length) return IconMessageQuestion;
  if (isTerminalTool(tool)) return IconTerminal2;
  if (tool.diffs?.length) return IconFileDiff;
  return kindIcons[tool.kind] ?? IconTool;
}

/** 行首名称：有独立工具名就用它（如 `run_command`），否则用工具类型的中文名。 */
export function toolLabel(tool: AcpToolCall): string {
  if (questionItems(tool).length) return "提问";
  if (tool.name && tool.name !== tool.title) return tool.name;
  return kindLabels[tool.kind] ?? "工具调用";
}

function oneLine(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

function readString(value: unknown, keys: readonly string[]): string {
  if (!value || typeof value !== "object") return "";
  const record = value as Record<string, unknown>;
  for (const key of keys) {
    const found = record[key];
    if (typeof found === "string" && found.trim()) return found;
  }
  return "";
}

export type AcpQuestionItem = { question: string; options: string[]; multi: boolean };

/** 提问类调用（`agy` 的 ask_question）参数里的问题：`questions: [{ question, options, is_multi_select }]`；不是提问时为空。 */
export function questionItems(tool: AcpToolCall): AcpQuestionItem[] {
  const list = tool.args && typeof tool.args === "object" ? (tool.args as Record<string, unknown>).questions : undefined;
  if (!Array.isArray(list)) return [];
  return list.flatMap(item => {
    const question = readString(item, ["question"]);
    if (!question) return [];
    const options = (item as Record<string, unknown>).options;
    return [{
      question,
      options: Array.isArray(options) ? options.filter((option): option is string => typeof option === "string" && Boolean(option.trim())) : [],
      multi: (item as Record<string, unknown>).is_multi_select === true,
    }];
  });
}

export function terminalCommand(tool: AcpToolCall): string {
  return readString(tool.args, ["command", "CommandLine", "commandLine", "cmd", "script"]);
}

export function shortPath(path: string, directory?: string): string {
  if (!path) return "";
  if (directory && path.startsWith(directory)) {
    const rest = path.slice(directory.length).replace(/^[/\\]+/, "");
    if (rest) return rest;
  }
  return path;
}

/** 行内的目标摘要：标题（与名称不同时）、命令、文件路径，取第一个有的；完整内容放悬停提示。 */
export function toolTarget(tool: AcpToolCall, directory?: string): string {
  const questions = questionItems(tool);
  if (questions.length) return oneLine(questions[0]!.question) + (questions.length > 1 ? ` 等 ${questions.length} 个问题` : "");
  if (tool.title && tool.title !== tool.name) return oneLine(tool.title);
  if (isTerminalTool(tool)) {
    const command = terminalCommand(tool);
    if (command) return oneLine(command);
  }
  const path = tool.locations?.[0] ?? tool.diffs?.[0]?.path ?? readString(tool.args, ["path", "Path", "file_path", "filePath", "AbsolutePath", "TargetFile"]);
  if (path) return shortPath(path, directory);
  return oneLine(readString(tool.args, ["query", "pattern", "url", "Query", "Url"]));
}

export function hasArgs(args: unknown): boolean {
  if (!args || typeof args !== "object") return false;
  return Object.keys(args as Record<string, unknown>).length > 0;
}

export function formatJson(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

export type AcpDiffView = { path: string; rows: DiffRow[]; added: number; removed: number };

const diffCache = new WeakMap<AcpDiffBlock, AcpDiffView>();
const diffLruMax = 256;
const diffLru = new Map<string, { oldText: string; newText: string; view: AcpDiffView }>();

function hashText(text: string): number {
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i += 1) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}

/** 按行对比旧文与新文，只留改动附近的上下文；按对象与内容双层缓存，避免重建消息数组时重复做行级 diff。 */
export function diffView(diff: AcpDiffBlock): AcpDiffView {
  const cached = diffCache.get(diff);
  if (cached) return cached;
  const oldText = diff.oldText ?? "";
  const newText = diff.newText;
  const key = `${diff.path}\0${oldText.length}\0${newText.length}\0${hashText(oldText)}\0${hashText(newText)}`;
  const hit = diffLru.get(key);
  if (hit && hit.oldText === oldText && hit.newText === newText) {
    diffLru.delete(key);
    diffLru.set(key, hit);
    diffCache.set(diff, hit.view);
    return hit.view;
  }
  const lines = diffLines(oldText, newText);
  let added = 0;
  let removed = 0;
  for (const line of lines) {
    if (line.kind === "add") added += 1;
    else if (line.kind === "del") removed += 1;
  }
  const view = { path: diff.path, rows: collapseDiff(lines), added, removed };
  diffCache.set(diff, view);
  if (diffLru.has(key)) diffLru.delete(key);
  diffLru.set(key, { oldText, newText, view });
  if (diffLru.size > diffLruMax) {
    const oldest = diffLru.keys().next().value;
    if (oldest !== undefined) diffLru.delete(oldest);
  }
  return view;
}

export function diffTotals(tools: readonly AcpToolCall[]): { added: number; removed: number } | undefined {
  let added = 0;
  let removed = 0;
  let any = false;
  for (const tool of tools) {
    for (const diff of tool.diffs ?? []) {
      const view = diffView(diff);
      added += view.added;
      removed += view.removed;
      any = true;
    }
  }
  return any ? { added, removed } : undefined;
}

export function formatSeconds(ms: number): string {
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)} 秒`;
  const minutes = Math.floor(seconds / 60);
  const rest = Math.round(seconds % 60);
  return rest ? `${minutes} 分 ${rest} 秒` : `${minutes} 分`;
}

export type AcpBlock =
  | { kind: "thinking"; key: string; text: string; live: boolean; duration: string }
  | { kind: "text"; key: string; text: string; live: boolean }
  | { kind: "tool"; key: string; tool: AcpToolCall }
  | {
    kind: "timeline";
    key: string;
    tools: AcpToolCall[];
    state: "running" | "failed" | "done";
    latest: string;
    diff?: { added: number; removed: number };
  };

/**
 * 把一条助手消息拆成显示块。`live`：这条消息仍在生成（会话运行中的最后一条），它的最后一段思考算作「正在思考」，
 * 最后一段正文按流式渲染（未闭合的 Markdown 语法先不展开）。
 */
export function buildAcpBlocks(message: AcpMessage, live: boolean, directory?: string): AcpBlock[] {
  const parts = message.parts?.length ? message.parts : message.text ? [{ type: "text" as const, text: message.text }] : [];
  const blocks: AcpBlock[] = [];
  let tools: AcpToolCall[] = [];

  const flush = () => {
    if (!tools.length) return;
    if (tools.length === 1) {
      blocks.push({ kind: "tool", key: tools[0]!.toolCallId, tool: tools[0]! });
    } else {
      const states = tools.map(tool => toolState(tool.status));
      const last = tools[tools.length - 1]!;
      blocks.push({
        kind: "timeline",
        key: `${message.id}:timeline:${tools[0]!.toolCallId}`,
        tools,
        state: states.some(state => state === "running" || state === "pending") ? "running" : states.includes("failed") ? "failed" : "done",
        latest: [toolLabel(last), toolTarget(last, directory)].filter(Boolean).join(" · "),
        diff: diffTotals(tools),
      });
    }
    tools = [];
  };

  parts.forEach((part, index) => {
    if (part.type === "tool") {
      if (isActiveImageGenTool(part.tool)) {
        flush();
        blocks.push({ kind: "tool", key: part.tool.toolCallId, tool: part.tool });
        return;
      }
      tools.push(part.tool);
      return;
    }
    flush();
    if (part.type === "thinking") {
      if (!part.text.trim()) return;
      const isLive = live && index === parts.length - 1 && !part.endedAt;
      const duration = part.startedAt && part.endedAt ? formatSeconds(part.endedAt - part.startedAt) : "";
      blocks.push({ kind: "thinking", key: `${message.id}:${index}`, text: part.text, live: isLive, duration });
    } else if (part.text) {
      blocks.push({ kind: "text", key: `${message.id}:${index}`, text: part.text, live: live && index === parts.length - 1 });
    }
  });
  flush();
  return blocks;
}

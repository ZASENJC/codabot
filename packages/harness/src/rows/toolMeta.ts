// 外部内核会话（Antigravity、远程 Claude Code）的工具调用与思考如何成行：图标、名称、目标摘要、Diff 统计，以及把连续的
// 工具调用收成执行时间线（与内置内核 Harness 视图同一套规则：连续两个及以上的工具调用合成一条可展开的时间线）。
import type { Component } from "vue";
import {
  IconArrowsExchange,
  IconAtom,
  IconBrowser,
  IconClock,
  IconCompass,
  IconPencil,
  IconFileText,
  IconGitBranch,
  IconListCheck,
  IconMessageForward,
  IconMessageQuestion,
  IconSearch,
  IconTerminal2,
  IconTool,
  IconTrash,
  IconUsersGroup,
  IconWorld,
} from "@tabler/icons-vue";
import type { AcpDiffBlock, AcpMediaBlock, AcpMessage, AcpPlanEntry, AcpResourceLink, AcpToolCall, TrajectoryLane } from "@coda/contracts/harnessAcp";
import { collapseDiff, diffLines, type DiffRow } from "../remote/sync/lineDiff";
import type { SubagentTask } from "./subagentSlot";

/** 消息列表的一项：ACP 消息，加上 CC 会话记录才有的分界 / 提示 / 打断（`note`）、排队送达、图片数与斜杠命令标记。 */
export type RowMessage = AcpMessage & {
  note?: { kind: "divider" | "notice" | "interrupted"; text: string; level?: string };
  queued?: boolean;
  images?: number;
  command?: boolean;
};

/** 消息所在回合：进行中、被停止或出错；正常结束的为空。 */
export type TurnPhase = "live" | "stopped" | undefined;
/** 按用户消息 id 记下的回合变化：`steered` 是回合进行中追加的输入，不另起回合；`stopped` 是由它开始的回合被停止或出错。 */
export type TurnMarks = ReadonlyMap<string, "steered" | "stopped">;

/** 各条消息所在回合的状态，与 `messages` 一一对应；`busy` 时最后一个回合在进行中。 */
export function turnPhases(messages: readonly RowMessage[], busy: boolean, marks?: TurnMarks): TurnPhase[] {
  const phases = new Array<TurnPhase>(messages.length);
  let end = messages.length;
  for (let i = end - 1; i >= 0; i -= 1) {
    const { id, role, queued } = messages[i]!;
    const mark = marks?.get(id);
    if (i > 0 && (role !== "user" || queued || mark === "steered")) continue;
    phases.fill(busy && end === messages.length ? "live" : mark === "stopped" ? "stopped" : undefined, i, end);
    end = i;
  }
  return phases;
}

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
  edit: IconPencil,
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

const exactToolLabels: Record<string, string> = {
  update_steps: "任务清单",
  TodoWrite: "任务清单",
  todo_write: "任务清单",
  update_plan: "任务清单",
  update_focus: "当前状态",
  invoke_subagent: "子代理",
  define_subagent: "定义子代理",
  manage_subagents: "管理子代理",
  send_message: "发送消息",
  manage_task: "后台任务",
  schedule: "定时任务",
  run_workflow: "工作流",
  swarm: "协作群",
  read_file: "读取文件",
  write_file: "写入文件",
  edit_file: "编辑文件",
  run_command: "运行命令",
  view_file: "读取文件",
  list_dir: "列出目录",
  find_by_name: "查找文件",
  grep_search: "搜索代码",
  read_url_content: "获取网页",
  replace_file_content: "编辑文件",
  multi_replace_file_content: "编辑文件",
  write_to_file: "写入文件",
  search_web: "搜索网页",
  search_marketplace: "搜索插件",
  list_resources: "列出资源",
  read_resource: "读取资源",
  call_mcp_tool: "MCP 工具",
  browser: "浏览器",
  // Claude Code 的原生工具。
  Task: "子代理",
  Agent: "子代理",
  Bash: "运行命令",
  BashOutput: "后台输出",
  TaskOutput: "后台输出",
  KillShell: "停止后台任务",
  TaskStop: "停止后台任务",
  Monitor: "监听任务",
  Read: "读取文件",
  NotebookRead: "读取文件",
  Write: "写入文件",
  Edit: "编辑文件",
  MultiEdit: "编辑文件",
  NotebookEdit: "编辑文件",
  LS: "列出目录",
  Glob: "查找文件",
  Grep: "搜索代码",
  WebFetch: "获取网页",
  WebSearch: "搜索网页",
  Skill: "技能",
  ToolSearch: "查找工具",
  EnterPlanMode: "进入计划",
  ExitPlanMode: "提交计划",
  SendMessage: "发送消息",
  // DeepSeek Harness（dsh）的原生工具：名称就是标题、类型是 other，只能按名称识别。
  bash: "运行命令",
  read: "读取文件",
  write: "写入文件",
  edit: "编辑文件",
  glob: "查找文件",
  grep: "搜索代码",
  web_fetch: "获取网页",
  subagent: "子代理",
  subagent_fork: "子代理",
  job_list: "后台任务",
  job_output: "后台输出",
  job_kill: "停止后台任务",
  // Codex（codex app-server）的原生工具。
  exec_command: "运行命令",
  write_stdin: "向终端写入",
  apply_patch: "编辑文件",
  web_search: "搜索网页",
  view_image: "查看图片",
  request_permissions: "申请权限",
  request_user_input: "提问",
  spawnAgent: "子代理",
  wait: "等待子代理",
  resumeAgent: "恢复子代理",
  closeAgent: "关闭子代理",
  interruptAgent: "中断子代理",
  listAgents: "列出子代理",
  sendInput: "追加输入",
  sendMessage: "发送消息",
  followupTask: "追加任务",
  subAgentActivity: "子代理",
  contextCompaction: "压缩上下文",
  enteredReviewMode: "开始审查",
  sleep: "等待",
};

// dsh 工具按名称给图标（类型是 other，按类型取不到）；`bash` 走终端判断，不在此列。
const leafIcons: Record<string, Component> = {
  read: IconFileText,
  write: IconPencil,
  edit: IconPencil,
  glob: IconSearch,
  grep: IconSearch,
  web_fetch: IconWorld,
  job_list: IconTerminal2,
  job_output: IconTerminal2,
  job_kill: IconTerminal2,
  exec_command: IconTerminal2,
  write_stdin: IconTerminal2,
  apply_patch: IconPencil,
  web_search: IconWorld,
  view_image: IconFileText,
};

function canonicalToolLeaf(raw: string): string {
  const trimmed = raw.trim();
  const stripped = trimmed.replace(/^run\s+/i, "").trim();
  const afterDunder = stripped.includes("__") ? stripped.slice(stripped.lastIndexOf("__") + 2) : stripped;
  const parts = afterDunder.split(/[:/.]/);
  return parts[parts.length - 1] ?? afterDunder;
}

function toolLeaf(name: string): string {
  return canonicalToolLeaf(name);
}

function parseToolArgsObject(args: unknown): Record<string, unknown> | null {
  if (args && typeof args === "object" && !Array.isArray(args)) {
    return args as Record<string, unknown>;
  }
  if (typeof args === "string") {
    try {
      const parsed: unknown = JSON.parse(args);
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        return parsed as Record<string, unknown>;
      }
    } catch { /* 非 JSON 字符串参数忽略 */ }
  }
  return null;
}

export function isPlanTool(tool: AcpToolCall): boolean {
  for (const raw of [tool.name, tool.title]) {
    if (!raw) continue;
    const leaf = canonicalToolLeaf(raw);
    if (leaf === "update_steps" || leaf === "TodoWrite" || leaf === "todo_write" || leaf === "update_plan") {
      return true;
    }
  }
  return false;
}

const codaBrowserActions = new Set([
  "open", "navigate", "snapshot", "read", "click", "hover", "type", "pressKey",
  "scroll", "screenshot", "tabs", "newTab", "selectTab", "closeTab", "close",
]);

function unwrapMcpToolCall(tool: AcpToolCall): { serverName: string; toolName: string; args?: Record<string, unknown> } | null {
  const isMcpWrapper = [tool.name, tool.title].some(raw => raw && canonicalToolLeaf(raw).toLowerCase() === "call_mcp_tool");
  if (!isMcpWrapper) return null;
  const rec = parseToolArgsObject(tool.args);
  if (!rec) return { serverName: "", toolName: "" };
  const serverName = readString(rec, ["ServerName", "serverName", "server_name", "server"]);
  const toolName = readString(rec, ["ToolName", "toolName", "tool_name", "tool"]);
  const rawInner = rec.Arguments ?? rec.arguments ?? rec.args;
  const args = parseToolArgsObject(rawInner) ?? undefined;
  return { serverName, toolName, args };
}

export function unwrapBrowserToolArgs(tool: AcpToolCall): Record<string, unknown> | undefined {
  const mcp = unwrapMcpToolCall(tool);
  if (mcp) return mcp.args;
  return parseToolArgsObject(tool.args) ?? undefined;
}

const codaBrowserServerPattern = /^coda[-_]browser(?:_[0-9a-f]{8})?$/i;

function isCodaBrowserServerName(name: string): boolean {
  return codaBrowserServerPattern.test(name.trim());
}

export function isBrowserToolCall(tool: AcpToolCall): boolean {
  const mcp = unwrapMcpToolCall(tool);
  if (mcp) {
    if (isCodaBrowserServerName(mcp.serverName)) return true;
    const strippedTool = mcp.toolName.trim();
    if (strippedTool) {
      const leaf = canonicalToolLeaf(strippedTool).toLowerCase();
      if (leaf === "browser" || /(?:^|[_:/.-])browser$/i.test(strippedTool)) return true;
    }
    return false;
  }
  for (const raw of [tool.name, tool.title]) {
    if (!raw) continue;
    const stripped = raw.trim().replace(/^run\s+/i, "").trim();
    const leaf = canonicalToolLeaf(stripped).toLowerCase();
    if (leaf === "browser" || /(?:^|[_:/.-])browser$/i.test(stripped)) {
      return true;
    }
  }
  return false;
}

export function isCodaBrowserToolCall(tool: AcpToolCall): boolean {
  const mcp = unwrapMcpToolCall(tool);
  if (mcp) {
    const server = mcp.serverName.trim();
    const toolLeafName = canonicalToolLeaf(mcp.toolName).toLowerCase();
    if (isCodaBrowserServerName(server)) {
      return !toolLeafName || toolLeafName === "browser";
    }
    if (server) return false;
    if (toolLeafName !== "browser") return false;
    if (tool.output && tool.output.includes("browserSessionId")) return true;
    if (typeof mcp.args?.browserSessionId === "string" && mcp.args.browserSessionId.trim()) return true;
    const action = typeof mcp.args?.action === "string" ? mcp.args.action : "";
    return codaBrowserActions.has(action);
  }
  if (!isBrowserToolCall(tool)) return false;
  const names = `${tool.name} ${tool.title}`.toLowerCase();
  if (names.includes("coda-browser") || names.includes("coda_browser")) return true;
  if (tool.output && tool.output.includes("browserSessionId")) return true;
  const args = parseToolArgsObject(tool.args);
  if (typeof args?.browserSessionId === "string" && args.browserSessionId.trim()) return true;
  const action = typeof args?.action === "string" ? args.action : "";
  return codaBrowserActions.has(action);
}

function normalizeStepStatus(raw: unknown): AcpPlanEntry["status"] {
  const value = typeof raw === "string" ? raw.trim().toLowerCase() : "";
  if (value === "done" || value === "completed" || value === "complete" || value === "finished" || value === "success") return "done";
  if (value === "in_progress" || value === "inprogress" || value === "in-progress" || value === "running" || value === "active") return "in_progress";
  if (value === "skipped" || value === "cancelled" || value === "canceled") return "skipped";
  if (value === "failed" || value === "error" || value === "blocked") return "failed";
  return "pending";
}

/** 提取 `update_steps` / `TodoWrite` 工具参数里的结构化步骤清单。 */
export function planEntriesFromTool(tool: AcpToolCall): AcpPlanEntry[] {
  if (!isPlanTool(tool)) return [];
  const rec = parseToolArgsObject(tool.args);
  if (!rec) return [];
  const rawList = rec.steps ?? rec.todos ?? rec.plan ?? rec.entries ?? rec.items;
  if (!Array.isArray(rawList)) return [];
  return rawList.flatMap(item => {
    if (!item || typeof item !== "object") return [];
    const entry = item as Record<string, unknown>;
    const title = readString(entry, ["title", "content", "step", "text"]);
    if (!title) return [];
    const priority = readString(entry, ["priority"]).toLowerCase();
    return [{
      title,
      status: normalizeStepStatus(entry.status),
      priority: priority === "high" || priority === "medium" || priority === "low" ? priority : undefined,
    }];
  });
}

/** 提取 `update_focus` 工具参数里的活动焦点短语。 */
export function focusFromTool(tool: AcpToolCall): string {
  const isFocus = [tool.name, tool.title].some(raw => raw && canonicalToolLeaf(raw) === "update_focus");
  if (!isFocus) return "";
  const rec = parseToolArgsObject(tool.args);
  return readString(rec, ["focus"]);
}

export type AcpSubagentInfo = {
  role: string;
  typeName?: string;
  model?: string;
  workspace?: string;
  prompt?: string;
};

const subagentToolNames = new Set(["invoke_subagent", "Task", "Agent", "subagent", "subagent_fork", "spawnAgent"]);

/** 提取委派子代理的调用信息；`inherit`（沿用主会话）等于没有另外指定。 */
export function subagentInfoFromTool(tool: AcpToolCall): AcpSubagentInfo | null {
  if (!subagentToolNames.has(toolLeaf(tool.name))) return null;
  const own = (keys: readonly string[]) => {
    const value = readString(tool.args, keys).trim();
    return value && value !== "inherit" ? value : undefined;
  };
  const prompt = own(["Prompt", "prompt"]);
  const typeName = own(["TypeName", "subagent_type", "type"]);
  const role = own(["Role", "role", "description", "name"]) ?? typeName ?? (prompt && firstLine(prompt).replace(/[。.；;，,]$/, ""));
  if (!role) return null;
  return { role: oneLine(role), typeName: typeName === role ? undefined : typeName, model: own(["Model", "model"]), workspace: own(["Workspace", "workspace"]), prompt };
}

// 启动后台子代理时工具只回执一句编号说明，不是它的结果。
const launchReceipt = /^(?:Async agent launched|Created the following subagent)/i;

/** 工具输出里可当作子代理结果的正文；只有启动回执时为空。 */
export function subagentOutput(tool: AcpToolCall): string {
  const output = tool.output?.trim() ?? "";
  if (launchReceipt.test(output)) return "";
  return tool.name === "spawnAgent" ? parseAgentStates(output)[0]?.message ?? output : output;
}

/** 子代理或后台任务可显示的结果：失败而没有正文时用完成通知里的说明（失败原因）。 */
export function taskResult(task: SubagentTask): string | undefined {
  return task.result || (task.kind === "background" || task.status === "failed" ? task.summary : undefined);
}

type AgentState = { id: string; status: string; message: string };
/** `codex` 子代理编号 → 最后一次报告，`turn` 是报告所在回合的状态。 */
export type AgentStates = ReadonlyMap<string, AgentState & { turn: TurnPhase }>;

/** `codex` 管理子代理的调用按子代理分段输出，每段首行是「编号 · 状态」。 */
function parseAgentStates(output: string): AgentState[] {
  return output.split(/\n\n(?=\S+ · \w*(?:\n|$))/).flatMap(block => {
    const match = /^(\S+) · (\w*)(?:\n([\s\S]*))?$/.exec(block);
    return match ? [{ id: match[1]!, status: match[2]!, message: match[3]?.trim() ?? "" }] : [];
  });
}

/** 去掉 Markdown 标记后的首个非空行，用作一行摘要。 */
export function firstLine(raw: string): string {
  const line = raw.split(/\r?\n/).map(part => part.replace(/^\s*(?:#{1,6}|[-*+>]|\d+[.)])\s+/, "").replace(/[*_`~]+/g, "").trim()).find(Boolean) ?? "";
  return line.length > 120 ? `${line.slice(0, 120)}…` : line;
}

export function toolIcon(tool: AcpToolCall): Component {
  const leaf = toolLeaf(tool.name);
  if (questionItems(tool).length) return IconMessageQuestion;
  if (isPlanTool(tool)) return IconListCheck;
  if (leaf === "update_focus") return IconCompass;
  if (subagentToolNames.has(leaf) || leaf === "define_subagent" || leaf === "manage_subagents" || leaf === "swarm" || leaf === "wait" || leaf === "subAgentActivity") return IconUsersGroup;
  if (leaf === "send_message" || leaf === "sendMessage" || leaf === "SendMessage") return IconMessageForward;
  if (isMcpTool(tool)) return IconTool;
  if (leaf === "schedule") return IconClock;
  if (leaf === "run_workflow") return IconGitBranch;
  if (isBrowserToolCall(tool)) return IconBrowser;
  if (leaf === "search_web") return IconWorld;
  if (leaf === "search_marketplace") return IconSearch;
  if (isTerminalTool(tool)) return IconTerminal2;
  if (tool.diffs?.length) return IconPencil;
  return kindIcons[tool.kind] ?? leafIcons[leaf] ?? IconTool;
}

// 会话记录里的 MCP 工具名是 `mcp__服务器__工具`，类型一律记作获取，不能按类型取名。
function isMcpTool(tool: AcpToolCall): boolean {
  return /^mcp_/.test(tool.name);
}

/** 行首名称：识别各内核的原生工具为简洁中文名，其余有独立工具名就用它，否则用工具类型的中文名。 */
export function toolLabel(tool: AcpToolCall): string {
  if (questionItems(tool).length) return "提问";
  if (isBrowserToolCall(tool)) return "浏览器";
  const leaf = toolLeaf(tool.name);
  if (exactToolLabels[leaf]) return exactToolLabels[leaf]!;
  if (isMcpTool(tool)) return leaf;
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
    const rest = path.slice(directory.length);
    if (/[/\\]$/.test(directory) || /^[/\\]/.test(rest)) return rest.replace(/^[/\\]+/, "") || path;
  }
  return path;
}

/** 行内的目标：路径、命令、检索式用等宽字体（`mono`）；说明文字用正文字体，背后的整条命令放进 `hint` 供悬停查看；目标是文件时 `path` 是没有缩短的路径（可带行号）。 */
export type ToolTarget = { text: string; mono: boolean; hint?: string; path?: string };

const prose = (text: string, hint?: string): ToolTarget => ({ text: oneLine(text), mono: false, hint: hint || undefined });
const code = (text: string): ToolTarget => ({ text: oneLine(text), mono: true });
const file = (path: string, lines: string, directory?: string): ToolTarget => ({ ...code(`${shortPath(path, directory)}${lines}`), path: `${path}${lines}` });

/** 只读了文件的一段时附上行号：`agy` 给起止行，Claude Code 与 dsh 给起始行加行数，其余看位置信息。 */
function lineRange(tool: AcpToolCall): string {
  const args = (tool.args && typeof tool.args === "object" ? tool.args : {}) as Record<string, unknown>;
  const start = args.StartLine ?? args.offset ?? tool.locationDetails?.[0]?.line;
  if (typeof start !== "number" || start < 1) return "";
  const end = args.EndLine ?? (typeof args.offset === "number" && typeof args.limit === "number" ? args.offset + args.limit - 1 : undefined);
  return typeof end === "number" && end > start ? `:${start}-${end}` : `:${start}`;
}

export function toolTargetInfo(tool: AcpToolCall, directory?: string): ToolTarget {
  const leaf = toolLeaf(tool.name);
  const questions = questionItems(tool);
  if (questions.length) return prose(questions[0]!.question + (questions.length > 1 ? ` 等 ${questions.length} 个问题` : ""));
  const planSteps = planEntriesFromTool(tool);
  if (planSteps.length) {
    const done = planSteps.filter(step => step.status === "done").length;
    const active = planSteps.find(step => step.status === "in_progress");
    return prose(active ? `${done}/${planSteps.length} · ${active.title}` : `${done}/${planSteps.length}`);
  }
  if (leaf === "update_focus") {
    const focus = readString(tool.args, ["focus"]);
    if (focus) return prose(focus);
  }
  const sub = subagentInfoFromTool(tool);
  if (sub) return prose(sub.typeName ? `${sub.role} (${sub.typeName})` : sub.role);
  const command = isTerminalTool(tool) ? oneLine(terminalCommand(tool)) : "";
  if (leaf === "run_command") {
    const summary = readString(tool.args, ["toolSummary"]);
    if (summary) return prose(summary, command);
  }
  const paths = tool.locations?.length ? tool.locations : tool.diffs?.map(diff => diff.path) ?? [];
  const path = paths[0] ?? readString(tool.args, ["path", "Path", "file_path", "filePath", "AbsolutePath", "TargetFile"]);
  // 读写单个文件时直接写路径：标题多半是「Read x」一类的英文说明。
  if (path && paths.length <= 1 && (tool.diffs?.length || /^(?:read|edit|delete|move)$/.test(tool.kind) || /^read(?:_file)?$/i.test(leaf))) {
    return file(path, lineRange(tool), directory);
  }
  // 搜索类先看检索式（目录是次要信息），后台任务看任务编号。
  if (/^(?:grep|glob)$/i.test(leaf)) {
    const pattern = readString(tool.args, ["pattern"]) || readString(tool.args, ["path"]);
    if (pattern) return code(pattern);
  }
  if (leaf === "job_output" || leaf === "job_kill") {
    const jobId = readString(tool.args, ["job_id"]);
    if (jobId) return code(jobId);
  }
  if (leaf === "schedule") {
    const cron = readString(tool.args, ["CronExpression"]);
    if (cron) return code(cron);
    const secs = tool.args && typeof tool.args === "object" ? (tool.args as Record<string, unknown>).DurationSeconds : undefined;
    if (typeof secs === "number") return prose(`${secs}s 定时器`);
  }
  if (leaf === "run_workflow") {
    const desc = readString(tool.args, ["Description"]);
    if (desc) return prose(desc);
  }
  if (isBrowserToolCall(tool)) {
    const inner = unwrapBrowserToolArgs(tool);
    const target = readString(inner, ["url", "Url", "action", "Action"]);
    if (target) return code(target);
  }
  if (leaf === "call_mcp_tool") {
    const toolName = readString(tool.args, ["ToolName", "toolName", "tool_name"]);
    if (toolName) return code(toolName);
  }
  if (leaf === "search_marketplace" && tool.args && typeof tool.args === "object") {
    const queries = (tool.args as Record<string, unknown>).queries;
    if (Array.isArray(queries)) {
      const first = queries.filter((q): q is string => typeof q === "string" && Boolean(q.trim())).join(", ");
      if (first) return prose(first);
    }
  }
  if (tool.title && tool.title !== tool.name && tool.title !== `Run ${tool.name}`) {
    const title = oneLine(tool.title);
    if (isTerminalTool(tool)) return !command || command.startsWith(title.replace(/(?:…|\.{3})$/, "")) ? code(title) : prose(title, command);
    // 标题本身是路径或网址时按等宽显示，其余当说明文字。
    return /\s/.test(title) || !/[\\/.]/.test(title) ? prose(title) : code(shortPath(title, directory));
  }
  if (command) return code(command);
  if (path) return file(path, lineRange(tool), directory);
  const query = readString(tool.args, ["query", "Query"]);
  return query ? prose(query) : code(readString(tool.args, ["pattern", "url", "Url", "Action", "action", "skill"]));
}

/** 行内的目标文字：标题（与名称不同时）、命令、文件路径，取第一个有的。 */
export function toolTarget(tool: AcpToolCall, directory?: string): string {
  return toolTargetInfo(tool, directory).text;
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
  if (ms < 9950) return `${(ms / 1000).toFixed(1)} 秒`;
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) return `${seconds} 秒`;
  const rest = seconds % 60;
  return rest ? `${Math.floor(seconds / 60)} 分 ${rest} 秒` : `${seconds / 60} 分`;
}

/** 终端里读到的用时（`48s`、`1m 12s`）换成同一种写法，认不出时原样返回。 */
export function localElapsed(raw?: string): string | undefined {
  const match = /^(?:(\d+)h\s*)?(?:(\d+)m\s*)?(?:(\d+)s)?$/.exec(raw?.trim() ?? "");
  const seconds = match ? Number(match[1] ?? 0) * 3600 + Number(match[2] ?? 0) * 60 + Number(match[3] ?? 0) : 0;
  if (!seconds) return raw || undefined;
  return seconds < 60 ? `${seconds} 秒` : formatSeconds(seconds * 1000);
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
  // 与左侧栏 formatShortTime 一致的紧凑相对时间（now / 5m / 2h / 3d / 2w / 3mo / 1y）。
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

export type AcpTrajectoryAgent = {
  name: string;
  type?: string;
  status: "running" | "waiting" | "done" | "error" | "stopped";
  activity?: string;
  /** 结果首行；完整正文在 `output`。 */
  result?: string;
  output?: string;
  steps?: number;
  elapsed?: string;
};

export type AcpTrajectoryStep = {
  key: string;
  lane: TrajectoryLane;
  kind: "thinking" | "tool";
  status: "running" | "pending" | "done" | "error" | "interrupted";
  label: string;
  target?: string;
  targetMono?: boolean;
  /** 读写的文件（没有缩短的路径，可带行号）：供链接层直接打开。 */
  path?: string;
  hint?: string;
  icon?: Component;
  agent?: AcpTrajectoryAgent;
  diff?: { added: number; removed: number };
  duration?: string;
  durationMs?: number;
  startedAt?: number;
  endedAt?: number;
};

export type AcpTrajectorySummary = {
  status: "running" | "error" | "done";
  tickerKey: string;
  headline: string;
  detail?: string;
  detailMono?: boolean;
  stepCountLabel?: string;
  toolCount: number;
  duration?: string;
  diff?: { added: number; removed: number };
};

const validTrajectoryLanes = new Set<string>(["thinking", "explore", "search", "edit", "execute", "delegate"]);

export function resolveAcpToolLane(tool: AcpToolCall): TrajectoryLane {
  if (typeof tool.lane === "string" && validTrajectoryLanes.has(tool.lane)) {
    return tool.lane as TrajectoryLane;
  }
  const leaf = toolLeaf(tool.name).toLowerCase();
  if (
    leaf === "invoke_subagent" || leaf === "define_subagent" || leaf === "manage_subagents"
    || leaf === "send_message" || leaf === "swarm" || leaf === "run_workflow"
    || leaf === "subagent" || leaf === "subagent_fork" || leaf === "task" || leaf === "agent"
  ) {
    return "delegate";
  }
  if (tool.diffs?.length) return "edit";
  if (isTerminalTool(tool)) return "execute";
  if (tool.kind === "edit" || tool.kind === "delete" || tool.kind === "move") return "edit";
  if (tool.kind === "search" || tool.kind === "fetch") return "search";
  if (tool.kind === "read") return "explore";
  if (leaf === "edit" || leaf === "edit_file" || leaf === "write" || leaf === "write_file") return "edit";
  if (leaf === "grep" || leaf === "glob" || leaf === "search_web" || leaf === "web_fetch" || leaf === "search_marketplace") return "search";
  if (leaf === "read" || leaf === "read_file" || leaf === "list_resources" || leaf === "read_resource") return "explore";
  if (leaf === "job_list" || leaf === "job_output" || leaf === "job_kill" || leaf === "manage_task" || leaf === "schedule") return "execute";
  return "delegate";
}

export type AcpProcessItem =
  | {
    kind: "thinking";
    key: string;
    text: string;
    live: boolean;
    duration: string;
    durationMs: number;
    startedAt?: number;
    endedAt?: number;
    snippet: string;
    lineIndex: number;
  }
  | {
    kind: "tool";
    key: string;
    tool: AcpToolCall;
    target: ToolTarget;
  };

export type AcpProcessSummary = {
  status: "running" | "failed" | "done";
  tickerKey: string;
  headline: string;
  detail: string;
  detailMono: boolean;
  stepCountLabel: string;
  toolCount: number;
  duration: string;
  diff?: { added: number; removed: number };
};

export type AcpBlock =
  | { kind: "text"; key: string; text: string; live: boolean }
  | { kind: "media"; key: string; media: AcpMediaBlock }
  | { kind: "resourceLink"; key: string; link: AcpResourceLink }
  | { kind: "browser"; key: string }
  | { kind: "tool"; key: string; tool: AcpToolCall }
  | {
    kind: "process";
    key: string;
    items: AcpProcessItem[];
    summary: AcpProcessSummary;
    trajectorySteps: AcpTrajectoryStep[];
    trajectorySummary: AcpTrajectorySummary;
  };

function buildAcpProcessSummary(
  items: readonly AcpProcessItem[],
  trailingLive: boolean,
  stopped: boolean,
  formatRunningTool?: (tool: AcpToolCall) => string,
): AcpProcessSummary {
  let thinkingCount = 0;
  let toolCount = 0;
  let totalDurationMs = 0;
  let hasFailed = false;
  let runningCount = 0;
  const tools: AcpToolCall[] = [];
  let activeTool: Extract<AcpProcessItem, { kind: "tool" }> | undefined;

  for (const item of items) {
    if (item.kind === "thinking") {
      thinkingCount += 1;
      if (item.live) runningCount += 1;
      if (item.durationMs > 0) totalDurationMs += item.durationMs;
      continue;
    }
    toolCount += 1;
    tools.push(item.tool);
    if (item.tool.startedAt && item.tool.endedAt && item.tool.endedAt >= item.tool.startedAt) {
      totalDurationMs += item.tool.endedAt - item.tool.startedAt;
    }
    const st = toolState(item.tool.status);
    if (st === "running" || st === "pending") {
      if (stopped) continue;
      runningCount += 1;
      activeTool = item;
    } else if (st === "failed") {
      hasFailed = true;
    }
  }

  const diff = tools.length ? diffTotals(tools) : undefined;
  const duration = totalDurationMs > 0 ? formatSeconds(totalDurationMs) : "";

  if (activeTool) {
    const parallel = runningCount >= 2;
    const rawHeadline = parallel
      ? `并行执行 ${runningCount} 项`
      : formatRunningTool
        ? formatRunningTool(activeTool.tool)
        : `正在${toolLabel(activeTool.tool)}`;
    return {
      status: "running",
      tickerKey: parallel ? `parallel:${runningCount}:${toolCount}` : `tool:${activeTool.tool.toolCallId}`,
      headline: rawHeadline.replace(/…+$/, ""),
      detail: activeTool.target.text,
      detailMono: activeTool.target.mono,
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
      toolCount,
      duration,
      diff,
    };
  }

  if (trailingLive) {
    const last = items.at(-1);
    if (last?.kind === "thinking") {
      return {
        status: "running",
        tickerKey: `thinking:${last.key}:${last.lineIndex}`,
        headline: "正在思考",
        detail: last.snippet,
        detailMono: false,
        stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
        toolCount,
        duration,
        diff,
      };
    }
    const lastTool = last?.kind === "tool" ? last : undefined;
    return {
      status: "running",
      tickerKey: `thinking:after:${items.length}`,
      headline: "正在思考",
      detail: lastTool ? [toolLabel(lastTool.tool), lastTool.target.text].filter(Boolean).join(" · ") : "",
      detailMono: Boolean(lastTool?.target.mono),
      stepCountLabel: toolCount > 0 ? `${toolCount} 步` : "",
      toolCount,
      duration,
      diff,
    };
  }

  const status: "failed" | "done" = hasFailed ? "failed" : "done";
  let headline: string;
  let detail = "";
  let detailMono = false;

  if (thinkingCount > 0 && toolCount > 0) {
    headline = `思考并执行了 ${toolCount} 个步骤`;
  } else if (toolCount > 0) {
    headline = `执行了 ${toolCount} 个步骤`;
    if (toolCount === 1) {
      const onlyTool = items.find((item): item is Extract<AcpProcessItem, { kind: "tool" }> => item.kind === "tool");
      if (onlyTool) {
        detail = [toolLabel(onlyTool.tool), onlyTool.target.text].filter(Boolean).join(" · ");
        detailMono = onlyTool.target.mono;
      }
    }
  } else {
    headline = "已思考";
  }

  return {
    status,
    tickerKey: `${status}:${thinkingCount}:${toolCount}`,
    headline,
    detail,
    detailMono,
    stepCountLabel: "",
    toolCount,
    duration,
    diff,
  };
}

const stepStatusOf: Record<AcpToolState, AcpTrajectoryStep["status"]> = { running: "running", pending: "pending", failed: "error", completed: "done" };
const taskStepStatus: Record<SubagentTask["status"], AcpTrajectoryStep["status"]> = { running: "running", waiting: "running", completed: "done", failed: "error", stopped: "interrupted" };
const taskAgentStatus: Record<SubagentTask["status"], AcpTrajectoryAgent["status"]> = { running: "running", waiting: "waiting", completed: "done", failed: "error", stopped: "stopped" };
const codexAgentStatus: Record<string, AcpTrajectoryAgent["status"]> = { pendingInit: "running", running: "running", completed: "done", errored: "error", interrupted: "stopped", shutdown: "stopped", notFound: "stopped" };

function toolDurationMs(tool: AcpToolCall): number {
  return tool.startedAt && tool.endedAt && tool.endedAt > tool.startedAt ? tool.endedAt - tool.startedAt : 0;
}

const codexAgentTools = new Set(["spawnAgent", "sendInput", "resumeAgent", "wait", "closeAgent"]);

/** `codex` 用一次启动加后续的等待、追加输入等调用管理子代理，之间可能隔着几条消息：取整个会话里最后一次报告的状态，完成后再关闭仍算完成。 */
export function codexAgentStates(messages: readonly AcpMessage[], turns: readonly TurnPhase[]): AgentStates {
  const states = new Map<string, AgentState & { turn: TurnPhase }>();
  messages.forEach((message, index) => {
    for (const part of message.parts ?? []) {
      if (part.type !== "tool" || !codexAgentTools.has(part.tool.name) || !part.tool.output) continue;
      for (const next of parseAgentStates(part.tool.output)) {
        const known = states.get(next.id);
        if (known?.status === "completed" && next.status === "shutdown") continue;
        states.set(next.id, { ...next, message: next.message || known?.message || "", turn: turns[index] });
      }
    }
  });
  return states;
}

/** 子代理小块的内容：有实时任务就用它，否则从工具调用自身的状态与输出、所在回合的状态取；`states` 只在 `codex` 启动子代理时读。 */
export function trajectoryAgent(tool: AcpToolCall, turn: TurnPhase, states?: () => AgentStates | undefined, task?: SubagentTask): AcpTrajectoryAgent | undefined {
  const info = subagentInfoFromTool(tool);
  if (!info) return undefined;
  if (task) {
    const ms = task.usage?.durationMs ?? 0;
    const output = taskResult(task);
    return {
      name: task.title,
      type: task.subagentType === task.title ? undefined : task.subagentType,
      status: taskAgentStatus[task.status],
      activity: task.activity,
      result: firstLine(output ?? "") || undefined,
      output,
      steps: task.usage?.toolUses,
      elapsed: ms ? formatSeconds(ms) : localElapsed(task.elapsed),
    };
  }
  const agent = (status: AcpTrajectoryAgent["status"], output = "", ms = 0): AcpTrajectoryAgent => ({
    name: info.role,
    type: info.typeName,
    status,
    result: firstLine(output) || undefined,
    output: output || undefined,
    elapsed: ms ? formatSeconds(ms) : undefined,
  });
  // 还没有结果：所在回合进行中就是还在跑，被停止的就是停止；回合正常结束后等不到更多消息，已经启动的按完成算，没启动成的按停止算。
  const unsettled = (status: "running" | "waiting", phase: TurnPhase, launched: boolean) => (phase === "live" ? status : launched && !phase ? "done" : "stopped");
  const state = toolState(tool.status);
  const output = subagentOutput(tool);
  if (state === "failed") return agent("error", output);
  if (state !== "completed") return agent(unsettled(state === "pending" ? "waiting" : "running", turn, false), output);
  const spawned = tool.name === "spawnAgent" ? parseAgentStates(tool.output ?? "")[0] : undefined;
  if (spawned) {
    const latest = states?.()?.get(spawned.id) ?? { ...spawned, turn };
    const status = codexAgentStatus[latest.status] ?? "done";
    return agent(status === "running" ? unsettled(status, latest.turn, true) : status, latest.message);
  }
  if (output || !tool.output?.trim()) return agent("done", output, toolDurationMs(tool));
  // 只有启动回执：子代理还在后台跑。
  return agent(unsettled("running", turn, true));
}

export type AcpBlockContext = {
  directory?: string;
  /** 所在回合的状态。 */
  turn?: TurnPhase;
  browserToolIds?: ReadonlySet<string>;
  formatRunningTool?: (tool: AcpToolCall) => string;
  taskOf?: (toolCallId: string) => SubagentTask | undefined;
  agentStates?: () => AgentStates | undefined;
};

/**
 * 把一条助手消息拆成显示块：连续的思考与工具调用合并成一个默认折叠的过程块（`process`），
 * 仅在正文、媒体、资源链接、浏览器预览与生图占位卡处切开。
 */
export function buildAcpBlocks(
  message: AcpMessage,
  live: boolean,
  { directory, turn, browserToolIds, formatRunningTool, taskOf, agentStates }: AcpBlockContext = {},
): AcpBlock[] {
  const parts = message.parts?.length ? message.parts : message.text ? [{ type: "text" as const, text: message.text }] : [];
  const blocks: AcpBlock[] = [];
  let processItems: AcpProcessItem[] = [];
  let processKeySeed = "";
  let browserEmitted = false;

  const flushProcess = (trailing: boolean) => {
    if (!processItems.length) return;
    const trailingLive = trailing && live;
    const summary = buildAcpProcessSummary(processItems, trailingLive, turn === "stopped", formatRunningTool);
    const trajectorySteps: AcpTrajectoryStep[] = processItems.map(item => {
      if (item.kind === "thinking") {
        return {
          key: item.key,
          lane: "thinking",
          kind: "thinking",
          status: item.live ? "running" : "done",
          label: item.live ? "正在思考" : "思考",
          target: item.snippet || undefined,
          targetMono: false,
          duration: item.duration || undefined,
          startedAt: item.startedAt,
          endedAt: item.endedAt,
        };
      }
      const durMs = toolDurationMs(item.tool);
      const task = taskOf?.(item.tool.toolCallId);
      const state = toolState(item.tool.status);
      const interrupted = turn === "stopped" && (state === "running" || state === "pending");
      return {
        key: item.key,
        lane: resolveAcpToolLane(item.tool),
        kind: "tool",
        // 转入后台的命令早已返回，按任务自己的状态显示。
        status: task?.kind === "background" ? taskStepStatus[task.status] : interrupted ? "interrupted" : stepStatusOf[state],
        label: toolLabel(item.tool),
        target: item.target.text || undefined,
        targetMono: item.target.mono,
        path: item.target.path,
        hint: item.target.hint,
        icon: toolIcon(item.tool),
        agent: trajectoryAgent(item.tool, turn, agentStates, task),
        diff: diffTotals([item.tool]),
        duration: durMs > 0 ? formatSeconds(durMs) : undefined,
        durationMs: durMs || undefined,
        startedAt: item.tool.startedAt,
        endedAt: item.tool.endedAt,
      };
    });
    const trajectorySummary: AcpTrajectorySummary = {
      status: summary.status === "failed" ? "error" : summary.status,
      tickerKey: summary.tickerKey,
      headline: summary.headline,
      detail: summary.detail || undefined,
      detailMono: summary.detailMono,
      stepCountLabel: summary.stepCountLabel || undefined,
      toolCount: summary.toolCount,
      duration: summary.duration || undefined,
      diff: summary.diff,
    };
    blocks.push({
      kind: "process",
      key: `${message.id}:process:${processKeySeed}`,
      items: processItems,
      summary,
      trajectorySteps,
      trajectorySummary,
    });
    processItems = [];
    processKeySeed = "";
  };

  parts.forEach((part, index) => {
    if (part.type === "tool") {
      if (browserToolIds?.has(part.tool.toolCallId)) {
        if (!browserEmitted) {
          flushProcess(false);
          blocks.push({ kind: "browser", key: `${message.id}:browser` });
          browserEmitted = true;
        }
        return;
      }
      if (isActiveImageGenTool(part.tool)) {
        flushProcess(false);
        blocks.push({ kind: "tool", key: part.tool.toolCallId, tool: part.tool });
        return;
      }
      if (!processKeySeed) processKeySeed = part.tool.toolCallId;
      processItems.push({
        kind: "tool",
        key: part.tool.toolCallId,
        tool: part.tool,
        target: toolTargetInfo(part.tool, directory),
      });
      return;
    }
    if (part.type === "thinking") {
      if (!part.text.trim()) return;
      const key = `${message.id}:t${index}`;
      if (!processKeySeed) processKeySeed = `t${index}`;
      const isLive = live && index === parts.length - 1 && !part.endedAt;
      const durationMs = part.startedAt && part.endedAt ? Math.max(0, part.endedAt - part.startedAt) : 0;
      const snippet = extractThinkingSnippet(part.text);
      processItems.push({
        kind: "thinking",
        key,
        text: part.text,
        live: isLive,
        duration: durationMs > 0 ? formatSeconds(durationMs) : "",
        durationMs,
        startedAt: part.startedAt,
        endedAt: part.endedAt,
        snippet: snippet?.text ?? "",
        lineIndex: snippet?.lineIndex ?? 0,
      });
      return;
    }
    flushProcess(false);
    if (part.type === "media") {
      blocks.push({ kind: "media", key: `${message.id}:media:${index}`, media: part.media });
    } else if (part.type === "resourceLink") {
      blocks.push({ kind: "resourceLink", key: `${message.id}:link:${index}`, link: part.link });
    } else if (part.text) {
      blocks.push({ kind: "text", key: `${message.id}:${index}`, text: part.text, live: live && index === parts.length - 1 });
    }
  });
  flushProcess(true);
  return blocks;
}

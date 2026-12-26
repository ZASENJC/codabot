// Coda Harness 外部内核（本机 ACP / 远程 TUI）共用的像素状态进度解析：
// 与 Coda Bot（botProgress.vue + pixelStatusIcon.vue）对齐 5 组 5×5 像素状态分类、简洁中文阶段短语与长任务步数/耗时阈值。
import type { AcpMessagePart, AcpToolCall } from "@coda/contracts/harnessAcp";
import { isActiveImageGenTool, isBrowserToolCall, isTerminalTool, questionItems, toolState, type RowMessage } from "./toolMeta";

export type PixelStatusKind = "thinking" | "searching" | "writing" | "running" | "asking";
export type HarnessProgressStatus = { kind: PixelStatusKind; text: string };

export const progressStepThreshold = 3;
export const progressTimeThresholdSec = 15;

const exactToolStatus: Record<string, HarnessProgressStatus> = {
  // 提问与等待输入
  ask_question: { kind: "asking", text: "等你回答…" },
  AskUserQuestion: { kind: "asking", text: "等你回答…" },
  askUser: { kind: "asking", text: "等你回答…" },
  request_user_input: { kind: "asking", text: "等你回答…" },
  // 文件读取
  Read: { kind: "searching", text: "正在读取文件…" },
  read: { kind: "searching", text: "正在读取文件…" },
  read_file: { kind: "searching", text: "正在读取文件…" },
  view_file: { kind: "searching", text: "正在读取文件…" },
  view_file_outline: { kind: "searching", text: "正在查看文件结构…" },
  view_code_item: { kind: "searching", text: "正在查看代码…" },
  NotebookRead: { kind: "searching", text: "正在读取笔记本…" },
  read_resource: { kind: "searching", text: "正在读取资源…" },
  vpsFileRead: { kind: "searching", text: "正在读取远端文件…" },
  // 目录与文件查找
  LS: { kind: "searching", text: "正在浏览文件…" },
  ls: { kind: "searching", text: "正在浏览文件…" },
  Glob: { kind: "searching", text: "正在查找文件…" },
  list_dir: { kind: "searching", text: "正在浏览目录…" },
  find_by_name: { kind: "searching", text: "正在查找文件…" },
  list_resources: { kind: "searching", text: "正在列出资源…" },
  vpsFilesList: { kind: "searching", text: "正在列出远端目录…" },
  // 代码搜索
  Grep: { kind: "searching", text: "正在搜索代码…" },
  grep_search: { kind: "searching", text: "正在搜索代码…" },
  search_marketplace: { kind: "searching", text: "正在搜索扩展…" },
  // 网页搜索与抓取
  WebSearch: { kind: "searching", text: "正在搜索网页…" },
  web_search: { kind: "searching", text: "正在搜索网页…" },
  search_web: { kind: "searching", text: "正在搜索网页…" },
  tavily_search: { kind: "searching", text: "正在搜索网页…" },
  web_search_exa: { kind: "searching", text: "正在搜索网页…" },
  WebFetch: { kind: "searching", text: "正在获取网页…" },
  web_fetch: { kind: "searching", text: "正在获取网页…" },
  read_url_content: { kind: "searching", text: "正在获取网页…" },
  fetch: { kind: "searching", text: "正在获取网页…" },
  tavily_extract: { kind: "searching", text: "正在获取网页…" },
  web_fetch_exa: { kind: "searching", text: "正在获取网页…" },
  memory_search: { kind: "searching", text: "正在检索记忆…" },
  // 文件编辑与写入
  Edit: { kind: "writing", text: "正在修改文件…" },
  MultiEdit: { kind: "writing", text: "正在修改文件…" },
  edit: { kind: "writing", text: "正在修改文件…" },
  edit_file: { kind: "writing", text: "正在修改文件…" },
  NotebookEdit: { kind: "writing", text: "正在修改笔记本…" },
  replace_file_content: { kind: "writing", text: "正在修改文件…" },
  multi_replace_file_content: { kind: "writing", text: "正在修改文件…" },
  Write: { kind: "writing", text: "正在写入文件…" },
  write: { kind: "writing", text: "正在写入文件…" },
  write_file: { kind: "writing", text: "正在写入文件…" },
  write_to_file: { kind: "writing", text: "正在写入文件…" },
  // 命令与后台任务
  Bash: { kind: "running", text: "正在运行命令…" },
  bash: { kind: "running", text: "正在运行命令…" },
  shell: { kind: "running", text: "正在运行命令…" },
  run_command: { kind: "running", text: "正在运行命令…" },
  BashOutput: { kind: "running", text: "正在查看命令输出…" },
  KillShell: { kind: "running", text: "正在停止后台命令…" },
  TaskOutput: { kind: "running", text: "正在查看任务输出…" },
  TaskStop: { kind: "running", text: "正在停止任务…" },
  Monitor: { kind: "running", text: "正在监听任务…" },
  manage_task: { kind: "running", text: "正在管理后台任务…" },
  schedule: { kind: "running", text: "正在安排定时任务…" },
  vpsExec: { kind: "running", text: "正在执行远端命令…" },
  vpsTerminalOpen: { kind: "running", text: "正在开启远端终端…" },
  vpsTerminalTakeover: { kind: "running", text: "正在调整远端控制权…" },
  vpsTerminalWait: { kind: "running", text: "正在等待远端终端…" },
  vpsTerminalSend: { kind: "writing", text: "正在向远端终端输入…" },
  vpsListSessions: { kind: "searching", text: "正在查看远端会话…" },
  vpsTerminalSnapshot: { kind: "searching", text: "正在读取远端画面…" },
  vpsAgentTranscript: { kind: "searching", text: "正在读取远端记录…" },
  vpsPortsList: { kind: "searching", text: "正在查看远端端口…" },
  vpsGitReview: { kind: "searching", text: "正在审阅远端变更…" },
  vpsSyncStatus: { kind: "searching", text: "正在查看同步状态…" },
  vpsSyncDetail: { kind: "searching", text: "正在查看同步明细…" },
  vpsHostConnect: { kind: "running", text: "正在连接远程主机…" },
  vpsPortForward: { kind: "running", text: "正在调整端口转发…" },
  vpsFilesTransfer: { kind: "writing", text: "正在传输远端文件…" },
  vpsFilesMkdir: { kind: "writing", text: "正在新建远端目录…" },
  vpsFilesDelete: { kind: "writing", text: "正在删除远端文件…" },
  vpsSyncHandoff: { kind: "writing", text: "正在同步镜像…" },
  vpsSyncControl: { kind: "writing", text: "正在控制镜像同步…" },
  vpsSyncResolve: { kind: "writing", text: "正在处理同步冲突…" },
  vpsWorktreeOpen: { kind: "writing", text: "正在打开工作树…" },
  vpsWorktreeArchive: { kind: "writing", text: "正在归档工作树…" },
  // 子代理与规划
  Task: { kind: "thinking", text: "正在调用子代理…" },
  Agent: { kind: "thinking", text: "正在调用子代理…" },
  invoke_subagent: { kind: "thinking", text: "正在调用子代理…" },
  subAgent: { kind: "thinking", text: "正在调用子代理…" },
  subagent: { kind: "thinking", text: "正在调用子代理…" },
  subagent_fork: { kind: "thinking", text: "正在调用子代理…" },
  spawnAgent: { kind: "thinking", text: "正在启动子代理…" },
  wait: { kind: "thinking", text: "正在等待子代理…" },
  sendInput: { kind: "thinking", text: "正在协作处理…" },
  resumeAgent: { kind: "thinking", text: "正在继续子代理…" },
  closeAgent: { kind: "thinking", text: "正在关闭子代理…" },
  define_subagent: { kind: "thinking", text: "正在配置子代理…" },
  manage_subagents: { kind: "thinking", text: "正在协作处理…" },
  send_message: { kind: "thinking", text: "正在协作处理…" },
  run_workflow: { kind: "running", text: "正在运行工作流…" },
  swarm: { kind: "thinking", text: "正在调度协作团队…" },
  update_steps: { kind: "thinking", text: "正在更新任务清单…" },
  update_focus: { kind: "thinking", text: "正在更新状态…" },
  TodoWrite: { kind: "thinking", text: "正在更新计划…" },
  todoPlan: { kind: "thinking", text: "正在更新计划…" },
  browser: { kind: "searching", text: "正在操作浏览器…" },
  sequentialthinking: { kind: "thinking", text: "正在思考…" },
};

const kindStatusMap: Record<string, HarnessProgressStatus> = {
  read: { kind: "searching", text: "正在读取文件…" },
  search: { kind: "searching", text: "正在搜索代码…" },
  fetch: { kind: "searching", text: "正在获取网页…" },
  edit: { kind: "writing", text: "正在修改文件…" },
  delete: { kind: "writing", text: "正在删除文件…" },
  move: { kind: "writing", text: "正在移动文件…" },
  execute: { kind: "running", text: "正在运行命令…" },
  think: { kind: "thinking", text: "正在思考…" },
  switch_mode: { kind: "thinking", text: "正在切换模式…" },
};

function toolLeafName(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "";
  const parts = trimmed.split("__");
  return parts[parts.length - 1] ?? trimmed;
}

function classifyLiveToolTitle(title: string): HarnessProgressStatus | null {
  const head = title.trim().split(/[\s(（:：]/)[0] ?? "";
  if (!head) return null;
  if (exactToolStatus[head]) return exactToolStatus[head]!;
  if (/^(?:read|view|list|ls|glob|find|grep|search|fetch|web)/i.test(head)) return { kind: "searching", text: "正在检索内容…" };
  if (/^(?:edit|write|patch|create|update|delete|remove|multi)/i.test(head)) return { kind: "writing", text: "正在修改文件…" };
  if (/^(?:bash|run|exec|shell|command|terminal)/i.test(head)) return { kind: "running", text: "正在运行命令…" };
  if (/^(?:agent|task|subagent)/i.test(head)) return { kind: "thinking", text: "正在调用子代理…" };
  return null;
}

export function classifyToolStatus(tool: AcpToolCall): HarnessProgressStatus {
  if (questionItems(tool).length > 0) return { kind: "asking", text: "等你回答…" };
  if (isActiveImageGenTool(tool)) return { kind: "writing", text: "正在生成图片…" };
  if (isBrowserToolCall(tool)) return { kind: "searching", text: "正在操作浏览器…" };
  if (tool.toolCallId === "live:tool") {
    const fromTitle = classifyLiveToolTitle(tool.title || tool.name);
    if (fromTitle) return fromTitle;
  }

  const leaf = toolLeafName(tool.name);
  if (exactToolStatus[tool.name]) return exactToolStatus[tool.name]!;
  if (leaf && exactToolStatus[leaf]) return exactToolStatus[leaf]!;

  if (leaf.startsWith("workspace")) {
    if (/(?:List|Overview|Search|Read|Revisions|Proposals|Summary|Responses|Export|Sync)$/.test(leaf)) {
      return { kind: "searching", text: "正在查看协作空间…" };
    }
    return { kind: "writing", text: "正在更新协作空间…" };
  }

  if (tool.diffs?.length) return { kind: "writing", text: "正在修改文件…" };
  if (isTerminalTool(tool)) return { kind: "running", text: "正在运行命令…" };
  if (tool.kind && kindStatusMap[tool.kind]) return kindStatusMap[tool.kind]!;

  if (/(?:^|_|-)(?:bash|exec|run|shell|terminal|code|script|build|deploy|compile|test|eval|command)(?:$|_|-)/i.test(leaf)) {
    return { kind: "running", text: "正在运行命令…" };
  }
  if (/search|find|grep|glob|fetch|read|list|lookup|inspect|query|browse|get|view|stat|outline/i.test(leaf)) {
    return { kind: "searching", text: "正在检索资料…" };
  }
  if (/write|edit|draft|create|save|update|patch|append|compose|generate|post|send|replace|delete|remove|mkdir|upload/i.test(leaf)) {
    return { kind: "writing", text: "正在编写内容…" };
  }
  return { kind: "thinking", text: leaf ? `正在调用 ${leaf}…` : "正在思考…" };
}

export function classifySpinnerStatus(verb: string): HarnessProgressStatus {
  const text = verb.trim();
  if (!text) return { kind: "thinking", text: "正在思考…" };
  if (/compact/i.test(text)) return { kind: "thinking", text: "正在压缩上下文…" };
  if (/search|find|grep|glob|fetch|read|list|inspect|lookup|browse|scan|explor/i.test(text)) {
    return { kind: "searching", text: "正在检索内容…" };
  }
  if (/write|edit|patch|create|save|draft|reply|respond|generat|updat/i.test(text)) {
    return { kind: "writing", text: "正在编写内容…" };
  }
  if (/run|exec|bash|shell|command|build|test|compil|deploy/i.test(text)) {
    return { kind: "running", text: "正在运行命令…" };
  }
  return { kind: "thinking", text: "正在思考…" };
}

export function formatElapsed(seconds: number): string {
  if (seconds < 60) return `${seconds}秒`;
  const minutes = Math.floor(seconds / 60);
  const remainSeconds = seconds % 60;
  if (minutes < 60) return remainSeconds ? `${minutes}分${String(remainSeconds).padStart(2, "0")}秒` : `${minutes}分`;
  const hours = Math.floor(minutes / 60);
  const remainMinutes = minutes % 60;
  return `${hours}时${String(remainMinutes).padStart(2, "0")}分`;
}

export interface TurnInspection {
  toolCount: number;
  runningTool: AcpToolCall | undefined;
  lastPart: AcpMessagePart | undefined;
  turnStartedAt: number | undefined;
}

function findLastRunningTool(messages: readonly RowMessage[]): AcpToolCall | undefined {
  for (let m = messages.length - 1; m >= 0; m -= 1) {
    const msg = messages[m]!;
    if (msg.role !== "assistant" || msg.note) continue;
    const parts = msg.parts ?? [];
    for (let i = parts.length - 1; i >= 0; i -= 1) {
      const part = parts[i]!;
      if (part.type !== "tool") continue;
      const state = toolState(part.tool.status);
      if (state === "running" || state === "pending") return part.tool;
    }
  }
  return undefined;
}

/** 提取当前回合（最后一条用户消息之后）的进度上下文：工具步数、运行中工具、末段内容与回合起点时间。 */
export function inspectCurrentTurn(messages: readonly RowMessage[], scanEarlierForRunning = false): TurnInspection {
  let lastUserIndex = -1;
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const item = messages[i]!;
    if (item.role === "user" && !item.note) {
      lastUserIndex = i;
      break;
    }
  }
  const turnAssistants = messages
    .slice(lastUserIndex + 1)
    .filter(item => item.role === "assistant" && !item.note);

  let toolCount = 0;
  for (const msg of turnAssistants) {
    for (const part of msg.parts ?? []) {
      if (part.type === "tool") toolCount += 1;
    }
  }

  let runningTool = findLastRunningTool(turnAssistants);
  if (!runningTool && scanEarlierForRunning && lastUserIndex > 0) {
    // 后台命令可能早于当前用户消息启动并跨回合继续运行，只向前回溯上一条助手消息。
    for (let i = lastUserIndex - 1; i >= 0; i -= 1) {
      const item = messages[i]!;
      if (item.role === "assistant" && !item.note) {
        runningTool = findLastRunningTool([item]);
        break;
      }
    }
  }

  const lastAssistant = turnAssistants.at(-1);
  const lastPart = lastAssistant?.parts?.at(-1);
  const userTime = lastUserIndex >= 0 ? messages[lastUserIndex]!.createdAt : undefined;
  const turnStartedAt = typeof userTime === "number" && Number.isFinite(userTime) && userTime > 0 ? userTime : undefined;

  return { toolCount, runningTool, lastPart, turnStartedAt };
}

// 远程 Claude Code 会话记录的展示级条目 → 消息列表（设计 harnessTermViewDesign §4.2、§6.4）：用户消息、斜杠命令与分界各成一项，
// 两条用户消息之间的正文、思考与工具调用合成一条助手消息，工具结果按 `toolUseId` 配回调用，与 `agy` 共用 `rows/messageRows.vue`。
import type { AcpDiffBlock, AcpToolCall } from "@coda/contracts/harnessAcp";
import type { HarnessConvEntry } from "@coda/contracts/harnessRemote";
import type { RowMessage } from "../rows/toolMeta";

type Kind = HarnessConvEntry["kind"];
type EntryOf<K extends Kind> = Extract<HarnessConvEntry, { kind: K }>;

// 远程 TUI（Claude Code / Antigravity）工具名 → ACP 的 ToolKind（决定图标与默认展开）。
const toolKinds: Record<string, string> = {
  Bash: "execute",
  BashOutput: "execute",
  KillShell: "execute",
  TaskOutput: "execute",
  TaskStop: "execute",
  Monitor: "execute",
  Read: "read",
  NotebookRead: "read",
  Edit: "edit",
  MultiEdit: "edit",
  Write: "edit",
  NotebookEdit: "edit",
  Grep: "search",
  Glob: "search",
  LS: "search",
  WebFetch: "fetch",
  WebSearch: "fetch",
  Task: "think",
  Agent: "think",
  run_command: "execute",
  manage_task: "execute",
  schedule: "execute",
  read_file: "read",
  read_resource: "read",
  list_resources: "read",
  edit_file: "edit",
  write_file: "edit",
  search_web: "fetch",
  search_marketplace: "search",
  invoke_subagent: "think",
  define_subagent: "think",
  manage_subagents: "think",
  send_message: "think",
  call_mcp_tool: "fetch",
};

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function toolDiffs(name: string, input: Record<string, unknown>): AcpDiffBlock[] | undefined {
  const path = text(input.file_path) || text(input.notebook_path) || text(input.Path);
  if (!path) return undefined;
  if (name === "Edit") return [{ path, oldText: text(input.old_string), newText: text(input.new_string) }];
  if (name === "Write") return [{ path, newText: text(input.content) }];
  if (name === "MultiEdit" && Array.isArray(input.edits)) {
    return input.edits.map(edit => ({ path, oldText: text(record(edit).old_string), newText: text(record(edit).new_string) }));
  }
  if (name === "edit_file") {
    if (Array.isArray(input.Edits)) {
      return input.Edits.map(edit => ({ path, oldText: text(record(edit).Target), newText: text(record(edit).Replacement) }));
    }
    return [{ path, oldText: text(input.Target), newText: text(input.Replacement) }];
  }
  if (name === "write_file") return [{ path, newText: text(input.Content) }];
  return undefined;
}

// CC 的 AskUserQuestion：`questions: [{ question, options: [{ label }], multiSelect }]` → 行组件认的 `{ question, options: string[], is_multi_select }`。
function questionArgs(input: Record<string, unknown>): unknown {
  if (!Array.isArray(input.questions)) return input;
  return {
    questions: input.questions.map(item => {
      const q = record(item);
      const options = Array.isArray(q.options) ? q.options.map(option => typeof option === "string" ? option : text(record(option).label)).filter(Boolean) : [];
      return { question: text(q.question), options, is_multi_select: q.multiSelect === true };
    }),
  };
}

function toolTitle(name: string, input: Record<string, unknown>): string {
  if (name === "Bash") return text(input.description) || name;
  if (name === "Task" || name === "Agent") return text(input.description) || name;
  if (name === "run_command") return text(input.toolSummary) || name;
  if (name === "invoke_subagent") return text(input.Role) || name;
  if (name === "call_mcp_tool") return text(input.ToolName) || name;
  return text(input.toolSummary) || name;
}

export function toolCallOf(entry: EntryOf<"toolUse">): AcpToolCall {
  const input = record(entry.input);
  const isQuestion = entry.name === "AskUserQuestion";
  return {
    toolCallId: entry.toolUseId,
    name: entry.name,
    title: toolTitle(entry.name, input),
    kind: toolKinds[entry.name] ?? (entry.name.startsWith("mcp__") || entry.name.startsWith("mcp_") ? "fetch" : "other"),
    status: "in_progress",
    args: isQuestion ? questionArgs(input) : entry.input,
    diffs: toolDiffs(entry.name, input),
  };
}

function resultOutput(entry: EntryOf<"toolResult">): string {
  const answers = record(entry.extra?.answers);
  const pairs = Object.entries(answers).filter(([, value]) => typeof value === "string");
  if (pairs.length) return pairs.map(([question, answer]) => `${question}\n→ ${answer}`).join("\n\n");
  return entry.truncated ? `${entry.text}\n…（已截断）` : entry.text;
}

function commandText(entry: EntryOf<"command">): string {
  if (entry.name === "!") return `! ${entry.args}`.trimEnd();
  return `${entry.name} ${entry.args}`.trimEnd();
}

// 只改设置的命令（切模型、思考强度、快速模式等）连同它的输出不进会话：新的模型与强度直接显示在输入框的状态里（§6.6）。
const settingCommands = new Set(["/model", "/effort", "/fast", "/output-style", "/theme", "/config", "/statusline", "/vim", "/color"]);
const settingOutput = /^(Set model to |Kept model as |Set effort level to |Effort level |Fast mode |Set output style to |Theme set to )/;

const dividerText: Record<string, string> = {
  compact: "上下文已压缩",
  clear: "已清空，开始新的会话记录",
};

export type CcTaskKind = "subagent" | "background";
export type CcTaskStatus = "running" | "completed" | "failed" | "stopped";

export interface CcTaskUsage {
  tokens?: number;
  toolUses?: number;
  durationMs?: number;
}

/** 固定显示在输入框上方的子代理或后台任务项（点击后展开查看输出与子代理会话记录）。 */
export interface CcTaskItem {
  key: string;
  kind: CcTaskKind;
  status: CcTaskStatus;
  title: string;
  summary?: string;
  subagentType?: string;
  model?: string;
  toolUseId?: string;
  taskId?: string;
  agentId?: string;
  prompt?: string;
  command?: string;
  outputFile?: string;
  result?: string;
  truncated?: boolean;
  /** 来源条目在当前会话文件里的偏移与序号（输出被截断时按此补取全文）。 */
  fullEntry?: { offset: number; index: number };
  usage?: CcTaskUsage;
  startedAt: number;
  updatedAt: number;
  background: boolean;
}

export interface CcConversationView {
  messages: RowMessage[];
  /** 已排队、还没送达的用户消息（不含 `<task-notification>`）。 */
  pending: string[];
  /** 当前会话里的子代理与后台任务（按出现顺序；不直接把通知正文塞进消息流）。 */
  tasks: CcTaskItem[];
  /** 最后一条之后会话还在跑（最后一个回合没有 `turnEnd`、也没被打断）。 */
  open: boolean;
}

function num(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

function firstLine(value: string): string {
  const line = value.split(/\r?\n/).find(part => part.trim())?.trim() ?? "";
  return line.length > 88 ? `${line.slice(0, 88)}…` : line;
}

function entryIndexOf(id: string): number {
  const colon = id.lastIndexOf(":");
  const parsed = colon >= 0 ? Number.parseInt(id.slice(colon + 1), 10) : 0;
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : 0;
}

function matchText(pattern: RegExp, raw: string): string {
  return pattern.exec(raw)?.[1]?.trim() ?? "";
}

function titleFromSummary(summary: string, kind: CcTaskKind): string {
  const trimmed = summary.trim();
  const quoted = /"([^"\n]+)"/.exec(trimmed)?.[1]?.trim();
  if (quoted) return quoted;
  const cleaned = trimmed.replace(/\s+(?:completed|failed|stopped|killed)(?:\s*\([^)]*\))?\s*$/i, "").trim();
  return cleaned || (kind === "subagent" ? "子代理" : "后台任务");
}

function statusFromNotification(status: string | undefined, summary: string): CcTaskStatus {
  const raw = (status ?? "").trim().toLowerCase();
  if (raw === "failed" || raw === "error" || raw === "errored" || raw === "timed_out" || raw === "timeout") return "failed";
  if (raw === "killed" || raw === "stopped" || raw === "cancelled" || raw === "canceled" || raw === "aborted") return "stopped";
  if (raw === "running" || raw === "in_progress" || raw === "pending") return "running";
  if (raw === "completed" || raw === "done" || raw === "success") return "completed";
  if (/exit code\s+[1-9]\d*/i.test(summary) || /\b(?:failed|error|timed out)\b/i.test(summary)) return "failed";
  if (/\b(?:killed|stopped|cancelled|canceled)\b/i.test(summary)) return "stopped";
  return "completed";
}

function mergeUsage(task: CcTaskItem, patch: CcTaskUsage) {
  if (patch.tokens === undefined && patch.toolUses === undefined && patch.durationMs === undefined) return;
  const next: CcTaskUsage = { ...task.usage };
  if (patch.tokens !== undefined) next.tokens = patch.tokens;
  if (patch.toolUses !== undefined) next.toolUses = patch.toolUses;
  if (patch.durationMs !== undefined) next.durationMs = patch.durationMs;
  task.usage = next;
}

function taskIdFromToolArgs(tool: AcpToolCall): string {
  const args = record(tool.args);
  return text(args.task_id) || text(args.bash_id) || text(args.shell_id);
}

/** 把条目（按偏移升序）转成消息列表与子代理 / 后台任务列表。纯函数：同样的条目得到同样的结果，增量到达时整体重算。 */
export function buildCcMessages(entries: readonly HarnessConvEntry[]): CcConversationView {
  const messages: RowMessage[] = [];
  const tools = new Map<string, AcpToolCall>();
  let tasks: CcTaskItem[] = [];
  let taskByToolUse = new Map<string, CcTaskItem>();
  let taskById = new Map<string, CcTaskItem>();
  let pending: string[] = [];
  let assistant: RowMessage | undefined;
  let open = false;

  const at = (entry: HarnessConvEntry) => (entry.at ? Date.parse(entry.at) : 0) || 0;
  const linkTask = (item: CcTaskItem) => {
    if (item.toolUseId) taskByToolUse.set(item.toolUseId, item);
    if (item.taskId) taskById.set(item.taskId, item);
    if (item.agentId) taskById.set(item.agentId, item);
  };
  const findTask = (toolUseId?: string, taskId?: string) =>
    (toolUseId ? taskByToolUse.get(toolUseId) : undefined) ?? (taskId ? taskById.get(taskId) : undefined);
  const pushTask = (item: CcTaskItem) => {
    tasks.push(item);
    linkTask(item);
    return item;
  };
  const assistantFor = (entry: HarnessConvEntry): RowMessage => {
    if (!assistant) {
      assistant = { id: `a:${entry.id}`, role: "assistant", text: "", parts: [], createdAt: at(entry) };
      messages.push(assistant);
    }
    return assistant;
  };
  const note = (entry: HarnessConvEntry, kind: "divider" | "notice" | "interrupted", value: string, level?: string) => {
    assistant = undefined;
    messages.push({ id: entry.id, role: "assistant", text: "", createdAt: at(entry), note: { kind, text: value, level } });
  };
  const settle = (status: "completed" | "failed") => {
    for (const tool of tools.values()) if (tool.status === "in_progress") tool.status = status;
    // 前台子代理随回合结束 / 打断收口；后台子代理与后台命令跨回合持续运行，只由通知或停止工具收口
    for (const item of tasks) {
      if (!item.background && item.status === "running") item.status = status === "failed" ? "stopped" : "completed";
    }
  };
  // 上一条是被隐藏的设置命令：紧跟的命令输出一并隐藏
  let hidingOutput = false;

  for (const entry of entries) {
    const hideThis = hidingOutput && entry.kind === "commandOutput";
    hidingOutput = false;
    if (hideThis) continue;
    switch (entry.kind) {
      case "user": {
        assistant = undefined;
        open = true;
        const index = pending.indexOf(entry.text);
        if (index >= 0) pending.splice(index, 1);
        messages.push({ id: entry.id, role: "user", text: entry.text, createdAt: at(entry), queued: entry.queued, images: entry.images });
        break;
      }
      case "command":
        if (settingCommands.has(entry.name)) {
          hidingOutput = true;
          break;
        }
        assistant = undefined;
        messages.push({ id: entry.id, role: "user", text: commandText(entry), createdAt: at(entry), command: true });
        break;
      case "commandOutput": {
        // 上一页末尾的设置命令不在本页时，按输出本身认出来
        if (settingOutput.test(entry.text.trim())) break;
        const target = assistantFor(entry);
        target.parts!.push({ type: "text", text: `\`\`\`text\n${entry.text.replace(/```/g, "``​`")}\n\`\`\`` });
        break;
      }
      case "text":
        if (entry.text.trim()) assistantFor(entry).parts!.push({ type: "text", text: entry.truncated ? `${entry.text}\n\n…（已截断）` : entry.text });
        break;
      case "thinking":
        if (entry.text.trim()) assistantFor(entry).parts!.push({ type: "thinking", text: entry.text });
        break;
      case "toolUse": {
        const tool = toolCallOf(entry);
        tools.set(tool.toolCallId, tool);
        assistantFor(entry).parts!.push({ type: "tool", tool });
        const input = record(entry.input);
        const now = at(entry);
        if (entry.name === "Agent" || entry.name === "Task") {
          const background = input.run_in_background === true;
          const title = text(input.description) || text(input.name) || text(input.subagent_type) || "子代理";
          pushTask({
            key: `tool:${entry.toolUseId}`,
            kind: "subagent",
            status: "running",
            title,
            subagentType: text(input.subagent_type) || undefined,
            model: text(input.model) || undefined,
            toolUseId: entry.toolUseId,
            prompt: text(input.prompt) || undefined,
            startedAt: now,
            updatedAt: now,
            background,
          });
        } else if ((entry.name === "Bash" && input.run_in_background === true) || entry.name === "Monitor") {
          const command = text(input.command) || text(input.script);
          const title = text(input.description) || firstLine(command) || "后台命令";
          pushTask({
            key: `tool:${entry.toolUseId}`,
            kind: "background",
            status: "running",
            title,
            toolUseId: entry.toolUseId,
            command: command || undefined,
            startedAt: now,
            updatedAt: now,
            background: true,
          });
        }
        break;
      }
      case "toolResult": {
        const tool = tools.get(entry.toolUseId);
        if (tool) {
          tool.status = entry.isError ? "failed" : "completed";
          tool.output = resultOutput(entry);
        }
        const extra = record(entry.extra);
        const now = at(entry);
        const agentId = text(extra.agentId) || matchText(/\bagentId:\s*([A-Za-z0-9_-]+)/, entry.text);
        const bgTaskId = text(extra.backgroundTaskId) || matchText(/running in background with ID:\s*([A-Za-z0-9_-]+)/i, entry.text);
        const outputFile = text(extra.outputFile) || matchText(/(?:output_file|Output is being written to):\s*(\S+)/i, entry.text);
        const isAsyncAgent = extra.isAsync === true || extra.status === "async_launched" || /^Async agent launched/i.test(entry.text.trim());
        const isBgBash = Boolean(bgTaskId) || extra.backgroundedByUser === true;

        let task = taskByToolUse.get(entry.toolUseId);
        // 前台 Bash 在执行中被 Ctrl+B 切入后台：由 toolResult 补登到固定任务条
        if (!task && tool?.name === "Bash" && isBgBash) {
          const args = record(tool.args);
          const command = text(args.command);
          task = pushTask({
            key: `tool:${entry.toolUseId}`,
            kind: "background",
            status: "running",
            title: text(args.description) || text(extra.description) || firstLine(command) || "后台命令",
            toolUseId: entry.toolUseId,
            taskId: bgTaskId || undefined,
            command: command || undefined,
            outputFile: outputFile || undefined,
            startedAt: now,
            updatedAt: now,
            background: true,
          });
        }
        if (task) {
          task.updatedAt = Math.max(task.updatedAt, now);
          if (agentId) {
            task.agentId = agentId;
            if (!task.taskId) task.taskId = agentId;
          }
          if (bgTaskId) task.taskId = bgTaskId;
          if (outputFile) task.outputFile = outputFile;
          if (text(extra.description) && (task.title === "子代理" || task.title === "后台命令")) task.title = text(extra.description);
          linkTask(task);

          const stillRunningAsync =
            !entry.isError &&
            ((task.kind === "subagent" && (isAsyncAgent || (task.background && extra.status !== "completed" && !extra.totalDurationMs))) ||
              (task.kind === "background" && (isBgBash || task.background)));
          if (stillRunningAsync) {
            task.background = true;
          } else {
            task.status = entry.isError ? "failed" : extra.interrupted === true ? "stopped" : "completed";
            if (entry.text.trim()) {
              task.result = entry.text;
              task.truncated = Boolean(entry.truncated);
              task.fullEntry = { offset: entry.offset, index: entryIndexOf(entry.id) };
            }
            mergeUsage(task, {
              tokens: num(extra.totalTokens),
              toolUses: num(extra.totalToolUseCount),
              durationMs: num(extra.totalDurationMs),
            });
          }
        } else if (tool && (tool.name === "TaskOutput" || tool.name === "BashOutput")) {
          const target = findTask(undefined, taskIdFromToolArgs(tool));
          if (target && !target.result && entry.text.trim()) {
            target.result = entry.text;
            target.truncated = Boolean(entry.truncated);
            target.fullEntry = { offset: entry.offset, index: entryIndexOf(entry.id) };
            target.updatedAt = Math.max(target.updatedAt, now);
          }
        } else if (tool && (tool.name === "TaskStop" || tool.name === "KillShell") && !entry.isError) {
          const target = findTask(undefined, taskIdFromToolArgs(tool));
          if (target && target.status === "running") {
            target.status = "stopped";
            target.updatedAt = Math.max(target.updatedAt, now);
          }
        }
        break;
      }
      case "taskNotification": {
        // 子代理 / 后台任务完成通知统一归拢到固定任务条，不进入中栏消息流或排队列表
        const now = at(entry);
        const nextStatus = statusFromNotification(entry.status, entry.summary);
        const kind: CcTaskKind = entry.taskKind === "subagent" ? "subagent" : "background";
        let task = findTask(entry.toolUseId, entry.taskId);
        if (!task && !entry.toolUseId && !entry.taskId) {
          task = tasks.find(item => !item.toolUseId && !item.taskId && item.summary === entry.summary);
        }
        if (!task) {
          task = pushTask({
            key: entry.toolUseId ? `tool:${entry.toolUseId}` : entry.taskId ? `task:${entry.taskId}` : `note:${entry.id}`,
            kind,
            status: nextStatus,
            title: titleFromSummary(entry.summary, kind),
            summary: entry.summary,
            toolUseId: entry.toolUseId,
            taskId: entry.taskId,
            agentId: kind === "subagent" ? entry.taskId : undefined,
            outputFile: entry.outputFile,
            result: entry.result,
            truncated: Boolean(entry.truncated),
            fullEntry: entry.result ? { offset: entry.offset, index: entryIndexOf(entry.id) } : undefined,
            startedAt: now,
            updatedAt: now,
            background: true,
          });
          mergeUsage(task, { tokens: entry.tokens, toolUses: entry.toolUses, durationMs: entry.durationMs });
        } else {
          if (kind === "subagent") task.kind = "subagent";
          task.status = nextStatus;
          task.updatedAt = Math.max(task.updatedAt, now);
          if (entry.summary) {
            task.summary = entry.summary;
            if (!task.title || task.title === "子代理" || task.title === "后台命令" || task.title === "后台任务") {
              task.title = titleFromSummary(entry.summary, task.kind);
            }
          }
          if (entry.toolUseId && !task.toolUseId) task.toolUseId = entry.toolUseId;
          if (entry.taskId && !task.taskId) task.taskId = entry.taskId;
          if (task.kind === "subagent" && entry.taskId && !task.agentId) task.agentId = entry.taskId;
          if (entry.outputFile) task.outputFile = entry.outputFile;
          if (entry.result) {
            task.result = entry.result;
            task.truncated = Boolean(entry.truncated);
            task.fullEntry = { offset: entry.offset, index: entryIndexOf(entry.id) };
          }
          mergeUsage(task, { tokens: entry.tokens, toolUses: entry.toolUses, durationMs: entry.durationMs });
          linkTask(task);
        }
        break;
      }
      case "interrupted":
        settle("failed");
        open = false;
        note(entry, "interrupted", "已打断");
        break;
      case "turnEnd":
        settle("completed");
        open = false;
        assistant = undefined;
        break;
      case "divider":
        settle("completed");
        open = false;
        pending = [];
        if (entry.reason === "clear") {
          tasks = [];
          taskByToolUse = new Map();
          taskById = new Map();
        }
        note(entry, "divider", dividerText[entry.reason] ?? "分界");
        break;
      case "notice":
        note(entry, "notice", entry.text, entry.level);
        break;
      case "queue":
        if (entry.op === "enqueue" && entry.text) pending.push(entry.text);
        else if (entry.op === "popAll") pending = [];
        else if ((entry.op === "remove" || entry.op === "dequeue") && entry.text) {
          const index = pending.indexOf(entry.text);
          if (index >= 0) pending.splice(index, 1);
        }
        break;
    }
  }
  // 助手消息只剩空壳（比如只有被跳过的空思考）时不显示
  return { messages: messages.filter(item => item.role === "user" || item.note || item.parts?.length), pending, tasks, open };
}

/** 比较用的规范化文本：去掉 Markdown 符号与空白（实时块与会话记录对齐，§5.3）。 */
export function normalizeText(value: string): string {
  return value.replace(/[`*_#>~|[\]()-]/g, "").replace(/\s+/g, "");
}

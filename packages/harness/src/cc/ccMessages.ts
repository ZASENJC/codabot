// 远程 Claude Code 会话记录的展示级条目 → 消息列表（设计 harnessTermViewDesign §4.2、§6.4）：用户消息、斜杠命令与分界各成一项，
// 两条用户消息之间的正文、思考与工具调用合成一条助手消息，工具结果按 `toolUseId` 配回调用，与 `agy` 共用 `rows/messageRows.vue`。
import { toRaw } from "vue";
import type { AcpDiffBlock, AcpToolCall, TrajectoryLane } from "@coda/contracts/harnessAcp";
import type { HarnessConvEntry, HarnessConvLiveTask } from "@coda/contracts/harnessRemote";
import type { RowMessage } from "../rows/toolMeta";

type Kind = HarnessConvEntry["kind"];
type EntryOf<K extends Kind> = Extract<HarnessConvEntry, { kind: K }>;

// 远程 TUI（Claude Code / Antigravity）工具名 → ACP 的 ToolKind（决定图标与展示形式）。
const toolKinds: Record<string, string> = {
  exec_command: "execute",
  write_stdin: "execute",
  apply_patch: "edit",
  web_search: "search",
  view_image: "read",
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
  if (name === "exec_command") return text(input.cmd) || text(input.command) || name;
  if (name === "Bash") return text(input.description) || name;
  if (name === "Task" || name === "Agent") return text(input.description) || name;
  if (name === "run_command") return text(input.toolSummary) || name;
  if (name === "invoke_subagent") return text(input.Role) || name;
  if (name === "call_mcp_tool") return text(input.ToolName) || name;
  return text(input.toolSummary) || name;
}

function ccToolLane(name: string, kind: string, hasDiffs: boolean): TrajectoryLane {
  if (
    name === "Task" || name === "Agent" || name === "invoke_subagent"
    || name === "define_subagent" || name === "manage_subagents" || name === "send_message"
    || name.startsWith("mcp_")
  ) {
    return "delegate";
  }
  if (hasDiffs || kind === "edit") return "edit";
  if (kind === "execute") return "execute";
  if (kind === "search" || kind === "fetch") return "search";
  if (kind === "read") return "explore";
  return "delegate";
}

export function toolCallOf(entry: EntryOf<"toolUse">): AcpToolCall {
  const input = record(entry.input);
  const isQuestion = entry.name === "AskUserQuestion";
  const kind = toolKinds[entry.name] ?? (entry.name.startsWith("mcp__") || entry.name.startsWith("mcp_") ? "fetch" : "other");
  const diffs = toolDiffs(entry.name, input);
  const parsedAt = entry.at ? Date.parse(entry.at) : NaN;
  const startedAt = Number.isFinite(parsedAt) && parsedAt > 0 ? parsedAt : undefined;
  return {
    toolCallId: entry.toolUseId,
    name: entry.name,
    title: toolTitle(entry.name, input),
    kind,
    status: "in_progress",
    args: isQuestion ? questionArgs(input) : entry.input,
    diffs,
    lane: ccToolLane(entry.name, kind, Boolean(diffs?.length)),
    ...(startedAt !== undefined ? { startedAt } : {}),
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
export type CcTaskStatus = "running" | "waiting" | "completed" | "failed" | "stopped";

export interface CcTaskUsage {
  tokens?: number;
  toolUses?: number;
  durationMs?: number;
}

/** 子代理或后台任务：消息流里的子代理小块与输入框上方的胶囊都用它。 */
export interface CcTaskItem {
  key: string;
  kind: CcTaskKind;
  status: CcTaskStatus;
  title: string;
  summary?: string;
  subagentType?: string;
  model?: string;
  workspace?: string;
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
  /** 实时层从终端状态槽提取的当前动作（如 `Reading file`）与已运行时间（如 `18s`）。 */
  activity?: string;
  elapsed?: string;
  /** 子代理发回结果的次数（多轮协作时标明）。 */
  replies?: number;
  /** 仅来自屏幕实时状态槽、当前页会话记录里还没有启动条目的项。 */
  liveOnly?: boolean;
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
  if (raw === "waiting" || raw === "idle" || raw === "paused") return "waiting";
  if (raw === "running" || raw === "in_progress" || raw === "pending") return "running";
  if (raw === "completed" || raw === "done" || raw === "success") return "completed";
  if (/exit code\s+[1-9]\d*/i.test(summary) || /\b(?:failed|error|timed out)\b/i.test(summary)) return "failed";
  if (/\b(?:killed|stopped|cancelled|canceled)\b/i.test(summary)) return "stopped";
  return "completed";
}

function parseManageSubagentsList(raw: string): Array<{ conversationId: string; role?: string; type?: string; state?: string; transcript?: string }> {
  const start = raw.indexOf("[");
  const end = raw.lastIndexOf("]");
  if (start < 0 || end <= start) return [];
  try {
    const parsed = JSON.parse(raw.slice(start, end + 1)) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.flatMap(item => {
      const obj = record(item);
      const conversationId = text(obj.conversationId);
      if (!conversationId) return [];
      const transcript = text(obj.transcript).replace(/^file:\/\//, "") || undefined;
      return [{
        conversationId,
        role: text(obj.role) || undefined,
        type: text(obj.type) || undefined,
        state: text(obj.state) || undefined,
        transcript,
      }];
    });
  } catch {
    return [];
  }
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

/** 去掉被 `/rewind` 回退的一段：后一条消息与它同一上级，从它到后一条之间都已不在对话里。 */
function keptEntries(entries: readonly HarnessConvEntry[]): HarnessConvEntry[] {
  const seen = new Map<string, number>();
  const out: HarnessConvEntry[] = [];
  for (const item of entries) {
    const entry = toRaw(item);
    if (entry.parent) {
      const at = seen.get(entry.parent);
      if (at === undefined) {
        seen.set(entry.parent, out.length);
      } else if (out[at]!.offset < entry.offset) {
        out.length = at;
        for (const [key, index] of seen) if (index > at) seen.delete(key);
      }
    }
    out.push(entry);
  }
  return out;
}

/**
 * 去掉不进会话的条目：只改设置的命令与它的输出、空正文、空思考。
 * 条目到达后不再改动、列表总是整体替换，所以直接读原始对象，省去逐个属性的依赖收集。
 */
function* shownEntries(entries: readonly HarnessConvEntry[]): Generator<HarnessConvEntry> {
  // 上一条是被隐藏的设置命令：紧跟的命令输出一并隐藏
  let hidingOutput = false;
  for (const entry of keptEntries(toRaw(entries))) {
    const hideThis = hidingOutput;
    hidingOutput = entry.kind === "command" && settingCommands.has(entry.name);
    if (hidingOutput) continue;
    // 上一页末尾的设置命令不在本页时，按输出本身认出来
    if (entry.kind === "commandOutput" && (hideThis || settingOutput.test(entry.text.trim()))) continue;
    if ((entry.kind === "text" || entry.kind === "thinking") && !entry.text.trim()) continue;
    yield entry;
  }
}

// 这些条目只更新已有的工具、任务或排队状态，自己不成消息。
const silentKinds = new Set<Kind>(["toolResult", "taskNotification", "turnEnd", "queue"]);

/** 有没有可显示的消息：遇到第一条就返回，不整表构建。 */
export function hasCcMessages(entries: readonly HarnessConvEntry[]): boolean {
  for (const entry of shownEntries(entries)) if (!silentKinds.has(entry.kind)) return true;
  return false;
}

/** 逐层比对两次结果：内容相同的部分沿用上一次的对象，不同的部分用新的；不改动入参。 */
export function share<T>(previous: unknown, next: T): T {
  if (Object.is(previous, next)) return next;
  if (!previous || !next || typeof previous !== "object" || typeof next !== "object" || Array.isArray(previous) !== Array.isArray(next)) return next;
  const before = previous as Record<string, unknown>;
  const out = (Array.isArray(next) ? [...next] : { ...next }) as Record<string, unknown>;
  const keys = Object.keys(out);
  let same = keys.length === Object.keys(before).length;
  for (const key of keys) {
    out[key] = share(before[key], out[key]);
    if (!Object.is(out[key], before[key])) same = false;
  }
  return (same ? previous : out) as T;
}

/**
 * 把条目（按偏移升序）转成消息列表与子代理 / 后台任务列表。同样的条目得到同样的结果，增量到达时整体重算；
 * 传入上一次的结果时，内容没变的消息沿用原对象，列表据此跳过历史消息的重渲染。
 */
export function buildCcMessages(entries: readonly HarnessConvEntry[], previous?: CcConversationView): CcConversationView {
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
    const ts = at(entry);
    if (!assistant) {
      assistant = { id: `a:${entry.id}`, role: "assistant", text: "", parts: [], createdAt: ts };
      messages.push(assistant);
    } else if (ts > 0 && (!assistant.createdAt || entry.kind === "text")) {
      assistant.createdAt = ts;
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

  for (const entry of shownEntries(entries)) {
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
        assistant = undefined;
        messages.push({ id: entry.id, role: "user", text: commandText(entry), createdAt: at(entry), command: true });
        break;
      case "commandOutput": {
        const target = assistantFor(entry);
        target.parts!.push({ type: "text", text: `\`\`\`text\n${entry.text.replace(/```/g, "``​`")}\n\`\`\`` });
        break;
      }
      case "text":
        assistantFor(entry).parts!.push({ type: "text", text: entry.truncated ? `${entry.text}\n\n…（已截断）` : entry.text });
        break;
      case "thinking":
        assistantFor(entry).parts!.push({ type: "thinking", text: entry.text });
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
        } else if (entry.name === "invoke_subagent") {
          const subagentType = text(input.TypeName) || undefined;
          const title = text(input.Role) || subagentType || "子代理";
          const rawModel = text(input.Model);
          const model = rawModel && rawModel !== "inherit" ? rawModel : undefined;
          const rawWorkspace = text(input.Workspace);
          const workspace = rawWorkspace && rawWorkspace !== "inherit" ? rawWorkspace : undefined;
          pushTask({
            key: `tool:${entry.toolUseId}`,
            kind: "subagent",
            status: "running",
            title,
            subagentType,
            model,
            workspace,
            toolUseId: entry.toolUseId,
            prompt: text(input.Prompt) || undefined,
            startedAt: now,
            updatedAt: now,
            background: true,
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
        const resultAt = at(entry);
        if (tool) {
          tool.status = entry.isError ? "failed" : "completed";
          tool.output = resultOutput(entry);
          if (resultAt > 0) tool.endedAt = resultAt;
        }
        const extra = record(entry.extra);
        const now = at(entry);
        const agentId =
          text(extra.agentId) ||
          matchText(/\bagentId:\s*([A-Za-z0-9_-]+)/, entry.text) ||
          matchText(/"conversationId"\s*:\s*"([0-9a-f-]{8,64})"/i, entry.text);
        const bgTaskId =
          text(extra.backgroundTaskId) ||
          matchText(/running in background with ID:\s*([A-Za-z0-9_-]+)/i, entry.text) ||
          matchText(/background task with task id:\s*([^\s\r\n]+)/i, entry.text);
        const outputFile =
          text(extra.outputFile) ||
          matchText(/(?:output_file|Output is being written to|Task logs are available at):\s*(\S+)/i, entry.text).replace(/^file:\/\//, "");
        const isAsyncAgent =
          extra.isAsync === true ||
          extra.status === "async_launched" ||
          /^Async agent launched/i.test(entry.text.trim()) ||
          entry.text.includes("Created the following subagent:");
        const isBgBash = Boolean(bgTaskId) || extra.backgroundedByUser === true;

        let task = taskByToolUse.get(entry.toolUseId);
        // 前台 Bash / `agy` run_command / schedule 切入后台：由 toolResult 补登到固定任务条
        if (!task && tool && (tool.name === "Bash" || tool.name === "run_command" || tool.name === "schedule") && isBgBash) {
          const args = record(tool.args);
          const command =
            text(args.command) ||
            text(args.CommandLine) ||
            text(args.CronExpression) ||
            (typeof args.DurationSeconds === "number" ? `Timer ${args.DurationSeconds}s` : "");
          const fallbackTitle = tool.name === "schedule" ? firstLine(text(args.Prompt)) || "定时任务" : firstLine(command) || "后台命令";
          task = pushTask({
            key: `tool:${entry.toolUseId}`,
            kind: "background",
            status: "running",
            title: text(args.description) || text(args.toolSummary) || text(extra.description) || fallbackTitle,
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
          if (text(extra.workspace) && !task.workspace) task.workspace = text(extra.workspace);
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
          if (target && (target.status === "running" || target.status === "waiting")) {
            target.status = "stopped";
            target.updatedAt = Math.max(target.updatedAt, now);
          }
        } else if (tool && tool.name === "manage_subagents" && !entry.isError) {
          const args = record(tool.args);
          const action = text(args.Action);
          if (action === "kill_all") {
            for (const item of tasks) {
              if (item.kind === "subagent" && (item.status === "running" || item.status === "waiting")) {
                item.status = "stopped";
                item.updatedAt = Math.max(item.updatedAt, now);
              }
            }
          } else if (action === "kill" && Array.isArray(args.ConversationIds)) {
            for (const rawId of args.ConversationIds) {
              const target = findTask(undefined, text(rawId));
              if (target && (target.status === "running" || target.status === "waiting")) {
                target.status = "stopped";
                target.updatedAt = Math.max(target.updatedAt, now);
              }
            }
          } else if (action === "list") {
            for (const listed of parseManageSubagentsList(entry.text)) {
              const existing = findTask(undefined, listed.conversationId);
              const mappedStatus = listed.state ? statusFromNotification(listed.state, "") : "running";
              if (!existing) {
                pushTask({
                  key: `task:${listed.conversationId}`,
                  kind: "subagent",
                  status: mappedStatus,
                  title: listed.role || listed.type || "子代理",
                  subagentType: listed.type,
                  taskId: listed.conversationId,
                  agentId: listed.conversationId,
                  outputFile: listed.transcript,
                  startedAt: now,
                  updatedAt: now,
                  background: true,
                });
              } else {
                if (listed.role && existing.title === "子代理") existing.title = listed.role;
                if (listed.type && !existing.subagentType) existing.subagentType = listed.type;
                if (listed.transcript && !existing.outputFile) existing.outputFile = listed.transcript;
                if (listed.state && (existing.status === "running" || existing.status === "waiting")) {
                  existing.status = mappedStatus;
                }
              }
            }
          }
        } else if (tool && tool.name === "manage_task" && !entry.isError) {
          const args = record(tool.args);
          if (text(args.Action) === "kill") {
            const target = findTask(undefined, text(args.TaskId));
            if (target && (target.status === "running" || target.status === "waiting")) {
              target.status = "stopped";
              target.updatedAt = Math.max(target.updatedAt, now);
            }
          }
        } else if (tool && tool.name === "send_message" && !entry.isError) {
          const recipient = text(record(tool.args).Recipient);
          const target = findTask(undefined, recipient);
          if (target && target.kind === "subagent" && target.status !== "stopped") {
            target.status = "running";
            target.updatedAt = Math.max(target.updatedAt, now);
          }
        }
        break;
      }
      case "taskNotification": {
        // 子代理 / 后台任务完成通知统一归拢到固定任务条，不进入中栏消息流或排队列表
        const now = at(entry);
        if (entry.taskId === "*" && entry.taskKind === "all") {
          for (const item of tasks) {
            if (item.status === "running" || item.status === "waiting") {
              item.status = "stopped";
              item.updatedAt = Math.max(item.updatedAt, now);
            }
          }
          break;
        }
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
            replies: kind === "subagent" && entry.result ? 1 : undefined,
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
            if (task.kind === "subagent") task.replies = (task.replies ?? 0) + 1;
          }
          const inferredDuration = entry.durationMs ?? (task.startedAt > 0 && now > task.startedAt ? now - task.startedAt : undefined);
          mergeUsage(task, { tokens: entry.tokens, toolUses: entry.toolUses, durationMs: inferredDuration });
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
  const known = new Map(previous?.messages.map(item => [item.id, item]));
  return { messages: messages.map(item => share(known.get(item.id), item)), pending, tasks, open };
}

/** 比较用的规范化文本：剥离 Markdown 链接目标、列表/表格装饰符与空白（实时块与会话记录对齐，§5.3）。 */
export function normalizeText(value: string): string {
  const unlinked = value.includes("](")
    ? value.replace(/\[([^[\]\n]+)\]\([^)\s]+(?:\s+"[^"]*")?\)/g, "$1")
    : value;
  return unlinked
    .replace(/[`*_#>~|[\]()\-•◦▪▫●⏺◆◇▸▹‣⁃─━│┃┌┐└┘├┤┬┴┼╭╮╰╯╌┄═]/g, "")
    .replace(/\s+/g, "");
}

/** 判断屏幕实时正文是否已被当前回合的会话记录覆盖（支持短文精确匹配、头部前缀与长文尾部匹配）。 */
export function isLiveTextCommitted(liveText: string, committedTexts: readonly string[]): boolean {
  const norm = normalizeText(liveText);
  if (!norm) return true;
  const head = norm.slice(0, 48);
  const tail = norm.length > 48 ? norm.slice(-48) : "";
  return committedTexts.some(done => {
    if (!done) return false;
    if (done === norm || done.includes(head)) return true;
    if (done.length >= 8 && head.startsWith(done.slice(0, 48))) return true;
    if (tail && done.length >= 48 && (done.includes(tail) || norm.endsWith(done.slice(-48)))) return true;
    return false;
  });
}

function normalizeToolSnippet(value: string): string {
  return value.replace(/^\$\s+/, "").replace(/\s+/g, " ").trim().toLowerCase();
}

function toolCommandOf(args: unknown): string {
  const obj = record(args);
  return text(obj.command) || text(obj.CommandLine) || text(obj.commandLine) || text(obj.cmd) || text(obj.script);
}

function toolTargetHint(args: unknown): string {
  const obj = record(args);
  return (
    text(obj.command)
    || text(obj.CommandLine)
    || text(obj.commandLine)
    || text(obj.cmd)
    || text(obj.script)
    || text(obj.file_path)
    || text(obj.filePath)
    || text(obj.path)
    || text(obj.pattern)
    || text(obj.url)
    || text(obj.query)
  );
}

function toolFamilyMatches(prefix: string, itemName: string): boolean {
  return (
    !prefix
    || !itemName
    || prefix === itemName
    || (prefix === "update" && itemName === "edit")
    || (prefix === "search" && (itemName === "grep" || itemName === "glob"))
  );
}

function matchesToolHint(itemHint: string, probe: string): boolean {
  if (itemHint.length < 4 || probe.length < 4) return false;
  if (itemHint === probe || itemHint.endsWith(`/${probe}`) || itemHint.endsWith(`\\${probe}`)) {
    return true;
  }
  const hasLeadingEllipsis = probe.startsWith("…") || probe.startsWith("...");
  const hasTrailingEllipsis = probe.endsWith("…") || probe.endsWith("...");
  if (!hasLeadingEllipsis && !hasTrailingEllipsis) return false;
  const core = probe.replace(/^(?:…|\.\.\.)+/, "").replace(/(?:…|\.\.\.)+$/, "").trim();
  if (core.length < 6) return false;
  if (hasLeadingEllipsis && hasTrailingEllipsis) return itemHint.includes(core);
  if (hasLeadingEllipsis) return itemHint.endsWith(core);
  return itemHint.startsWith(core) || itemHint.includes(core);
}

/** 当前回合的会话记录里已有同源已完成工具时，不再因终端屏幕残留的 `⎿` 伪造运行中 `live:tool`，避免步骤数来回跳闪。 */
export function isLiveToolSettled(
  tool: { title: string; lines: readonly string[] },
  messages: readonly RowMessage[],
): boolean {
  let start = messages.length;
  while (start > 0 && messages[start - 1]!.role !== "user") start -= 1;
  const settled: AcpToolCall[] = [];
  for (let i = start; i < messages.length; i += 1) {
    const msg = messages[i]!;
    if (msg.role !== "assistant" || msg.note) continue;
    for (const part of msg.parts ?? []) {
      if (part.type === "tool" && part.tool.status !== "in_progress" && part.tool.status !== "pending") {
        settled.push(part.tool);
      }
    }
  }
  if (!settled.length) return false;
  const titleNorm = normalizeToolSnippet(tool.title);
  const firstLineNorm = tool.lines.map(normalizeToolSnippet).find(Boolean) ?? "";
  if (!titleNorm && !firstLineNorm) return true;
  const parenMatch = titleNorm.match(/^([a-z0-9_.-]+)\((.+)\)$/);
  const toolPrefix = parenMatch?.[1] ?? "";
  const innerArg = parenMatch?.[2]?.trim() ?? "";
  return settled.some(item => {
    const itemTitle = normalizeToolSnippet(item.title || "");
    const itemName = normalizeToolSnippet(item.name || "");
    const hasSpecificTitle = Boolean(itemTitle && itemTitle !== itemName);
    const itemCmd = normalizeToolSnippet(toolCommandOf(item.args));
    const itemHint = normalizeToolSnippet(toolTargetHint(item.args));
    const itemOutput = normalizeToolSnippet(item.output || "");
    if (
      (hasSpecificTitle && titleNorm.length >= 4 && itemTitle === titleNorm)
      || (hasSpecificTitle && itemTitle.length >= 8 && titleNorm.length >= 6 && (itemTitle.includes(titleNorm) || titleNorm.includes(itemTitle)))
      || (innerArg && toolFamilyMatches(toolPrefix, itemName) && matchesToolHint(itemHint, innerArg))
      || (!innerArg && titleNorm.length >= 8 && itemCmd.length >= 8 && matchesToolHint(itemCmd, titleNorm))
    ) {
      return true;
    }
    if (firstLineNorm.length >= 12 && (
      (itemCmd.length >= 12 && matchesToolHint(itemCmd, firstLineNorm))
      || (toolFamilyMatches(toolPrefix, itemName) && itemOutput.length >= 12 && itemOutput.includes(firstLineNorm))
    )) {
      return true;
    }
    return false;
  });
}

function normTaskTitle(value: string): string {
  return value.trim().replace(/\s+/g, " ").toLowerCase();
}

function liveTaskStatus(status: string): CcTaskStatus {
  const raw = status.trim().toLowerCase();
  if (raw === "waiting" || raw === "idle" || raw === "paused") return "waiting";
  if (raw === "completed" || raw === "done") return "completed";
  if (raw === "failed" || raw === "error") return "failed";
  if (raw === "stopped" || raw === "killed" || raw === "canceled" || raw === "cancelled") return "stopped";
  return "running";
}

function liveTitleMatchScore(task: CcTaskItem, live: HarnessConvLiveTask, liveNorm: string, livePrefix: string): number {
  const taskNorm = normTaskTitle(task.title);
  const typeMatch = !live.subagentType || !task.subagentType || live.subagentType.toLowerCase() === task.subagentType.toLowerCase();
  const active = task.status === "running" || task.status === "waiting";
  if (taskNorm === liveNorm) {
    return (active ? 100 : 40) + (typeMatch ? 20 : 0);
  }
  if (livePrefix.length >= 4 && taskNorm.startsWith(livePrefix)) {
    return (active ? 70 : 20) + (typeMatch ? 15 : 0);
  }
  return 0;
}

/**
 * 将会话记录里的子代理 / 后台任务与终端屏幕状态槽里的实时状态合并（`agy` 的实时动作与耗时）：
 * - 已在记录里的按角色/标题 1 对 1 补全实时 `activity` / `elapsed` 与状态；
 * - 记录尚未滑到本页（或刚启动尚未落盘）的实时项直接以 `liveOnly` 展示；
 * - 运行中与等待中排在前（尽量保持与终端屏幕一致的顺序），其余按最近更新倒序。
 */
export function mergeLiveTasks(
  tasks: readonly CcTaskItem[],
  liveTasks: readonly HarnessConvLiveTask[],
  ended: boolean,
): CcTaskItem[] {
  const merged = tasks.map((item, order) => ({
    item: ended && (item.status === "running" || item.status === "waiting")
      ? { ...item, status: "stopped" as CcTaskStatus }
      : { ...item },
    order,
    liveOrder: Number.MAX_SAFE_INTEGER,
  }));

  if (!ended && liveTasks.length) {
    const claimed = new Set<number>();
    liveTasks.forEach((live, liveIndex) => {
      const kind: CcTaskKind = live.kind === "subagent" ? "subagent" : "background";
      const liveNorm = normTaskTitle(live.title);
      const stripped = live.title.trim().replace(/(?:\.\.\.|…)+$/, "");
      const livePrefix = stripped !== live.title.trim() ? normTaskTitle(stripped) : "";
      const nextStatus = liveTaskStatus(live.status);

      let bestIdx = -1;
      let bestScore = 0;
      for (let i = merged.length - 1; i >= 0; i -= 1) {
        if (claimed.has(i)) continue;
        const candidate = merged[i]!.item;
        if (candidate.kind !== kind) continue;
        // 已被显式停止的旧任务不复用为新启动的同名运行中任务
        if (candidate.status === "stopped" && (nextStatus === "running" || nextStatus === "waiting")) continue;
        const score = liveTitleMatchScore(candidate, live, liveNorm, livePrefix);
        if (score > bestScore) {
          bestScore = score;
          bestIdx = i;
        }
      }

      if (bestIdx >= 0) {
        claimed.add(bestIdx);
        const entry = merged[bestIdx]!;
        entry.liveOrder = liveIndex;
        const target = entry.item;
        if (live.activity) target.activity = live.activity;
        if (live.elapsed) target.elapsed = live.elapsed;
        if (live.subagentType && !target.subagentType) target.subagentType = live.subagentType;
        if (nextStatus === "running" || nextStatus === "waiting" || nextStatus === "failed" || nextStatus === "stopped") {
          target.status = nextStatus;
        } else if (nextStatus === "completed" && (target.status === "running" || target.status === "waiting")) {
          target.status = "completed";
        }
      } else {
        merged.push({
          item: {
            key: `live:${kind}:${live.subagentType ?? ""}:${liveNorm}:${liveIndex}`,
            kind,
            status: nextStatus,
            title: live.title,
            subagentType: live.subagentType,
            activity: live.activity,
            elapsed: live.elapsed,
            startedAt: 0,
            updatedAt: 0,
            background: true,
            liveOnly: true,
          },
          order: merged.length,
          liveOrder: liveIndex,
        });
      }
    });
  }

  const rank = (status: CcTaskStatus) => (status === "running" ? 0 : status === "waiting" ? 1 : 2);
  return merged
    .sort((a, b) => {
      const aRank = rank(a.item.status);
      const bRank = rank(b.item.status);
      if (aRank !== bRank) return aRank - bRank;
      if (aRank < 2 && a.liveOrder !== b.liveOrder) return a.liveOrder - b.liveOrder;
      if (b.item.updatedAt !== a.item.updatedAt) return b.item.updatedAt - a.item.updatedAt;
      return b.order - a.order;
    })
    .map(entry => entry.item);
}

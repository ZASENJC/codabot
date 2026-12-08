// 远程 Claude Code 会话记录的展示级条目 → 消息列表（设计 harnessTermViewDesign §4.2、§6.4）：用户消息、斜杠命令与分界各成一项，
// 两条用户消息之间的正文、思考与工具调用合成一条助手消息，工具结果按 `toolUseId` 配回调用，与 `agy` 共用 `rows/messageRows.vue`。
import type { AcpDiffBlock, AcpToolCall } from "@coda/contracts/harnessAcp";
import type { HarnessConvEntry } from "@coda/contracts/harnessRemote";
import type { RowMessage } from "../rows/toolMeta";

type Kind = HarnessConvEntry["kind"];
type EntryOf<K extends Kind> = Extract<HarnessConvEntry, { kind: K }>;

// CC 工具名 → ACP 的 ToolKind（决定图标与默认展开）。
const toolKinds: Record<string, string> = {
  Bash: "execute",
  BashOutput: "execute",
  KillShell: "execute",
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
};

function record(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function toolDiffs(name: string, input: Record<string, unknown>): AcpDiffBlock[] | undefined {
  const path = text(input.file_path) || text(input.notebook_path);
  if (!path) return undefined;
  if (name === "Edit") return [{ path, oldText: text(input.old_string), newText: text(input.new_string) }];
  if (name === "Write") return [{ path, newText: text(input.content) }];
  if (name === "MultiEdit" && Array.isArray(input.edits)) {
    return input.edits.map(edit => ({ path, oldText: text(record(edit).old_string), newText: text(record(edit).new_string) }));
  }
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
  return name;
}

export function toolCallOf(entry: EntryOf<"toolUse">): AcpToolCall {
  const input = record(entry.input);
  const isQuestion = entry.name === "AskUserQuestion";
  return {
    toolCallId: entry.toolUseId,
    name: entry.name,
    title: toolTitle(entry.name, input),
    kind: toolKinds[entry.name] ?? (entry.name.startsWith("mcp__") ? "fetch" : "other"),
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

export interface CcConversationView {
  messages: RowMessage[];
  /** 已排队、还没送达的消息（`queue-operation enqueue` 之后、对应的 `queued` 用户消息之前）。 */
  pending: string[];
  /** 最后一条之后会话还在跑（最后一个回合没有 `turnEnd`、也没被打断）。 */
  open: boolean;
}

/** 把条目（按偏移升序）转成消息列表。纯函数：同样的条目得到同样的结果，增量到达时整体重算。 */
export function buildCcMessages(entries: readonly HarnessConvEntry[]): CcConversationView {
  const messages: RowMessage[] = [];
  const tools = new Map<string, AcpToolCall>();
  let pending: string[] = [];
  let assistant: RowMessage | undefined;
  let open = false;

  const at = (entry: HarnessConvEntry) => (entry.at ? Date.parse(entry.at) : 0) || 0;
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
        if (entry.queued) {
          const index = pending.indexOf(entry.text);
          if (index >= 0) pending.splice(index, 1);
        }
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
        break;
      }
      case "toolResult": {
        const tool = tools.get(entry.toolUseId);
        if (tool) {
          tool.status = entry.isError ? "failed" : "completed";
          tool.output = resultOutput(entry);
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
        note(entry, "divider", dividerText[entry.reason] ?? "分界");
        break;
      case "notice":
        note(entry, "notice", entry.text, entry.level);
        break;
      case "queue":
        if (entry.op === "enqueue") pending.push(entry.text);
        else if (entry.op === "popAll") pending = [];
        else if (entry.op === "remove" || entry.op === "dequeue") {
          const index = pending.indexOf(entry.text);
          if (index >= 0) pending.splice(index, 1);
        }
        break;
    }
  }
  // 助手消息只剩空壳（比如只有被跳过的空思考）时不显示
  return { messages: messages.filter(item => item.role === "user" || item.note || item.parts?.length), pending, open };
}

/** 比较用的规范化文本：去掉 Markdown 符号与空白（实时块与会话记录对齐，§5.3）。 */
export function normalizeText(value: string): string {
  return value.replace(/[`*_#>~|[\]()-]/g, "").replace(/\s+/g, "");
}

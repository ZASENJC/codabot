import { convertToLlm, serializeConversation, type ExtensionFactory } from "@earendil-works/pi-coding-agent";
import type { Usage } from "@earendil-works/pi-ai";

// Coda 会话扩展（参照 DSH 的缓存设计）：
// 1. 每轮以 Coda 自己的系统提示词替换 pi 拼装的整段提示词（不带 pi 的 <cwd>、<skills> 等区块），内容在会话内保持不变；
// 2. 工作目录、AGENTS.md、记忆、技能目录等会变的信息作为 <system-reminder> 会话快照放进消息，只在变化时追加一条新快照；
// 3. 压缩由 Coda 的英文压缩提示词生成摘要，请求带压缩用途标记。
export const runtimeContextType = "codaRuntimeContext";

type ContextMessage = { role: string; customType?: string; details?: unknown };
type SnapshotDetails = { body: string };

export type CompactionRequest = { systemPrompt: string; prompt: string; signal: AbortSignal };
export type CompactionResponse = { text: string; usage?: Usage };

export type CodaExtensionOptions = {
  systemPrompt: () => string;
  // 当前会话信息的各个段落；空数组表示没有会话信息。
  runtimeContext: () => string[];
  // 不传时不接管压缩，沿用 SDK 默认实现（例如关闭压缩的子任务）。
  summarize?: (request: CompactionRequest) => Promise<CompactionResponse>;
};

const clearedSnapshot = "<system-reminder>\nCurrent session context: none. Earlier session context no longer applies.\n</system-reminder>";

function escapeReminder(text: string) {
  return text.replace(/<\/system-reminder\s*>/gi, tag => `<\\${tag.slice(1)}`);
}

// 最近一条仍在上下文里的会话快照；压缩掉之后视为没有，下一轮重新注入。
function lastSnapshot(messages: readonly ContextMessage[]): SnapshotDetails | undefined {
  const message = messages.findLast(item => item.role === "custom" && item.customType === runtimeContextType);
  if (!message) return undefined;
  const body = (message.details as Partial<SnapshotDetails> | undefined)?.body;
  return { body: typeof body === "string" ? body : "" };
}

export function formatRuntimeContext(sections: readonly string[], replacing: boolean) {
  const body = sections.join("\n\n");
  if (!body) return clearedSnapshot;
  const intro = replacing
    ? "The following information describes your current session. It replaces earlier versions of this context, including any retained in conversation summaries."
    : "The following information describes your current session.";
  return `<system-reminder>\n${intro}\n\n${escapeReminder(body)}\n</system-reminder>`;
}

const compactionSystemPrompt = `You are the context compaction engine of Coda. Read the conversation between the user and Coda and output only the structured checkpoint the instructions describe. Do not continue the conversation and do not answer questions in it.`;

const checkpointFormat = `Output EXACTLY the Markdown structure below, keeping every section in order. Use terse bullets, not prose paragraphs. Write "(none)" for an empty section; never drop a section. Keep names, quotes and creative content in the language the user used.

## Primary Request and Intent
## Constraints and Preferences
## Progress
### Done
### In Progress
### Blocked
## Key Decisions
## Files and Artifacts
## Next Steps
## Critical Context

Preserve exact file paths, node and canvas names, model IDs, function names and error messages.`;

type Preparation = {
  messagesToSummarize: Parameters<typeof convertToLlm>[0];
  turnPrefixMessages: Parameters<typeof convertToLlm>[0];
  isSplitTurn: boolean;
  previousSummary?: string;
  firstKeptEntryId: string;
  tokensBefore: number;
};

const isSnapshot = (message: ContextMessage) => message.role === "custom" && message.customType === runtimeContextType;

function compactionPrompt(preparation: Preparation, customInstructions?: string) {
  // 会话快照不进摘要：压缩后会重新注入，且快照里有主人的记忆与指令文件，进了摘要会被之后的非主人回合读到。
  const messages = [...preparation.messagesToSummarize, ...(preparation.isSplitTurn ? preparation.turnPrefixMessages : [])]
    .filter(message => !isSnapshot(message as ContextMessage));
  const conversation = serializeConversation(convertToLlm(messages));
  const parts = [`<conversation>\n${conversation}\n</conversation>`];
  if (preparation.previousSummary) parts.push(`<previous-summary>\n${preparation.previousSummary}\n</previous-summary>`);
  parts.push(preparation.previousSummary
    ? "The <conversation> above is new context from an ongoing Coda session, and <previous-summary> is the checkpoint from an earlier compaction. Merge them into one updated checkpoint: keep everything still relevant, move finished work to Done, and update Next Steps."
    : "The <conversation> above is earlier context from an ongoing Coda session. Condense it into a structured checkpoint that lets Coda resume the work with no loss of essential context.");
  if (preparation.isSplitTurn && preparation.turnPrefixMessages.length) {
    parts.push("The last part of the conversation is the beginning of a turn that continues after this checkpoint; record its request and progress so far.");
  }
  parts.push(checkpointFormat);
  if (customInstructions?.trim()) parts.push(`Additional focus: ${customInstructions.trim()}`);
  return parts.join("\n\n");
}

export function createCodaExtension(options: CodaExtensionOptions): ExtensionFactory {
  return pi => {
    function currentSections() {
      try { return options.runtimeContext().map(text => text.trim()).filter(Boolean); }
      catch (error) {
        console.error("生成会话信息失败，已清空本次请求的快照", error);
        return [];
      }
    }
    pi.on("before_agent_start", async (_event, ctx) => {
      const systemPrompt = options.systemPrompt();
      const sections = currentSections();
      const body = sections.join("\n\n");
      const previous = lastSnapshot(ctx.sessionManager.buildSessionProjection().messages as ContextMessage[]);
      if (previous ? previous.body === body : !body) return { systemPrompt };
      return {
        systemPrompt,
        message: { customType: runtimeContextType, content: formatRuntimeContext(sections, Boolean(previous)), display: false, details: { body } satisfies SnapshotDetails },
      };
    });
    // 运行中的工具可切换工作区、群成员或插件。下一次请求投影最新快照，下一轮开始时再写入会话。
    pi.on("context", async event => {
      const messages = event.messages;
      const sections = currentSections();
      const body = sections.join("\n\n");
      const last = messages.findLastIndex(isSnapshot);
      const previous = lastSnapshot(messages);
      const changed = previous ? previous.body !== body : Boolean(body);
      if (!changed && messages.findIndex(isSnapshot) === last) return;
      const snapshot = {
        role: "custom" as const, customType: runtimeContextType, display: false, timestamp: Date.now(),
        content: formatRuntimeContext(sections, Boolean(previous)), details: { body },
      };
      if (last < 0) return { messages: [...messages, snapshot] };
      return { messages: messages.flatMap((item, index) =>
        index === last ? [changed ? snapshot : item] : isSnapshot(item) ? [] : [item]) };
    });
    const summarize = options.summarize;
    if (!summarize) return;
    pi.on("session_before_compact", async event => {
      try {
        const preparation = event.preparation as Preparation;
        const { text, usage } = await summarize({
          systemPrompt: compactionSystemPrompt,
          prompt: compactionPrompt(preparation, event.customInstructions),
          signal: event.signal,
        });
        const summary = text.trim();
        if (!summary) throw new Error("压缩摘要为空");
        return { compaction: {
          summary, firstKeptEntryId: preparation.firstKeptEntryId, tokensBefore: preparation.tokensBefore,
          ...(usage ? { usage } : {}),
        } };
      } catch (error) {
        // SDK 会吞掉钩子的异常并用未经脱敏的原历史重试。显式取消才能保留原历史且不派发第二次。
        console.warn("会话摘要未完成，保留原历史", error instanceof Error ? error.name : "error");
        return { cancel: true };
      }
    });
  };
}

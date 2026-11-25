// Coda 会话扩展（参照 DSH 的缓存设计）：
// 1. 每轮以 Coda 自己的系统提示词替换 pi 拼装的整段提示词（不带 pi 的 <cwd>、<skills> 等区块），内容在会话内保持不变；
// 2. 工作目录、AGENTS.md、记忆、技能目录等会变的信息作为 <system-reminder> 会话快照放进消息，只在变化时追加一条新快照；
// 3. 压缩由 Coda 的英文压缩提示词生成摘要，请求带压缩用途标记。
export const runtimeContextType = "codaRuntimeContext";

export type ContextMessage = { role: string; customType?: string; details?: unknown };
type SnapshotDetails = { body: string };

const clearedSnapshot = "<system-reminder>\nCurrent session context: none. Earlier session context no longer applies.\n</system-reminder>";

function escapeReminder(text: string) {
  return text.replace(/<\/system-reminder\s*>/gi, tag => `<\\${tag.slice(1)}`);
}

// 最近一条仍在上下文里的会话快照；压缩掉之后视为没有，下一轮重新注入。
export function lastSnapshot(messages: readonly ContextMessage[]): SnapshotDetails | undefined {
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

export const compactionSystemPrompt = `You are the context compaction engine of Coda. Read the conversation between the user and Coda and output only the structured checkpoint the instructions describe. Do not continue the conversation and do not answer questions in it.`;

export const checkpointFormat = `Output EXACTLY the Markdown structure below, keeping every section in order. Use terse bullets, not prose paragraphs. Write "(none)" for an empty section; never drop a section. Keep names, quotes and creative content in the language the user used.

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

export function compactionPrompt(conversation: string, preparation: { previousSummary?: string; hasTurnPrefix: boolean }, customInstructions?: string) {
  const parts = [`<conversation>\n${conversation}\n</conversation>`];
  if (preparation.previousSummary) parts.push(`<previous-summary>\n${preparation.previousSummary}\n</previous-summary>`);
  parts.push(preparation.previousSummary
    ? "The <conversation> above is new context from an ongoing Coda session, and <previous-summary> is the checkpoint from an earlier compaction. Merge them into one updated checkpoint: keep everything still relevant, move finished work to Done, and update Next Steps."
    : "The <conversation> above is earlier context from an ongoing Coda session. Condense it into a structured checkpoint that lets Coda resume the work with no loss of essential context.");
  if (preparation.hasTurnPrefix) {
    parts.push("The last part of the conversation is the beginning of a turn that continues after this checkpoint; record its request and progress so far.");
  }
  parts.push(checkpointFormat);
  if (customInstructions?.trim()) parts.push(`Additional focus: ${customInstructions.trim()}`);
  return parts.join("\n\n");
}

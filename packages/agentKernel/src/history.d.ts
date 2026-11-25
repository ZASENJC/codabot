import type { AiMessage, AiSystemMessage, AiUsage, AiUserMessage, AiAssistantMessage, AiToolResultMessage } from "@coda/contracts/ai";

// 桌面宿主的历史与上下文投影。数据沿用现有 JSONL，保留未被宿主消费的扩展字段。
type CustomMessage = {
  role: "custom"; customType: string; content: AiUserMessage["content"]; display: boolean; details?: unknown; timestamp: number;
};
export type HostHistoryMessage = AiMessage | CustomMessage
  | { role: "bashExecution"; command: string; output: string; exitCode: number | undefined; cancelled: boolean; truncated: boolean;
      fullOutputPath?: string; timestamp: number; excludeFromContext?: boolean }
  | { role: "branchSummary"; summary: string; fromId: string | null; timestamp: number }
  | { role: "compactionSummary"; summary: string; tokensBefore: number; timestamp: number };

type HistoryHeader = { type: "session"; id: string; cwd: string; timestamp: string; version?: number; parentSession?: string };
type EditableContent = AiUserMessage["content"] | AiAssistantMessage["content"] | AiToolResultMessage["content"];
export type HostHistoryEntry = { id: string; parentId: string | null; timestamp: string } & (
  | { type: "message"; message: HostHistoryMessage }
  | { type: "custom"; customType: string; data?: unknown }
  | { type: "custom_message"; customType: string; content: CustomMessage["content"]; display: boolean; details?: unknown }
  | { type: "session_info"; name?: string }
  | { type: "model_change"; provider: string; modelId: string }
  | { type: "thinking_level_change"; thinkingLevel: string }
  | { type: "usage"; kind: string; provider: string; model: string; usage: AiUsage; note?: string }
  | { type: "compaction"; summary: string; firstKeptEntryId: string; tokensBefore: number; details?: unknown; usage?: AiUsage; fromHook?: boolean; systemMessage?: AiSystemMessage }
  | { type: "branch_summary"; fromId: string; summary: string; details?: unknown; usage?: AiUsage; fromHook?: boolean }
  | { type: "context_edit"; targetId: string; replacement: { content: EditableContent } | null }
  | { type: "label"; targetId: string; label: string | undefined }
);
export type HostHistoryRow = HistoryHeader | HostHistoryEntry;

export interface HostHistory {
  getSessionId(): string;
  getSessionFile(): string | undefined;
  getSessionName(): string | undefined;
  getParentSession(): string | undefined;
  getLeafId(): string | null;
  getEntry(id: string): HostHistoryEntry | undefined;
  getEntries(): HostHistoryEntry[];
  getBranch(): HostHistoryEntry[];
  snapshot(): HostHistoryRow[];
  selection(): { model: { provider: string; modelId: string } | null; thinkingLevel: string; hasMessages: boolean };
  contextTokens(): number;
  branch(id: string): void;
  resetLeaf(): void;
  appendCustomEntry(name: string, data: unknown): string;
  appendCustomMessageEntry(name: string, content: string, display: boolean, details?: unknown): string;
  appendMessage(message: AiUserMessage | AiAssistantMessage | AiToolResultMessage): string;
  appendModelChange(provider: string, modelId: string): string;
  appendThinkingLevelChange(level: string): string;
  appendSessionInfo(name: string): string;
}

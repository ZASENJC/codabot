import type { HostHistory, HostModelBinding, HostPromptContext, HostToolDefinition } from "@coda/agent-kernel";
import type { loadAgentSkills } from "@/agent/skills";

export type SessionOptions = {
  clientId?: string;
  localOwner?: boolean;
  promptHasImages?: boolean;
  question?: import("@coda/tools-scaffold/runtime").QuestionContext;
  /** 兼容仍传入回退通知的临时对话调用方。 */
  onFallback?: (reason: string) => void;
  cwd: string;
  history: HostHistory;
  binding: HostModelBinding;
  tools: HostToolDefinition[];
  resources: HostPromptContext & { skills?: () => ReturnType<typeof loadAgentSkills> };
  signal?: AbortSignal;
  compaction?: false;
  stopAfterTurn?: () => boolean;
  requestActivity?: { begin(signal?: AbortSignal): Promise<void>; end(): void };
};

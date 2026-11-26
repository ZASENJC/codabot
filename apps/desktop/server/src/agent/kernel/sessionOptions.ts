import type { HostHistory, HostModelBinding, HostPromptContext, HostToolDefinition } from "@coda/agent-kernel";
import type { loadAgentSkills } from "@/agent/skills";

export type SessionOptions = {
  clientId?: string;
  localOwner?: boolean;
  question?: import("@coda/tools-scaffold/runtime").QuestionContext;
  onFallback?: (reason: string) => void;
  cwd: string;
  history: HostHistory;
  binding: HostModelBinding;
  tools: HostToolDefinition[];
  resources: HostPromptContext & { skills?: () => ReturnType<typeof loadAgentSkills> };
  signal?: AbortSignal;
  compaction?: false;
  steerAll?: boolean;
  stopAfterTurn?: () => boolean;
  requestActivity?: { begin(signal?: AbortSignal): Promise<void>; end(): void };
};

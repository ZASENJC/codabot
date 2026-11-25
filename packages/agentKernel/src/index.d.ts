import type { kernelVersion, KernelCommand, KernelEvent, KernelModel, KernelToolResult } from "@coda/contracts/kernelEvent";
export type { KernelEvent, KernelModel, KernelToolResult } from "@coda/contracts/kernelEvent";

export interface KernelTool extends KernelCommand<"toolDescriptor"> {
  execute(args: Record<string, unknown>, signal: AbortSignal, context: {
    callId: string; update(result: KernelToolResult): void;
  }): Promise<KernelToolResult>;
}
export type KernelSession = KernelCommand<"sessionHandle">;
export interface AgentKernel {
  readonly version: typeof kernelVersion;
  createSession(input: KernelCommand<"createSession">): Promise<KernelSession>;
  resumeSession(input: KernelCommand<"resumeSession">): Promise<KernelSession>;
  run(sessionId: string, input: KernelCommand<"runOptions"> & { tools: readonly KernelTool[] }): AsyncIterable<KernelEvent>;
  abort(sessionId: string, runId: string): Promise<void>;
  compact(sessionId: string, model: KernelModel, instructions?: string): Promise<KernelCommand<"compactionResult">>;
}

export type { HostToolDefinition, HostToolExecutionContext, HostToolResult } from "./tool";
export type { HostHistory, HostHistoryMessage, HostHistoryEntry, HostHistoryRow } from "./history";
export type { QueuedInput, HostAgentSession, HostPromptContext, HostSessionEvent } from "./session";
export type * from "./model";

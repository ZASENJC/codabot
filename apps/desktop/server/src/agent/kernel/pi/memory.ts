import { Agent, type AgentTool, type StreamFn } from "@earendil-works/pi-agent-core";
import { SessionManager, convertToLlm, estimateTokens, generateSummaryWithUsage } from "@earendil-works/pi-coding-agent";
import type { KernelTool } from "@coda/agent-kernel";
import { customModelKey, parseCustomModelKey } from "@coda/contracts/customModel";
import {
  kernelCommands, kernelEventSchema, kernelVersion, parseKernelInput, prepareKernelToolResult, prepareKernelWriteText,
  type KernelCommand, type KernelEvent, type KernelModel,
} from "@coda/contracts/kernelEvent";
import { sdkThinkingLevel } from "@coda/contracts/modelReasoning";
import { projectPiEvents } from "./events";
import { prepareModelStream } from "./stream";
import { streamPiBinding, unwrapPiModel } from "./model";

type ModelRequest = Pick<KernelCommand<"runOptions">, "model" | "thinkingLevel" | "contextWindow" | "maxOutputTokens">;
type ModelResolver = (cwd: string, input: ModelRequest, purpose: "run" | "compaction", onRetry?: (attempt: number, code: string) => void, signal?: AbortSignal)
  => Promise<{ model: Parameters<StreamFn>[0]; stream: StreamFn }>;
type Review = (call: { sessionId: string; runId: string; callId: string; name: string; args: Record<string, unknown> }, signal: AbortSignal) => Promise<boolean> | boolean;

const desktopModel: ModelResolver = async (cwd, input, purpose, retry, signal) => {
  const { modelId, customProviderId } = input.model;
  const key = customProviderId === undefined ? modelId : customModelKey(customProviderId, modelId);
  const custom = parseCustomModelKey(key);
  if (customProviderId === undefined ? key.startsWith("custom:") : custom?.providerId !== customProviderId || custom.modelId !== modelId) {
    throw new Error("invalid_model_binding");
  }
  const { createAgentModel } = await import("@/agent/runtime/model");
  const binding = await createAgentModel(cwd, "newApi", key, input.thinkingLevel, input, retry, signal);
  const { modelRuntime, model } = await unwrapPiModel(binding);
  return { model, stream: (m, context, options) => purpose === "compaction" ? streamPiBinding(binding, context, options, "compaction")
    : modelRuntime.streamSimple(m, context, options) };
};

function bindTool(tool: KernelTool): AgentTool {
  const { name, description, parameters } = tool;
  const descriptor = parseKernelInput(kernelCommands.toolDescriptor, { name, description, parameters });
  if (typeof tool.execute !== "function") throw new Error("invalid_tool");
  const execute = tool.execute.bind(tool);
  return { ...descriptor, label: name, async execute(callId, args, signal, update) {
    if (!signal) throw new Error("missing_run_signal");
    signal.throwIfAborted();
    const call = parseKernelInput(kernelCommands.toolDescriptor.shape.parameters, args);
    try {
      return prepareKernelToolResult(await execute(call, signal, { callId,
        update: result => { if (!signal.aborted) update?.(prepareKernelToolResult(result)); } }));
    } catch { return { isError: true, content: [{ type: "text", text: "tool_failed" }], details: null }; }
  } };
}

type Active = { id: string; controller: AbortController; finished: Promise<void> };
type Memory = { history: SessionManager; active?: Active; compacting?: boolean };

// 受信宿主為每個工作區建立實例。只有記憶體子集；不登記為完整的 AgentKernel。
// resolveModel 只由宿主提供，不接收 URL、憑證或呼叫方選擇的傳輸函式。
export function createPiMemoryAdapter(workspace: string, cwd: string, host: { review?: Review; resolveModel?: ModelResolver } = {}) {
  const resolveModel = host.resolveModel ?? desktopModel;
  const sessions = new Map<string, Memory>();
  const usedRuns = new Set<string>();
  const get = (sessionId: string) => {
    const item = sessions.get(parseKernelInput(kernelCommands.sessionHandle.shape.id, sessionId));
    if (!item) throw new Error("unknown_session");
    return item;
  };
  const idle = (session: Memory) => { if (session.active || session.compacting) throw new Error("session_busy"); };
  return {
    version: kernelVersion,
    async createSession(input: KernelCommand<"createSession">) {
      const parsed = parseKernelInput(kernelCommands.createSession, input);
      if (parsed.workspace !== workspace) throw new Error("workspace_mismatch");
      if (parsed.storage !== "memory") throw new Error("persistent_session_unavailable");
      const history = SessionManager.inMemory(cwd, { parentSession: parsed.parentSession });
      const id = history.getSessionId();
      sessions.set(id, { history });
      return { id };
    },
    async resumeSession(input: KernelCommand<"resumeSession">): Promise<never> {
      parseKernelInput(kernelCommands.resumeSession, input);
      throw new Error("persistent_session_unavailable");
    },
    run(sessionId: string, options: KernelCommand<"runOptions"> & { tools: readonly KernelTool[] }): AsyncIterable<KernelEvent> {
      const session = get(sessionId);
      idle(session);
      const { tools, ...command } = options;
      const input = parseKernelInput(kernelCommands.runOptions, command);
      if (usedRuns.has(input.runId)) throw new Error("duplicate_run");
      if (!Array.isArray(tools)) throw new Error("invalid_tools");
      const registered = tools.map(bindTool);
      if (new Set(registered.map(tool => tool.name)).size !== registered.length) throw new Error("duplicate_tool");
      const controller = new AbortController(), finished = Promise.withResolvers<void>();
      usedRuns.add(input.runId);
      session.active = { id: input.runId, controller, finished: finished.promise };
      // 取消訂閱只停止排入事件。只有 abort(sessionId,runId) 能中止工作；結束時先釋放會話。
      let sink: ReadableStreamDefaultController<KernelEvent> | undefined;
      const events = new ReadableStream<KernelEvent>({
        start(value) { sink = value; }, cancel() { sink = undefined; },
      });
      const publish = (event: KernelEvent) => { const value = parseKernelInput(kernelEventSchema, event); sink?.enqueue(value); };
      void (async () => {
        let reason: "completed" | "failed" | "aborted" = "completed";
        try {
          publish({ type: "start", model: input.model });
          const selected = await resolveModel(cwd, input, "run", (attempt, code) => {
            if (attempt && !controller.signal.aborted && session.active?.id === input.runId) publish({ type: "retry", attempt, code });
          }, controller.signal);
          controller.signal.throwIfAborted();
          const history = session.history;
          // 工具實作與系統提示詞只取自本輪；歷史宣告不是授權，也不能啟用 pi 內建工具。
          const messages = history.buildSessionContext().messages.filter(message => message.role !== "system");
          const agent = new Agent({ initialState: { model: selected.model, systemPrompt: input.systemPrompt, tools: registered,
            thinkingLevel: sdkThinkingLevel(input.thinkingLevel ?? "off"), messages }, sessionId, streamFn: prepareModelStream(selected.stream, "run"),
            convertToLlm, toolExecution: "sequential", async beforeToolCall({ toolCall, args }, signal) {
              if (signal && !signal.aborted) {
                try {
                  const approvedArgs = parseKernelInput(kernelCommands.toolDescriptor.shape.parameters, args);
                  const allowed = await host.review?.({ sessionId, runId: input.runId, callId: toolCall.id, name: toolCall.name, args: approvedArgs }, signal);
                  if (allowed === true && !signal.aborted) return;
                } catch { /* 拒絕時不將審查通道的原始錯誤交給模型。 */ }
              }
              return { block: true, reason: "tool_not_authorized" };
            } });
          const abort = () => agent.abort();
          controller.signal.addEventListener("abort", abort, { once: true });
          const project = projectPiEvents(publish);
          const calls = new Set<string>();
          let failed = false;
          const off = agent.subscribe(event => {
            project(event);
            if (event.type !== "message_end") return;
            const msg = event.message;
            if (msg.role === "assistant") {
              for (const part of msg.content) if (part.type === "toolCall") {
                parseKernelInput(kernelEventSchema, { type: "toolCall", callId: part.id, name: part.name, args: part.arguments });
                if (calls.has(part.id)) throw new Error("duplicate_call");
                calls.add(part.id);
              }
              failed = msg.stopReason === "error" || msg.stopReason === "length" || msg.stopReason === "aborted" || msg.stopReason === "deferred";
            }
            if (msg.role === "user" || msg.role === "assistant" || msg.role === "toolResult" || msg.role === "system") history.appendMessage(msg);
          });
          try {
            await agent.prompt({ role: "user", content: input.content, timestamp: Date.now() });
            if (failed || agent.state.errorMessage) throw new Error("model_run_failed");
          } finally { off(); controller.signal.removeEventListener("abort", abort); }
        } catch {
          reason = controller.signal.aborted ? "aborted" : "failed";
          if (reason === "failed") publish({ type: "error", code: "RUN_FAILED", message: "模型執行失敗" });
        } finally {
          if (controller.signal.aborted) reason = "aborted";
          delete session.active;
          finished.resolve();
          publish({ type: "done", reason });
          sink?.close();
        }
      })();
      return events;
    },
    async abort(sessionId: string, runId: string) {
      const ids = parseKernelInput(kernelCommands.abortRun, { sessionId, runId });
      const active = get(ids.sessionId).active;
      if (active?.id !== ids.runId) return;
      active.controller.abort();
      await active.finished;
    },
    async compact(sessionId: string, model: KernelModel, instructions?: string) {
      const input = parseKernelInput(kernelCommands.compactSession, { sessionId, model, instructions });
      const session = get(input.sessionId);
      idle(session);
      session.compacting = true;
      try {
        const messages = session.history.buildSessionContext().messages.filter(m => m.role !== "system");
        if (!messages.some(m => m.role === "user" || m.role === "assistant")) throw new Error("nothing_to_compact");
        const selected = await resolveModel(cwd, input, "compaction");
        const summary = await generateSummaryWithUsage(messages, selected.model, undefined, undefined, undefined, undefined,
          input.instructions, undefined, undefined, prepareModelStream(selected.stream, "compaction"), undefined,
          { enabled: false, maxRetries: 0, baseDelayMs: 0 }, undefined, sessionId);
        const text = prepareKernelWriteText(summary.text);
        if (!text.trim()) throw new Error("empty_summary");
        const tokens = messages.reduce((sum, m) => sum + estimateTokens(m), 0);
        const entryId = session.history.appendCompaction(text, null, tokens, undefined, false, summary.usage);
        return parseKernelInput(kernelCommands.compactionResult, { entryId });
      } catch { throw new Error("compaction_failed"); }
      finally { delete session.compacting; }
    },
  };
}

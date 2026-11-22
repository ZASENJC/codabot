import { runAgentLoop, type AgentTool, type AgentToolResult } from "@earendil-works/pi-agent-core";
import { createAssistantMessageEventStream, getCurrentSystemPrompt, getCurrentTools, withoutInitialSystemMessage, type AssistantMessage, type Context, type Message, type Model, type TranscriptContext } from "@earendil-works/pi-ai";
import { EventSourceParserStream } from "eventsource-parser/stream";
import type { NodeAiHost, NodeAiModel, NodeAiResult, NodeAiRunInput } from "@coda/nodes-scaffold/nodeAi";

async function readResult<T>(response: Response): Promise<T> {
  const result = await response.json().catch(() => null);
  if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || `AI 请求失败（HTTP ${response.status}）`);
  return result.data;
}

async function requestModel(input: NodeAiRunInput, rawContext: Context | TranscriptContext, model: Model<NodeAiModel["protocol"]>, signal: AbortSignal) {
  const { references, onEvent, target } = input;
  const systemPrompt = ("systemPrompt" in rawContext && rawContext.systemPrompt) || getCurrentSystemPrompt(rawContext.messages) || undefined;
  const tools = ("tools" in rawContext && rawContext.tools?.length ? rawContext.tools : getCurrentTools(rawContext.messages));
  const context: Context = {
    ...(systemPrompt ? { systemPrompt } : {}),
    messages: withoutInitialSystemMessage(rawContext.messages).filter(message => message.role !== "system"),
    ...(tools.length ? { tools } : {}),
  };
  const stream = createAssistantMessageEventStream();
  try {
    signal.throwIfAborted();
    const response = await fetch("/api/ai/generate", {
      method: "POST", headers: { "Content-Type": "application/json", "x-coda-desktop": "1", "x-coda-workspace": "1" },
      body: JSON.stringify({ modelId: input.model.modelId, projectId: target.projectId, requestId: crypto.randomUUID(), context, directory: target.directory, references }), signal,
    });
    if (!response.ok) await readResult(response);
    if (!response.body || !response.headers.get("content-type")?.includes("text/event-stream")) throw new Error("AI 未返回 SSE 数据流");
    const reader = response.body.pipeThrough(new TextDecoderStream()).pipeThrough(new EventSourceParserStream()).getReader();
    try {
      while (true) {
        const { value, done } = await reader.read();
        signal.throwIfAborted();
        if (done) throw new Error("AI 数据流提前结束，请重试");
        const event = JSON.parse(value.data);
        if (event.type === "error") throw new Error(event.message || "AI 生成失败");
        if (event.type === "text" || event.type === "reasoning") onEvent?.(event);
        if (event.type !== "done") continue;
        const message = event.message as AssistantMessage;
        if (message?.role !== "assistant" || !Array.isArray(message.content)) throw new Error("AI 返回消息不完整，请确认服务端已更新");
        if (message.stopReason === "deferred" || message.stopReason === "pending") throw new Error("AI 返回了未完成的任务");
        if (message.stopReason === "error" || message.stopReason === "aborted") throw new Error(message.errorMessage || "AI 请求失败");
        // ACT: 增量直接通知 UI；SDK 只消费完整单轮消息，避免每个 token 传输全量快照。
        stream.push({ type: "start", partial: { ...message, content: [], stopReason: "pending" } });
        stream.push({ type: "done", reason: message.stopReason, message });
        break;
      }
    } finally {
      await reader.cancel().catch(() => {});
      reader.releaseLock();
    }
  } catch (error) {
    const reason = signal.aborted ? "aborted" : "error";
    stream.push({ type: "error", reason, error: {
      role: "assistant", content: [], api: model.api, provider: model.provider, model: model.id, timestamp: Date.now(),
      stopReason: reason, errorMessage: error instanceof Error ? error.message : "AI 请求失败",
      usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
    } });
  }
  return stream;
}

async function run(input: NodeAiRunInput, signal: AbortSignal): Promise<NodeAiResult> {
  const { prompt, systemPrompt, onEvent, target } = input;
  const definitions = input.tools ?? [];
  const model: Model<NodeAiModel["protocol"]> = {
    id: input.model.modelId, name: input.model.label, provider: "newApi", api: input.model.protocol, baseUrl: "",
    reasoning: false, input: ["text", "image"],
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    contextWindow: input.model.contextWindow ?? 262144, maxTokens: input.model.maxOutputTokens ?? 32768,
  };
  const tools: AgentTool[] = definitions.map(tool => ({
    name: tool.name, label: tool.name, description: tool.description, parameters: tool.parameters,
    async execute(_id, args, toolSignal) {
      signal.throwIfAborted();
      if (!args || typeof args !== "object" || Array.isArray(args)) throw new Error("工具参数必须是对象");
      const result = await tool.execute(args as Record<string, unknown>, toolSignal) ?? null;
      signal.throwIfAborted();
      return { content: [{ type: "text", text: JSON.stringify(result) ?? "null" }], details: undefined };
    },
  }));
  let turns = 0;
  const initialMessages: Message[] = systemPrompt ? [{ role: "system", content: systemPrompt, timestamp: 0 }] : [];
  const messages = await runAgentLoop([{ role: "user", content: prompt, timestamp: Date.now() }], {
    messages: initialMessages, tools,
  }, {
    model, convertToLlm: messages => messages as Message[], toolExecution: "sequential",
    finishTurn: ({ message }) => ++turns >= 40 || message.stopReason === "length" ? { action: "end" } : undefined,
  }, event => {
    signal.throwIfAborted();
    if (event.type === "tool_execution_start") onEvent?.({ type: "toolStart", id: event.toolCallId, name: event.toolName, args: event.args });
    if (event.type === "tool_execution_end" && onEvent) {
      const text = (event.result as AgentToolResult<unknown>).content.filter(part => part.type === "text").map(part => part.text).join("\n");
      onEvent({ type: "toolEnd", id: event.toolCallId, name: event.toolName, result: event.isError ? text : JSON.parse(text), isError: event.isError });
    }
  }, signal, (_model, context) => requestModel(input, context, model, signal));
  signal.throwIfAborted();
  const message = messages.findLast((message): message is AssistantMessage => message.role === "assistant");
  if (!message) throw new Error("AI 未返回结果");
  if (message.stopReason === "error" || message.stopReason === "aborted") throw new Error(message.errorMessage || "AI 请求失败");
  if (definitions.length && message.stopReason === "length") throw new Error("模型输出达到上限，请精简任务后重试");
  if (message.content.some(part => part.type === "toolCall")) throw new Error("AI 已达到 40 轮调用上限，请缩小任务后重试");
  const text = message.content.filter(part => part.type === "text").map(part => part.text).join("");
  const reasoning = message.content.filter(part => part.type === "thinking").map(part => part.thinking).join("");
  return { text, ...(reasoning ? { reasoning } : {}) };
}

// 舊節點 UMD 的固定 external namespace；新節點只經 NodeAiHost.run。
export const legacyNodeAi = { runAgentLoop, createAssistantMessageEventStream, getCurrentSystemPrompt, getCurrentTools, withoutInitialSystemMessage };
export const workbenchAi: Pick<NodeAiHost, "run"> = { run };

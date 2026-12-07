import type { AiAssistantMessage, AiHttpContext, AiToolCall, AiToolResultMessage } from "@coda/contracts/ai";
import type { NodeAiHost, NodeAiResult, NodeAiRunInput } from "@coda/nodes-scaffold/nodeAi";
import { EventSourceParserStream } from "eventsource-parser/stream";

const maxTurns = 40;

function readMessage(message: AiAssistantMessage): AiAssistantMessage {
  if (message?.role !== "assistant" || !Array.isArray(message.content)) throw new Error("AI 返回消息不完整，请确认服务端已更新");
  if (message.stopReason === "error" || message.stopReason === "aborted") throw new Error(message.errorMessage || "AI 请求失败");
  if (!["stop", "toolUse", "length"].includes(message.stopReason)) throw new Error("AI 返回了未完成的任务");
  for (const part of message.content) {
    if (part?.type === "text" && typeof part.text === "string") continue;
    if (part?.type === "thinking" && typeof part.thinking === "string") continue;
    if (part?.type === "toolCall" && typeof part.id === "string" && part.id && typeof part.name === "string" && part.name) continue;
    throw new Error("AI 返回了无效的消息内容");
  }
  // 原样保留协议字段（包括思考签名、响应 ID 和工具调用 ID），下一轮由同一后端转回上游协议。
  return message;
}

async function requestModel(input: NodeAiRunInput, context: AiHttpContext, signal: AbortSignal): Promise<AiAssistantMessage> {
  signal.throwIfAborted();
  const response = await fetch("/api/ai/generate", {
    method: "POST", headers: { "Content-Type": "application/json", "x-coda-desktop": "1", "x-coda-workspace": "1" },
    body: JSON.stringify({ modelId: input.model.modelId, requestId: crypto.randomUUID(), context, references: input.references,
      ...(input.target ? { projectId: input.target.projectId, directory: input.target.directory } : {}) }), signal,
  });
  if (!response.ok) {
    const result = await response.json().catch(() => null);
    throw new Error(result?.message || `AI 请求失败（HTTP ${response.status}）`);
  }
  if (!response.body || !response.headers.get("content-type")?.includes("text/event-stream")) throw new Error("AI 未返回 SSE 数据流");
  const reader = response.body.pipeThrough(new TextDecoderStream()).pipeThrough(new EventSourceParserStream()).getReader();
  try {
    while (true) {
      const { value, done } = await reader.read();
      signal.throwIfAborted();
      if (done) throw new Error("AI 数据流提前结束，请重试");
      const event = JSON.parse(value.data);
      if (event.type === "error") throw new Error(event.message || "AI 生成失败");
      if (event.type === "done") return readMessage(event.message);
      if (event.type === "text" || event.type === "reasoning") {
        if (typeof event.delta !== "string") throw new Error("AI 数据流格式错误");
        input.onEvent?.({ type: event.type, delta: event.delta });
      }
    }
  } finally {
    // 断流时 cancel 会重复抛出流错误，保留读取处的原始异常。
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

async function runTool(input: NodeAiRunInput, call: AiToolCall, truncated: boolean, signal: AbortSignal): Promise<AiToolResultMessage> {
  signal.throwIfAborted();
  const { id, name } = call;
  input.onEvent?.({ type: "toolStart", id, name, args: structuredClone(call.arguments) });
  let text: string;
  let isError = false;
  try {
    if (truncated) throw new Error("模型输出达到上限，工具参数可能不完整");
    if (call.argumentsError) throw new Error(`工具参数解析失败：${call.argumentsError}`);
    const tool = input.tools?.find(item => item.name === name);
    if (!tool) throw new Error(`未提供工具 ${name}`);
    const { parseNodeToolArguments } = await import("./nodeToolArguments");
    const args = parseNodeToolArguments(name, tool.parameters, call.arguments);
    signal.throwIfAborted();
    text = JSON.stringify(await tool.execute(args, signal)) ?? "null";
  } catch (error) {
    isError = true;
    text = error instanceof Error ? error.message : String(error);
  }
  signal.throwIfAborted();
  input.onEvent?.({ type: "toolEnd", id, name, result: isError ? text : JSON.parse(text), isError });
  return { role: "toolResult", toolCallId: id, toolName: name, content: [{ type: "text", text }], isError, timestamp: Date.now() };
}

async function run(input: NodeAiRunInput, signal: AbortSignal): Promise<NodeAiResult> {
  const context: AiHttpContext = {
    ...(input.systemPrompt ? { systemPrompt: input.systemPrompt } : {}),
    messages: [{ role: "user", content: input.prompt, timestamp: Date.now() }],
    ...(input.tools?.length ? { tools: input.tools.map(({ name, description, parameters }) => ({ name, description, parameters })) } : {}),
  };
  for (let turn = 0; turn < maxTurns; turn++) {
    const message = await requestModel(input, context, signal);
    signal.throwIfAborted();
    const calls = message.content.filter(part => part.type === "toolCall");
    context.messages.push(message);
    for (const call of calls) context.messages.push(await runTool(input, call, message.stopReason === "length", signal));
    signal.throwIfAborted();
    if (message.stopReason === "length" && (calls.length || input.tools?.length)) throw new Error("模型输出达到上限，请精简任务后重试");
    if (!calls.length) {
      const text = message.content.filter(part => part.type === "text").map(part => part.text).join("");
      const reasoning = message.content.filter(part => part.type === "thinking").map(part => part.thinking).join("");
      return { text, ...(reasoning ? { reasoning } : {}) };
    }
  }
  throw new Error(`AI 已达到 ${maxTurns} 轮调用上限，请缩小任务后重试`);
}

export const workbenchAi: Pick<NodeAiHost, "run"> = { run };

import type { HostSessionEvent, HostModelDescription, HostHistoryMessage, QueuedInput } from "@coda/agent-kernel";
import type { AiAssistantMessage, AiUsage } from "@coda/contracts/ai";
import { kernelErrorMessage } from "./control";
import { unpackHostToolResult } from "./toolResult";
import type { KernelEvent } from "@coda/contracts/kernelEvent";

function emptyUsage(): AiUsage {
  return { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
}

export function hostEvents(model: HostModelDescription, send: (event: HostSessionEvent) => void) {
  let streaming: AiAssistantMessage | undefined;
  let last: AiAssistantMessage | undefined;
  let error: Error | undefined;
  let toolFinished = false;
  const blocks = new Map<string, number>();
  const tools = new Map<string, string>();
  function message() {
    if (!streaming) {
      streaming = { role: "assistant", model: model.modelId, provider: "newApi", api: model.protocol,
        content: [], usage: emptyUsage(), stopReason: "pending", timestamp: Date.now() };
      send({ type: "message_start", message: streaming });
    }
    return streaming;
  }
  function finish(stopReason: AiAssistantMessage["stopReason"] = "toolUse") {
    if (!streaming) return;
    last = { ...streaming, stopReason, ...(error ? { errorMessage: error.message } : {}) };
    streaming = undefined;
    blocks.clear();
    toolFinished = false;
    send({ type: "message_end", message: last });
  }
  return {
    get last() { return last; }, get streaming() { return streaming; }, get error() { return error; },
    beginModel() { if (toolFinished) finish(); },
    beginCompaction() { finish(toolFinished ? "toolUse" : "stop"); send({ type: "compaction_start", reason: "threshold" }); },
    delivered(input: QueuedInput) {
      finish(toolFinished ? "toolUse" : "stop");
      const timestamp = Date.now();
      const message: HostHistoryMessage = "text" in input
        ? { role: "user", content: [{ type: "text", text: input.text }], timestamp }
        : { role: "custom", ...input, timestamp };
      send({ type: "message_start", message });
      send({ type: "message_end", message });
    },
    handle(event: Exclude<KernelEvent, { type: "compaction" }>) {
      switch (event.type) {
        case "start": return;
        case "text": case "thinking": {
          if (toolFinished) finish();
          const partial = message();
          let index = blocks.get(event.blockId);
          if (index === undefined) {
            index = partial.content.length;
            blocks.set(event.blockId, index);
            partial.content.push(event.type === "text" ? { type: "text", text: "" } : { type: "thinking", thinking: "" });
            send({ type: "message_update", assistantMessageEvent: { type: event.type === "text" ? "text_start" : "thinking_start", contentIndex: index, partial } });
          }
          const part = partial.content[index];
          if (event.type === "text" && part?.type === "text") part.text += event.delta;
          else if (event.type === "thinking" && part?.type === "thinking") part.thinking += event.delta;
          else throw new Error("内核内容块类型不一致");
          send({ type: "message_update", assistantMessageEvent: { type: event.type === "text" ? "text_delta" : "thinking_delta", contentIndex: index, partial, delta: event.delta } });
          return;
        }
        case "toolCall": {
          const partial = message();
          const toolCall = { type: "toolCall" as const, id: event.callId, name: event.name, arguments: event.args };
          if (tools.has(event.callId)) throw new Error("内核重复发送工具调用");
          tools.set(event.callId, event.name);
          const contentIndex = partial.content.push(toolCall) - 1;
          send({ type: "message_update", assistantMessageEvent: { type: "toolcall_end", toolCall, contentIndex, partial } });
          send({ type: "tool_execution_start", toolCallId: event.callId, toolName: event.name, args: event.args });
          return;
        }
        case "toolUpdate": case "toolResult": {
          const toolName = tools.get(event.callId);
          if (!toolName) throw new Error("工具输出没有对应的调用");
          const result = { ...event.result, ...unpackHostToolResult(event.result.details) };
          if (event.type === "toolUpdate") send({ type: "tool_execution_update", toolName, toolCallId: event.callId, partialResult: result });
          else {
            toolFinished = true;
            send({ type: "tool_execution_end", toolName, toolCallId: event.callId, result, isError: event.result.isError === true });
          }
          return;
        }
        case "usage": {
          const usage = event.usage;
          message().usage = { ...emptyUsage(), ...usage, totalTokens: usage.input + usage.output + usage.cacheRead + usage.cacheWrite };
          return;
        }
        case "error": error = Object.assign(new Error(kernelErrorMessage(event.code, event.message || event.code)), { code: event.code }); return;
        case "retry": send({ type: "model_retry", attempt: event.attempt, code: event.code }); return;
        case "done": {
          if (event.reason !== "completed" && !error) error = new Error(event.reason === "aborted" ? "本次回复已停止" : "内核运行失败");
          finish(event.reason === "aborted" ? "aborted" : error ? "error" : "stop");
          return;
        }
      }
    },
  };
}

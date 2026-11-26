import type { HostModelBinding, HostModelDescription } from "@coda/agent-kernel";
import type { AiAssistantMessage } from "@coda/contracts/ai";
import { createAiEventStream } from "@coda/server-kit/ai";

export { lookupOfficialModel, preferredOpenAiProtocol, sessionThinkingLevel } from "@/utils/ai/modelCatalog";
export { normalizeModelContext } from "@/utils/ai/driverContext";
export { streamAi, streamAnthropicAi, streamCompletionsAi, streamResponsesAi } from "@/utils/ai/modelDrivers";

// 桌面宿主的 SSE 只传 text/reasoning/error/done；最终消息保留供应商签名、用量与工具调用。
export function readModelResponse(
  model: Pick<HostModelDescription, "modelId" | "protocol">,
  fetchResponse: () => Promise<Response>,
  signal?: AbortSignal,
): ReturnType<HostModelBinding["stream"]> {
  const output = createAiEventStream();
  void (async () => {
    const partial: AiAssistantMessage = {
      role: "assistant", content: [], api: model.protocol, provider: "newApi", model: model.modelId,
      timestamp: Date.now(), stopReason: "pending", usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0,
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
    };
    let started = false;
    let finished = false;
    let contentIndex = -1;
    let activeKind: "text" | "thinking" | undefined;
    const start = () => {
      if (started) return;
      started = true;
      output.push({ type: "start", partial });
    };
    const closeContent = () => {
      if (activeKind === undefined || contentIndex < 0) return;
      const part = partial.content[contentIndex];
      if (activeKind === "text" && part?.type === "text") output.push({ type: "text_end", contentIndex, content: part.text, partial });
      if (activeKind === "thinking" && part?.type === "thinking") output.push({ type: "thinking_end", contentIndex, content: part.thinking, partial });
      activeKind = undefined;
    };
    const delta = (kind: "text" | "thinking", value: string) => {
      start();
      if (activeKind !== kind) {
        closeContent();
        contentIndex++;
        partial.content.push(kind === "text" ? { type: "text", text: "" } : { type: "thinking", thinking: "" });
        activeKind = kind;
        output.push({ type: kind === "text" ? "text_start" : "thinking_start", contentIndex, partial });
      }
      const part = partial.content[contentIndex];
      if (part?.type === "text" && kind === "text") part.text += value;
      if (part?.type === "thinking" && kind === "thinking") part.thinking += value;
      output.push({ type: kind === "text" ? "text_delta" : "thinking_delta", contentIndex, delta: value, partial });
    };
    try {
      signal?.throwIfAborted();
      const response = await fetchResponse();
      const reader = response.body!.pipeThrough(new TextDecoderStream()).getReader();
      let buffer = "";
      try {
        while (true) {
          const next = await reader.read();
          if (next.done) break;
          buffer += next.value;
          let boundary = buffer.indexOf("\n\n");
          while (boundary >= 0) {
            const block = buffer.slice(0, boundary);
            buffer = buffer.slice(boundary + 2);
            boundary = buffer.indexOf("\n\n");
            const data = block.split("\n").filter(line => line.startsWith("data:")).map(line => line.slice(5).trimStart()).join("\n");
            if (!data) continue;
            const event = JSON.parse(data) as { type?: string; delta?: unknown; message?: unknown };
            if (event.type === "text" || event.type === "reasoning") {
              if (typeof event.delta !== "string") throw new Error("云端文本增量格式无效");
              delta(event.type === "text" ? "text" : "thinking", event.delta);
              continue;
            }
            if (event.type === "error") throw new Error(typeof event.message === "string" && event.message.trim() ? event.message : "文本生成未完成，结果待确认；请勿重放原请求");
            if (event.type !== "done") continue;
            const message = event.message as AiAssistantMessage;
            if (message?.role !== "assistant" || !Array.isArray(message.content) || !["stop", "length", "toolUse", "deferred"].includes(message.stopReason)) {
              throw new Error("模型返回消息不完整");
            }
            closeContent();
            start();
            for (const part of message.content.filter(part => part.type === "toolCall")) {
              contentIndex++;
              partial.content.push(part);
              output.push({ type: "toolcall_start", contentIndex, partial });
              output.push({ type: "toolcall_end", contentIndex, toolCall: part, partial });
            }
            output.push({ type: "done", reason: message.stopReason as "stop" | "length" | "toolUse" | "deferred", message });
            finished = true;
          }
        }
      } finally {
        await reader.cancel().catch(() => {});
        reader.releaseLock();
      }
      if (!finished) throw new Error("文本数据流提前结束，结果待确认");
    } catch (error) {
      start();
      closeContent();
      const reason = signal?.aborted ? "aborted" : "error";
      output.push({ type: "error", reason, error: {
        ...partial, stopReason: reason, errorMessage: error instanceof Error ? error.message : "文本请求失败",
      } });
    } finally { output.end(); }
  })();
  return output;
}

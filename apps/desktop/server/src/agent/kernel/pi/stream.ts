import { createAssistantMessageEventStream, type AssistantMessage } from "@earendil-works/pi-ai";
import type { StreamFn } from "@earendil-works/pi-agent-core";
import { kernelJsonSchema, parseKernelInput, prepareKernelWriteText } from "@coda/contracts/kernelEvent";
import { validatePiMessage } from "./audit";

function prepareMessage(message: AssistantMessage): AssistantMessage {
  return { ...message, content: message.content.map(part => part.type === "text" ? { ...part, text: prepareKernelWriteText(part.text) }
    : part.type === "thinking" ? { ...part, thinking: prepareKernelWriteText(part.thinking) } : part),
    ...(message.errorMessage !== undefined && { errorMessage: prepareKernelWriteText(message.errorMessage) }) };
}

// 位於模型產生端與 SDK 之間。先保存跨片代理對，只有結束區塊時才替換落單碼元。
// 此處不處理歷史、工具引數或外來簽章，也不更動是否有權執行工具。
export function prepareModelStream(stream: StreamFn, purpose: "run" | "compaction"): StreamFn {
  return async (...args) => {
    const source = await stream(...args), out = createAssistantMessageEventStream();
    void (async () => {
      const pending = new Map<number, { type: "text_delta" | "thinking_delta"; value: string }>();
      const flush = (index: number, partial: AssistantMessage) => {
        const tail = pending.get(index);
        if (tail) { pending.delete(index); out.push({ type: tail.type, contentIndex: index, delta: prepareKernelWriteText(tail.value), partial }); }
      };
      try {
        for await (const event of source) {
          if (event.type === "done" || event.type === "error") {
            const msg = prepareMessage(event.type === "done" ? event.message : event.error);
            if (purpose === "compaction" && (event.type !== "done" || event.reason !== "stop" || msg.stopReason !== "stop")) {
              throw new Error("incomplete_summary");
            }
            // 只修復上述新正文。入 SDK／歷史前嚴格快照外來識別、簽章與不透明 metadata。
            const snapshot = parseKernelInput(kernelJsonSchema, msg) as unknown as AssistantMessage;
            validatePiMessage("assistant", { ...snapshot });
            for (const index of pending.keys()) flush(index, msg);
            out.push(event.type === "done" ? { ...event, message: snapshot } : { ...event, error: snapshot });
            return;
          }
          const partial = prepareMessage(event.partial);
          if (event.type === "text_delta" || event.type === "thinking_delta") {
            const index = event.contentIndex;
            const prior = pending.get(index);
            if (prior && prior.type !== event.type) flush(index, partial);
            let delta = (pending.get(index)?.value ?? "") + event.delta;
            pending.delete(index);
            const last = delta.charCodeAt(delta.length - 1);
            if (last >= 0xd800 && last <= 0xdbff) {
              pending.set(index, { type: event.type, value: delta.slice(-1) });
              delta = delta.slice(0, -1);
            }
            if (delta) out.push({ ...event, partial, delta: prepareKernelWriteText(delta) });
          } else if (event.type === "text_end" || event.type === "thinking_end") {
            flush(event.contentIndex, partial);
            out.push({ ...event, partial, content: prepareKernelWriteText(event.content) });
          } else out.push({ ...event, partial });
        }
        throw new Error("incomplete_model_stream");
      } catch {
        const [model] = args;
        const error: AssistantMessage = { role: "assistant", api: model.api, model: model.id, provider: model.provider, stopReason: "error",
          timestamp: Date.now(), content: [], errorMessage: "invalid_model_stream", usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0,
            totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } };
        out.push({ type: "error", reason: "error", error });
      } finally { out.end(); }
    })();
    return out;
  };
}

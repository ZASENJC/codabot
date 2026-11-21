import type { AgentEvent } from "@earendil-works/pi-agent-core";
import { prepareKernelToolResult, type KernelEvent } from "@coda/contracts/kernelEvent";

// 每次 run 的區塊與工具 ID 都是這輪自己的。原生 start/end/final 快照不是額外的 delta。
export function projectPiEvents(send: (event: KernelEvent) => void) {
  let message = 0;
  type Block = { type: "text" | "thinking"; value: string };
  const emitted = new Map<number, Block>();
  function text(index: number, type: "text" | "thinking", value: string, final = false) {
    const prior = emitted.get(index);
    if (prior && prior.type !== type) throw new Error("inconsistent_model_content");
    const delta = final ? value.slice(prior?.value.length ?? 0) : value;
    if (!delta) return;
    emitted.set(index, { type, value: (prior?.value ?? "") + delta });
    send({ type, blockId: `${message}:${index}`, delta });
  }
  const matches = (blocks: Map<number, Block>) => [...emitted].every(([index, prior]) => {
    const block = blocks.get(index);
    return block?.type === prior.type && block.value.startsWith(prior.value);
  });
  return (event: AgentEvent) => {
    switch (event.type) {
      case "message_start":
        if (event.message.role === "assistant") { message++; emitted.clear(); }
        break;
      case "message_update": {
        const update = event.assistantMessageEvent;
        if (update.type === "text_delta") text(update.contentIndex, "text", update.delta);
        if (update.type === "thinking_delta") text(update.contentIndex, "thinking", update.delta);
        break;
      }
      case "message_end":
        if (event.message.role === "assistant") {
          let blocks = new Map<number, Block>();
          event.message.content.forEach((p, i) => {
            if (p.type === "text" || p.type === "thinking") blocks.set(i, { type: p.type, value: p.type === "text" ? p.text : p.thinking });
          });
          if (!matches(blocks)) {
            // 桌面串流以正文種類分段，最終快照保留原始區塊與簽章。只在同一投影的前綴逐塊一致時才接受。
            const grouped = new Map<number, Block>();
            for (const block of blocks.values()) {
              if (!block.value) continue;
              const last = grouped.get(grouped.size - 1);
              if (last?.type === block.type) last.value += block.value;
              else grouped.set(grouped.size, { ...block });
            }
            if (!matches(grouped)) throw new Error("inconsistent_model_content");
            blocks = grouped;
          }
          for (const [i, block] of blocks) text(i, block.type, block.value, true);
          const { input, output, cacheRead, cacheWrite } = event.message.usage;
          send({ type: "usage", usage: { input, output, cacheRead, cacheWrite } });
        }
        break;
      case "tool_execution_start":
        send({ type: "toolCall", callId: event.toolCallId, name: event.toolName, args: event.args });
        break;
      case "tool_execution_update":
      case "tool_execution_end": {
        const updated = event.type === "tool_execution_update";
        const result = updated ? event.partialResult : event.result;
        send({ type: updated ? "toolUpdate" : "toolResult", callId: event.toolCallId,
          result: prepareKernelToolResult({ content: result.content, details: result.details ?? null,
            ...(updated ? result.isError !== undefined && { isError: result.isError } : { isError: event.isError }) }) });
        break;
      }
    }
  };
}

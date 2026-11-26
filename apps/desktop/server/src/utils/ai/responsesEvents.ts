import type { AiAssistantMessage, AiEventStream, AiToolCall } from "@coda/contracts/ai";
import type { Response, ResponseOutputItem, ResponseStreamEvent } from "openai/resources/responses/responses";
import { ArgumentPreview } from "./toolArguments";
import { finalArgs } from "./driverContext";

type Block = AiAssistantMessage["content"][number];
type Slot = { index: number; block: Block; raw: string; preview: ArgumentPreview; custom: boolean; sent: string; closed: boolean };

function blockFor(item: ResponseOutputItem, preview: ArgumentPreview): Block | undefined {
  if (item.type === "message") return { type: "text", text: "" };
  if (item.type === "reasoning") return { type: "thinking", thinking: "" };
  if (item.type === "function_call" || item.type === "custom_tool_call") return {
    type: "toolCall", name: item.name, id: `${item.call_id}|${item.id}`,
    arguments: item.type === "function_call" ? preview.append(item.arguments ?? "") : { input: item.input ?? "" },
    ...("namespace" in item && item.namespace !== undefined ? { namespace: item.namespace } : {}),
  };
}

function finishResponse(response: Response, message: AiAssistantMessage) {
  if (response.id) message.responseId = response.id;
  const u = response.usage;
  if (u) {
    const details = u.input_tokens_details;
    const read = details?.cached_tokens || 0;
    const write = Number((details as { cache_write_tokens?: number })?.cache_write_tokens) || 0;
    message.usage = { input: Math.max(0, (u.input_tokens || 0) - read - write), output: u.output_tokens || 0, cacheRead: read, cacheWrite: write,
      reasoning: u.output_tokens_details?.reasoning_tokens || 0, totalTokens: u.total_tokens || 0, cost: message.usage.cost };
  }
  message.usage.cost.totalFromProvider = false;
  const reason = response.incomplete_details?.reason;
  message.rawStopReason = reason ? `${response.status}.${reason}` : response.status;
  switch (response.status) {
    case "incomplete":
      if (reason === "max_output_tokens") message.stopReason = "length";
      else throw new Error(reason ? `Response incomplete: ${reason}` : "Response incomplete without a provider reason");
      break;
    case "failed": case "cancelled": throw new Error("An unknown error occurred");
    case undefined: case "completed": case "in_progress": case "queued":
      message.stopReason = message.content.some(part => part.type === "toolCall") ? "toolUse" : "stop"; break;
    default: throw new Error(`Unhandled stop reason: ${response.status}`);
  }
}

export async function responsesEvents(frames: AsyncIterable<ResponseStreamEvent>, message: AiAssistantMessage, output: AiEventStream): Promise<void> {
  const slots = new Map<number, Slot>();
  const pending = new Set<AiToolCall>();
  const reasoning = new Map<string, Extract<Block, { type: "thinking" }>>();
  let terminal = false;
  const begin = (index: number, item: ResponseOutputItem) => {
    const preview = new ArgumentPreview();
    const block = blockFor(item, preview);
    if (!block) return;
    const slot = { index: message.content.length, block, preview, raw: item.type === "function_call" ? item.arguments || "" : item.type === "custom_tool_call" ? item.input || "" : "",
      custom: item.type === "custom_tool_call", sent: "", closed: false };
    message.content.push(block);
    if (block.type === "toolCall") pending.add(block);
    if (item.type === "message" && item.phase === "final_answer") message.stopReason = "stop";
    slots.set(index, slot);
    output.push({ type: block.type === "text" ? "text_start" : block.type === "thinking" ? "thinking_start" : "toolcall_start", contentIndex: slot.index, partial: message });
    return slot;
  };
  const toolDelta = (slot: Slot, delta: string) => output.push({ type: "toolcall_delta", contentIndex: slot.index, delta, partial: message });
  function customDelta(slot: Slot, text: string, done: boolean) {
    if (slot.closed || slot.block.type !== "toolCall") return;
    slot.raw = text; slot.block.arguments = { input: text };
    const json = JSON.stringify(slot.block.arguments);
    const preview = done ? json : json.slice(0, -2);
    const delta = preview.slice(slot.sent.length);
    slot.sent = preview; slot.closed = done;
    if (delta) toolDelta(slot, delta);
  }
  for await (const frame of frames) {
    const slot = "output_index" in frame ? slots.get(frame.output_index) : undefined;
    const part = slot?.block;
    switch (frame.type) {
      case "response.created": message.responseId = frame.response.id; break;
      case "response.output_item.added": begin(frame.output_index, frame.item); break;
      case "response.reasoning_summary_part.done": case "response.reasoning_summary_text.delta": case "response.reasoning_text.delta":
        if (part?.type === "thinking") {
          const delta = "delta" in frame ? frame.delta : "\n\n";
          part.thinking += delta;
          output.push({ type: "thinking_delta", contentIndex: slot!.index, delta, partial: message });
        }
        break;
      case "response.output_text.delta": case "response.refusal.delta":
        if (part?.type === "text") {
          part.text += frame.delta;
          output.push({ type: "text_delta", contentIndex: slot!.index, delta: frame.delta, partial: message });
        }
        break;
      case "response.function_call_arguments.delta": case "response.function_call_arguments.done":
        if (slot && part?.type === "toolCall" && !slot.custom) {
          const raw = "delta" in frame ? slot.raw + frame.delta : frame.arguments;
          const delta = raw.startsWith(slot.raw) ? raw.slice(slot.raw.length) : undefined;
          if (delta === undefined) slot.preview = new ArgumentPreview();
          part.arguments = slot.preview.append(delta ?? raw); slot.raw = raw;
          if ("delta" in frame || delta) toolDelta(slot, "delta" in frame ? frame.delta : delta!);
        }
        break;
      case "response.custom_tool_call_input.delta": case "response.custom_tool_call_input.done":
        if (slot?.custom) customDelta(slot, "delta" in frame ? slot.raw + frame.delta : frame.input, !("delta" in frame));
        break;
      case "response.output_item.done": {
        const item = frame.item;
        const completed = slot ?? begin(frame.output_index, item);
        if (!completed) break;
        const { index, block } = completed;
        if (block.type === "thinking" && item.type === "reasoning") {
          block.thinking = item.summary?.map(s => s.text).join("\n\n") || item.content?.map(s => s.text).join("\n\n") || block.thinking;
          block.thinkingSignature = JSON.stringify(item); reasoning.set(item.id, block);
          output.push({ type: "thinking_end", contentIndex: index, content: block.thinking, partial: message });
        } else if (block.type === "text" && item.type === "message") {
          if (item.phase === "final_answer") message.stopReason = "stop";
          block.text = (item.content ?? []).map(s => s.type === "output_text" ? s.text : s.refusal).join("");
          block.textSignature = JSON.stringify({ v: 1, id: item.id, ...(item.phase ? { phase: item.phase } : {}) });
          output.push({ type: "text_end", contentIndex: index, content: block.text, partial: message });
        } else if (block.type === "toolCall" && (item.type === "function_call" || item.type === "custom_tool_call")) {
          if (item.type === "function_call") Object.assign(block, finalArgs(item.arguments || completed.raw));
          else customDelta(completed, item.input, true);
          if (item.namespace !== undefined) block.namespace = item.namespace;
          pending.delete(block);
          output.push({ type: "toolcall_end", contentIndex: index, toolCall: block, partial: message });
        }
        slots.delete(frame.output_index);
        break;
      }
      case "response.completed": case "response.incomplete":
        for (const item of frame.response.output ?? []) {
          if (item.type !== "reasoning" || !item.encrypted_content) continue;
          const block = reasoning.get(item.id);
          if (!block?.thinkingSignature) continue;
          const prior = JSON.parse(block.thinkingSignature);
          if (!prior.encrypted_content) block.thinkingSignature = JSON.stringify({ ...prior, encrypted_content: item.encrypted_content });
        }
        finishResponse(frame.response, message); terminal = true; break;
      case "response.failed": {
        const { error, status, incomplete_details: details } = frame.response;
        message.rawStopReason = status;
        throw new Error(error ? `${error.code || "unknown"}: ${error.message || "no message"}` : details?.reason ? `incomplete: ${details.reason}` : "Unknown error (no error details in response)");
      }
      case "error": throw new Error(`Error Code ${frame.code}: ${frame.message}`);
    }
  }
  if (!terminal) throw new Error("OpenAI Responses stream ended before a terminal response event");
  if (message.stopReason === "toolUse" && pending.size) {
    const call = pending.values().next().value!;
    throw new Error(`OpenAI Responses stream completed with an unfinished tool call: ${call.name} (${call.id})`);
  }
}

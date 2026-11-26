import type { AiAssistantMessage, AiEventStream, AiTextContent, AiThinkingContent, AiToolCall, AiUsage } from "@coda/contracts/ai";
import { ArgumentPreview } from "./toolArguments";
import { finalArgs } from "./driverContext";
import { appendReasoningDetail, isReasoningDetail, reasoningFields, type ReasoningDetail } from "./chatReasoning";

type Fields = Record<string, unknown>;

function object(value: unknown): Fields | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? value as Fields : undefined;
}

function nonnegative(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function tokens(value: unknown): number {
  return nonnegative(value) ? value : 0;
}

function reportedCost(usage: Fields): number | undefined {
  if (!nonnegative(usage.cost)) return;
  if (usage.is_byok === false) return usage.cost;
  if (usage.is_byok !== true) return;
  const details = object(usage.cost_details);
  if (!details) return;
  const upstream = details.upstream_inference_cost;
  if (nonnegative(upstream)) return usage.cost + upstream;
  if (upstream === null && nonnegative(details.upstream_inference_prompt_cost) && nonnegative(details.upstream_inference_completions_cost)) {
    return usage.cost + details.upstream_inference_prompt_cost + details.upstream_inference_completions_cost;
  }
}

function usageFromFrame(raw: Fields, openRouter: boolean): AiUsage {
  const details = object(raw.prompt_tokens_details);
  const cacheRead = tokens(details?.cached_tokens ?? raw.prompt_cache_hit_tokens ?? raw.cached_tokens);
  const cacheWrite = tokens(details?.cache_write_tokens);
  const input = Math.max(0, tokens(raw.prompt_tokens) - cacheRead - cacheWrite);
  const output = tokens(raw.completion_tokens);
  const total = openRouter ? reportedCost(raw) : undefined;
  return {
    input, output, cacheRead, cacheWrite, totalTokens: input + output + cacheRead + cacheWrite,
    reasoning: tokens(object(raw.completion_tokens_details)?.reasoning_tokens),
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: total ?? 0, totalFromProvider: total !== undefined },
  };
}

function setFinishReason(message: AiAssistantMessage, reason: string): void {
  message.rawStopReason = reason;
  switch (reason) {
    case "stop": case "end": message.stopReason = "stop"; break;
    case "length": message.stopReason = "length"; break;
    case "function_call": case "tool_calls": message.stopReason = "toolUse"; break;
    default:
      message.stopReason = "error";
      message.errorMessage = `Provider finish_reason: ${reason}`;
  }
}

function frameError(value: unknown): Error {
  const fields = object(value);
  const message = fields?.message;
  const text = typeof message === "string" && message ? message : JSON.stringify(message || value) || "(no status code or body)";
  const raw = object(fields?.metadata)?.raw;
  return new Error(raw && !text.includes(String(raw)) ? `${text}\n${raw}` : text);
}

type PendingCall = { block: AiToolCall; contentIndex: number; streamIndex?: number; raw: string; preview: ArgumentPreview; custom: boolean };

class ChatStream {
  private text?: AiTextContent;
  private thinking?: AiThinkingContent;
  private details: ReasoningDetail[] = [];
  private byId = new Map<string, PendingCall>();
  private byStreamIndex = new Map<number, PendingCall>();
  private byContentIndex = new Map<number, PendingCall>();
  private receivedFinish = false;

  constructor(private message: AiAssistantMessage, private output: AiEventStream, private openRouter: boolean) {}

  accept(frame: Fields): void {
    if (frame.error) throw frameError(frame.error);
    if (typeof frame.id === "string" && frame.id) this.message.responseId ||= frame.id;
    if (typeof frame.model === "string" && frame.model && frame.model !== this.message.model) this.message.responseModel ||= frame.model;
    const choice = Array.isArray(frame.choices) ? object(frame.choices[0]) : undefined;
    const usage = object(frame.usage) ?? object(choice?.usage);
    if (usage) this.message.usage = usageFromFrame(usage, this.openRouter);
    if (!choice) return;
    if (typeof choice.finish_reason === "string" && choice.finish_reason) {
      this.receivedFinish = true;
      setFinishReason(this.message, choice.finish_reason);
    }
    const delta = object(choice.delta);
    if (!delta) return;
    this.readThinking(delta);
    if (typeof delta.content === "string" && delta.content.length) this.readText(delta.content);
    if (Array.isArray(delta.tool_calls)) {
      for (const entry of delta.tool_calls) {
        const call = object(entry);
        if (call) this.readCall(call);
      }
    }
  }

  private readText(delta: string): void {
    if (!this.text) {
      this.text = { type: "text", text: "" };
      const contentIndex = this.message.content.push(this.text) - 1;
      this.output.push({ type: "text_start", contentIndex, partial: this.message });
    }
    this.text.text += delta;
    this.output.push({ type: "text_delta", contentIndex: this.message.content.indexOf(this.text), delta, partial: this.message });
  }

  private thinkingBlock(signature: string): AiThinkingContent {
    if (!this.thinking) {
      this.thinking = { type: "thinking", thinking: "", thinkingSignature: signature };
      const contentIndex = this.message.content.push(this.thinking) - 1;
      this.output.push({ type: "thinking_start", contentIndex, partial: this.message });
    }
    return this.thinking;
  }

  private readThinking(fields: Fields): void {
    for (const key of reasoningFields) {
      const delta = fields[key];
      if (typeof delta !== "string" || !delta) continue;
      const block = this.thinkingBlock(key);
      block.thinking += delta;
      this.output.push({ type: "thinking_delta", contentIndex: this.message.content.indexOf(block), delta, partial: this.message });
      break;
    }
    if (!Array.isArray(fields.reasoning_details)) return;
    for (const detail of fields.reasoning_details) {
      if (!isReasoningDetail(detail)) continue;
      this.thinkingBlock("");
      appendReasoningDetail(this.details, detail);
    }
  }

  private callFor(id: string, index: number | undefined, name: string, custom: boolean): PendingCall {
    let call = (index === undefined ? undefined : this.byStreamIndex.get(index)) ?? (id ? this.byId.get(id) : undefined);
    if (!call) {
      const block: AiToolCall = { type: "toolCall", id, name, arguments: custom ? { input: "" } : {} };
      const contentIndex = this.message.content.push(block) - 1;
      call = { block, contentIndex, raw: "", preview: new ArgumentPreview(), custom };
      this.byContentIndex.set(contentIndex, call);
      this.output.push({ type: "toolcall_start", contentIndex, partial: this.message });
    }
    if (index !== undefined && call.streamIndex === undefined) {
      call.streamIndex = index;
      this.byStreamIndex.set(index, call);
    }
    if (id) {
      this.byId.set(id, call);
      call.block.id ||= id;
    }
    call.block.name ||= name;
    if (custom && !call.custom) {
      call.custom = true;
      call.raw = "";
      call.block.arguments = { input: "" };
    }
    return call;
  }

  private readCall(fields: Fields): void {
    const fn = object(fields.function);
    const custom = object(fields.custom);
    const name = fn?.name ?? custom?.name;
    const call = this.callFor(typeof fields.id === "string" ? fields.id : "", typeof fields.index === "number" ? fields.index : undefined,
      typeof name === "string" ? name : "", !!custom && !fn);
    let delta = "";
    if (!call.custom && typeof fn?.arguments === "string" && fn.arguments) {
      delta = fn.arguments;
      call.raw += delta;
      call.block.arguments = call.preview.append(delta);
    } else if (call.custom && typeof custom?.input === "string" && custom.input) {
      delta = (call.raw ? "" : '{"input":"') + JSON.stringify(custom.input).slice(1, -1);
      call.raw += custom.input;
      call.block.arguments = { input: call.raw };
    }
    this.output.push({ type: "toolcall_delta", contentIndex: call.contentIndex, delta, partial: this.message });
  }

  saveThinking(): void {
    if (this.thinking && this.details.length) this.thinking.thinkingSignature = JSON.stringify(this.details);
  }

  finish(): void {
    const partial = this.message;
    for (const [contentIndex, block] of partial.content.entries()) {
      if (block.type === "thinking") {
        this.saveThinking();
        this.output.push({ type: "thinking_end", contentIndex, content: block.thinking, partial });
      } else if (block.type === "text") {
        this.output.push({ type: "text_end", contentIndex, content: block.text, partial });
      } else {
        const call = this.byContentIndex.get(contentIndex)!;
        if (call.custom) {
          const delta = call.raw ? '"}' : '{"input":""}';
          this.output.push({ type: "toolcall_delta", contentIndex, delta, partial });
        } else {
          Object.assign(block, finalArgs(call.raw));
        }
        this.output.push({ type: "toolcall_end", contentIndex, toolCall: block, partial });
      }
    }
    if (partial.stopReason === "error") throw new Error(partial.errorMessage || "Provider returned an error stop reason");
    if (!this.receivedFinish) throw new Error("Stream ended without finish_reason");
  }
}

export async function chatEvents(frames: AsyncIterable<Record<string, any>>, message: AiAssistantMessage, output: AiEventStream, baseUrl = ""): Promise<void> {
  const state = new ChatStream(message, output, message.provider === "openrouter" || baseUrl.includes("openrouter.ai"));
  try {
    for await (const frame of frames) {
      if (frame && typeof frame === "object") state.accept(frame);
    }
    state.finish();
  } catch (error) {
    state.saveThinking();
    message.stopReason = "error";
    message.errorMessage = error instanceof Error ? error.message : String(error);
    throw error;
  }
}

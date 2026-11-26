import type { AiAssistantMessage, AiEventStream } from "@coda/contracts/ai";
import { getCurrentAiTools, type AiDriverRequest } from "@coda/server-kit/ai";
import { ArgumentPreview } from "./toolArguments";
import { finalArgs, normalizeModelContext } from "./driverContext";

type Frame = Record<string, any>;
type OpenBlock = { contentIndex: number; argumentText: string; preview: ArgumentPreview };

function registeredToolNames(request: AiDriverRequest): string[] {
  if (!request.apiKey.includes("sk-ant-oat")) return [];
  return getCurrentAiTools(normalizeModelContext(request.context).messages).map(tool => tool.name);
}

function openBlock(raw: Frame, message: AiAssistantMessage, output: AiEventStream, toolNames: string[]): OpenBlock | undefined {
  const contentIndex = message.content.length;
  const position = { contentIndex, partial: message };
  switch (raw.type) {
    case "text":
      message.content.push({ type: "text", text: raw.text ?? "" });
      output.push({ ...position, type: "text_start" });
      break;
    case "thinking":
    case "redacted_thinking":
      message.content.push(raw.type === "thinking"
        ? { type: "thinking", thinking: raw.thinking ?? "", thinkingSignature: raw.signature ?? "" }
        : { type: "thinking", thinking: "[Reasoning redacted]", thinkingSignature: raw.data, redacted: true });
      output.push({ ...position, type: "thinking_start" });
      break;
    case "tool_use": {
      const name = toolNames.find(tool => tool.toLowerCase() === raw.name.toLowerCase()) ?? raw.name;
      message.content.push({ type: "toolCall", id: raw.id, name, arguments: raw.input ?? {} });
      output.push({ ...position, type: "toolcall_start" });
      break;
    }
    case "fallback":
      if (contentIndex) throw new Error("Anthropic performed an unsupported mid-output model fallback");
      return;
    default:
      return;
  }
  return { contentIndex, argumentText: "", preview: new ArgumentPreview() };
}

function updateBlock(delta: Frame, open: OpenBlock, message: AiAssistantMessage, output: AiEventStream) {
  const { contentIndex } = open;
  const block = message.content[contentIndex];
  const position = { contentIndex, partial: message };
  if (block.type === "text" && delta.type === "text_delta") {
    block.text += delta.text;
    output.push({ ...position, type: "text_delta", delta: delta.text });
  } else if (block.type === "thinking" && delta.type === "thinking_delta") {
    block.thinking += delta.thinking;
    output.push({ ...position, type: "thinking_delta", delta: delta.thinking });
  } else if (block.type === "thinking" && delta.type === "signature_delta") {
    block.thinkingSignature = (block.thinkingSignature ?? "") + delta.signature;
  } else if (block.type === "toolCall" && delta.type === "input_json_delta") {
    open.argumentText += delta.partial_json;
    block.arguments = open.preview.append(delta.partial_json);
    output.push({ ...position, type: "toolcall_delta", delta: delta.partial_json });
  }
}

function closeBlock(open: OpenBlock, message: AiAssistantMessage, output: AiEventStream) {
  const { contentIndex } = open;
  const block = message.content[contentIndex];
  const position = { contentIndex, partial: message };
  switch (block.type) {
    case "text":
      output.push({ ...position, type: "text_end", content: block.text });
      break;
    case "thinking":
      output.push({ ...position, type: "thinking_end", content: block.thinking });
      break;
    case "toolCall":
      Object.assign(block, finalArgs(open.argumentText));
      output.push({ ...position, type: "toolcall_end", toolCall: block });
      break;
  }
}

function applyStop(message: AiAssistantMessage, delta: Frame) {
  const reason = delta.stop_reason;
  if (!reason) return;
  message.rawStopReason = reason;
  switch (reason) {
    case "end_turn": case "pause_turn": case "stop_sequence":
      message.stopReason = "stop";
      break;
    case "max_tokens":
      message.stopReason = "length";
      break;
    case "tool_use":
      message.stopReason = "toolUse";
      break;
    case "refusal": case "sensitive":
      message.stopReason = "error";
      message.errorMessage = reason === "sensitive" ? "Provider stopped with: sensitive"
        : delta.stop_details?.explanation || "The model refused to complete the request";
      break;
    default:
      throw new Error(`Unhandled stop reason: ${reason}`);
  }
}

function isCost(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function reportedCost(usage: Frame): number | undefined {
  if (!isCost(usage.cost)) return;
  if (usage.is_byok === false) return usage.cost;
  if (usage.is_byok !== true || !usage.cost_details) return;
  const details = usage.cost_details;
  let upstream = details.upstream_inference_cost;
  if (upstream === null && isCost(details.upstream_inference_prompt_cost) && isCost(details.upstream_inference_completions_cost)) {
    upstream = details.upstream_inference_prompt_cost + details.upstream_inference_completions_cost;
  }
  if (isCost(upstream)) return usage.cost + upstream;
}

function applyUsage(message: AiAssistantMessage, raw: Frame, initial: boolean, openRouter: boolean) {
  const usage = message.usage;
  usage.input = raw.input_tokens ?? (initial ? 0 : usage.input);
  usage.output = raw.output_tokens ?? (initial ? 0 : usage.output);
  usage.cacheRead = raw.cache_read_input_tokens ?? (initial ? 0 : usage.cacheRead);
  usage.cacheWrite = raw.cache_creation_input_tokens ?? (initial ? 0 : usage.cacheWrite);
  const longWrites = raw.cache_creation?.ephemeral_1h_input_tokens;
  if (initial || longWrites != null) usage.cacheWrite1h = longWrites ?? 0;
  if (!initial && raw.output_tokens_details?.thinking_tokens != null) usage.reasoning = raw.output_tokens_details.thinking_tokens;
  usage.totalTokens = usage.input + usage.output + usage.cacheRead + usage.cacheWrite;
  // 桌面适配器的目录单价均为零；OpenRouter 在增量帧中返回实扣金额。
  const cost = !initial && openRouter ? reportedCost(raw) : undefined;
  usage.cost.total = cost ?? 0;
  usage.cost.totalFromProvider = cost !== undefined;
}

export async function messagesEvents(frames: AsyncIterable<Record<string, any>>, message: AiAssistantMessage,
  output: AiEventStream, request: AiDriverRequest): Promise<void> {
  const openBlocks = new Map<number, OpenBlock>();
  const toolNames = registeredToolNames(request);
  const openRouter = request.configured.baseUrl.includes("openrouter.ai");
  let started = false;
  let stopped = false;
  let transformations: Frame[] = [];
  for await (const frame of frames) {
    switch (frame.type) {
      case "message_start": {
        started = true;
        const initial = frame.message;
        message.responseId = initial.id;
        if (initial.model !== message.model) message.responseModel = initial.model;
        if (Array.isArray(initial.input_transformations)) transformations = initial.input_transformations;
        applyUsage(message, initial.usage, true, openRouter);
        break;
      }
      case "message_delta":
        if (Array.isArray(frame.input_transformations)) transformations = frame.input_transformations;
        applyStop(message, frame.delta);
        applyUsage(message, frame.usage ?? {}, false, openRouter);
        break;
      case "message_stop":
        stopped = true;
        break;
      case "content_block_start": {
        const open = openBlock(frame.content_block, message, output, toolNames);
        if (open) openBlocks.set(frame.index, open);
        break;
      }
      case "content_block_delta": case "content_block_stop": {
        const open = openBlocks.get(frame.index);
        if (!open) break;
        if (frame.type === "content_block_delta") updateBlock(frame.delta, open, message, output);
        else {
          openBlocks.delete(frame.index);
          closeBlock(open, message, output);
        }
        break;
      }
      case "error":
        throw new Error(JSON.stringify(frame));
    }
  }
  if (started && !stopped) throw new Error("Anthropic stream ended before message_stop");
  if (message.stopReason === "pending") throw new Error("Anthropic stream ended without a stop reason");
  if (message.stopReason === "error" || message.stopReason === "aborted") throw new Error(message.errorMessage || "An unknown error occurred");
  if (transformations.length) {
    Object.assign(message, { diagnostics: [{ type: "anthropic_input_transformations", timestamp: Date.now(),
      details: { transformations: transformations.map(({ type, path, reason }) => ({ type: type ?? undefined, path: path ?? undefined, reason: reason ?? undefined })) },
    }] });
  }
}

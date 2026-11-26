import type { AiAssistantMessage, AiImageContent, AiTextContent, AiTranscriptContext } from "@coda/contracts/ai";
import { getCurrentAiTools, type AiDriverRequest } from "@coda/server-kit/ai";
import { type DriverModel, cleanText, outputLimit, shortId } from "./driverContext";

function inputPart(part: AiTextContent | AiImageContent) {
  return part.type === "text" ? { type: "input_text", text: cleanText(part.text) }
    : { type: "input_image", detail: "auto", image_url: `data:${part.mimeType};base64,${part.data}` };
}

function messageSignature(signature: string | undefined, fallback: string) {
  let id = signature || fallback;
  let phase: string | undefined;
  if (signature?.startsWith("{")) {
    try {
      const value = JSON.parse(signature);
      if (value?.v === 1 && typeof value.id === "string") {
        id = value.id || fallback;
        if (["commentary", "final_answer"].includes(value.phase)) phase = value.phase;
      }
    } catch { /* 历史版本允许任意纯文本签名。 */ }
  }
  return { id: id.length > 64 ? `msg_${shortId(id)}` : id, phase };
}

function assistantItems(message: AiAssistantMessage, model: DriverModel, index: number): object[] {
  let textIndex = 0;
  const items: object[] = [];
  const same = message.model === model.id && message.provider === model.provider && message.api === model.api;
  for (const part of message.content) {
    if (part.type === "thinking") {
      if (part.thinkingSignature) items.push(JSON.parse(part.thinkingSignature));
    } else if (part.type === "text") {
      const fallback = `msg_pi_${index}${textIndex ? `_${textIndex}` : ""}`;
      textIndex++;
      items.push({ type: "message", role: "assistant", content: [{ type: "output_text", text: cleanText(part.text), annotations: [] }],
        status: "completed", ...messageSignature(part.textSignature, fallback) });
    } else {
      const [callId, id] = part.id.split("|");
      items.push({ type: "function_call", id: same && id?.startsWith("fc_") ? id : undefined, call_id: callId, name: part.name, arguments: JSON.stringify(part.arguments), ...(same && part.namespace !== undefined ? { namespace: part.namespace } : {}) });
    }
  }
  return items;
}

export function responsesPayload(request: AiDriverRequest, model: DriverModel, context: AiTranscriptContext): Record<string, unknown> {
  const input: object[] = [];
  let index = 0;
  for (const message of context.messages) {
    if (message.role === "system") {
      if (message.content) input.push({ role: model.reasoning ? "developer" : "system", content: cleanText(String(message.content)) });
      continue;
    }
    if (message.role === "user") {
      const parts = typeof message.content === "string" ? [{ type: "input_text", text: cleanText(message.content) }] : message.content.map(inputPart);
      if (!parts.length) continue;
      input.push({ role: "user", content: parts });
    } else if (message.role === "assistant") {
      const items = assistantItems(message, model, index);
      if (!items.length) continue;
      input.push(...items);
    } else {
      const images = message.content.filter(part => part.type === "image");
      const text = cleanText(message.content.filter(part => part.type === "text").map(part => part.text).join("\n"));
      const output = images.length ? [...(text.trim() ? [{ type: "input_text", text }] : []), ...images.map(inputPart)] : text.trim() ? text : "(no tool output)";
      input.push({ type: "function_call_output", call_id: message.toolCallId.split("|")[0], output });
    }
    index++;
  }
  const tools = getCurrentAiTools(context.messages).map(tool => {
    if (tool.constrainedSampling && tool.constrainedSampling.type === "json_schema" && tool.constrainedSampling.strict === "require") {
      throw new Error(`Tool "${tool.name}" requires JSON-schema constrained sampling, but strict tools are unsupported.`);
    }
    return { type: "function", name: tool.name, description: tool.description, parameters: tool.parameters };
  });
  const limit = outputLimit(request);
  return { model: model.id, input, stream: true,
    prompt_cache_key: request.sessionId === undefined ? undefined : Array.from(request.sessionId).slice(0, 64).join(""),
    prompt_cache_retention: undefined, prompt_cache_options: undefined, store: false,
    ...(limit ? { max_output_tokens: Math.max(16, limit) } : {}), ...(tools.length ? { tools } : {}) };
}

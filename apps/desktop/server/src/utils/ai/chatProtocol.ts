import type { AiAssistantMessage, AiImageContent, AiTool, AiTranscriptContext } from "@coda/contracts/ai";
import { getCurrentAiTools, type AiDriverRequest } from "@coda/server-kit/ai";
import { type DriverModel, cleanText, outputLimit } from "./driverContext";
import { replayReasoning } from "./chatReasoning";

export { chatEvents } from "./chatEvents";

function imagePart(image: AiImageContent) {
  return { type: "image_url", image_url: { url: `data:${image.mimeType};base64,${image.data}` } };
}

function assistantPayload(message: AiAssistantMessage): Record<string, unknown> | undefined {
  const text = message.content.filter(block => block.type === "text")
    .filter(block => block.text.trim().length > 0).map(block => cleanText(block.text)).join("");
  const calls = message.content.filter(block => block.type === "toolCall");
  if (!text && !calls.length) return;
  const toolCalls = calls.map(call => ({
    id: call.id, type: "function", function: { name: call.name, arguments: JSON.stringify(call.arguments) },
  }));
  return {
    role: "assistant", content: text || null,
    ...replayReasoning(message.content.filter(block => block.type === "thinking"), calls),
    ...(calls.length ? { tool_calls: toolCalls } : {}),
  };
}

function chatMessages(context: AiTranscriptContext): Record<string, unknown>[] {
  const result: Record<string, unknown>[] = [];
  let images: ReturnType<typeof imagePart>[] = [];
  // 连续的工具结果必须紧跟在工具调用后；它们的图片合并到下一条 user 消息。
  const flushImages = () => {
    if (!images.length) return;
    result.push({ role: "user", content: [{ type: "text", text: "Attached image(s) from tool result:" }, ...images] });
    images = [];
  };
  for (const message of context.messages) {
    if (message.role === "toolResult") {
      const text = message.content.filter(block => block.type === "text").map(block => block.text).join("\n");
      const attachments = message.content.filter(block => block.type === "image");
      const content = text.trim() ? cleanText(text) : attachments.length ? "(see attached image)" : "(no tool output)";
      result.push({ role: "tool", content, tool_call_id: message.toolCallId });
      for (const image of attachments) images.push(imagePart(image));
      continue;
    }
    flushImages();
    if (message.role === "assistant") {
      const payload = assistantPayload(message);
      if (payload) result.push(payload);
    } else if (message.role === "system") {
      const text = typeof message.content === "string" ? message.content : message.content.map(part => part.text).join("\n");
      if (text) result.push({ role: "system", content: cleanText(text) });
    } else if (typeof message.content === "string") {
      result.push({ role: "user", content: cleanText(message.content) });
    } else {
      const content = message.content.filter(part => part.type === "image" || part.text.length > 0)
        .map(part => part.type === "image" ? imagePart(part) : { type: "text", text: cleanText(part.text) });
      if (content.length) result.push({ role: "user", content });
    }
  }
  flushImages();
  return result;
}

function chatTool(tool: AiTool) {
  const mode = tool.constrainedSampling;
  // 桌面 Chat 固定关闭原生 grammar 与 strict。可选约束回退为原始函数 schema。
  if (mode && mode.type === "json_schema" && mode.strict === "require") {
    throw new Error(`Tool "${tool.name}" requires JSON-schema constrained sampling, but strict tools are unsupported.`);
  }
  return { type: "function", function: { name: tool.name, description: tool.description, parameters: tool.parameters } };
}

export function chatPayload(request: AiDriverRequest, model: DriverModel, context: AiTranscriptContext): Record<string, unknown> {
  const tools = getCurrentAiTools(context.messages);
  const history = request.context.messages.some(message => message.role === "toolResult"
    || (message.role === "assistant" && message.content?.some(block => block.type === "toolCall")));
  const maxTokens = outputLimit(request, context);
  return {
    model: model.id, messages: chatMessages(context), stream: true,
    prompt_cache_key: undefined, prompt_cache_retention: undefined,
    stream_options: { include_usage: true },
    ...(maxTokens ? { max_tokens: maxTokens } : {}),
    ...(tools.length || history ? { tools: tools.map(chatTool) } : {}),
    provider: {},
  };
}

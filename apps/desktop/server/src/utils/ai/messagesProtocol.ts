import type {
  AiAssistantMessage, AiImageContent, AiTextContent, AiTool, AiToolResultMessage, AiTranscriptContext,
} from "@coda/contracts/ai";
import { codaUserAgent, type AiDriverRequest } from "@coda/server-kit/ai";
import { type DriverModel, cleanText, outputLimit } from "./driverContext";

export { messagesEvents } from "./messagesEvents";

type WireBlock = { type: string; [key: string]: unknown };
type WireMessage = { role: "user" | "assistant"; content: string | WireBlock[] };

function inputBlock(part: AiTextContent | AiImageContent): WireBlock {
  if (part.type === "text") return { type: "text", text: cleanText(part.text) };
  return { type: "image", source: { type: "base64", media_type: part.mimeType, data: part.data } };
}

function assistantBlocks(content: AiAssistantMessage["content"]): WireBlock[] {
  const blocks: WireBlock[] = [];
  for (const part of content) {
    switch (part.type) {
      case "text":
        if (part.text.trim()) blocks.push(inputBlock(part));
        break;
      case "thinking":
        if (part.redacted) blocks.push({ type: "redacted_thinking", data: part.thinkingSignature });
        else if (part.thinkingSignature?.trim()) {
          blocks.push({ type: "thinking", thinking: cleanText(part.thinking), signature: part.thinkingSignature });
        } else if (part.thinking.trim()) blocks.push({ type: "text", text: cleanText(part.thinking) });
        break;
      case "toolCall":
        blocks.push({ type: "tool_use", id: part.id, name: part.name, input: part.arguments ?? {} });
        break;
    }
  }
  return blocks;
}

function toolResult(message: AiToolResultMessage, attachments: WireBlock[]): WireBlock {
  const images = message.content.filter(part => part.type === "image");
  let content: string | WireBlock[];
  if (images.length && message.isError) {
    const placeholder = "(image attached after the tool results)";
    const lines: string[] = [];
    for (const part of message.content) {
      if (part.type === "text") lines.push(part.text);
      else if (lines.at(-1) !== placeholder) lines.push(placeholder);
    }
    content = cleanText(lines.join("\n"));
    attachments.push({ type: "text", text: `Images from the error result of tool call ${message.toolCallId} (${message.toolName}):` }, ...images.map(inputBlock));
  } else if (images.length) {
    content = message.content.map(inputBlock);
    if (images.length === content.length) content.unshift({ type: "text", text: "(see attached image)" });
  } else {
    content = cleanText(message.content.filter(part => part.type === "text").map(part => part.text).join("\n"));
  }
  return { type: "tool_result", tool_use_id: message.toolCallId, content, is_error: message.isError };
}

function conversation(context: AiTranscriptContext, cache: object): WireMessage[] {
  const messages: WireMessage[] = [];
  const history = context.messages;
  for (let i = 0; i < history.length; i++) {
    const turn = history[i];
    if (turn.role === "user") {
      if (typeof turn.content === "string") {
        if (turn.content.trim()) messages.push({ role: "user", content: cleanText(turn.content) });
      } else {
        const content = turn.content.map(inputBlock).filter(block => typeof block.text !== "string" || block.text.trim().length > 0);
        if (content.length) messages.push({ role: "user", content });
      }
    } else if (turn.role === "assistant") {
      const content = assistantBlocks(turn.content);
      if (content.length) messages.push({ role: "assistant", content });
    } else if (turn.role === "toolResult") {
      const attachments: WireBlock[] = [];
      const results = [toolResult(turn, attachments)];
      while (i + 1 < history.length) {
        const next = history[i + 1];
        if (next.role !== "toolResult") break;
        i++;
        results.push(toolResult(next, attachments));
      }
      messages.push({ role: "user", content: results.concat(attachments) });
    }
  }
  const last = messages.at(-1);
  if (last?.role === "user") {
    if (typeof last.content === "string") last.content = [{ type: "text", text: last.content, cache_control: cache }];
    else last.content[last.content.length - 1].cache_control = cache;
  }
  return messages;
}

function toolDefinition(tool: AiTool, cache?: object) {
  const sampling = tool.constrainedSampling;
  if (sampling && sampling.type === "json_schema" && sampling.strict === "require") {
    throw new Error(`Tool "${tool.name}" requires JSON-schema constrained sampling, but strict tools are unsupported.`);
  }
  const schema = tool.parameters as { properties?: object; required?: string[] };
  return {
    name: tool.name, description: tool.description, eager_input_streaming: true,
    input_schema: { type: "object", properties: schema.properties ?? {}, required: schema.required ?? [] },
    ...(cache && { cache_control: cache }),
  };
}

const thinkingBudgets = { minimal: 1024, low: 2048, medium: 8192, high: 16384, xhigh: 16384, max: 16384 };

export function messagesRequest(request: AiDriverRequest, model: DriverModel, context: AiTranscriptContext): {
  body: Record<string, unknown>; headers: Record<string, string>;
} {
  const cache = { type: "ephemeral", ...(process.env.PI_CACHE_RETENTION === "long" && { ttl: "1h" }) };
  const limit = outputLimit(request, context);
  const body: Record<string, unknown> = { model: model.id, messages: conversation(context, cache), max_tokens: limit, stream: true };
  const initial = context.messages[0];
  if (initial?.role === "system") {
    const prompt = typeof initial.content === "string" ? initial.content : initial.content.map(part => part.text).join("\n");
    if (prompt) body.system = [{ type: "text", text: cleanText(prompt), cache_control: cache }];
    const tools = initial.toolsAdded ?? [];
    if (tools.length) body.tools = tools.map((tool, index) => toolDefinition(tool, index === tools.length - 1 ? cache : undefined));
  }
  const oauth = request.apiKey.includes("sk-ant-oat");
  const betas: string[] = oauth ? ["oauth-2025-04-20"] : [];
  if (model.reasoning && request.reasoning) {
    // 桌面模型共用输出与思考上限。基线为答复预留 1024，预算为零时仍发送协议默认 1024。
    const budget = Math.min(thinkingBudgets[request.reasoning], Math.max(0, limit - 1024));
    body.thinking = { type: "enabled", budget_tokens: budget || 1024, display: "summarized" };
    betas.push("interleaved-thinking-2025-05-14");
  }
  if (betas.length) body.betas = betas;
  return {
    body,
    headers: {
      accept: "application/json", "content-type": "application/json", "anthropic-version": "2023-06-01",
      "anthropic-dangerous-direct-browser-access": "true", "user-agent": codaUserAgent,
      ...(oauth ? { authorization: `Bearer ${request.apiKey}` } : { "x-api-key": request.apiKey }),
    },
  };
}

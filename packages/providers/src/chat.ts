import { z } from "zod";

export type ChatMessage = { role: "user" | "assistant"; content: string };

// ACT: 轻量端先提供纯文本非流式协议；不启用 SDK 自动重试，未知结果由宿主持久记录。
export async function completeChat({ apiUrl, apiKey, modelId, messages, requestId }: {
  apiUrl: string; apiKey: string; modelId: string; messages: ChatMessage[]; requestId?: string;
}, signal: AbortSignal) {
  const response = await fetch(new URL("/v1/chat/completions", apiUrl), {
    method: "POST", headers: { "Content-Type": "application/json", Authorization: `Bearer ${apiKey}`, ...(requestId ? { "Idempotency-Key": requestId } : {}) },
    body: JSON.stringify({ model: modelId, messages, stream: false, max_tokens: 4096 }), signal, redirect: "error",
  });
  if (!response.ok) { await response.body?.cancel(); throw new Error("对话请求未完成，请查询原记录；请勿重复发送"); }
  const reader = response.body?.getReader();
  if (!reader) throw new Error("对话响应为空");
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const next = await reader.read();
      if (next.done) break;
      size += next.value.byteLength;
      if (size > 2 * 1024 * 1024) throw new Error("对话响应过大");
      chunks.push(next.value);
    }
  } finally { await reader.cancel().catch(() => {}); reader.releaseLock(); }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
  const result = z.object({ choices: z.array(z.object({ message: z.object({ content: z.string().max(500000) }) })).min(1) })
    .parse(JSON.parse(new TextDecoder().decode(bytes)));
  const reply = result.choices[0]!.message.content;
  if (!reply.trim()) throw new Error("对话响应没有文本内容");
  return reply;
}

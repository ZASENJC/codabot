import { z } from "zod";
import { replayReasons } from "../legacyPi/reason";
import { kernelCommands, kernelEventSchema, kernelVersion, parseKernelInput } from "@coda/contracts/kernelEvent";
import { isProviderVaultAuthorityExpected, requireProviderVaultProxyConnection } from "@/utils/desktop/providerVaultAuthority";

const id = kernelCommands.sessionHandle.shape.id;
const text = z.string().refine(value => value.isWellFormed(), "C3_INVALID_CONTENT");
const content = z.tuple([z.strictObject({ Text: z.strictObject({ text }) })]);
export const inputSchema = z.union([
  z.strictObject({ User: z.strictObject({ content }) }),
  z.strictObject({ Custom: z.strictObject({ custom_type: id, content, display: z.boolean(), details: z.json().optional() }) }),
]);
export type SteeringMessage = z.output<typeof inputSchema>;
export const inputResult = z.strictObject({ messages: z.array(inputSchema) });
const frameSchema = z.union([
  z.strictObject({ inputDelivered: inputSchema }), z.strictObject({ event: kernelEventSchema }), z.strictObject({ cancel: id }),
  z.strictObject({ event: z.strictObject({ type: z.literal("compaction"), active: z.literal(false) }), compactionReason: z.enum(["completed", "aborted", "failed"]) }),
  z.strictObject({ callback: z.literal("beforeRequest"), requestId: id, sessionId: id, runId: id, pendingTokens: z.int().nonnegative() }),
  z.strictObject({ callback: z.literal("beforeModel"), requestId: id, sessionId: id, runId: id }),
  z.strictObject({ callback: z.enum(["review", "execute"]), requestId: id, sessionId: id, runId: id,
    call: z.strictObject({ id, name: id, args: kernelCommands.toolDescriptor.shape.parameters }) }),
]);
export type Callback = Extract<z.output<typeof frameSchema>, { callback: string }>;
export const openResult = z.strictObject({ handle: id, sessionId: id });
export const digestResult = z.strictObject({ sha256: z.string().regex(/^[a-f0-9]{64}$/) });
export const snapshotResult = z.strictObject({ jsonl: z.string().min(1) });
const maxFrameBytes = 64 * 1024 * 1024;

export function kernelErrorMessage(code: string, fallback: string): string {
  if (code === "MODEL_ACCOUNT_VISION") return "账号模型目录尚未声明图像输入能力。请选择已声明支持图像的本机模型，或移除本轮图片。";
  if (code === "COMPACTION_MODEL" || code === "COMPACTION_SUMMARY") return "回合内压缩未能生成摘要，本轮已停止。";
  if (code === "COMPACTION_PREFLIGHT") return "回合内摘要未通过模型预检，请使用更大窗口或手动压缩后继续。";
  if (code === "C3_INVALID_JSON") return "内核收到无法解析的 JSON 数据。";
  if (code === "C3_INVALID_CONTENT") return "内核收到包含无效 Unicode 字符的内容。";
  if (code === "C3_INVALID_IDENTIFIER") return "内核收到包含无效 Unicode 字符的标识。";
  if (Object.hasOwn(replayReasons, code)) return `会话仅可读取（${replayReasons[code as keyof typeof replayReasons]}）。请新建会话继续。`;
  return fallback;
}

export function channelError(message = "内核控制通道不可用", cause?: unknown) {
  return Object.assign(new Error(message, { cause }), { status: 503, code: "KERNEL_CONTROL_UNAVAILABLE" });
}

export async function kernelRequest(action: "status" | "open" | "run" | "reply" | "abort" | "compact" | "close" | "snapshot" | "enqueue" | "clearQueue" | "pending" | "setTools", body: object, signal?: AbortSignal) {
  const { proxyUrl, proxyToken } = requireProviderVaultProxyConnection();
  const streaming = action === "run";
  const timeout = streaming || action === "compact" || action === "abort" ? undefined : AbortSignal.timeout(15_000);
  let response: Response;
  try {
    response = await fetch(`${proxyUrl}/_control/kernel/${action}`, { method: "POST", redirect: "error",
      headers: { "x-coda-vault-proxy-token": proxyToken, "Content-Type": "application/json", Accept: streaming ? "application/x-ndjson" : "application/json" },
      body: JSON.stringify(body), signal: timeout && signal ? AbortSignal.any([timeout, signal]) : signal ?? timeout, timeout: false,
    });
  } catch (cause) { signal?.throwIfAborted(); throw channelError(undefined, cause); }
  if (!response.ok) {
    const failure = await response.json().catch(() => null) as { code?: unknown } | null;
    const code = typeof failure?.code === "string" && /^[A-Z0-9_]{1,100}$/.test(failure.code) ? failure.code : "KERNEL_CONTROL_UNAVAILABLE";
    throw Object.assign(new Error(kernelErrorMessage(code, `内核${action}请求失败（${code}）`)), { status: response.status >= 500 || response.status === 404 ? 503 : response.status, code });
  }
  return response;
}

export async function readReply<S extends z.ZodType>(response: Response, schema: S): Promise<z.output<S>> {
  try { return schema.parse(await response.json()); }
  catch (cause) { throw channelError("内核返回的控制响应无效", cause); }
}

export async function kernelCommand(action: "close" | "abort" | "reply" | "enqueue" | "setTools", body: object) {
  await readReply(await kernelRequest(action, body), z.strictObject({}));
}

export async function getCodacliAvailability(): Promise<{ available: boolean; reason?: string }> {
  if (!isProviderVaultAuthorityExpected()) return { available: false, reason: "当前设备暂不支持本机对话，请连接电脑后使用。" };
  await readReply(await kernelRequest("status", {}), z.strictObject({ available: z.literal(true), version: z.literal(kernelVersion) }));
  return { available: true };
}

export async function* kernelFrames(response: Response) {
  if (!response.body || response.headers.get("content-type")?.split(";")[0]?.trim() !== "application/x-ndjson") throw channelError("内核未返回 NDJSON 事件流");
  const reader = response.body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let rest = "";
  const frame = (line: string) => {
    if (line.length > maxFrameBytes) throw channelError("内核事件超过大小限制");
    return parseKernelInput(frameSchema, JSON.parse(line));
  };
  try {
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) break;
      const lines = (rest + decoder.decode(chunk.value, { stream: true })).split("\n");
      rest = lines.pop()!;
      if (rest.length > maxFrameBytes) throw channelError("内核事件超过大小限制");
      for (const line of lines) yield frame(line);
    }
    rest += decoder.decode();
    if (rest) yield frame(rest);
  } finally { await reader.cancel().catch(() => {}); reader.releaseLock(); }
}

import type { HostHistoryRow } from "@coda/agent-kernel";
import type { AiUsage } from "@coda/contracts/ai";
import type { SessionEntry, SessionHeader } from "@coda/contracts/sessionFile";
import { restorePiEntry, restorePiHeader } from "./mapping";
import { unpackHostToolResult } from "../codacli/toolResult";

type Model = { provider: string; modelId: string };
const nativeModel = { provider: "newApi", modelId: "codacli" };

function nativeUsage(value?: Record<string, unknown>): AiUsage {
  const count = (name: string) => typeof value?.[name] === "number" ? value[name] : 0;
  const input = count("input"), output = count("output"), cacheRead = count("cacheRead"), cacheWrite = count("cacheWrite");
  return { input, output, cacheRead, cacheWrite, totalTokens: input + output + cacheRead + cacheWrite,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
}

// 只为旧宿主/SDK 建立消息视图。原生行和所有 metadata 仍以原始 C3 字节为准，绝不从该视图重建旧行。
export function projectSession(header: SessionHeader, entries: SessionEntry[]): HostHistoryRow[] {
  const models = new Map<string, Model>();
  const usages = new Map(entries.flatMap(entry => entry.type === "usage" && entry.category === "model" && entry.parentId
    ? [[entry.parentId, entry.usage] as const] : []));
  const rows = entries.map(entry => {
    const row = restorePiEntry(entry);
    const inherited = entry.parentId ? models.get(entry.parentId) : undefined;
    const model = entry.type === "model" ? { provider: typeof row.provider === "string" ? row.provider : "newApi", modelId: String(row.modelId) } : inherited ?? nativeModel;
    models.set(entry.id, model);
    if (entry.type === "model") return { ...row, provider: model.provider };
    if (entry.type === "usage" && !entry.metadata?.pi) return { ...row, provider: model.provider, usage: nativeUsage(entry.usage) };
    if (entry.type === "customMessage" && row.type === "message") return { ...row, message: { ...(row.message as object), role: "custom" } };
    if (entry.type !== "message" && entry.type !== "toolResult") return row;
    const message = row.message as Record<string, unknown>;
    const stamp = { timestamp: Date.parse(entry.timestamp) };
    if (entry.type === "toolResult") {
      const extra = entry.metadata && !entry.metadata.pi && Object.hasOwn(entry.metadata, "details")
        ? unpackHostToolResult(entry.metadata.details, entry.content) : {};
      return { ...row, message: { ...stamp, ...extra, ...message, ...(extra.content ? { content: extra.content } : {}) } };
    }
    if (entry.role !== "assistant") return { ...row, message: { ...stamp, ...message } };
    const kernel = entry.metadata?.kernel;
    const aborted = kernel && typeof kernel === "object" && !Array.isArray(kernel) && kernel.stopReason === "aborted";
    return { ...row, message: { ...stamp, api: "openai-completions", provider: model.provider, model: model.modelId,
      usage: nativeUsage(usages.get(entry.id)), stopReason: entry.content.some(block => block.type === "toolCall") ? "toolUse" : "stop",
      ...message, ...(aborted ? { stopReason: "aborted" } : {}) } };
  });
  return [restorePiHeader(header), ...rows] as HostHistoryRow[];
}

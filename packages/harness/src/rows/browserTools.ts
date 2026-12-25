// 助手消息里的受控浏览器调用：整理成画面卡要的形式，并从参数与结果里认出浏览器会话。
import { isCodaBrowserToolCall, toolState, unwrapBrowserToolArgs, type RowMessage } from "./toolMeta";

export type BrowserPreviewTool = { id: string; name: string; status: string; args?: Record<string, unknown>; result?: string };

function extractBrowserSessionHint(raw: unknown, depth = 0): { id?: string; closed?: boolean } {
  if (depth > 4 || raw === null || raw === undefined) return {};
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    if (!trimmed || !trimmed.includes("browserSessionId")) return {};
    const firstLine = trimmed.split("\n", 1)[0]!;
    const candidates = firstLine === trimmed ? [trimmed] : [firstLine, trimmed];
    for (const candidate of candidates) {
      try {
        const hit = extractBrowserSessionHint(JSON.parse(candidate), depth + 1);
        if (hit.id) return hit;
      } catch { /* 尝试下一候选 */ }
    }
    const idMatch = /"browserSessionId"\s*:\s*"([^"]+)"/.exec(trimmed);
    if (idMatch?.[1]?.trim()) {
      const closed = /"status"\s*:\s*"closed"/.test(trimmed);
      return { id: idMatch[1].trim(), closed };
    }
    return {};
  }
  if (Array.isArray(raw)) {
    for (const item of raw) {
      const hit = extractBrowserSessionHint(item, depth + 1);
      if (hit.id) return hit;
    }
    return {};
  }
  if (typeof raw === "object") {
    const rec = raw as Record<string, unknown>;
    if (typeof rec.browserSessionId === "string" && rec.browserSessionId.trim()) {
      return { id: rec.browserSessionId.trim(), closed: rec.status === "closed" };
    }
    for (const key of ["details", "structuredContent", "structured_content", "result", "content", "text", "output"]) {
      if (rec[key] !== undefined) {
        const hit = extractBrowserSessionHint(rec[key], depth + 1);
        if (hit.id) return hit;
      }
    }
  }
  return {};
}

export function readBrowserSessionHint(tool: BrowserPreviewTool): { id?: string; closed?: boolean } {
  const fromResult = extractBrowserSessionHint(tool.result);
  if (fromResult.id) return fromResult;
  const argId = tool.args?.browserSessionId;
  if (typeof argId === "string" && argId.trim()) {
    return { id: argId.trim(), closed: tool.args?.action === "close" && tool.status === "done" };
  }
  return {};
}

export function browserToolsOf(msg: RowMessage): BrowserPreviewTool[] {
  const result: BrowserPreviewTool[] = [];
  for (const part of msg.parts ?? []) {
    if (part.type !== "tool" || !isCodaBrowserToolCall(part.tool)) continue;
    const tool = part.tool;
    const st = toolState(tool.status);
    result.push({
      id: tool.toolCallId,
      name: "browser",
      status: st === "running" || st === "pending" ? "running" : st === "failed" ? "error" : "done",
      args: unwrapBrowserToolArgs(tool),
      result: tool.output,
    });
  }
  return result;
}

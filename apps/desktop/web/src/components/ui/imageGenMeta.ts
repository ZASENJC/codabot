import type { AgentToolCall } from "@coda/contracts/agent/types";

const minAspectRatio = 0.55;
const maxAspectRatio = 2.0;

function clampAspectRatio(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 1;
  return Math.min(maxAspectRatio, Math.max(minAspectRatio, value));
}

export function parseAspectRatioValue(raw: unknown): number | undefined {
  if (typeof raw === "number") {
    return Number.isFinite(raw) && raw > 0 ? clampAspectRatio(raw) : undefined;
  }
  if (typeof raw !== "string") return undefined;
  const trimmed = raw.trim();
  if (!trimmed) return undefined;
  const ratioMatch = /^(\d+(?:\.\d+)?)\s*[:/xX×]\s*(\d+(?:\.\d+)?)$/.exec(trimmed);
  if (ratioMatch) {
    const width = Number(ratioMatch[1]);
    const height = Number(ratioMatch[2]);
    if (width > 0 && height > 0) return clampAspectRatio(width / height);
  }
  const numeric = Number(trimmed);
  if (Number.isFinite(numeric) && numeric > 0) return clampAspectRatio(numeric);
  return undefined;
}

function readArgsObject(args: unknown): Record<string, unknown> | undefined {
  if (!args) return undefined;
  if (typeof args === "string") {
    try {
      const parsed: unknown = JSON.parse(args);
      return parsed && typeof parsed === "object" ? parsed as Record<string, unknown> : undefined;
    } catch {
      return undefined;
    }
  }
  return typeof args === "object" ? args as Record<string, unknown> : undefined;
}

export function extractImageAspectRatio(args: unknown, fallback = 1): number {
  const record = readArgsObject(args);
  if (!record) return clampAspectRatio(fallback);
  for (const key of ["ratio", "aspectRatio", "aspect_ratio", "size"]) {
    const parsed = parseAspectRatioValue(record[key]);
    if (parsed !== undefined) return parsed;
  }
  return clampAspectRatio(fallback);
}

export function isActiveImageGenTool(tool: AgentToolCall): boolean {
  if (tool.name !== "generateImage" || tool.status !== "running") return false;
  if (tool.question?.skipped) return false;
  if (tool.question?.permission && !tool.question.answered) return false;
  if (tool.question?.modelChoice && !tool.question.answered) return false;
  return true;
}

export function formatImageGenStatus(tool: AgentToolCall): string {
  const record = readArgsObject(tool.question?.toolArgs ?? tool.args);
  const prompt = typeof record?.prompt === "string" ? record.prompt.replace(/\s+/g, " ").trim() : "";
  if (!prompt) return "正在生成图片";
  const snippet = prompt.length > 28 ? `${prompt.slice(0, 28)}…` : prompt;
  return `正在生成图片 · ${snippet}`;
}

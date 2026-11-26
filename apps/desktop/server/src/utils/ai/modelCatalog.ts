import { sdkThinkingLevel, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { OpenAiWireProtocol } from "@coda/server-kit/ai";
import { modelGroups } from "./modelData";

type OfficialModelInfo = { contextWindow: number; maxOutputTokens: number; reasoningLevels: ThinkingLevel[] };
const catalog = new Map<string, OfficialModelInfo>();
const protocols = new Map<string, OpenAiWireProtocol>();
for (const [contextWindow, maxOutputTokens, levels, protocol, ids] of modelGroups) {
  for (const id of ids) {
    catalog.set(id, { contextWindow, maxOutputTokens, reasoningLevels: [...levels] });
    if (protocol) protocols.set(id, protocol);
  }
}

function exact<T>(table: Map<string, T>, id: string): T | undefined {
  return table.get(id) ?? table.get(id.slice(id.lastIndexOf("/") + 1));
}

export function lookupOfficialModel(modelId: string): OfficialModelInfo | undefined {
  return exact(catalog, modelId.trim().toLowerCase());
}

export function preferredOpenAiProtocol(modelId: string): OpenAiWireProtocol {
  const id = modelId.split("@", 1)[0]!.trim().toLowerCase();
  const protocol = exact(protocols, id);
  if (protocol) return protocol;
  // 沿用旧版对未知 ID 的首次探测顺序。此偏好不登记能力，实际协议仍由声明和端点响应决定。
  const tail = id.slice(id.lastIndexOf("/") + 1);
  return /(?:^|\/|-)codex(?:$|\/|-)/i.test(id) || /^gpt-[56](?:[.-]|$)/i.test(tail) ? "openai-responses" : "openai-completions";
}

export function sessionThinkingLevel(level?: ThinkingLevel): Exclude<ThinkingLevel, "ultra"> {
  return sdkThinkingLevel(level ?? "off");
}

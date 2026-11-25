import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { lookupOfficialModel } from "@/agent/kernel/modelTransport";
export { preferredOpenAiProtocol as officialWireProtocol } from "@/agent/kernel/modelTransport";

// 查不到官方声明时不填默认值，交由宿主按账号或自定义供应商目录的规则选择。
export function officialThinkingLevels(modelId: string): ThinkingLevel[] | undefined {
  return lookupOfficialModel(modelId)?.reasoningLevels.slice();
}

export function officialContextWindow(modelId: string): number | undefined {
  const value = lookupOfficialModel(modelId)?.contextWindow;
  return value && value > 0 ? value : undefined;
}

export function officialMaxOutputTokens(modelId: string): number | undefined {
  const value = lookupOfficialModel(modelId)?.maxOutputTokens;
  return value && value > 0 ? value : undefined;
}

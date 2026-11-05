import { z } from "zod";
import type { SessionManager, ToolDefinition } from "@earendil-works/pi-coding-agent";

// 按组折叠的工具（docs/memoryAndContext.md）：默认不进工具列表，模型用 loadTools 展开。
// 展开记成会话条目 codaToolGroups，本会话之后一直保留；每展开一组提示词变一次，所以只增不减。
export type ToolGroup = { name: string; label: string; description: string; tools: readonly string[] };

const entryType = "codaToolGroups";

export function loadedToolGroups(history: SessionManager) {
  const entry = history.getBranch().findLast(item => item.type === "custom" && item.customType === entryType);
  const groups = entry?.type === "custom" ? (entry.data as { groups?: unknown })?.groups : undefined;
  return Array.isArray(groups) ? groups.filter((name): name is string => typeof name === "string") : [];
}

export function saveToolGroups(history: SessionManager, groups: string[]) {
  history.appendCustomEntry(entryType, { groups });
}

export function createLoadToolsTool(groups: ToolGroup[], load: (names: string[]) => Promise<void>): ToolDefinition {
  const parameters = z.strictObject({
    groups: z.array(z.enum(groups.map(group => group.name) as [string, ...string[]])).min(1).describe("要展开的组"),
  });
  return {
    name: "loadTools",
    label: "展开工具",
    description: `部分工具默认折叠，不在本轮可用工具里；需要时展开对应的组，展开后本会话一直可用。可展开的组：\n${groups.map(group => `- ${group.name}：${group.description}（${group.tools.join("、")}）`).join("\n")}`,
    promptSnippet: `展开默认折叠的工具组：${groups.map(group => group.label).join("、")}。`,
    promptGuidelines: ["要做的事需要折叠的工具时，先用 loadTools 展开对应的组，下一步再调用；已经展开的组不用再展开，也不为了试试而展开。"],
    parameters: z.toJSONSchema(parameters, { io: "input", target: "draft-07" }),
    executionMode: "sequential",
    async execute(_id, params, signal) {
      signal?.throwIfAborted();
      const picked = parameters.parse(params).groups;
      await load(picked);
      const tools = groups.filter(group => picked.includes(group.name)).flatMap(group => group.tools);
      const details = { loaded: picked, tools };
      return { content: [{ type: "text", text: JSON.stringify(details) }], details };
    },
  };
}

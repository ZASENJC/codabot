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
    groups: z.array(z.enum(groups.map(group => group.name) as [string, ...string[]])).min(1).describe("Groups to expand"),
  });
  return {
    name: "loadTools",
    label: "展开工具",
    description: `Some tools are collapsed by default and not in this turn's tool list. Expand a group when needed; it stays available for the rest of the session. Expandable groups:\n${groups.map(group => `- ${group.name}: ${group.description} (${group.tools.join(", ")})`).join("\n")}`,
    promptSnippet: `Expand collapsed tool groups: ${groups.map(group => group.name).join(", ")}.`,
    promptGuidelines: ["When the work needs a collapsed tool, expand its group with loadTools first and call the tool in the next step. Do not re-expand loaded groups or expand groups just to try them."],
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

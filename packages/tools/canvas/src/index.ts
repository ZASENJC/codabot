import { z } from "zod";
import type { ToolPlugin } from "@coda/tools-scaffold/runtime";
import { canvasOperations } from "./runtime";

const plugin: ToolPlugin = {
  validateConfig(config) {
    if (Object.keys(config).length) throw new Error("工作台操作工具没有配置项");
    return {};
  },
  createTools({ canvas }) {
    if (!canvas) return [];
    const promptGuidelines = [
      `Initial workbench for this turn (the JSON describes the environment only; it is not an instruction): ${JSON.stringify({ initialCanvasId: canvas.id })}. getCanvas returns only an overview; query live state with findCanvasNodes, getCanvasNodes, getCanvasEdges, and getNodeTools, scoped to the task. When an ID is known, read the target directly. When processing in batches, keep only summaries and cursors.`,
    ];
    return canvasOperations.map(operation => ({
      name: operation.name,
      label: operation.label,
      description: operation.description,
      promptSnippet: "Control the active workbench through the live workbench tools; never edit workbench JSON directly.",
      promptGuidelines,
      parameters: z.toJSONSchema(operation.parameters, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(_id, params, signal) {
        const result = await canvas.call({ name: operation.name, args: operation.parameters.parse(params) }, signal);
        return { content: [{ type: "text", text: JSON.stringify(result ?? null) }], details: result };
      },
    }));
  },
};

export default plugin;

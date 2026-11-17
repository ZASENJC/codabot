import { z } from "zod";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { reportToParent } from "@/agent/runtime/sessions";
import type { AgentEvent } from "@coda/contracts/agent/types";

export function createReportTool(cwd: string, parentFile: string, file: string, name: string, send: (event: AgentEvent) => void): ToolDefinition {
  const parameters = z.strictObject({ content: z.string().trim().min(1).max(16000).describe("Conclusion, progress or issue needing coordination to report to the parent Agent") });
  return {
    name: "report", label: "上报父 Agent",
    description: "Send important progress or the final conclusion of the current subtask to the parent Agent. The report enters the parent's context; it does not replace direct conversation with the user and does not wake an idle parent Agent.",
    promptGuidelines: ["When the delegated task is done or something needs the parent Agent's coordination, use report to send the actual conclusion, changes, verification status and unfinished items."],
    parameters: z.toJSONSchema(parameters), executionMode: "sequential",
    async execute(_id, params, signal) {
      signal?.throwIfAborted();
      const { content } = parameters.parse(params);
      const id = await reportToParent(cwd, parentFile, file, name, content);
      send({ type: "report", id, parentFile, file, name, content });
      return { content: [{ type: "text", text: "已上报父 Agent" }], details: { id } };
    },
  };
}

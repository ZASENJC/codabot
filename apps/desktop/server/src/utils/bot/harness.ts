import { z } from "zod";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { harnessTools } from "@coda/bot";
import { getKnownProjects } from "@/utils/workspace/projects";

export type HarnessToolOptions = {
  // 按当前请求的工作区规则解析目录，无权访问时抛错；设备互联、Web 接力各有可访问范围。
  resolveDirectory(directory: string): Promise<string>;
};

const maxProjects = 50;
const openSchema = z.strictObject({
  directory: z.string().min(1).max(4096).describe("目标工程的绝对路径，取自 listProjects 的 directory"),
  sessionFile: z.string().regex(/^[\w-]+\.jsonl$/).optional().describe("要打开的 Work 会话文件名，主人指定时才传"),
});

function result<T extends object>(details: T) {
  return { content: [{ type: "text" as const, text: JSON.stringify(details) }], details };
}

// bot 只在主人明确要求时带主人去 Work 打开工程；只接受本机最近打开过、且当前请求有权访问的工程（登记时已规范为真实路径）。
export function createHarnessTools(options: HarnessToolOptions): ToolDefinition[] {
  return [
    {
      name: harnessTools.list,
      label: "最近工程",
      description: "列出用户最近在 Work 中打开过、当前设备可访问的工程（按最近打开排序）。只在主人要求去 Work 打开工程时使用。",
      promptSnippet: "列出 Work 的最近工程。",
      parameters: z.toJSONSchema(z.strictObject({}), { io: "input", target: "draft-07" }),
      async execute(_id, _params, signal) {
        const projects = [];
        for (const project of getKnownProjects()) {
          signal?.throwIfAborted();
          if (projects.length >= maxProjects) break;
          const directory = await options.resolveDirectory(project.directory).catch(() => undefined);
          if (directory) projects.push({ name: project.name, directory, lastOpenedAt: new Date(project.lastOpenedAt).toISOString() });
        }
        return result({ projects });
      },
    },
    {
      name: harnessTools.open,
      label: "打开 Work",
      description: "让界面切换到 Work 模式并打开目标工程，可打开指定的 Work 会话。只在主人明确要求在 Work 中打开时使用。",
      promptSnippet: "按主人要求在 Work 中打开工程。",
      parameters: z.toJSONSchema(openSchema, { io: "input", target: "draft-07" }),
      async execute(_id, params) {
        const args = openSchema.parse(params);
        const directory = await options.resolveDirectory(args.directory);
        if (!getKnownProjects().some(project => project.directory === directory)) {
          throw new Error("只能打开最近打开过的工程，请先用 listProjects 确认目录");
        }
        return result({ directory, sessionFile: args.sessionFile });
      },
    },
  ];
}

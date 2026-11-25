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
  directory: z.string().min(1).max(4096).describe("Absolute path of the target project, from listProjects directory"),
  sessionFile: z.string().regex(/^[\w-]+\.jsonl$/).optional().describe("Work session file name to open; pass only when the owner specifies one"),
});

function result<T extends object>(details: T) {
  return { content: [{ type: "text" as const, text: JSON.stringify(details) }], details };
}

// 最近工程供后台操作工作台与在 Work 中打开前确认目标；bot 只在主人明确要求时带主人去 Work 打开工程，Work 界面关闭时不提供这一项。
// 只接受本机最近打开过、且当前请求有权访问的工程（登记时已规范为真实路径）。
export function createHarnessTools(options: HarnessToolOptions, openInWork: boolean): ToolDefinition[] {
  const tools: ToolDefinition[] = [
    {
      name: harnessTools.list,
      label: "最近工程",
      description: "List projects recently opened in Work that this device can access, most recent first. Use it to find the target project before operating its workbench or opening it in Work.",
      promptSnippet: "List recent Work projects.",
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
      description: "Switch the UI to Work mode and open the target project, optionally a specific Work session. Use only when the owner explicitly asks to open it in Work.",
      promptSnippet: "Open a project in Work at the owner's request.",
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
  return openInWork ? tools : tools.filter(tool => tool.name !== harnessTools.open);
}

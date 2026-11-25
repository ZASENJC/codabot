import { t } from "@/lib/i18n";
import { join } from "node:path";
import { z } from "zod";
import type { HostToolDefinition } from "@coda/agent-kernel";
import { memoryHistory } from "@/agent/kernel/history";
import type { CanvasContext } from "@coda/tools-scaffold/runtime";
import { teamResourcePathSchema } from "@coda/teams-scaffold/runtime";
import { createAgentToolContext } from "@/agent/tools";
import { areToolsRestricted, isRestrictedToolPlugin, restrictAgentTools } from "@/agent/tools/restricted";
import { addUsage, emptyUsage, runSubAgent, type SubAgentModel } from "@/agent/runtime/subAgent";
import { readTeam, saveTeamFile } from "@/utils/teams";
import { assertNotBuiltinPlugin, isBuiltinPlugin } from "@/utils/plugins/builtins";
import { loadTool, validateToolConfig } from "@/utils/plugins/tools";

const resourceSchema = z.strictObject({
  action: z.enum(["list", "read", "write"]),
  path: teamResourcePathSchema.optional(),
  content: z.string().max(200000).optional(),
});
const delegationSchema = z.strictObject({
  tasks: z.array(z.strictObject({ member: z.string().min(1), task: z.string().trim().min(1).max(24000) })).min(1),
});

export async function createTeamRunner(options: SubAgentModel & {
  name: string;
  cwd: string;
  tools: HostToolDefinition[];
  canvas?: CanvasContext;
  protectedPaths?: string[];
  botStoreId?: string;
  wrapTools?: (tools: HostToolDefinition[], context?: { isBuiltinTeam?: boolean }) => HostToolDefinition[];
}) {
  const { name, cwd, tools, canvas, protectedPaths = [], botStoreId, wrapTools, ...modelOptions } = options;
  const restricted = areToolsRestricted(tools);
  const isBuiltinTeam = await isBuiltinPlugin("agent", name);
  const { directory, manifest, files, enabled } = await readTeam(name);
  if (!enabled) throw new Error(t`团队 ${name} 已禁用`);
  const excludedTools = new Set([
    "subAgent", "runTeam", "report", "askUser", "delegate", "teamResources", "requestInput", "loadTools",
    "bash", "otherAgentMemory", "listProjects", "openInHarness", "workbench",
    "listBots", "readBotChat", "messageBot", "copyBotFile", "routine", "listAppOperations", "appOperation",
  ]);
  const hostTools = tools.filter(tool => !excludedTools.has(tool.name));
  const privatePlugins = await Promise.all(Object.entries(manifest.tools ?? {}).map(async ([pluginName, config]) => {
    if (restricted && isRestrictedToolPlugin(pluginName)) return null;
    const { plugin, metadata } = await loadTool(pluginName, join(directory, "tools"));
    return { plugin, metadata, config: validateToolConfig(plugin, config) };
  }));
  const memberTools = new Map<string, HostToolDefinition[]>();
  const instructions = new Map<string, string>();
  for (const [memberName, member] of Object.entries(manifest.members)) {
    const available = new Map(hostTools.map(tool => [tool.name, tool]));
    for (const item of privatePlugins) {
      if (!item) continue;
      const { plugin, metadata, config } = item;
      const definitions = await plugin.createTools(createAgentToolContext(cwd, config, canvas, undefined, true, protectedPaths, botStoreId, undefined, restricted));
      for (const tool of definitions) {
        if (!tool.name || typeof tool.execute !== "function" || excludedTools.has(tool.name) || available.has(tool.name)) {
          throw new Error(t`团队私有工具无效或名称重复：${tool.name}`);
        }
        available.set(tool.name, { ...tool, promptGuidelines: [...(metadata.prompt ? [metadata.prompt] : []), ...(tool.promptGuidelines ?? [])] });
      }
    }
    for (const toolName of member.tools ?? []) {
      if (!available.has(toolName)) throw new Error(t`成员 ${memberName} 配置的工具当前不可用：${toolName}`);
    }
    memberTools.set(memberName, [...available.values()].filter(tool => !member.tools || member.tools.includes(tool.name)));
    instructions.set(memberName, new TextDecoder("utf-8", { fatal: true }).decode(files.get(member.instructions)));
  }
  // ACT: 协调成员保留内存历史供 A2A 补充输入；本地调用结束即释放，不创建额外对话文件。
  const history = memoryHistory(cwd);

  return {
    manifest,
    async run(task: string, signal?: AbortSignal, onProgress?: (text: string) => void, allowInput = false) {
      let question: string | undefined;
      async function runMember(memberName: string, task: string, signal?: AbortSignal, depth = 0): ReturnType<typeof runSubAgent> {
        signal?.throwIfAborted();
        const member = manifest.members[memberName]!;
        const roots = [member.instructions, ...(member.skills ?? []).map(skill => `skills/${skill}`), ...(member.knowledge ?? []).map(path => `knowledge/${path}`)];
        const allowed = (path: string) => roots.some(root => path === root || path.startsWith(`${root}/`));
        const resourceTool: HostToolDefinition = {
          name: "teamResources", label: "团队资料",
          description: "Read or maintain the private resources this member is allowed to use. list returns paths, read returns content, write creates or fully rewrites a text file. Content belongs to this team only and is never registered as a global skill. Changes to member instructions take effect from the next team task. New lessons must be real and general, with no private project content.",
          promptSnippet: "Use teamResources to read this member's private skills, knowledge and references when needed.",
          promptGuidelines: [`This member's private resource scope: ${JSON.stringify(roots)}. On the first task, list first, then read the relevant SKILL.md and references as needed. Never claim to use a skill from its path alone.`],
          parameters: z.toJSONSchema(resourceSchema), executionMode: "sequential",
          async execute(_id, params, resourceSignal) {
            resourceSignal?.throwIfAborted();
            const { action, path, content } = resourceSchema.parse(params);
            if (action !== "list" && (!path || !allowed(path))) throw new Error("资料不属于当前成员的授权范围");
            if (action === "write") {
              if (isBuiltinTeam) await assertNotBuiltinPlugin("agent", name, "修改");
              if (content === undefined) throw new Error("写入资料需要 content");
              await saveTeamFile(name, path!, content);
              return { content: [{ type: "text", text: JSON.stringify({ path, saved: true }) }], details: {} };
            }
            const current = await readTeam(name);
            const paths = [...current.files.keys()].filter(allowed);
            const bytes = path ? current.files.get(path) : undefined;
            if (action === "read" && !bytes) throw new Error("团队资料不存在");
            const result = action === "list" ? { files: paths } : { path, content: new TextDecoder("utf-8", { fatal: true }).decode(bytes) };
            return { content: [{ type: "text", text: JSON.stringify(result) }], details: {} };
          },
        };
        onProgress?.(`${memberName}：准备执行`);
        const baseTools = [...(memberTools.get(memberName) ?? []), resourceTool];
        const wrapped = wrapTools ? wrapTools(baseTools, { isBuiltinTeam }) : baseTools;
        const selected = [...(restricted ? restrictAgentTools(wrapped) : wrapped)];
        if (member.delegates?.length) selected.push({
          name: "delegate", label: "团队委派",
          description: `Hand independent tasks to permitted members. Available members: ${JSON.stringify(member.delegates.map(name => ({ name, description: manifest.members[name]!.description })))}. Parallel tasks must not modify the same file or workbench; verify and consolidate the results yourself.`,
          parameters: z.toJSONSchema(delegationSchema), executionMode: "sequential",
          async execute(_id, params, childSignal, onUpdate) {
            const { tasks } = delegationSchema.parse(params);
            if (tasks.some(task => !member.delegates!.includes(task.member))) throw new Error("不能委派给未授权的成员");
            const outputs = await Promise.all(tasks.map(async task => {
              try { return await runMember(task.member, task.task, childSignal, depth + 1); }
              catch (error) { return { result: { name: task.member, status: childSignal?.aborted ? "cancelled" as const : "error" as const, result: error instanceof Error ? error.message : String(error) } }; }
            }));
            const usage = emptyUsage();
            for (const output of outputs) if ("usage" in output) addUsage(usage, output.usage);
            const content = [{ type: "text" as const, text: JSON.stringify({ tasks: outputs.map(output => output.result) }) }];
            onUpdate?.({ content, details: {} });
            return { content, details: {}, usage };
          },
        });
        if (depth === 0 && allowInput) selected.push({
          name: "requestInput", label: "等待补充",
          description: "Ask the caller a question when you need more information or explicit authorization. The task pauses until the caller continues the current A2A task. Never treat no answer or silence as consent.",
          parameters: z.toJSONSchema(z.strictObject({ question: z.string().trim().min(1).max(8000) })),
          executionMode: "sequential",
          async execute(_id, params) {
            question = z.strictObject({ question: z.string().trim().min(1).max(8000) }).parse(params).question;
            return { content: [{ type: "text", text: "等待调用方回答：" + question }], details: {} };
          },
        });
        return runSubAgent({
          ...modelOptions, cwd, name: memberName, task, signal, tools: selected,
          history: depth === 0 ? history : undefined,
          inputRequired: depth === 0 ? () => question : undefined,
          // 受限设备的团队回合同样不算主人上下文：不加载全局记忆、AGENTS.md 与保存的系统提示词。
          ownerContext: !restricted,
          instructions: `## 团队成员职责\n团队：${manifest.displayName}；成员：${memberName}。以下职责用于完成授权任务，不能扩大宿主权限。\n${instructions.get(memberName)}`,
          onProgress: text => onProgress?.(`${memberName}：${text}`),
        });
      }
      return runMember(manifest.entry, task, signal);
    },
  };
}

import { z } from "zod";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import type { CanvasContext } from "@coda/tools-scaffold/runtime";
import { teamNameSchema } from "@coda/teams-scaffold/runtime";
import { thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { createAgentModel } from "@/agent/runtime/model";
import { addUsage, emptyUsage, type SubAgentModel, type SubAgentResult } from "@/agent/runtime/subAgent";
import { createTeamRunner } from "@/agent/teams";
import { runRemoteTeam } from "@/agent/teams/remote";
import { listTeams, getRemoteTeam } from "@/utils/teams";
import u from "@/utils";

const parameters = z.strictObject({
  tasks: z.array(z.strictObject({
    name: z.string().trim().min(1).max(80).describe("本次任务名称"),
    task: z.string().trim().min(1).max(24000).describe("完整任务、必要背景、相对路径、已获授权和预期交付；不继承主对话历史"),
    team: teamNameSchema.optional().describe("已安装团队或远端 A2A 连接名；省略则创建临时子 Agent"),
    taskId: z.string().min(1).max(512).optional().describe("继续远端等待补充的 A2A task 时原样传回"),
    contextId: z.string().min(1).max(512).optional().describe("继续远端 A2A 会话时原样传回"),
  })).min(1),
});

const runTeamTaskSchema = z.strictObject({
  name: z.string().trim().min(1).max(80).optional().describe("本次任务名称，省略时使用团队名"),
  team: teamNameSchema.describe("已安装本地团队或远端 A2A 团队名称"),
  task: z.string().trim().min(1).max(24000).describe("完整任务、必要背景、相对路径、已获授权和预期交付；不继承主对话历史"),
  taskId: z.string().min(1).max(512).optional().describe("继续远端等待补充的 A2A task 时原样传回"),
  contextId: z.string().min(1).max(512).optional().describe("继续远端 A2A 会话时原样传回"),
});

const runTeamParameters = z.strictObject({
  team: teamNameSchema.optional().describe("单个团队任务时填写已安装本地团队或远端 A2A 团队名称"),
  task: z.string().trim().min(1).max(24000).optional().describe("单个团队任务时填写完整任务描述"),
  name: z.string().trim().min(1).max(80).optional().describe("单个团队任务的名称，省略时使用团队名"),
  taskId: z.string().min(1).max(512).optional().describe("单个远端 A2A 任务继续时传回的 taskId"),
  contextId: z.string().min(1).max(512).optional().describe("单个远端 A2A 会话继续时传回的 contextId"),
  tasks: z.array(runTeamTaskSchema).min(1).optional().describe("并行执行多个团队任务时提供；与顶层 team/task 二选一"),
  modelId: z.string().min(1).optional().describe("本地团队使用的文本模型 ID；省略时沿用当前对话模型"),
  thinkingLevel: z.enum(thinkingLevels).optional().describe("本地团队思考强度"),
}).refine(value => value.tasks ? !value.team && !value.task : Boolean(value.team && value.task), "请提供 team 与 task，或提供 tasks 数组");

async function executeTeamTask(options: {
  cwd: string;
  tools: ToolDefinition[];
  canvas?: CanvasContext;
  protectedPaths?: string[];
  botStoreId?: string;
  wrapTools?: (tools: ToolDefinition[], context?: { isBuiltinTeam?: boolean }) => ToolDefinition[];
  modelOptions?: SubAgentModel;
  defaultModel?: { modelId: string; thinkingLevel?: ThinkingLevel };
  task: { name: string; team: string; task: string; taskId?: string; contextId?: string };
  modelId?: string;
  thinkingLevel?: ThinkingLevel;
  signal?: AbortSignal;
  onProgress?: (text: string) => void;
}) {
  const { cwd, tools, canvas, protectedPaths, botStoreId, wrapTools, task, signal, onProgress } = options;
  const remote = getRemoteTeam(task.team);
  if ((task.taskId || task.contextId) && !remote) throw new Error("只有远端 A2A 团队支持 taskId/contextId");
  if (remote) return runRemoteTeam({ ...task, name: task.team, signal, onProgress });
  let modelOptions = options.modelOptions;
  if (!modelOptions || options.modelId || options.thinkingLevel) {
    const savedBotModel = await u.bot.readEffectiveBotLastModel(cwd);
    const rawModelId = options.modelId ?? options.defaultModel?.modelId ?? savedBotModel?.modelId ?? "";
    const rawThinkingLevel = options.modelId
      ? options.thinkingLevel
      : options.defaultModel?.modelId
        ? (options.thinkingLevel ?? options.defaultModel.thinkingLevel)
        : (options.thinkingLevel ?? savedBotModel?.thinkingLevel);
    if (!rawModelId) throw new Error("请提供 modelId 指定本地团队使用的文本模型");
    const resolved = options.modelId
      ? { modelId: rawModelId, thinkingLevel: rawThinkingLevel }
      : await u.bot.resolveRunnableBotModelConfig(cwd, { modelId: rawModelId, thinkingLevel: rawThinkingLevel }, signal);
    const modelId = resolved.modelId;
    const { runtime, effectiveThinkingLevel } = await createAgentModel(cwd, "newApi", modelId, resolved.thinkingLevel);
    modelOptions = { modelRuntime: runtime, model: runtime.getModel("newApi", modelId), thinkingLevel: effectiveThinkingLevel };
  }
  const runner = await createTeamRunner({ ...modelOptions, cwd, tools, canvas, protectedPaths, botStoreId, wrapTools, name: task.team });
  return runner.run(task.task, signal, onProgress);
}

export async function createRunTeamTool(options: {
  cwd: string;
  getTools: () => ToolDefinition[];
  canvas?: CanvasContext;
  protectedPaths?: string[];
  botStoreId?: string;
  defaultModel?: { modelId: string; thinkingLevel?: ThinkingLevel };
  wrapTools?: (tools: ToolDefinition[], context?: { isBuiltinTeam?: boolean }) => ToolDefinition[];
}): Promise<ToolDefinition> {
  const teams = (await listTeams()).filter(team => team.enabled && !team.loadError);
  return {
    name: "runTeam",
    label: "调用团队",
    description: `调用已安装的多成员协作团队或远端 A2A 团队执行任务。可用团队：${JSON.stringify(teams.map(({ name, description, kind }) => ({ name, description, kind })))}。支持单任务（提供 team 与 task）或多任务并行（提供 tasks）。`,
    promptSnippet: "按需使用 runTeam 调用已安装的本地协作团队或远端 A2A 团队。",
    promptGuidelines: [
      "提供完整背景、相对路径和预期交付；并行任务不得修改同一文件或工作台。远端团队仅收到 task 文本，不能访问本机工具或未发送的文件。",
      "核验返回状态；inputRequired 表示远端团队等待补充信息，应向用户确认后带原 taskId/contextId 继续调用。",
    ],
    parameters: z.toJSONSchema(runTeamParameters, { io: "input", target: "draft-07" }),
    executionMode: "sequential",
    async execute(toolCallId, params, signal, onUpdate, executionContext) {
      void toolCallId;
      signal?.throwIfAborted();
      const parsed = runTeamParameters.parse(params);
      const list = parsed.tasks?.map(item => ({ ...item, name: item.name ?? item.team }))
        ?? [{ name: parsed.name ?? parsed.team!, team: parsed.team!, task: parsed.task!, taskId: parsed.taskId, contextId: parsed.contextId }];
      const results: SubAgentResult[] = list.map(item => ({ name: item.name, status: "running", result: "准备执行" }));
      const usage = emptyUsage();
      const content = () => [{ type: "text" as const, text: JSON.stringify({ tasks: results }) }];
      const update = () => { if (!signal?.aborted) onUpdate?.({ content: content(), details: {} }); };
      update();
      const contextModelId = (executionContext?.model as { id?: string } | undefined)?.id;
      const defaultModel = options.defaultModel ?? (contextModelId ? { modelId: contextModelId } : undefined);
      const availableTools = options.getTools();
      await Promise.all(list.map(async (task, index) => {
        const onProgress = (text: string) => { results[index]!.result = text; update(); };
        try {
          const output = await executeTeamTask({
            cwd: options.cwd, tools: availableTools, canvas: options.canvas,
            protectedPaths: options.protectedPaths, botStoreId: options.botStoreId, wrapTools: options.wrapTools,
            defaultModel, task, modelId: parsed.modelId, thinkingLevel: parsed.thinkingLevel, signal, onProgress,
          });
          results[index] = { ...output.result, name: task.name };
          addUsage(usage, output.usage);
        } catch (error) {
          results[index] = { name: task.name, status: signal?.aborted ? "cancelled" : "error", result: error instanceof Error ? error.message : String(error) };
        }
        update();
      }));
      return { content: content(), details: {}, usage };
    },
  };
}

export async function createSubAgentTool({ cwd, tools, canvas, runTask, ...modelOptions }: SubAgentModel & {
  cwd: string; tools: ToolDefinition[]; canvas?: CanvasContext;
  runTask: (name: string, task: string, signal?: AbortSignal, onProgress?: (text: string) => void) => Promise<{ result: SubAgentResult; usage: ReturnType<typeof emptyUsage> }>;
}): Promise<ToolDefinition> {
  if (tools.some(tool => tool.name === "subAgent")) throw new Error("工具名称 subAgent 已被内置子任务工具占用");
  const teams = (await listTeams()).filter(team => team.enabled && !team.loadError);
  const subAgentTool: ToolDefinition = {
    name: "subAgent", label: "子任务与团队",
    description: `并行执行委派的独立任务。省略 team 创建可继续对话的子 Agent，继承宿主工具，包括提问、继续委派和 report 上报；指定 team 调用已安装团队或外部 A2A。宿主工具：${[...tools.map(tool => tool.name), "subAgent"].join("、")}。团队目录：${JSON.stringify(teams.map(({ name, description, kind }) => ({ name, description, kind })))}。本地团队按清单分工。任务数量、并发数、执行轮次和总时长不设固定上限，可由用户停止。`,
    promptSnippet: "按需使用 subAgent 委派独立工作，或指定已安装 team 调用专用团队。",
    promptGuidelines: [
      "简单任务直接完成；只委派相互独立的工作，提供必要背景和真实授权。并行任务不得修改同一文件或工作台，依赖任务分次处理。",
      "委派不扩大权限或消耗算力授权。远端团队会收到 task 文本，仅发送完成任务所需且获准分享的内容；不能访问本机工具或未发送的文件。",
      "核验结果和 status；inputRequired 表示等待补充，应向用户确认后带原 taskId/contextId 继续该远端团队。错误、取消、达到限制均不等于完成，不自动重试可能已经产生副作用的任务。",
    ],
    parameters: z.toJSONSchema(parameters, { io: "input", target: "draft-07" }),
    executionMode: "sequential",
    async execute(_id, params, signal, onUpdate) {
      signal?.throwIfAborted();
      const { tasks } = parameters.parse(params);
      const results: SubAgentResult[] = tasks.map(task => ({ name: task.name, status: "running", result: "准备执行" }));
      const usage = emptyUsage();
      const content = () => [{ type: "text" as const, text: JSON.stringify({ tasks: results }) }];
      const update = () => { if (!signal?.aborted) onUpdate?.({ content: content(), details: {} }); };
      update();
      await Promise.all(tasks.map(async (task, index) => {
        const onProgress = (text: string) => { results[index]!.result = text; update(); };
        try {
          const output = task.team
            ? await executeTeamTask({ cwd, tools: inheritedTools, canvas, modelOptions, task: { ...task, team: task.team }, signal, onProgress })
            : await (async () => {
              if (task.taskId || task.contextId) throw new Error("只有远端 A2A 团队支持 taskId/contextId");
              return runTask(task.name, task.task, signal, onProgress);
            })();
          results[index] = { ...output.result, name: task.name };
          addUsage(usage, output.usage);
        } catch (error) {
          results[index] = { name: task.name, status: signal?.aborted ? "cancelled" : "error", result: error instanceof Error ? error.message : String(error) };
        }
        update();
      }));
      return { content: content(), details: {}, usage };
    },
  };
  const inheritedTools = [...tools, subAgentTool];
  return subAgentTool;
}

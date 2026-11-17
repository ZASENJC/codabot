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
    name: z.string().trim().min(1).max(80).describe("Task name"),
    task: z.string().trim().min(1).max(24000).describe("Full task, needed context, relative paths, granted authorizations and expected deliverables; the main conversation history is not inherited"),
    team: teamNameSchema.optional().describe("Installed team or remote A2A connection name; omit to create a temporary sub-agent"),
    taskId: z.string().min(1).max(512).optional().describe("Pass back unchanged to continue a remote A2A task awaiting input"),
    contextId: z.string().min(1).max(512).optional().describe("Pass back unchanged to continue a remote A2A conversation"),
  })).min(1),
});

const runTeamTaskSchema = z.strictObject({
  name: z.string().trim().min(1).max(80).optional().describe("Task name; defaults to the team name"),
  team: teamNameSchema.describe("Installed local team or remote A2A team name"),
  task: z.string().trim().min(1).max(24000).describe("Full task, needed context, relative paths, granted authorizations and expected deliverables; the main conversation history is not inherited"),
  taskId: z.string().min(1).max(512).optional().describe("Pass back unchanged to continue a remote A2A task awaiting input"),
  contextId: z.string().min(1).max(512).optional().describe("Pass back unchanged to continue a remote A2A conversation"),
});

const runTeamParameters = z.strictObject({
  team: teamNameSchema.optional().describe("For a single team task: installed local team or remote A2A team name"),
  task: z.string().trim().min(1).max(24000).optional().describe("For a single team task: full task description"),
  name: z.string().trim().min(1).max(80).optional().describe("Single team task name; defaults to the team name"),
  taskId: z.string().min(1).max(512).optional().describe("taskId to pass back when continuing a single remote A2A task"),
  contextId: z.string().min(1).max(512).optional().describe("contextId to pass back when continuing a single remote A2A conversation"),
  tasks: z.array(runTeamTaskSchema).min(1).optional().describe("Multiple team tasks to run in parallel; use either this or top-level team/task"),
  modelId: z.string().min(1).optional().describe("Text model ID for local teams; defaults to the current conversation model"),
  thinkingLevel: z.enum(thinkingLevels).optional().describe("Thinking level for local teams"),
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
    description: `Run a task with an installed multi-member team or a remote A2A team. Available teams: ${JSON.stringify(teams.map(({ name, description, kind }) => ({ name, description, kind })))}. Pass team and task for one task, or tasks to run several in parallel.`,
    promptSnippet: "Use runTeam to call an installed local team or remote A2A team when needed.",
    promptGuidelines: [
      "Give full context, relative paths and expected deliverables. Parallel tasks must not modify the same file or workbench. Remote teams receive only the task text and cannot access local tools or unsent files.",
      "Check the returned status. inputRequired means the remote team needs more input: confirm with the user, then call again with the original taskId/contextId.",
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
    description: `Run delegated independent tasks in parallel. Omit team to create a sub-agent that can continue the conversation and inherits the host tools, including asking questions, further delegation and report; set team to call an installed team or external A2A. Host tools: ${[...tools.map(tool => tool.name), "subAgent"].join(", ")}. Teams: ${JSON.stringify(teams.map(({ name, description, kind }) => ({ name, description, kind })))}. Local teams split work per their manifest. No fixed limit on task count, concurrency, turns or total duration; the user can stop them.`,
    promptSnippet: "Use subAgent to delegate independent work, or set team to call an installed team.",
    promptGuidelines: [
      "Do simple tasks yourself. Delegate only independent work, with the needed context and the actual authorizations granted. Parallel tasks must not modify the same file or workbench; run dependent tasks in separate calls.",
      "Delegation never widens permissions or compute-spending authorization. Remote teams receive the task text: send only what the task needs and what may be shared. They cannot access local tools or unsent files.",
      "Check results and status. inputRequired means more input is needed: confirm with the user, then continue that remote team with the original taskId/contextId. Errors, cancellation and hitting limits do not mean done; never auto-retry a task that may already have had side effects.",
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

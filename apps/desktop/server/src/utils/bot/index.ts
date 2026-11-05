import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { mkdir, realpath, writeAtomic } from "@coda/file";
import type { QuestionContext } from "@coda/tools-scaffold/runtime";
import type { AgentEvent } from "@coda/contracts/agent/types";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { parseProjectManifest } from "@coda/contracts/projectManifest";
import { appOwner, buildBotSystemPrompt, formatRelayMessage, toolsForSender } from "@coda/bot";
import { runAgentForReply, type AgentProfile, type AgentRelay } from "@/agent";
import { createAgentTools } from "@/agent/tools";
import { botHomeDirectory } from "@/utils/workspace";
import { readDocument } from "@/utils/personalization";
import { createHarnessTools, type HarnessToolOptions } from "@/utils/bot/harness";
import { createWorkbenchTool, type WorkbenchBridge } from "@/utils/bot/workbench";
import { createCollabTools } from "@/utils/bot/collab";
import { reviewTools } from "@/utils/bot/review";
import { judgeOwnerIntent } from "@/utils/bot/intent";
import { listBots } from "@/utils/bot/bots";
import { createShellTool } from "@/utils/bot/shell";
import { createOtherMemoryTool } from "@/utils/bot/otherMemory";

export { listBots } from "@/utils/bot/bots";
export { generateBotIntro } from "@/utils/bot/intro";
export { ensureDefaultBot } from "@/utils/bot/defaultBot";
export { createWorkbenchBridge, finishWorkbenchCall } from "@/utils/bot/workbench";
export * from "@/utils/bot/registry";

// question 与 workbench 只有主人正在页面上对话时才有：转达与例行任务没有提问通道，也没有执行工作台调用的页面。
// intent 是主人本轮的原话（页面消息或例行任务内容），自动模式据此复核要授权的操作；bot 之间转达时沿用发起这件事的主人原话。
export type BotRunOptions = HarnessToolOptions & { modelId: string; thinkingLevel?: ThinkingLevel; question?: QuestionContext; workbench?: WorkbenchBridge; depth?: number; intent?: string };

// Coda 的工作区（~/Coda）：会话、登记与它做的文件都在这里，访问规则见 resolveWorkspace；不登记为最近项目。
// 清单只为复用会话与模型运行时（离线桌面身份，不绑定账号），首次使用时创建，不覆盖已有清单。
export async function botHome() {
  const directory = botHomeDirectory();
  await mkdir(directory, { recursive: true });
  const manifest = parseProjectManifest({
    formatVersion: 1, projectId: randomUUID(), origin: "desktop", siteId: null, userId: null, canvas: "工作台1.json", assets: [],
  });
  await writeAtomic(join(directory, ".coda.json"), `${JSON.stringify(manifest, null, 2)}\n`, { exclusive: true, mode: 0o644 })
    .catch((error: NodeJS.ErrnoException) => { if (error.code !== "EEXIST") throw error; });
  return realpath(directory);
}

export async function findBot(home: string, file: string) {
  const bots = await listBots(home);
  const bot = bots.find(item => item.file === file);
  if (!bot) throw Object.assign(new Error("Coda 不存在，请刷新列表"), { status: 404 });
  return { bot, bots };
}

// 应用内对话固定是本机主人；人设为空时使用核心内置人设。会话名称是 bot 的身份，群聊另带成员。
// bot 直接用已启用的插件工具在自己的工作区干活（会话、清单与登记只读），每次调用都经自动审查。
export async function createBotProfile(home: string, file: string, options: BotRunOptions): Promise<AgentProfile> {
  const internal = [join(home, ".agent"), join(home, ".coda.json"), join(home, "bots.json")];
  const [{ bot, bots }, persona, plugins] = await Promise.all([
    findBot(home, file), readDocument("persona"), createAgentTools(home, undefined, options.question, false, internal),
  ]);
  const members = bot.members && bots.filter(item => bot.members!.includes(item.file)).map(item => item.name);
  const depth = options.depth ?? 0;
  const tools = [
    ...plugins,
    createShellTool(home),
    createOtherMemoryTool(),
    ...createHarnessTools(options),
    ...(options.workbench ? [createWorkbenchTool({ resolveDirectory: options.resolveDirectory, bridge: options.workbench })] : []),
    ...createCollabTools({
      home, self: bot, modelId: options.modelId, depth,
      runBot: (target, relay, signal, onEvent) => runBotTurn(home, target, relay, { ...options, question: undefined, workbench: undefined, depth: depth + 1, signal }, onEvent),
    }),
  ];
  return {
    systemPrompt: buildBotSystemPrompt({ persona: persona.content, sender: appOwner, identity: { name: bot.name, members, isDefault: bot.isDefault } }),
    tools: reviewTools(toolsForSender(tools, appOwner), options.question, {
      words: [options.intent ?? ""].filter(Boolean),
      judge: (words, call, signal) => judgeOwnerIntent(home, options.modelId, words, call, signal),
    }),
  };
}

// 不经页面运行一轮：其他 bot 转达、群聊主持交接或例行任务触发；会话正忙时由 run 拒绝（409）。
export async function runBotTurn(
  home: string, file: string, relay: AgentRelay & { monitor?: boolean },
  options: BotRunOptions & { signal?: AbortSignal }, onEvent?: (event: AgentEvent) => void,
) {
  const { monitor, ...source } = relay;
  const profile = await createBotProfile(home, file, { ...options, intent: source.kind === "timer" ? source.content : options.intent });
  return runAgentForReply({
    prompt: formatRelayMessage({ kind: source.kind, name: source.name, monitor }, source.content), relay: source, profile,
    cwd: home, providerId: "newApi", modelId: options.modelId, thinkingLevel: options.thinkingLevel, sessionFile: file, signal: options.signal,
  }, onEvent);
}

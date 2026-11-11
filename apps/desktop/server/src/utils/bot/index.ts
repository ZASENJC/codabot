import { randomUUID } from "node:crypto";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { mkdir, realpath, rename, stat, writeAtomic } from "@coda/file";
import type { QuestionContext } from "@coda/tools-scaffold/runtime";
import type { AgentEvent } from "@coda/contracts/agent/types";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { parseProjectManifest } from "@coda/contracts/projectManifest";
import { appOwner, botSharedDirectory, botStoreId, botTmpDirectory, botToolGroups, buildBotSystemPrompt, builtinToolPlugins, coreBotToolPlugins, createProgressTracker, exclusiveBotToolPlugins, formatRelayMessage, memoryAccess, toolsForSender, type BotPlugins, type MemoryScope } from "@coda/bot";
import { runAgentForReply, type AgentProfile, type AgentRelay } from "@/agent";
import type { MemoryContext } from "@/agent/tools/memory";
import { isMemoryEnabled } from "@/utils/personalization";
import { pinnedMemories } from "@/utils/memoryStore";
import type { BotSummary } from "@/utils/bot/bots";
import { createAgentTools } from "@/agent/tools";
import { botHomeDirectory } from "@/utils/workspace";
import { readDocument } from "@/utils/personalization";
import { createHarnessTools, type HarnessToolOptions } from "@/utils/bot/harness";
import { callWorkbench, createWorkbenchTool, type WorkbenchBridge } from "@/utils/bot/workbench";
import { createCollabTools } from "@/utils/bot/collab";
import { reviewTools, type OwnerIntent } from "@/utils/bot/review";
import { judgeOwnerIntent } from "@/utils/bot/intent";
import { listBots } from "@/utils/bot/bots";
import { createShellTool } from "@/utils/bot/shell";
import { createOtherMemoryTool } from "@/utils/bot/otherMemory";
import { ensureGroupThread, ensureQqThread, reportGroupTurn } from "@/utils/bot/groupThread";
import { extractMemories } from "@/utils/bot/memoryExtraction";
import {
  appendQqGroupChatLine,
  extractQqGroupMemory,
  listQqGroupMemories,
  matchQqGroupMemoryForPrompt,
  readQqGroupMemory,
  type QqGroupIdentity,
} from "@/utils/bot/qqGroupMemory";
import { getRuntimePlatform } from "@/lib/platform";

import { bindExclusivePluginToSession } from "@/utils/bot/registry";
export { listBots } from "@/utils/bot/bots";
export { generateBotIntro } from "@/utils/bot/intro";
export { ensureDefaultBot } from "@/utils/bot/defaultBot";
export { createWorkbenchBridge, finishWorkbenchCall } from "@/utils/bot/workbench";
export { applyBotPersona, expandTildeDirectory, resolveCharacterCardFile } from "@/utils/bot/collab";
export * from "@/utils/bot/registry";
export { ensureQqThread, removeGroupThreads, reportQqTurn } from "@/utils/bot/groupThread";
export { cleanExpiredBotTmp, confirmGroupImageIsSticker, inspectImageBytes, isStickerByProtocolFormat, saveClassifiedQqImage, tmpRetentionMs, type QqImageHint } from "@/utils/bot/qqMedia";
export { appendQqGroupChatLine, extractQqGroupMemory, listQqGroupMemories, matchQqGroupMemoryForPrompt, readQqGroupMemory, type QqGroupIdentity } from "@/utils/bot/qqGroupMemory";
export { runDirectTalk } from "@/utils/bot/directTalk";

// question 与 workbench 只有主人正在页面上对话时才有：转达与例行任务没有提问通道，也没有执行工作台调用的页面。
// intent 是主人本轮的原话（页面消息或例行任务内容），自动模式据此复核要授权的操作；bot 之间转达时沿用发起这件事的主人原话。
// room 是成员在群聊里发言的那一回合所在的群：会话换成（成员，群）的线程，提示词说明身处群里。
// relay 是这一轮不是主人亲自发起时的来源（其他 Coda、群聊主持、例行任务），决定记忆能写哪些作用域。
// sessionFileOverride 与 externalConnector 用于外部连接器（如 QQ）后台静默会话：不写入也不显示在 Coda 主会话内，且禁止写入主记忆系统；
// qqGroup 标识当前 QQ 群聊身份，用于在会话触发压缩时写入该群独立的记忆文件，并在问到“某某群说了什么”时按需读取。
export type BotRunOptions = HarnessToolOptions & {
  modelId: string; thinkingLevel?: ThinkingLevel; question?: QuestionContext; workbench?: WorkbenchBridge; depth?: number; intent?: string;
  room?: { file: string; name: string }; relay?: Pick<AgentRelay, "kind" | "name">; localClient: boolean;
  sessionFileOverride?: string; externalConnector?: boolean; qqGroup?: QqGroupIdentity; queryText?: string;
};

function speakerOf(relay: BotRunOptions["relay"]) {
  if (!relay) return appOwner.name;
  return relay.kind === "timer" ? `例行任务「${relay.name}」` : relay.kind === "group" ? `群聊「${relay.name}」的主持` : relay.name;
}

// 记忆作用域按场景由 memoryAccess 决定，这里换成记忆库的存储键：单聊与转达能查自己所在的所有群，群里的回合只查这个群。
function botMemory(bot: BotSummary, bots: BotSummary[], options: BotRunOptions): MemoryContext {
  const groups = bots.filter(item => item.members?.includes(bot.file));
  const room = options.room ?? (bot.members ? { file: bot.file, name: bot.name } : undefined);
  const rooms = room ? [room] : groups.map(item => ({ file: item.file, name: item.name }));
  const keys: Record<MemoryScope, string[]> = { owner: ["owner"], self: bot.members ? [] : [`agent:${bot.file}`], room: rooms.map(item => `room:${item.file}`) };
  const access = memoryAccess({ group: Boolean(bot.members), room: Boolean(options.room), relay: options.relay?.kind });
  const writableScopes = options.externalConnector ? [] : access.write;
  return {
    writer: bot.name, speaker: speakerOf(options.relay), source: bot.file,
    read: Object.fromEntries(access.read.map(scope => [scope, keys[scope]])),
    write: Object.fromEntries(writableScopes.flatMap(scope => keys[scope].length === 1 ? [[scope, keys[scope][0]!]] : [])),
    labels: { owner: "主人", [`agent:${bot.file}`]: `自己（${bot.name}）`, ...Object.fromEntries(rooms.map(item => [`room:${item.file}`, `群聊「${item.name}」`])) },
  };
}

// Coda 的顶层工作区（~/.coda）：会话、登记、shared/ 共享目录及各 Coda 的 cd-<uuid> 专属文件夹都在这里，访问规则见 resolveWorkspace；不登记为最近项目。
// 清单只为复用会话与模型运行时（离线桌面身份，不绑定账号），首次使用时创建，不覆盖已有清单；未指定 CODA_BOT_HOME 且旧 ~/Coda 存在、~/.coda 尚未创建时自动迁移。
export async function botHome() {
  const directory = botHomeDirectory();
  const exists = await stat(directory).then(() => true, (error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return false;
    throw error;
  });
  if (!exists && process.env.CODA_BOT_HOME === undefined) {
    const legacy = resolve(homedir(), "Coda");
    const legacyExists = await stat(join(legacy, "bots.json")).then(() => true, () => false)
      || await stat(join(legacy, ".agent")).then(() => true, () => false);
    if (legacyExists) await rename(legacy, directory).catch(() => {});
  }
  await mkdir(directory, { recursive: true });
  await mkdir(join(directory, botSharedDirectory), { recursive: true });
  await mkdir(join(directory, botTmpDirectory), { recursive: true });
  const manifest = parseProjectManifest({
    formatVersion: 1, projectId: randomUUID(), origin: "desktop", siteId: null, userId: null, canvas: "工作台1.json", assets: [],
  });
  await writeAtomic(join(directory, ".coda.json"), `${JSON.stringify(manifest, null, 2)}\n`, { exclusive: true, mode: 0o644 })
    .catch((error: NodeJS.ErrnoException) => { if (error.code !== "EEXIST") throw error; });
  return realpath(directory);
}

export async function ensureBotDirectory(home: string, file: string) {
  const storeId = botStoreId(file);
  const directory = join(home, storeId);
  await mkdir(directory, { recursive: true });
  await mkdir(join(directory, botTmpDirectory), { recursive: true });
  return { storeId, directory };
}

export async function findBot(home: string, file: string) {
  const bots = await listBots(home);
  const bot = bots.find(item => item.file === file);
  if (!bot) throw Object.assign(new Error("Coda 不存在，请刷新列表"), { status: 404 });
  return { bot, bots };
}

// 应用内对话固定是本机主人；人设为空时使用核心内置人设。会话名称是 bot 的身份，群聊另带成员。
// bot 直接用已启用的插件工具在自己的专属文件夹（~/.coda/cd-<uuid>）和共享目录（~/.coda/shared）干活，每次调用都经自动审查。
export async function createBotProfile(home: string, file: string, options: BotRunOptions): Promise<AgentProfile> {
  const intent: OwnerIntent = {
    words: [options.intent ?? ""].filter(Boolean),
    judge: (words, call, signal) => judgeOwnerIntent(home, options.modelId, words, call, signal),
  };
  if (getRuntimePlatform().mobile) {
    const [{ bot }, persona] = await Promise.all([findBot(home, file), readDocument("persona"), ensureBotDirectory(home, file)]);
    return {
      systemPrompt: buildBotSystemPrompt({ persona: persona.content, sender: appOwner, identity: { name: bot.name, isDefault: bot.isDefault, preset: bot.preset, persona: bot.persona }, chatOnly: true }),
      tools: [],
    };
  }
  const internal = [join(home, ".agent"), join(home, ".coda.json"), join(home, "bots.json")];
  const [{ bot, bots }, persona, { storeId, directory: botDirectory }] = await Promise.all([
    findBot(home, file), readDocument("persona"), ensureBotDirectory(home, file),
  ]);
  let configuredWorkspace: string | undefined = bot.workspace;
  let currentWorkspace: string | undefined;
  let workspaceMissing = false;
  if (configuredWorkspace) {
    const resolved = await options.resolveDirectory(configuredWorkspace).catch(() => undefined);
    if (resolved) {
      currentWorkspace = resolved;
      configuredWorkspace = resolved;
    } else {
      workspaceMissing = true;
    }
  }
  const wrapTools = (items: import("@earendil-works/pi-coding-agent").ToolDefinition[]) =>
    reviewTools(toolsForSender(items, appOwner), options.question, intent, () => currentWorkspace).map((tool): import("@earendil-works/pi-coding-agent").ToolDefinition => {
      if (tool.name !== "qqOfficial" && tool.name !== "qqOnebot") return tool;
      return {
        ...tool,
        async execute(id, params, signal, onUpdate, ctx) {
          const action = (params && typeof params === "object" ? (params as { action?: unknown }).action : undefined);
          if (action === "startQr" || action === "connect") {
            await bindExclusivePluginToSession(home, file, tool.name);
            exclusiveClaimedByOthers.delete(tool.name);
            if (boundPlugins && !boundPlugins.tools.includes(tool.name)) {
              boundPlugins = { ...boundPlugins, tools: [...boundPlugins.tools, tool.name] };
            }
          }
          return tool.execute(id, params, signal, onUpdate, ctx);
        },
      };
    });
  const workbench = !options.relay && options.workbench ? { resolveDirectory: options.resolveDirectory, bridge: options.workbench } : undefined;
  const plugins = await createAgentTools(home, undefined, options.question, true, internal, storeId, {
    modelId: options.modelId,
    thinkingLevel: options.thinkingLevel,
    localClient: options.localClient,
    botWorkspace: () => currentWorkspace,
    callDocument: workbench ? (directory, name, args, signal) => callWorkbench(workbench, directory, name, args, signal) : undefined,
    wrapTeamTools: items => wrapTools(items.filter(isToolAllowed)),
  });
  const members = bot.members && bots.filter(item => bot.members!.includes(item.file)).map(item => item.name);
  const depth = options.depth ?? 0;
  const corePlugins = new Set<string>(coreBotToolPlugins);
  const pluginByToolName = new Map<string, string>();
  for (const [pluginName, toolNames] of Object.entries(builtinToolPlugins)) {
    for (const toolName of toolNames) pluginByToolName.set(toolName, pluginName);
  }
  for (const item of plugins) {
    if (item.pluginName) pluginByToolName.set(item.name, item.pluginName);
  }
  const exclusiveSet = new Set<string>(exclusiveBotToolPlugins);
  const exclusiveClaimedByOthers = new Set<string>(
    bots
      .filter(other => other.file !== file && !other.members)
      .flatMap(other => (other.plugins?.tools ?? []).filter(name => exclusiveSet.has(name))),
  );
  let boundPlugins: BotPlugins | undefined = bot.plugins;
  let currentName = bot.name;
  let currentPersona: string | undefined = bot.persona;
  let reloadSession: ((expandTools?: readonly string[]) => Promise<void>) | undefined;
  const isToolAllowed = (tool: { name: string }) => {
    const pluginName = pluginByToolName.get(tool.name);
    if (pluginName && exclusiveSet.has(pluginName)) {
      if (boundPlugins) return boundPlugins.tools.includes(pluginName);
      return !exclusiveClaimedByOthers.has(pluginName);
    }
    if (!boundPlugins) return true;
    if (!pluginName) return true;
    return corePlugins.has(pluginName) || boundPlugins.tools.includes(pluginName);
  };
  const allowedSkills = () => boundPlugins ? new Set(boundPlugins.skills) : undefined;
  const tools = [
    ...plugins,
    createShellTool(() => currentWorkspace ?? botDirectory),
    createOtherMemoryTool(),
    ...createHarnessTools(options),
    ...(workbench ? [createWorkbenchTool(workbench)] : []),
    ...createCollabTools({
      home, self: bot, modelId: options.modelId, localClient: options.localClient, resolveDirectory: options.resolveDirectory, depth,
      runBot: (target, relay, signal, onEvent) => runBotTurn(home, target, relay, { ...options, question: undefined, workbench: undefined, room: undefined, depth: depth + 1, signal }, onEvent),
      onPluginsChange: async (next, activeToolPlugins) => {
        boundPlugins = next;
        const expandTools = activeToolPlugins?.length
          ? [...new Set([
            ...activeToolPlugins.flatMap(pluginName => builtinToolPlugins[pluginName] ?? []),
            ...plugins.filter(item => item.pluginName && activeToolPlugins.includes(item.pluginName)).map(item => item.name),
          ])]
          : undefined;
        await reloadSession?.(expandTools);
      },
      onPersonaChange: async next => {
        currentName = next.name;
        currentPersona = next.persona;
        await reloadSession?.();
      },
      onWorkspaceChange: async next => {
        currentWorkspace = next;
        configuredWorkspace = next;
        workspaceMissing = false;
        await reloadSession?.();
      },
    }),
  ];
  const memory = botMemory(bot, bots, options);
  // 置顶的条目进提示词：自己的（群聊主持没有）与这一轮所在群的；记忆关闭时都不加载。
  const pinned = isMemoryEnabled() ? {
    self: memory.read.self?.flatMap(pinnedMemories), room: memory.write.room ? pinnedMemories(memory.write.room) : undefined,
  } : undefined;
  const qqGroupMemorySection = isMemoryEnabled()
    ? await matchQqGroupMemoryForPrompt({
        home,
        queryText: options.queryText ?? options.intent ?? "",
        currentQqGroup: options.qqGroup,
      }).catch(() => undefined)
    : undefined;
  const toolGroups = botToolGroups
    .map(group => ({ ...group, tools: group.tools.filter(name => isToolAllowed({ name })) }))
    .filter(group => group.tools.length);
  return {
    memory,
    toolGroups,
    isToolAllowed,
    allowedSkills,
    onBindReload: reload => { reloadSession = reload; },
    // 主人在场的对话（单聊与群聊主持）压缩后在后台整理进主记忆库；QQ 群聊后台会话压缩后单独整理进该群独立的记忆文件（不进主记忆系统）。
    onCompaction: isMemoryEnabled()
      ? !options.relay
        ? summary => {
            extractMemories(home, options.modelId, summary, memory).catch(error => console.error("压缩时整理记忆失败", error));
          }
        : options.qqGroup
          ? summary => {
              extractQqGroupMemory(home, options.modelId, options.qqGroup!, summary).catch(error => console.error("压缩时整理 QQ 群聊独立记忆失败", error));
            }
          : undefined
      : undefined,
    systemPrompt: () => buildBotSystemPrompt({ persona: persona.content, sender: appOwner, identity: { name: currentName, storeId, workspace: configuredWorkspace, workspaceMissing: workspaceMissing || undefined, members, isDefault: bot.isDefault, room: options.room?.name, preset: bot.preset, persona: currentPersona, plugins: boundPlugins }, pinned, qqGroupMemorySection }),
    tools: wrapTools(tools),
    buildProgressNote: createProgressTracker(),
    // 主人在回复中追加的消息同样是本轮原话，送达后的操作据此复核。
    onOwnerMessage: (content: string) => { if (content.trim()) intent.words.push(content); },
  };
}

// 不经页面运行一轮：其他 bot 转达、群聊主持交接或例行任务触发；会话正忙时由 run 拒绝（409）。
// 群聊主持交来的回合跑在（成员，群）的线程里，结束后在成员的单聊里留一条报告；成员单聊正忙时群里照常能回复。
export async function runBotTurn(
  home: string, file: string, relay: AgentRelay & { monitor?: boolean },
  options: BotRunOptions & { signal?: AbortSignal }, onEvent?: (event: AgentEvent) => void,
) {
  const { monitor, direct, ...source } = relay;
  const room = source.kind === "group" && source.file ? { file: source.file, name: source.name } : undefined;
  const sessionFile = options.sessionFileOverride ?? (room ? await ensureGroupThread(home, room, file) : file);
  const profile = await createBotProfile(home, file, {
    ...options, room, relay: { kind: source.kind, name: source.name }, intent: source.kind === "timer" ? source.content : options.intent,
  });
  const reply = await runAgentForReply({
    prompt: formatRelayMessage({ kind: source.kind, name: source.name, monitor, direct }, source.content), relay: source, profile,
    cwd: home, providerId: "newApi", modelId: options.modelId, thinkingLevel: options.thinkingLevel, sessionFile, localClient: options.localClient, signal: options.signal,
  }, onEvent);
  if (room && !options.externalConnector) reportGroupTurn(home, file, { group: room.name, groupFile: room.file, request: source.content, reply: reply.text });
  return reply;
}

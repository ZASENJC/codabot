import { randomUUID } from "node:crypto";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { mkdir, readFile, realpath, rename, stat, writeAtomic } from "@coda/file";
import { z } from "zod";
import type { QuestionContext } from "@coda/tools-scaffold/runtime";
import { SessionManager, type FileEntry, type ToolDefinition } from "@earendil-works/pi-coding-agent";
import type { AgentEvent } from "@coda/contracts/agent/types";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { modelThinkingLevels, thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { parseProjectManifest } from "@coda/contracts/projectManifest";
import { appOwner, botSharedDirectory, botStoreId, botTmpDirectory, botToolGroups, buildBotSystemPrompt, builtinToolPlugins, coreBotToolPlugins, createProgressTracker, exclusiveBotToolPlugins, formatRelayMessage, memoryAccess, stripThinkingChain, toolsForSender, type BotPlugins, type BotSender, type MemoryScope } from "@coda/bot";
import { getActiveAgentSession, runAgentForReply, type AgentProfile, type AgentRelay } from "@/agent";
import type { MemoryContext } from "@/agent/tools/memory";
import { isMemoryEnabled } from "@/utils/personalization";
import { pinnedMemories } from "@/utils/memoryStore";
import type { BotSummary } from "@/utils/bot/bots";
import { createAgentTools } from "@/agent/tools";
import { botHomeDirectory } from "@/utils/workspace";
import { resolveWorkspacePath } from "@/utils/workspace/files";
import { readDocument } from "@/utils/personalization";
import conf from "@/utils/conf";
import { findDesktopAiModel, listDesktopAiModels, readDesktopProject } from "@/utils/desktop/ai";
import * as desktopProviders from "@/utils/desktop/providers";
import { isCloudRelayActive } from "@/utils/mobileLink/cloudRelay";
import { isMagpieModelId, readMagpieBridge, resolveEffectiveDefaultBotModel } from "@/utils/desktop/magpieBridge";
import { createHarnessTools, type HarnessToolOptions } from "@/utils/bot/harness";
import { callWorkbench, createWorkbenchTool, type WorkbenchBridge } from "@/utils/bot/workbench";
import { createCollabTools, formatGroupMemberLabel } from "@/utils/bot/collab";
import { reviewTools, type OwnerIntent } from "@/utils/bot/review";
import { judgeOwnerIntent } from "@/utils/bot/intent";
import { listBots, readBot } from "@/utils/bot/bots";
import { createShellTool } from "@/utils/bot/shell";
import { createOtherMemoryTool } from "@/utils/bot/otherMemory";
import { ensureGroupThread, ensureQqThread, ensureRestrictedThread, reportGroupTurn } from "@/utils/bot/groupThread";
import { deliverOwnerMessage, listenOwnerWords } from "@/utils/bot/groupBus";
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
import { getBuiltinPluginProtectedPaths } from "@/utils/plugins/builtins";

import { bindExclusivePluginToSession, botFileSchema, saveBotPlugins } from "@/utils/bot/registry";
export { listBots } from "@/utils/bot/bots";
export { generateBotIntro } from "@/utils/bot/intro";
export { ensureDefaultBot } from "@/utils/bot/defaultBot";
export { createWorkbenchBridge, finishWorkbenchCall } from "@/utils/bot/workbench";
export { applyBotAvatar, applyBotPersona, expandTildeDirectory, resolveCharacterCardFile } from "@/utils/bot/collab";
export * from "@/utils/bot/registry";
export { ensureQqThread, ensureRestrictedThread, removeGroupThreads, reportQqTurn, restrictedThreadName } from "@/utils/bot/groupThread";
export { cleanExpiredBotTmp, confirmGroupImageIsSticker, inspectImageBytes, isStickerByProtocolFormat, saveClassifiedQqImage, tmpRetentionMs, type QqImageHint } from "@/utils/bot/qqMedia";
export { appendQqGroupChatLine, extractQqGroupMemory, listQqGroupMemories, matchQqGroupMemoryForPrompt, readQqGroupMemory, recentQqGroupLines, type QqGroupIdentity } from "@/utils/bot/qqGroupMemory";
export { runDirectTalk } from "@/utils/bot/directTalk";

// question 与 workbench 只有主人正在页面上对话时才有：转达与例行任务没有提问通道，也没有执行工作台调用的页面。
// intent 是主人本轮的原话（页面消息或例行任务内容），自动模式据此复核要授权的操作；bot 之间转达时沿用发起这件事的主人原话。
// room 是成员在群聊里发言的那一回合所在的群：会话换成（成员，群）的线程，提示词说明身处群里；direct 为主人单独传话，不参与群聊协作。
// relay 是这一轮不是主人亲自发起时的来源（其他 Coda、群聊主持、例行任务），决定记忆能写哪些作用域。
// sessionFileOverride 与 externalConnector 用于外部连接器（如 QQ）后台静默会话：不写入也不显示在 Coda 主会话内，且禁止写入主记忆系统；
// qqGroup 标识当前 QQ 群聊身份：这一轮带上该群的共享记忆（主人和群友共用、不带别的群），群友线程压缩时整理进该群的记忆文件。
// sender 是这一轮消息的发送者，不传时为本机主人；连接器按插件里绑定的主人账号判定，不是主人时这一轮只能聊天（见 createGuestProfile）。
// restricted 表示请求来自设备互联或 Web 接力的受限设备：这一轮只能聊天（见 createRestrictedProfile），不能由客户端参数指定。
export type BotRunOptions = HarnessToolOptions & {
  modelId: string; thinkingLevel?: ThinkingLevel; contextWindow?: number; maxOutputTokens?: number;
  question?: QuestionContext; workbench?: WorkbenchBridge; depth?: number; intent?: string;
  room?: { file: string; name: string; direct?: boolean }; relay?: Pick<AgentRelay, "kind" | "name">; localClient: boolean; restricted?: boolean;
  sessionFileOverride?: string; activeSessionFile?: string; externalConnector?: boolean; qqGroup?: QqGroupIdentity; queryText?: string; sender?: BotSender;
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
const preparedBotHomes = new Map<string, string>();
const inflightBotHomes = new Map<string, Promise<string>>();

export async function botHome() {
  const directory = botHomeDirectory();
  const cached = preparedBotHomes.get(directory);
  if (cached) {
    const intact = await Promise.all([
      realpath(directory),
      stat(join(directory, ".coda.json")),
      stat(join(directory, botSharedDirectory)),
      stat(join(directory, botTmpDirectory)),
    ]).then(
      ([resolved, manifestInfo, sharedInfo, tmpInfo]) =>
        resolved === cached && manifestInfo.isFile() && sharedInfo.isDirectory() && tmpInfo.isDirectory(),
      () => false,
    );
    if (intact) return cached;
    preparedBotHomes.delete(directory);
  }
  let pending = inflightBotHomes.get(directory);
  if (!pending) {
    pending = (async () => {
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
      const resolved = await realpath(directory);
      preparedBotHomes.set(directory, resolved);
      return resolved;
    })().finally(() => {
      if (inflightBotHomes.get(directory) === pending) inflightBotHomes.delete(directory);
    });
    inflightBotHomes.set(directory, pending);
  }
  return pending;
}

export async function ensureBotDirectory(home: string, file: string) {
  const storeId = botStoreId(file);
  const directory = join(home, storeId);
  await mkdir(directory, { recursive: true });
  await mkdir(join(directory, botTmpDirectory), { recursive: true });
  return { storeId, directory };
}

export { readBot };

export async function findBot(home: string, file: string) {
  const bots = await listBots(home);
  const bot = bots.find(item => item.file === file);
  if (!bot) throw Object.assign(new Error("Coda 不存在，请刷新列表"), { status: 404 });
  return { bot, bots };
}

// 应用内对话固定是本机主人，连接器里不是主人的人见 createGuestProfile，受限设备见 createRestrictedProfile；人设为空时使用核心内置人设。
// 会话名称是 bot 的身份，群聊另带成员。
// bot 直接用已启用的插件工具在自己的专属文件夹（~/.coda/cd-<uuid>）和共享目录（~/.coda/shared）干活，每次调用都经自动审查。
export async function createBotProfile(home: string, file: string, options: BotRunOptions): Promise<AgentProfile> {
  const sender = options.sender ?? appOwner;
  const restricted = options.restricted === true;
  if (restricted) return createRestrictedProfile(home, file, options);
  if (!sender.owner) return createGuestProfile(home, file, options, sender);
  // QQ 群里的主人回合：上下文里有群友的话和群记忆，每次工具调用都要是主人这条消息要求的；也不带应用里主人的长期记忆（群里的事只在群里）。
  const inQqGroup = Boolean(options.qqGroup);
  const intent: OwnerIntent = {
    words: [options.intent ?? ""].filter(Boolean),
    judge: (words, call, signal) => judgeOwnerIntent(home, options.modelId, words, call, signal),
    ownerWordsOnly: inQqGroup,
  };
  if (getRuntimePlatform().mobile) {
    const [{ bot }, persona] = await Promise.all([findBot(home, file), readDocument("persona"), ensureBotDirectory(home, file)]);
    return {
      systemPrompt: buildBotSystemPrompt({ persona: persona.content, sender: appOwner, identity: { name: bot.name, isDefault: bot.isDefault, preset: bot.preset, persona: bot.persona }, chatOnly: true }),
      tools: [],
      enableLongTurnStatusReplies: true,
    };
  }
  const [{ bot, bots }, persona, { storeId, directory: botDirectory }, builtinProtectedPaths] = await Promise.all([
    findBot(home, file), readDocument("persona"), ensureBotDirectory(home, file), getBuiltinPluginProtectedPaths(home),
  ]);
  const internal = [join(home, ".agent"), join(home, ".coda.json"), join(home, "bots.json"), ...builtinProtectedPaths];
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
  // QQ 插件连接或扫码时把插件独占绑定到当前会话；包在审查里面，被拒绝的调用不改绑定。
  const bindQqOnConnect = (tool: ToolDefinition): ToolDefinition => {
    if (tool.name !== "qqOfficial") return tool;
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
  };
  const wrapTools = (items: ToolDefinition[], isBuiltinTeamContext?: boolean) =>
    reviewTools(toolsForSender(items, sender).map(bindQqOnConnect), options.question, intent, () => currentWorkspace ?? botDirectory, {
      protectedPluginPaths: builtinProtectedPaths,
      isBuiltinTeamContext,
    });
  const workbench = !options.relay && options.workbench ? { resolveDirectory: options.resolveDirectory, bridge: options.workbench } : undefined;
  const plugins = await createAgentTools(home, undefined, options.question, true, internal, storeId, {
    modelId: options.modelId,
    thinkingLevel: options.thinkingLevel,
    localClient: options.localClient,
    restricted,
    botWorkspace: () => currentWorkspace,
    callDocument: workbench ? (directory, name, args, signal) => callWorkbench(workbench, directory, name, args, signal) : undefined,
    wrapTeamTools: (items, ctx) => wrapTools(items.filter(isToolAllowed), ctx?.isBuiltinTeam),
    onPluginInstalled: async installed => {
      if (!bot.members && !options.room && !options.externalConnector && boundPlugins) {
        const next: BotPlugins = installed.kind === "tool"
          ? { tools: [...new Set([...boundPlugins.tools, installed.name])], skills: boundPlugins.skills }
          : { tools: boundPlugins.tools, skills: [...new Set([...boundPlugins.skills, installed.name])] };
        boundPlugins = (await saveBotPlugins(home, file, next)) ?? next;
      }
      await reloadSession?.();
    },
  });
  const members = bot.members && bots.filter(item => bot.members!.includes(item.file)).map(formatGroupMemberLabel);
  // 主持交来的群聊回合可在群里发言、等其他成员的消息；单独传话的回合不参与协作。
  const roomGroup = options.room && !options.room.direct ? bots.find(item => item.file === options.room!.file && item.members) : undefined;
  const groupRun = roomGroup && {
    file: roomGroup.file,
    members: bots.filter(item => item.file !== file && roomGroup.members!.includes(item.file)).map(item => ({ file: item.file, name: item.name })),
  };
  // 协作中主人送来的话（追加或单独传话）记进本轮的主人原话，自动模式据此复核。
  if (groupRun) listenOwnerWords(groupRun.file, file, text => intent.words.push(text));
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
  let currentMembers = members;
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
      home, self: bot, modelId: options.modelId, localClient: options.localClient, restricted,
      resolveDirectory: options.resolveDirectory, depth,
      // QQ 等连接器的后台线程只属于这个 Coda：转达给其他 Coda 时，对方在自己的会话里回复，不沿用这里的线程与群记忆。
      runBot: (target, relay, signal, onEvent) => runBotTurn(home, target, relay, {
        ...options,
        contextWindow: relay.kind === "group" ? options.contextWindow : undefined,
        maxOutputTokens: relay.kind === "group" ? options.maxOutputTokens : undefined,
        question: undefined, workbench: undefined, room: undefined, depth: depth + 1, signal,
        sessionFileOverride: undefined, activeSessionFile: undefined, qqGroup: undefined, queryText: undefined,
      }, onEvent),
      onGroupMemberStatus: (member, content, at) => {
        const cleaned = stripThinkingChain(content).trim();
        if (!cleaned) return;
        const targetSessionFile = options.activeSessionFile ?? options.sessionFileOverride ?? file;
        const groupActive = getActiveAgentSession(join(home, ".agent", "sessions", targetSessionFile));
        if (!groupActive || groupActive.ending) return;
        const entryId = groupActive.history.appendCustomEntry("codaStatusReply", {
          content: cleaned,
          speaker: member.name,
          speakerFile: member.file,
          timestamp: at,
        });
        groupActive.send({
          type: "statusReply",
          id: entryId,
          content: cleaned,
          speaker: member.name,
          speakerFile: member.file,
          at,
        });
      },
      groupRun,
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
      onMembersChange: async nextNames => {
        currentMembers = nextNames;
        await reloadSession?.();
      },
      question: !options.relay ? options.question : undefined,
      onOwnerChoice: text => {
        if (text.trim()) intent.words.push(text);
      },
      enableTodoPlan: !options.relay && !options.room && !options.externalConnector,
    }),
  ];
  const memory = botMemory(bot, bots, options);
  // 置顶的条目进提示词：自己的（群聊主持没有）与这一轮所在群的；记忆关闭时与 QQ 群里都不加载。
  const pinned = isMemoryEnabled() && !inQqGroup ? {
    self: memory.read.self?.flatMap(pinnedMemories), room: memory.write.room ? pinnedMemories(memory.write.room) : undefined,
  } : undefined;
  // 在 QQ 群里带上这个群的共享记忆；在应用内或主人的 QQ 私聊里，问到某个群时按需带上被问到的群。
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
    ...(inQqGroup ? { ownerMemory: false as const } : {}),
    toolGroups,
    isToolAllowed,
    allowedSkills,
    onBindReload: reload => { reloadSession = reload; },
    // 主人在场的对话（单聊与群聊主持）压缩后在后台整理进主记忆库。主人在 QQ 里的后台线程可能有工具读到的私有内容，
    // 压缩后不整理进 QQ 群记忆（群友也能读到群记忆）；群记忆来自群里的原始发言与群友的线程（见 createGuestProfile）。
    onCompaction: isMemoryEnabled() && !options.relay
      ? summary => {
          extractMemories(home, options.modelId, summary, memory).catch(error => console.error("压缩时整理记忆失败", error));
        }
      : undefined,
    systemPrompt: () => buildBotSystemPrompt({ persona: persona.content, sender, identity: { name: currentName, storeId, workspace: configuredWorkspace, workspaceMissing: workspaceMissing || undefined, members: currentMembers, isDefault: bot.isDefault, room: options.room?.name, roomMembers: groupRun?.members, preset: bot.preset, persona: currentPersona, plugins: boundPlugins }, pinned, qqGroupMemorySection, enableTodoPlan: !options.relay && !options.room && !options.externalConnector }),
    tools: wrapTools(tools),
    buildProgressNote: createProgressTracker(),
    enableLongTurnStatusReplies: options.relay?.kind !== "timer",
    persistLocalStatusReplies: !options.room,
    // 主人在回复中追加的消息同样是本轮原话，送达后的操作据此复核。
    // 群聊主持回复中主人追加的话同时送给正在协作的成员：主持要等这批成员都回复后才收到。
    onOwnerMessage: (content: string) => {
      if (!content.trim()) return;
      intent.words.push(content);
      if (bot.members) void deliverOwnerMessage(file, content).catch(error => console.error("主人追加的消息转给群成员失败", error));
    },
  };
}

// 连接器里不是主人的人（QQ 群友、陌生人私聊）只能聊天：没有任何工具，也不注册记忆工具、不加载技能；
// 提示词不带主人的长期记忆、置顶记忆、AGENTS.md、插件绑定与工作区，只带当前这个群的共享记忆（私聊不带）；后台线程与主人分开（见 ensureQqThread）。
async function createGuestProfile(home: string, file: string, options: BotRunOptions, sender: BotSender): Promise<AgentProfile> {
  const [{ bot }, persona] = await Promise.all([findBot(home, file), readDocument("persona")]);
  const qqGroup = options.qqGroup;
  const memoryEnabled = isMemoryEnabled();
  const qqGroupMemorySection = memoryEnabled && qqGroup
    ? await matchQqGroupMemoryForPrompt({ home, queryText: options.queryText ?? "", currentQqGroup: qqGroup }).catch(() => undefined)
    : undefined;
  return {
    ownerContext: false,
    allowedSkills: () => new Set<string>(),
    systemPrompt: buildBotSystemPrompt({
      persona: persona.content, sender, qqGroupMemorySection,
      identity: { name: bot.name, isDefault: bot.isDefault, preset: bot.preset, persona: bot.persona },
    }),
    tools: [],
    enableLongTurnStatusReplies: true,
    onCompaction: memoryEnabled && qqGroup
      ? summary => {
          extractQqGroupMemory(home, options.modelId, qqGroup, summary).catch(error => console.error("压缩时整理 QQ 群聊独立记忆失败", error));
        }
      : undefined,
  };
}

// 设备互联与 Web 接力的已配对设备按受限设备处理：这一轮只陪对方聊天，没有任何工具，也不读取主人的长期记忆、置顶记忆、
// AGENTS.md、插件绑定与工作区；记忆、技能与素材上下文都不注册。边界由宿主强制，不依赖设备页面上的授权卡。
async function createRestrictedProfile(home: string, file: string, options: BotRunOptions): Promise<AgentProfile> {
  const [{ bot }, persona] = await Promise.all([findBot(home, file), readDocument("persona")]);
  const sender = options.sender ?? appOwner;
  // 用非主人身份生成提示词：不自称有工具、不透露主人的记忆与设置；这是主人自己的设备，但不代表这一轮能操作电脑。
  const base = buildBotSystemPrompt({
    persona: persona.content, sender: { ...sender, owner: false },
    identity: { name: bot.name, isDefault: bot.isDefault, preset: bot.preset, persona: bot.persona },
  });
  return {
    ownerContext: false,
    allowedSkills: () => new Set<string>(),
    systemPrompt: `${base}\n\n## 受限设备\n这一轮来自本地配对的受限设备，是主人的设备，但设备本身只能聊天：没有文件、终端、工作台、插件、外部 MCP、记忆或 QQ 能力，也不能修改电脑上的设置与授权。需要这些能力时，请主人在电脑本机页面上操作；不要声称已经执行过这些操作。`,
    tools: [],
    enableLongTurnStatusReplies: true,
  };
}

type MemberModelConfig = {
  modelId: string;
  thinkingLevel?: ThinkingLevel;
  contextWindow?: number;
  maxOutputTokens?: number;
};

const sessionReasoningSchema = z.object({
  thinkingLevel: z.enum(thinkingLevels).nullable(),
  contextWindow: z.number().int().positive().nullish(),
  maxOutputTokens: z.number().int().positive().nullish(),
});

const sessionEntryMetaSchema = z.object({
  type: z.string().min(1),
  id: z.string().min(1),
  parentId: z.string().nullable(),
  timestamp: z.string().min(1),
});

const sessionModelChangeSchema = z.object({
  type: z.literal("model_change"),
  provider: z.literal("newApi"),
  modelId: z.string().trim().min(1),
});

async function readStrictSessionEntries(path: string): Promise<FileEntry[]> {
  const raw = await readFile(path, "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") throw Object.assign(new Error("这位成员已不在了，请刷新后重试"), { status: 404 });
    throw error;
  });
  let entries: FileEntry[];
  try {
    entries = raw
      .split("\n")
      .filter(line => line.trim())
      .map(line => JSON.parse(line) as FileEntry);
  } catch (error) {
    if (error instanceof SyntaxError) {
      throw Object.assign(new Error("成员会话文件损坏，请检查后重试"), { status: 400 });
    }
    throw error;
  }
  if (entries[0]?.type !== "session") {
    throw Object.assign(new Error("成员会话文件无效，请检查后重试"), { status: 400 });
  }
  const knownIds = new Set<string>();
  for (const entry of entries.slice(1)) {
    const parsed = sessionEntryMetaSchema.safeParse(entry);
    if (!parsed.success || knownIds.has(parsed.data.id) || (parsed.data.parentId !== null && !knownIds.has(parsed.data.parentId))) {
      throw Object.assign(new Error("成员会话记录结构损坏，请检查后重试"), { status: 400 });
    }
    knownIds.add(parsed.data.id);
  }
  return entries;
}

// 读取成员原本主会话当前分支记录的模型、思考强度与上限（内存活跃会话优先，不改写原会话）。
async function readMemberSessionModel(home: string, file: string): Promise<Partial<MemberModelConfig>> {
  botFileSchema.parse(file);
  const { path } = await resolveWorkspacePath(home, `.agent/sessions/${file}`);
  const active = getActiveAgentSession(path);
  const entries = active
    ? [active.history.getHeader()!, ...active.history.getEntries()]
    : await readStrictSessionEntries(path);
  if (entries[0]?.type !== "session") throw Object.assign(new Error("成员会话文件无效，请检查后重试"), { status: 400 });
  const history = SessionManager.inMemory(home, undefined, entries);
  const branch = history.getBranch();
  const selection = branch.findLast(entry => entry.type === "model_change");
  let modelId: string | undefined;
  if (selection !== undefined) {
    const parsedSelection = sessionModelChangeSchema.safeParse(selection);
    if (!parsedSelection.success) {
      throw Object.assign(new Error("成员会话模型记录损坏，请检查后重试"), { status: 400 });
    }
    modelId = parsedSelection.data.modelId;
  }
  const reasoning = branch.findLast(entry => entry.type === "custom" && entry.customType === "codaReasoning");
  if (reasoning !== undefined) {
    const parsedReasoning = sessionReasoningSchema.safeParse(reasoning.type === "custom" ? reasoning.data : undefined);
    if (!parsedReasoning.success) {
      throw Object.assign(new Error("成员会话推理参数记录损坏，请检查后重试"), { status: 400 });
    }
    return {
      modelId,
      thinkingLevel: parsedReasoning.data.thinkingLevel ?? undefined,
      contextWindow: parsedReasoning.data.contextWindow ?? undefined,
      maxOutputTokens: parsedReasoning.data.maxOutputTokens ?? undefined,
    };
  }
  return {
    modelId,
    thinkingLevel: z.enum(thinkingLevels).safeParse(history.buildSessionContext().thinkingLevel).data,
  };
}

export async function readBotSessionModel(home: string, file: string): Promise<Partial<MemberModelConfig>> {
  return readMemberSessionModel(home, file).catch(() => ({}));
}

function readSavedLastModel(): MemberModelConfig | undefined {
  const saved = (conf.get("settings", {}) as { botLastModel?: { modelId?: unknown; thinkingLevel?: unknown } }).botLastModel;
  const modelId = typeof saved?.modelId === "string" ? saved.modelId.trim() : "";
  if (!modelId) return undefined;
  const parsedLevel = z.enum(thinkingLevels).safeParse(saved?.thinkingLevel);
  return { modelId, thinkingLevel: parsedLevel.success ? parsedLevel.data : undefined };
}

export async function readEffectiveBotLastModel(home?: string): Promise<MemberModelConfig | undefined> {
  const relayActive = isCloudRelayActive();
  let saved = readSavedLastModel();
  if (saved && parseCustomModelKey(saved.modelId)) {
    if (relayActive) {
      saved = undefined;
    } else {
      const resolvedCustom = await desktopProviders.resolveCustomTextModel(saved.modelId);
      if (!resolvedCustom?.model.streaming) {
        saved = undefined;
      }
    }
  }
  const snapshot = await readMagpieBridge({
    ...(home ? { botHome: home } : {}),
    relayActive,
  });
  return resolveEffectiveDefaultBotModel(saved, snapshot);
}

function clampModelLimits(
  selected: { contextWindow: number; maxOutputTokens: number },
  limits: { contextWindow?: number; maxOutputTokens?: number },
): { contextWindow?: number; maxOutputTokens?: number } {
  const contextWindow = typeof limits.contextWindow === "number" && limits.contextWindow > 0
    ? Math.min(limits.contextWindow, selected.contextWindow)
    : undefined;
  const maxOutputTokens = typeof limits.maxOutputTokens === "number" && limits.maxOutputTokens > 0
    ? Math.min(limits.maxOutputTokens, selected.maxOutputTokens)
    : undefined;
  return {
    ...(contextWindow !== undefined ? { contextWindow } : {}),
    ...(maxOutputTokens !== undefined ? { maxOutputTokens } : {}),
  };
}

// 统一校验会话、例行任务、连接器或页面传入的模型：
// 1. 仍有效的分身显式 Magpie 选择原样保留（并按模型能力限幅）；
// 2. 若 Magpie 已断开、模型已下架或处于云接力，依次校验有效默认候选与当前可用目录首模（校验真实存在、已启用、流式及来源限制）；
// 3. 发生换模回退时重置上下文与输出上限，并按目标新模型重新约束思考档位；无任何可用模型时明确报错。
export async function resolveRunnableBotModelConfig(
  home: string,
  requested: MemberModelConfig,
  signal?: AbortSignal,
  options?: { requireTools?: boolean },
): Promise<MemberModelConfig> {
  if (!isMagpieModelId(requested.modelId)) {
    return requested;
  }
  const relayActive = isCloudRelayActive();
  const requireTools = options?.requireTools ?? false;
  let cachedProject: Awaited<ReturnType<typeof readDesktopProject>> | undefined;
  const getProject = async () => {
    if (!cachedProject) {
      const canonicalHome = await realpath(home).catch(() => home);
      cachedProject = await readDesktopProject(canonicalHome);
    }
    return cachedProject;
  };

  const tryCandidate = async (
    candidate: MemberModelConfig,
    sameModel: boolean,
  ): Promise<MemberModelConfig | undefined> => {
    const candidateId = candidate.modelId?.trim();
    if (!candidateId) return undefined;
    const isCustom = Boolean(parseCustomModelKey(candidateId));
    if (relayActive && isCustom) return undefined;
    let selected: Awaited<ReturnType<typeof findDesktopAiModel>>;
    try {
      selected = isCustom
        ? (await desktopProviders.resolveCustomTextModel(candidateId))?.model
        : await findDesktopAiModel(await getProject(), candidateId, signal);
    } catch (error) {
      if (signal?.aborted) throw error;
      return undefined;
    }
    if (!selected?.streaming || (requireTools && !selected.toolCalls)) {
      return undefined;
    }
    const levels = modelThinkingLevels(selected.reasoningLevels);
    const thinkingLevel = candidate.thinkingLevel && levels.includes(candidate.thinkingLevel)
      ? candidate.thinkingLevel
      : undefined;
    if (sameModel) {
      return {
        modelId: selected.modelId,
        ...(thinkingLevel ? { thinkingLevel } : {}),
        ...clampModelLimits(selected, requested),
      };
    }
    return {
      modelId: selected.modelId,
      ...(thinkingLevel ? { thinkingLevel } : {}),
    };
  };

  // 1. 原请求的 custom:magpie:* 若当前仍有效则保留分身选择
  const matchedRequested = await tryCandidate(requested, true);
  if (matchedRequested) {
    return matchedRequested;
  }

  // 2. 尝试持久默认候选（验证其真实存在、已启用且符合当前接力/能力限制）
  const effectiveDefault = await readEffectiveBotLastModel(home);
  if (effectiveDefault && effectiveDefault.modelId !== requested.modelId) {
    const matchedDefault = await tryCandidate(effectiveDefault, false);
    if (matchedDefault) {
      return matchedDefault;
    }
  }

  // 3. 落到当前可用模型目录中的首个可用模型（换模不继承旧模型的档位与上下文/输出上限）
  const available = await listDesktopAiModels(undefined, signal).catch(error => {
    if (signal?.aborted) throw error;
    return [];
  });
  const firstAvailable = available.find(model =>
    model.streaming
    && (!requireTools || model.toolCalls)
    && !(relayActive && parseCustomModelKey(model.modelId)),
  );
  if (firstAvailable) {
    return { modelId: firstAvailable.modelId };
  }

  throw Object.assign(
    new Error("原 Magpie 模型已断开，且当前没有可用的替代模型，请先重新连接 Magpie 或启用可用模型"),
    { status: 400 },
  );
}

// 群聊成员发言沿用其主会话模型配置；未选过模型或原模型已下线/不支持当前成员工具回合时，按来源成套回退 botLastModel -> 群聊本次模型。
async function resolveGroupMemberModel(
  home: string,
  file: string,
  fallback: MemberModelConfig,
  signal?: AbortSignal,
): Promise<MemberModelConfig> {
  const saved = await readMemberSessionModel(home, file);
  const project = await readDesktopProject(home);
  const requireTools = !getRuntimePlatform().mobile;
  const relayActive = isCloudRelayActive();

  const tryCandidate = async (candidate: MemberModelConfig, sourceLabel?: string): Promise<MemberModelConfig | undefined> => {
    if (relayActive && parseCustomModelKey(candidate.modelId)) return undefined;
    const selected = await findDesktopAiModel(project, candidate.modelId, signal);
    if (!selected?.streaming || (requireTools && !selected.toolCalls)) {
      if (sourceLabel) {
        console.warn(
          !selected
            ? `群聊成员 ${file} 的${sourceLabel} ${candidate.modelId} 已不可用，本轮回退备用模型`
            : !selected.streaming
            ? `群聊成员 ${file} 的${sourceLabel} ${candidate.modelId} 未开放流式生成，本轮回退备用模型`
            : `群聊成员 ${file} 的${sourceLabel} ${candidate.modelId} 未声明工具调用能力，本轮回退备用模型`,
        );
      }
      return undefined;
    }
    const levels = modelThinkingLevels(selected.reasoningLevels);
    const thinkingLevel = candidate.thinkingLevel && levels.includes(candidate.thinkingLevel)
      ? candidate.thinkingLevel
      : undefined;
    return {
      modelId: selected.modelId,
      thinkingLevel,
      contextWindow: candidate.contextWindow,
      maxOutputTokens: candidate.maxOutputTokens,
    };
  };

  if (saved.modelId) {
    const matched = await tryCandidate({
      modelId: saved.modelId,
      thinkingLevel: saved.thinkingLevel,
      contextWindow: saved.contextWindow,
      maxOutputTokens: saved.maxOutputTokens,
    }, "原会话模型");
    if (matched) return matched;
  }
  const lastModel = await readEffectiveBotLastModel(home);
  if (lastModel && lastModel.modelId !== saved.modelId) {
    const matched = await tryCandidate(lastModel);
    if (matched) return matched;
  }
  const matchedFallback = await tryCandidate(fallback);
  if (matchedFallback) return matchedFallback;
  if (saved.modelId && !isMagpieModelId(saved.modelId)) {
    return { modelId: saved.modelId, thinkingLevel: saved.thinkingLevel, contextWindow: saved.contextWindow, maxOutputTokens: saved.maxOutputTokens };
  }
  return resolveRunnableBotModelConfig(home, fallback, signal, { requireTools });
}

// 不经页面运行一轮：其他 bot 转达、群聊主持交接或例行任务触发；会话正忙时由 run 拒绝（409）。
// 群聊主持交来的回合跑在（成员，群）的线程里，结束后在成员的单聊里留一条报告；成员单聊正忙时群里照常能回复。
export async function runBotTurn(
  home: string, file: string, relay: AgentRelay & { monitor?: boolean },
  options: BotRunOptions & { signal?: AbortSignal }, onEvent?: (event: AgentEvent) => void,
) {
  const { monitor, direct, ...source } = relay;
  const room = source.kind === "group" && source.file ? { file: source.file, name: source.name, ...(direct ? { direct } : {}) } : undefined;
  const requestedConfig: MemberModelConfig = {
    modelId: options.modelId,
    thinkingLevel: options.thinkingLevel,
    contextWindow: options.contextWindow,
    maxOutputTokens: options.maxOutputTokens,
  };
  const modelConfig: MemberModelConfig = room && !options.restricted && !options.externalConnector
    ? await resolveGroupMemberModel(home, file, requestedConfig, options.signal)
    : await resolveRunnableBotModelConfig(home, requestedConfig, options.signal);
  // 受限设备的回合（含其保存的例行任务）只写独立设备线程，不沿用主人或群聊线程，也不向它们写报告。
  const sessionFile = options.restricted
    ? await ensureRestrictedThread(home, file)
    : options.sessionFileOverride ?? (room ? await ensureGroupThread(home, room, file) : file);
  const profile = await createBotProfile(home, file, {
    ...options, ...modelConfig, room, relay: { kind: source.kind, name: source.name }, intent: source.kind === "timer" ? source.content : options.intent,
  });
  const reply = await runAgentForReply({
    prompt: formatRelayMessage({ kind: source.kind, name: source.name, monitor, direct, connector: options.externalConnector === true }, source.content), relay: source, profile,
    cwd: home, providerId: "newApi", modelId: modelConfig.modelId, thinkingLevel: modelConfig.thinkingLevel,
    contextWindow: modelConfig.contextWindow, maxOutputTokens: modelConfig.maxOutputTokens,
    sessionFile, localClient: options.localClient,
    restricted: options.restricted === true, signal: options.signal,
  }, onEvent);
  if (options.signal?.aborted) throw new Error("已中断");
  if (room && !options.externalConnector && !options.restricted) reportGroupTurn(home, file, { group: room.name, groupFile: room.file, request: source.content, reply: reply.text });
  return reply;
}

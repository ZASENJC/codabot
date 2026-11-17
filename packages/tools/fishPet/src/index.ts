import { join } from "node:path";
import { mkdir, readFile, writeAtomic } from "@coda/file";
import { z } from "zod";
import type { ToolFiles, ToolPlugin } from "@coda/tools-scaffold/runtime";
import {
  broadcastOverlayState,
  closeOverlayServer,
  ensureOverlayServer,
  feedTokens,
  interactWithPet,
  isOverlayRunning,
  loadPetState,
  reduceCompanionState,
  savePetState,
  updatePetMood,
} from "./companionEngine";
import {
  fishPetActionList,
  fishPetActivityList,
  fishPetInteractionList,
  fishPetMoodList,
  type FishPetActionResult,
  type FishPetConfig,
} from "./fishPetTypes";

const configSchema = z.object({
  petName: z.string().trim().min(1).max(40).default("大肥鱼"),
  appetiteRate: z.number().int().min(1).max(20).default(5),
  autoOverlay: z.boolean().default(false),
  overlayPort: z.number().int().min(1024).max(65535).default(19830),
}).strict();

const requestSchema = z.object({
  action: z.enum(fishPetActionList).describe(
    "Companion action. status: state and stats. feed: feed Token fish snacks to level up. setMood: change mood pose. sayBubble: show a given tsundere/companion speech bubble. interact: pat, poke belly, blow bubbles, nap or wake. activity: sync the current agent task state. openOverlay / closeOverlay: open or close the local floating desktop companion window.",
  ),
  tokens: z.number().int().min(10).max(1000000).optional().describe(
    "feed only: Token amount to feed. Default 500.",
  ),
  foodLabel: z.string().trim().max(80).optional().describe(
    "feed only: food or reward name, e.g. '深海三文鱼刺身' or '修完 Bug 庆功罐头'.",
  ),
  mood: z.enum(fishPetMoodList).optional().describe(
    "setMood/sayBubble only: target mood (idle/thinking/reading/writing/executing/eating/sleeping/excited/confused).",
  ),
  bubbleText: z.string().trim().max(500).optional().describe(
    "Speech bubble text above the pet; required for sayBubble, optional for setMood.",
  ),
  interactionType: z.enum(fishPetInteractionList).optional().describe(
    "interact only: pat (head pat), poke (belly poke), bubble (blow bubbles), nap, wake. Default pat.",
  ),
  activityType: z.enum(fishPetActivityList).optional().describe(
    "activity only: current task phase (idle/thinking/reading/writing/executing/surfingQq/surfingBili). Default thinking.",
  ),
  taskDetail: z.string().trim().max(200).optional().describe(
    "activity only: short summary of the current task, shown in the companion status bar.",
  ),
}).strict();

function createDataDirFiles(dataDirectory: string): ToolFiles {
  const resolveSafe = (rel: string) => join(dataDirectory, rel.replace(/^[\\/]+/, ""));
  return {
    readFile: async path => Buffer.from(await readFile(resolveSafe(path))),
    access: async () => {},
    stat: async () => { throw new Error("不支持"); },
    readdir: async () => [],
    detectImageMimeType: async () => null,
    writeFile: async (path, content) => {
      await writeAtomic(resolveSafe(path), content);
    },
    mkdir: async (path, recursive) => {
      await mkdir(resolveSafe(path), { recursive: Boolean(recursive) });
    },
    rename: async () => {},
    remove: async () => {},
    copyFile: async () => {},
    importImage: async () => { throw new Error("不支持"); },
  };
}

const plugin: ToolPlugin = {
  validateConfig: config => configSchema.parse(config),
  async manage(action, _input, context) {
    const config = configSchema.parse(context.config);
    const files = createDataDirFiles(context.dataDirectory);
    if (action === "status") {
      return { running: isOverlayRunning() };
    }
    if (action === "close" || action === "closeOverlay") {
      await closeOverlayServer();
      return { running: false };
    }
    if (action === "open" || action === "openOverlay" || (action === "toggle" && !isOverlayRunning())) {
      const state = await loadPetState(files, config);
      const info = await ensureOverlayServer(files, config, state);
      state.overlayUrl = info.url;
      state.bubbleText = "咕噜噜！本鱼的独立置顶桌面悬浮窗已经浮出水面啦，快来戳我！";
      await savePetState(files, state);
      broadcastOverlayState(state);
      return { running: isOverlayRunning(), url: info.url, nativeWindow: info.nativeWindow };
    }
    if (action === "toggle") {
      await closeOverlayServer();
      return { running: false };
    }
    throw new Error(`未知的大肥鱼桌宠管理动作：${action}`);
  },
  async dispose() {
    await closeOverlayServer();
  },
  createTools(context) {
    const config: FishPetConfig = configSchema.parse(context.config);

    return [{
      name: "fishPet",
      label: "大肥鱼桌宠",
      description: "Summon or operate the desktop companion 大肥鱼 (Big Fat Fish): view status, feed Tokens to level up, pat or poke, show tsundere speech bubbles, sync work/browsing state, and open or close the local floating companion window.",
      promptSnippet: "Interact with the 大肥鱼 desktop pet, feed it Tokens, update its mood/bubble, or sync work state.",
      promptGuidelines: [
        "Call fishPet proactively when the owner asks about the pet's status, wants to pet or feed it, or celebrates finishing a key task stage.",
        "The pet's persona is greedy, tsundere and soft-hearted behind a sharp tongue; keep a lively, cute ocean-companion voice in sayBubble and setMood.",
      ],
      parameters: z.toJSONSchema(requestSchema, { io: "input", target: "draft-07" }),
      executionMode: "sequential",
      async execute(toolCallId, params, signal) {
        void toolCallId;
        const input = requestSchema.parse(params);
        signal?.throwIfAborted();

        const state = await loadPetState(context.files, config);
        if (config.autoOverlay && input.action !== "closeOverlay") {
          const overlayInfo = await ensureOverlayServer(context.files, config, state);
          state.overlayUrl = overlayInfo.url;
        }

        let summary = "";
        let leveledUp = false;
        let levelsGained = 0;

        switch (input.action) {
          case "status": {
            summary = `${state.petName} (Lv.${state.level}) 当前状态：${state.currentActivity} | 饱食度 ${state.satiety}% · 心情 ${state.happiness}% · 精力 ${state.energy}% | 累计投喂 ${state.tokensFed} Tokens`;
            break;
          }
          case "feed": {
            const feedOutcome = feedTokens(state, input.tokens ?? 500, input.foodLabel);
            leveledUp = feedOutcome.leveledUp;
            levelsGained = feedOutcome.levelsGained;
            summary = `${state.petName}享用了「${input.foodLabel?.trim() || "香脆 Token 小鱼干"}」：${state.bubbleText}`;
            break;
          }
          case "setMood": {
            const targetMood = input.mood ?? "idle";
            updatePetMood(state, targetMood, input.bubbleText);
            summary = `${state.petName}切换心情为 ${targetMood}：${state.bubbleText}`;
            break;
          }
          case "sayBubble": {
            const text = input.bubbleText?.trim();
            if (!text) {
              throw new Error("sayBubble 操作需要提供非空的 bubbleText 参数");
            }
            updatePetMood(state, input.mood ?? state.mood, text);
            summary = `${state.petName}说：“${state.bubbleText}”`;
            break;
          }
          case "interact": {
            const kind = input.interactionType ?? "pat";
            interactWithPet(state, kind);
            summary = `与${state.petName}互动（${kind}）：${state.bubbleText}`;
            break;
          }
          case "activity": {
            const act = input.activityType ?? "thinking";
            reduceCompanionState(state, act, input.taskDetail);
            summary = `${state.petName}已同步工作状态（${state.currentActivity}）：${state.bubbleText}`;
            break;
          }
          case "openOverlay": {
            const info = await ensureOverlayServer(context.files, config, state);
            state.overlayUrl = info.url;
            state.bubbleText = info.nativeWindow
              ? `咕噜噜！本鱼的独立置顶桌面悬浮窗已经浮出水面啦，快来戳我！`
              : `咕噜噜！本鱼的独立桌面伴侣小窗已经在 ${info.url} 浮出水面啦，快来戳我！`;
            summary = info.nativeWindow
              ? `大肥鱼原生置顶桌面悬浮窗已弹出（本地同步地址：${info.url}）`
              : `大肥鱼本地桌面伴侣窗已启动：${info.url}`;
            break;
          }
          case "closeOverlay": {
            const closed = await closeOverlayServer();
            delete state.overlayUrl;
            state.bubbleText = "伴侣小窗先潜回海底休息啦，在对话框里随时喊本鱼出来哦~";
            summary = closed ? "已关闭大肥鱼本地桌面伴侣窗" : "大肥鱼本地桌面伴侣窗当前未开启";
            break;
          }
        }

        await savePetState(context.files, state);
        broadcastOverlayState(state);

        const result: FishPetActionResult = {
          action: input.action,
          summary,
          state,
          ...(leveledUp ? { leveledUp, levelsGained } : {}),
          overlayRunning: isOverlayRunning(),
        };

        return {
          content: [{ type: "text", text: JSON.stringify(result, null, 2) }],
          details: result,
        };
      },
    }];
  },
};

export default plugin;

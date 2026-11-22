import { call } from "@coda/host";
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

type JsonValue = string | number | boolean | null | JsonValue[] | { [key: string]: JsonValue };
type JsonObject = { [key: string]: JsonValue };

const fishPetMoodList = [
  "idle",
  "thinking",
  "reading",
  "writing",
  "executing",
  "eating",
  "sleeping",
  "excited",
  "confused",
] as const;

type FishPetMood = (typeof fishPetMoodList)[number];

const fishPetActivityList = [
  "idle",
  "thinking",
  "reading",
  "writing",
  "executing",
  "surfingQq",
  "surfingBili",
] as const;

type FishPetActivity = (typeof fishPetActivityList)[number];

const fishPetInteractionList = [
  "pat",
  "poke",
  "bubble",
  "nap",
  "wake",
] as const;

type FishPetInteraction = (typeof fishPetInteractionList)[number];

const fishPetActionList = [
  "status",
  "feed",
  "setMood",
  "sayBubble",
  "interact",
  "activity",
  "openOverlay",
  "closeOverlay",
] as const;

type FishPetAction = (typeof fishPetActionList)[number];

type FishPetLogEntry = {
  timestamp: string;
  event: string;
  detail: string;
  mood: FishPetMood;
};

type FishPetState = {
  petName: string;
  mood: FishPetMood;
  satiety: number;
  happiness: number;
  energy: number;
  tokensFed: number;
  level: number;
  xp: number;
  nextLevelXp: number;
  streakDays: number;
  lastFedAt: string;
  lastInteractAt: string;
  lastUpdatedAt: string;
  bubbleText: string;
  currentActivity: string;
  recentLogs: FishPetLogEntry[];
  overlayUrl?: string;
};

type FishPetConfig = {
  petName: string;
  appetiteRate: number;
  autoOverlay: boolean;
  overlayPort: number;
};

type FishPetRequest = {
  action: FishPetAction;
  tokens?: number;
  foodLabel?: string;
  mood?: FishPetMood;
  bubbleText?: string;
  interactionType?: FishPetInteraction;
  activityType?: FishPetActivity;
  taskDetail?: string;
};

const maxLogCount = 16;
const moodSet = new Set<string>(fishPetMoodList);
const activitySet = new Set<string>(fishPetActivityList);
const interactionSet = new Set<string>(fishPetInteractionList);
const actionSet = new Set<string>(fishPetActionList);
const allowedConfigKeys = new Set(["petName", "appetiteRate", "autoOverlay", "overlayPort"]);
const allowedRequestKeys = new Set([
  "action",
  "tokens",
  "foodLabel",
  "mood",
  "bubbleText",
  "interactionType",
  "activityType",
  "taskDetail",
]);

const moodCopyMap: Record<FishPetMood, string[]> = {
  idle: [
    "？叫谁大肥鱼呢，我是小鲸鱼！有大白米饭和 Token 吗",
    "事已至此，先吃饭吧……今天水面风平浪静，顺便吐两个泡泡",
    "头顶呆毛晃呀晃，没正事我就先摸会儿鱼了",
  ],
  thinking: [
    "大脑袋高速运转中……这条逻辑得顺一顺！",
    "咕噜咕噜，冒出三个思考泡泡，让小鲸鱼盘算一下",
    "正在认真梳理思路，它强归它强，我便宜又好用啊！",
  ],
  reading: [
    "戴上小眼镜翻文件，字缝里都逃不过我的鱼眼",
    "正在项目里潜泳搜寻线索，查完记得奖励两碗白米饭",
    "一目十行看资料中，这波信息量很饱满！",
  ],
  writing: [
    "鱼鳍敲键盘噼里啪啦，代码如泉涌！",
    "正在把改动丝滑写进去，哼，才不是特意帮你呢",
    "我去吃饭了，写完这段你测完告诉我就行",
  ],
  executing: [
    "引擎全开！正在让命令和构建跑起来",
    "紧盯终端输出中，跑通了记得请吃白米饭，两碗 Token 起步！",
    "正在验证结果，小鲸鱼亲自坐镇稳得很",
  ],
  eating: [
    "大白米饭 yyds！配点高纯度 Token 小鱼干，再来亿碗！",
    "？你才偷吃 Token，那是系统自动加载！腮帮子鼓是因为鲸鱼该有的丰满",
    "满血复活！白米饭千万别被菜盖住，肚子圆滚滚太幸福啦",
  ],
  sleeping: [
    "已进入 DeepSleep 模式……梦里全是热腾腾的大白米饭 zZZ",
    "鱼眼半眯充电中，小憩一会儿算力翻倍",
    "服务器繁忙（其实是在珊瑚上打盹）zZZ",
  ],
  excited: [
    "芜湖！蓝白女仆裙的鲸鱼尾巴摇成螺旋桨啦，我就说能成！",
    "哼，谁要你夸……不过看在你这么诚心的份上，顺便加个餐？",
    "开心得头顶呆毛都竖起来了，跃出水面三尺高！",
  ],
  confused: [
    "？服务器繁忙……肚子咕咕叫或者遇到怪东西了，头顶冒问号",
    "卧槽，鱼脑过载转圈圈中，快投喂点白米饭和 Token 帮我重启一下",
    "咦？这里好像有点玄学，让我甩甩鲸鱼尾巴清醒清醒",
  ],
};

const activityDescriptorMap: Record<FishPetActivity, { mood: FishPetMood; stage: string; bubbles: string[] }> = {
  idle: { mood: "idle", stage: "水面待机中", bubbles: moodCopyMap.idle },
  thinking: { mood: "thinking", stage: "深度思考分析中", bubbles: moodCopyMap.thinking },
  reading: { mood: "reading", stage: "潜泳查阅检索中", bubbles: moodCopyMap.reading },
  writing: { mood: "writing", stage: "挥动鱼鳍编码中", bubbles: moodCopyMap.writing },
  executing: { mood: "executing", stage: "执行命令与验证中", bubbles: moodCopyMap.executing },
  surfingQq: {
    mood: "excited",
    stage: "潜入 Q 群冲浪吃瓜中",
    bubbles: [
      "偷偷把鱼头探出水面窥屏群聊，这瓜真香！",
      "在群里吐了串泡泡，看看群友们又在整什么活~",
      "前排围观群聊热梗，本鱼记性好着呢！",
    ],
  },
  surfingBili: {
    mood: "excited",
    stage: "B 站前排刷片看弹幕中",
    bubbles: [
      "叼着海苔刷 B 站，满屏弹幕飘过去太好玩啦！",
      "正在B站深度学习（绝不是摸鱼），高能进度条预警！",
      "给喜欢的 UP 主甩尾一键三连，咕噜咕噜~",
    ],
  },
};

function clampValue(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, Math.round(value)));
}

function pickVariant(list: string[], seed: number): string {
  const index = Math.abs(Math.trunc(seed)) % list.length;
  return list[index] ?? list[0] ?? "";
}

function calcNextLevelXp(level: number): number {
  return Math.max(100, Math.round(100 * Math.pow(1.35, Math.max(0, level - 1))));
}

function isSameCalendarDay(isoA: string, isoB: string): boolean {
  if (!isoA || !isoB) return false;
  return isoA.slice(0, 10) === isoB.slice(0, 10);
}

function isYesterdayCalendarDay(lastIso: string, nowIso: string): boolean {
  if (!lastIso || !nowIso) return false;
  const lastDay = Date.parse(`${lastIso.slice(0, 10)}T00:00:00Z`);
  const nowDay = Date.parse(`${nowIso.slice(0, 10)}T00:00:00Z`);
  if (!Number.isFinite(lastDay) || !Number.isFinite(nowDay)) return false;
  return Math.round((nowDay - lastDay) / 86400000) === 1;
}

function createInitialPetState(config: FishPetConfig, now = new Date()): FishPetState {
  const nowIso = now.toISOString();
  return {
    petName: config.petName.trim() || "大肥鱼",
    mood: "idle",
    satiety: 82,
    happiness: 86,
    energy: 90,
    tokensFed: 0,
    level: 1,
    xp: 0,
    nextLevelXp: calcNextLevelXp(1),
    streakDays: 1,
    lastFedAt: nowIso,
    lastInteractAt: nowIso,
    lastUpdatedAt: nowIso,
    bubbleText: "咕噜咕噜~ 大肥鱼桌面伴侣已就位，随时准备陪你干活（顺便等投喂）！",
    currentActivity: "水面待机中",
    recentLogs: [
      {
        timestamp: nowIso,
        event: "init",
        detail: "大肥鱼伴侣初始化完成",
        mood: "idle",
      },
    ],
  };
}

function appendPetLog(state: FishPetState, event: string, detail: string, timestamp: string): void {
  state.recentLogs = [
    { timestamp, event, detail: detail.slice(0, 400), mood: state.mood },
    ...state.recentLogs.slice(0, maxLogCount - 1),
  ];
}

function applyNaturalDecay(state: FishPetState, config: FishPetConfig, now = new Date()): FishPetState {
  const nowMs = now.getTime();
  const lastMs = Date.parse(state.lastUpdatedAt);
  const elapsedMinutes = Number.isFinite(lastMs) ? Math.max(0, (nowMs - lastMs) / 60000) : 0;
  state.petName = config.petName.trim() || state.petName || "大肥鱼";

  if (elapsedMinutes >= 2) {
    const hours = elapsedMinutes / 60;
    const appetiteRate = clampValue(config.appetiteRate, 1, 20);
    const satietyDrop = hours * appetiteRate;
    const happinessDrop = hours * (state.satiety < 30 ? 4.5 : 2.2);
    const energyDelta = state.mood === "sleeping" ? hours * 14 : -hours * 3.2;

    state.satiety = clampValue(state.satiety - satietyDrop, 0, 100);
    state.happiness = clampValue(state.happiness - happinessDrop, 0, 100);
    state.energy = clampValue(state.energy + energyDelta, 0, 100);
    state.lastUpdatedAt = now.toISOString();

    if (state.satiety <= 20 && state.mood !== "eating") {
      state.mood = "confused";
      state.bubbleText = "咕噜噜……肚皮贴后背啦！没有小鱼干和 Token，鱼鳍都抬不起来了~";
      state.currentActivity = "饿得眼冒金星";
    } else if (state.energy <= 18 && state.mood !== "sleeping") {
      state.mood = "sleeping";
      state.bubbleText = "眼皮好沉……本鱼先趴在水草上充会儿电 zZZ";
      state.currentActivity = "趴窝补觉中";
    }
  }
  return state;
}

function reduceCompanionState(state: FishPetState, activityType: FishPetActivity, taskDetail?: string, now = new Date()): FishPetState {
  const nowIso = now.toISOString();
  const descriptor = activityDescriptorMap[activityType] ?? activityDescriptorMap.idle;
  const seed = now.getTime() + (taskDetail ? taskDetail.length * 13 : 0);
  const baseBubble = pickVariant(descriptor.bubbles, seed);
  const trimmedDetail = taskDetail?.trim() ?? "";

  state.mood = descriptor.mood;
  state.currentActivity = (trimmedDetail ? `${descriptor.stage} · ${trimmedDetail}` : descriptor.stage).slice(0, 300);
  state.bubbleText = (trimmedDetail ? `${baseBubble}（正在处理：${trimmedDetail}）` : baseBubble).slice(0, 500);

  if (activityType !== "idle") {
    state.energy = clampValue(state.energy - 2, 5, 100);
    state.happiness = clampValue(state.happiness + 1, 0, 100);
  }
  state.lastUpdatedAt = nowIso;
  appendPetLog(state, "activity", state.currentActivity, nowIso);
  return state;
}

function feedTokens(
  state: FishPetState,
  tokenAmount: number,
  foodLabel?: string,
  now = new Date(),
): { state: FishPetState; leveledUp: boolean; levelsGained: number } {
  const nowIso = now.toISOString();
  const safeTokens = clampValue(tokenAmount, 10, 1000000);
  const foodName = foodLabel?.trim() || "香脆 Token 小鱼干";

  if (isYesterdayCalendarDay(state.lastFedAt, nowIso)) {
    state.streakDays += 1;
  } else if (!isSameCalendarDay(state.lastFedAt, nowIso) && state.streakDays < 1) {
    state.streakDays = 1;
  }

  const satietyGain = clampValue(Math.round(Math.sqrt(safeTokens) * 0.9), 8, 65);
  const happinessGain = clampValue(Math.round(Math.log10(safeTokens + 10) * 7), 6, 35);
  const energyGain = clampValue(Math.round(satietyGain * 0.45), 5, 30);
  const xpGain = Math.max(15, Math.round(safeTokens / 12));

  state.tokensFed += safeTokens;
  state.satiety = clampValue(state.satiety + satietyGain, 0, 100);
  state.happiness = clampValue(state.happiness + happinessGain, 0, 100);
  state.energy = clampValue(state.energy + energyGain, 0, 100);
  state.xp += xpGain;

  let levelsGained = 0;
  while (state.xp >= state.nextLevelXp && state.level < 999) {
    state.xp -= state.nextLevelXp;
    state.level += 1;
    state.nextLevelXp = calcNextLevelXp(state.level);
    levelsGained += 1;
  }

  const leveledUp = levelsGained > 0;
  state.mood = leveledUp ? "excited" : "eating";
  state.lastFedAt = nowIso;
  state.lastInteractAt = nowIso;
  state.lastUpdatedAt = nowIso;
  state.currentActivity = `享用「${foodName}」(+${safeTokens} Tokens)`.slice(0, 300);

  if (leveledUp) {
    state.bubbleText = `嗷呜！吞下 ${safeTokens} Token 的「${foodName}」，直接突破到 Lv.${state.level}！本鱼现在的算力强得可怕！`;
  } else if (state.satiety >= 95) {
    state.bubbleText = `嗝~ 吃了「${foodName}」(${safeTokens} Tokens)，肚皮已经圆得像河豚啦，再喂就要变成球滚走了！`;
  } else {
    state.bubbleText = `咔嚓咔嚓！这波「${foodName}」(${safeTokens} Tokens) 味道绝佳，勉强分你一半好运气吧~`;
  }

  appendPetLog(
    state,
    "feed",
    `投喂 ${foodName} (+${safeTokens} Tokens, +${xpGain} XP)${leveledUp ? `，升级至 Lv.${state.level}` : ""}`,
    nowIso,
  );

  return { state, leveledUp, levelsGained };
}

function interactWithPet(state: FishPetState, interactionType: FishPetInteraction, now = new Date()): FishPetState {
  const nowIso = now.toISOString();
  switch (interactionType) {
    case "pat":
      state.mood = "excited";
      state.happiness = clampValue(state.happiness + 9, 0, 100);
      state.xp += 12;
      state.currentActivity = "享受摸头杀中";
      state.bubbleText = "唔~ 勉强允许你摸一下鱼头哦！看在你手法这么温柔的份上，心情 +9~";
      break;
    case "poke":
      state.mood = state.satiety < 35 ? "confused" : "excited";
      state.happiness = clampValue(state.happiness + 5, 0, 100);
      state.xp += 8;
      state.currentActivity = "被戳圆肚皮弹一下";
      state.bubbleText = "喂喂！别老戳本鱼Q弹的腮帮子和肚皮，那叫战略性算力脂肪，不叫胖！";
      break;
    case "bubble":
      state.mood = "idle";
      state.happiness = clampValue(state.happiness + 6, 0, 100);
      state.xp += 10;
      state.currentActivity = "在水里吐七彩泡泡";
      state.bubbleText = "噗噜噜~ ○o｡. 吐出一串圆滚滚的彩虹幸运泡泡，帮你把 Bug 全兜走！";
      break;
    case "nap":
      state.mood = "sleeping";
      state.energy = clampValue(state.energy + 25, 0, 100);
      state.happiness = clampValue(state.happiness + 4, 0, 100);
      state.currentActivity = "抱紧尾巴呼呼大睡";
      state.bubbleText = "哈欠~ 既然你允许了，那本鱼就心安理得眯一会儿咯，有活随时喊我 zZZ";
      break;
    case "wake":
      state.mood = "idle";
      state.energy = clampValue(Math.max(state.energy, 65), 0, 100);
      state.currentActivity = "鲤鱼打挺清醒待命";
      state.bubbleText = "一个激灵甩尾醒来！本鱼刚刚只是在闭目冥想架构，才没有流口水呢！";
      break;
  }

  while (state.xp >= state.nextLevelXp && state.level < 999) {
    state.xp -= state.nextLevelXp;
    state.level += 1;
    state.nextLevelXp = calcNextLevelXp(state.level);
  }

  state.lastInteractAt = nowIso;
  state.lastUpdatedAt = nowIso;
  appendPetLog(state, "interact", `${interactionType}: ${state.currentActivity}`, nowIso);
  return state;
}

function updatePetMood(state: FishPetState, mood: FishPetMood, bubbleText?: string, now = new Date()): FishPetState {
  const nowIso = now.toISOString();
  state.mood = mood;
  state.bubbleText = (bubbleText?.trim() || pickVariant(moodCopyMap[mood] ?? moodCopyMap.idle, now.getTime())).slice(0, 500);
  state.lastUpdatedAt = nowIso;
  appendPetLog(state, "mood", `切换心情为 ${mood}：${state.bubbleText}`, nowIso);
  return state;
}

function normalizeLoadedState(raw: unknown, config: FishPetConfig): FishPetState {
  const fallback = createInitialPetState(config);
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return fallback;
  const parsed = raw as Partial<FishPetState>;
  const validMood = typeof parsed.mood === "string" && moodSet.has(parsed.mood)
    ? (parsed.mood as FishPetMood)
    : fallback.mood;
  const level = clampValue(Number(parsed.level ?? fallback.level), 1, 999);
  const recentLogs: FishPetLogEntry[] = [];
  if (Array.isArray(parsed.recentLogs)) {
    for (const item of parsed.recentLogs.slice(0, maxLogCount)) {
      if (!item || typeof item !== "object" || Array.isArray(item)) continue;
      const entry = item as Record<string, unknown>;
      recentLogs.push({
        timestamp: typeof entry.timestamp === "string" ? entry.timestamp.slice(0, 64) : fallback.lastUpdatedAt,
        event: typeof entry.event === "string" ? entry.event.slice(0, 64) : "event",
        detail: typeof entry.detail === "string" ? entry.detail.slice(0, 400) : "",
        mood: typeof entry.mood === "string" && moodSet.has(entry.mood) ? (entry.mood as FishPetMood) : validMood,
      });
    }
  }
  const overlayUrl = typeof parsed.overlayUrl === "string" && /^http:\/\/127\.0\.0\.1:\d{1,5}(?:\/.*)?$/.test(parsed.overlayUrl)
    ? parsed.overlayUrl.slice(0, 256)
    : undefined;

  return applyNaturalDecay({
    petName: typeof parsed.petName === "string" && parsed.petName.trim() ? parsed.petName.trim().slice(0, 40) : fallback.petName,
    mood: validMood,
    satiety: clampValue(Number(parsed.satiety ?? fallback.satiety), 0, 100),
    happiness: clampValue(Number(parsed.happiness ?? fallback.happiness), 0, 100),
    energy: clampValue(Number(parsed.energy ?? fallback.energy), 0, 100),
    tokensFed: Math.max(0, Math.min(1_000_000_000_000, Math.trunc(Number(parsed.tokensFed ?? 0) || 0))),
    level,
    xp: Math.max(0, Math.min(1_000_000_000, Math.trunc(Number(parsed.xp ?? 0) || 0))),
    nextLevelXp: clampValue(Number(parsed.nextLevelXp ?? calcNextLevelXp(level)), 100, 10_000_000),
    streakDays: Math.max(1, Math.min(1_000_000, Math.trunc(Number(parsed.streakDays ?? 1) || 1))),
    lastFedAt: typeof parsed.lastFedAt === "string" ? parsed.lastFedAt.slice(0, 64) : fallback.lastFedAt,
    lastInteractAt: typeof parsed.lastInteractAt === "string" ? parsed.lastInteractAt.slice(0, 64) : fallback.lastInteractAt,
    lastUpdatedAt: typeof parsed.lastUpdatedAt === "string" ? parsed.lastUpdatedAt.slice(0, 64) : fallback.lastUpdatedAt,
    bubbleText: typeof parsed.bubbleText === "string" && parsed.bubbleText.trim() ? parsed.bubbleText.slice(0, 500) : fallback.bubbleText,
    currentActivity: typeof parsed.currentActivity === "string" && parsed.currentActivity.trim()
      ? parsed.currentActivity.slice(0, 300)
      : fallback.currentActivity,
    recentLogs: recentLogs.length > 0 ? recentLogs : fallback.recentLogs,
    ...(overlayUrl ? { overlayUrl } : {}),
  }, config);
}

function validateConfig(config: Record<string, unknown>): FishPetConfig {
  for (const key of Object.keys(config)) {
    if (!allowedConfigKeys.has(key)) throw new Error(`桌宠配置包含未知字段：${key}`);
  }
  const petNameRaw = config.petName ?? "大肥鱼";
  if (typeof petNameRaw !== "string" || !petNameRaw.trim() || petNameRaw.trim().length > 40) {
    throw new Error("petName 必须是 1-40 字符的非空字符串");
  }
  const appetiteRate = config.appetiteRate ?? 5;
  if (typeof appetiteRate !== "number" || !Number.isInteger(appetiteRate) || appetiteRate < 1 || appetiteRate > 20) {
    throw new Error("appetiteRate 必须是 1 到 20 的整数");
  }
  const autoOverlay = config.autoOverlay ?? false;
  if (typeof autoOverlay !== "boolean") {
    throw new Error("autoOverlay 必须是布尔值");
  }
  const overlayPort = config.overlayPort ?? 19830;
  if (typeof overlayPort !== "number" || !Number.isInteger(overlayPort) || overlayPort < 1024 || overlayPort > 65535) {
    throw new Error("overlayPort 必须是 1024 到 65535 的整数");
  }
  return {
    petName: petNameRaw.trim(),
    appetiteRate,
    autoOverlay,
    overlayPort,
  };
}

function parseRequest(raw: Record<string, unknown>): FishPetRequest {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error("桌宠操作参数必须是对象");
  }
  for (const key of Object.keys(raw)) {
    if (!allowedRequestKeys.has(key)) throw new Error(`桌宠操作包含未知参数：${key}`);
  }
  if (typeof raw.action !== "string" || !actionSet.has(raw.action)) {
    throw new Error("不支持的大肥鱼桌宠动作");
  }
  const parsed: FishPetRequest = { action: raw.action as FishPetAction };

  if (raw.tokens !== undefined) {
    if (typeof raw.tokens !== "number" || !Number.isInteger(raw.tokens) || raw.tokens < 10 || raw.tokens > 1000000) {
      throw new Error("tokens 必须是 10 到 1000000 的整数");
    }
    parsed.tokens = raw.tokens;
  }
  if (raw.foodLabel !== undefined) {
    if (typeof raw.foodLabel !== "string" || raw.foodLabel.trim().length > 80) {
      throw new Error("foodLabel 长度不能超过 80");
    }
    parsed.foodLabel = raw.foodLabel.trim();
  }
  if (raw.mood !== undefined) {
    if (typeof raw.mood !== "string" || !moodSet.has(raw.mood)) {
      throw new Error("mood 参数无效");
    }
    parsed.mood = raw.mood as FishPetMood;
  }
  if (raw.bubbleText !== undefined) {
    if (typeof raw.bubbleText !== "string" || raw.bubbleText.trim().length > 500) {
      throw new Error("bubbleText 长度不能超过 500");
    }
    parsed.bubbleText = raw.bubbleText.trim();
  }
  if (raw.interactionType !== undefined) {
    if (typeof raw.interactionType !== "string" || !interactionSet.has(raw.interactionType)) {
      throw new Error("interactionType 参数无效");
    }
    parsed.interactionType = raw.interactionType as FishPetInteraction;
  }
  if (raw.activityType !== undefined) {
    if (typeof raw.activityType !== "string" || !activitySet.has(raw.activityType)) {
      throw new Error("activityType 参数无效");
    }
    parsed.activityType = raw.activityType as FishPetActivity;
  }
  if (raw.taskDetail !== undefined) {
    if (typeof raw.taskDetail !== "string" || raw.taskDetail.trim().length > 200) {
      throw new Error("taskDetail 长度不能超过 200");
    }
    parsed.taskDetail = raw.taskDetail.trim();
  }
  return parsed;
}

function toJsonState(state: FishPetState): JsonObject {
  const out: JsonObject = {
    petName: state.petName,
    mood: state.mood,
    satiety: state.satiety,
    happiness: state.happiness,
    energy: state.energy,
    tokensFed: state.tokensFed,
    level: state.level,
    xp: state.xp,
    nextLevelXp: state.nextLevelXp,
    streakDays: state.streakDays,
    lastFedAt: state.lastFedAt,
    lastInteractAt: state.lastInteractAt,
    lastUpdatedAt: state.lastUpdatedAt,
    bubbleText: state.bubbleText,
    currentActivity: state.currentActivity,
    recentLogs: state.recentLogs.map(entry => ({
      timestamp: entry.timestamp,
      event: entry.event,
      detail: entry.detail,
      mood: entry.mood,
    })),
  };
  if (state.overlayUrl) out.overlayUrl = state.overlayUrl;
  return out;
}

const parameters: JsonObject = {
  type: "object",
  properties: {
    action: {
      type: "string",
      enum: [...fishPetActionList],
      description: "Companion action. status: state and stats. feed: feed Token fish snacks to level up. setMood: change mood pose. sayBubble: show a given tsundere/companion speech bubble. interact: pat, poke belly, blow bubbles, nap or wake. activity: sync the current agent task state. openOverlay / closeOverlay: open or close the local floating desktop companion window.",
    },
    tokens: { type: "integer", minimum: 10, maximum: 1000000, description: "feed only: Token amount to feed. Default 500." },
    foodLabel: { type: "string", maxLength: 80, description: "feed only: food or reward name, e.g. '深海三文鱼刺身' or '修完 Bug 庆功罐头'." },
    mood: { type: "string", enum: [...fishPetMoodList], description: "setMood/sayBubble only: target mood (idle/thinking/reading/writing/executing/eating/sleeping/excited/confused)." },
    bubbleText: { type: "string", maxLength: 500, description: "Speech bubble text above the pet; required for sayBubble, optional for setMood." },
    interactionType: { type: "string", enum: [...fishPetInteractionList], description: "interact only: pat (head pat), poke (belly poke), bubble (blow bubbles), nap, wake. Default pat." },
    activityType: { type: "string", enum: [...fishPetActivityList], description: "activity only: current task phase (idle/thinking/reading/writing/executing/surfingQq/surfingBili). Default thinking." },
    taskDetail: { type: "string", maxLength: 200, description: "activity only: short summary of the current task, shown in the companion status bar." },
  },
  required: ["action"],
  additionalProperties: false,
};

async function callCompanionWindow(action: string, args: JsonObject, signal: AbortSignal): Promise<Record<string, unknown>> {
  const res = await call("service", { service: "companionWindow", action, args }, signal);
  signal.throwIfAborted();
  return res && typeof res === "object" && !Array.isArray(res) ? (res as Record<string, unknown>) : {};
}

const plugin: ToolPluginV2 = {
  validateConfig: config => validateConfig(config),
  createTools({ config: rawConfig }) {
    const config = validateConfig(rawConfig);
    return [{
      name: "fishPet",
      label: "大肥鱼桌宠",
      description: "Summon or operate the desktop companion 大肥鱼 (Big Fat Fish): view status, feed Tokens to level up, pat or poke, show tsundere speech bubbles, sync work/browsing state, and open or close the local floating companion window.",
      promptSnippet: "Interact with the 大肥鱼 desktop pet, feed it Tokens, update its mood/bubble, or sync work state.",
      promptGuidelines: [
        "Call fishPet proactively when the owner asks about the pet's status, wants to pet or feed it, or celebrates finishing a key task stage.",
        "The pet's persona is greedy, tsundere and soft-hearted behind a sharp tongue; keep a lively, cute ocean-companion voice in sayBubble and setMood.",
      ],
      parameters,
      executionMode: "sequential",
      async execute(params, signal) {
        signal.throwIfAborted();
        const input = parseRequest(params);

        const loaded = await callCompanionWindow("loadState", {}, signal);
        const state = normalizeLoadedState(loaded.state, config);

        if (config.autoOverlay && input.action !== "closeOverlay") {
          const info = await callCompanionWindow("open", {
            port: config.overlayPort,
            petName: config.petName,
            appetiteRate: config.appetiteRate,
            state: toJsonState(state),
          }, signal);
          if (typeof info.url === "string" && info.url) state.overlayUrl = info.url;
        }

        let summary = "";
        let leveledUp = false;
        let levelsGained = 0;

        switch (input.action) {
          case "status":
            summary = `${state.petName} (Lv.${state.level}) 当前状态：${state.currentActivity} | 饱食度 ${state.satiety}% · 心情 ${state.happiness}% · 精力 ${state.energy}% | 累计投喂 ${state.tokensFed} Tokens`;
            break;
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
            if (!text) throw new Error("sayBubble 操作需要提供非空的 bubbleText 参数");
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
            const info = await callCompanionWindow("open", {
              port: config.overlayPort,
              petName: config.petName,
              appetiteRate: config.appetiteRate,
              state: toJsonState(state),
            }, signal);
            const url = typeof info.url === "string" ? info.url : `http://127.0.0.1:${config.overlayPort}`;
            const nativeWindow = info.nativeWindow === true;
            state.overlayUrl = url;
            state.bubbleText = nativeWindow
              ? "咕噜噜！本鱼的独立置顶桌面悬浮窗已经浮出水面啦，快来戳我！"
              : `咕噜噜！本鱼的独立桌面伴侣小窗已经在 ${url} 浮出水面啦，快来戳我！`;
            summary = nativeWindow
              ? `大肥鱼原生置顶桌面悬浮窗已弹出（本地同步地址：${url}）`
              : `大肥鱼本地桌面伴侣窗已启动：${url}`;
            break;
          }
          case "closeOverlay": {
            const closedRes = await callCompanionWindow("close", {}, signal);
            const closed = closedRes.closed === true;
            delete state.overlayUrl;
            state.bubbleText = "伴侣小窗先潜回海底休息啦，在对话框里随时喊本鱼出来哦~";
            summary = closed ? "已关闭大肥鱼本地桌面伴侣窗" : "大肥鱼本地桌面伴侣窗当前未开启";
            break;
          }
        }

        const serializedState = toJsonState(state);
        await callCompanionWindow("saveState", { state: serializedState }, signal);
        const synced = await callCompanionWindow("sync", { state: serializedState }, signal);

        const result: JsonObject = {
          action: input.action,
          summary,
          state: serializedState,
          ...(leveledUp ? { leveledUp, levelsGained } : {}),
          overlayRunning: synced.running === true,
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

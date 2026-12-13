import { clientApi } from "@coda/contracts/clientApi";
import { computed, reactive, ref, watch } from "vue";
import axios from "axios";
import { toast } from "@/components/ui/toast";
import { confirmDialog } from "@/components/ui/confirmDialog";
import type { BotPresetId } from "@coda/bot";
import { parseCustomModelKey } from "@coda/contracts/customModel";
import { magpieDefaultModel, saveSettings, settings } from "@/stores/settings";
import { notifyAttention } from "@/lib/notifications";
import { avatarFaces } from "./avatarFaces";

export const deletionNotice = "已绑定设备会同步删除。若两端同时修改，合并时会保留冲突内容。";

export async function confirmMessageRemoval(reply: boolean) {
  return confirmDialog.confirm(
    (reply ? "将删除这条提问对应的回复，保留原消息。" : "将删除这条消息及其附件引用。") + deletionNotice,
    reply ? "删除回复" : "删除消息",
    { type: "warning", confirmButtonText: "删除", cancelButtonText: "取消" },
  ).then(() => true, () => false);
}

// 与服务端 utils/bot/registry 与 bots 的返回保持一致。
export type BotSchedule = { kind: "daily"; time: string } | { kind: "once"; at: string } | { kind: "interval"; minutes: number };
export type BotTimer = {
  id: string; title: string; prompt: string; schedule: BotSchedule; enabled: boolean; modelId: string;
  lastRunAt?: string; lastError?: string; nextRunAt?: string;
};
export type BotIntro = { greeting: string; suggestions: string[] };
export type BotSummary = {
  file: string; storeId: string; name: string; modified: string; preview: string; running: boolean;
  intro?: BotIntro; members?: string[]; timers: BotTimer[];
  // 默认 Coda：每台设备唯一，无法删除，未自定义时使用默认形象。
  isDefault?: boolean;
  // 新建单个 Coda 时选的预设 id（见 @coda/bot 的 botPresetIds）。
  preset?: BotPresetId;
  // 单个 Coda 的专属角色人设（由角色卡导入或对话内设定）。
  persona?: string;
  // 单个 Coda 绑定的默认文件夹工作区绝对路径。
  workspace?: string;
  // 单个 Coda 的头像：内置形象 id 或自定义图片相对路径（assets/avatars/...）；老的 Coda 没有，仍是色块头像。
  avatar?: string;
};

export type BotFolder = { id: string; name: string; items: string[] };

// bot 与分组由 bot 页面统一加载与轮询，卡牌栏、对话和工具卡片共用；botDirectory 为当前 Coda 顶层目录（~/.coda）。
export const botDirectory = ref<string>();
export const bots = ref<BotSummary[]>([]);
export const folders = ref<BotFolder[]>([]);
export const dockOrder = ref<string[]>([]);

export function errorMessage(error: unknown, fallback: string) {
  if (axios.isAxiosError<{ message?: string }>(error)) return error.response?.data?.message || fallback;
  return error instanceof Error && error.message ? error.message : fallback;
}

export async function botRequest<T>(method: "get" | "post" | "patch" | "delete", url: string, data?: object) {
  const response = await axios.request<{ code: number; data: T; message?: string }>({
    method,
    url,
    timeout: 15000,
    headers: { "x-coda-workspace": "1" },
    ...(method === "get" ? { params: data } : { data }),
  });
  if (response.data.code !== 200) throw new Error(response.data.message || "Coda 暂时不可用，请重试");
  return response.data.data;
}

let generation = 0;
let initializedRunningSnapshot = false;
const knownRunningSingleBots = new Set<string>();
const knownRunningGroups = new Set<string>();
// 上次列表里正在群聊的成员：成员卡的 running 也会因群聊而亮起，群聊的完成提醒按群发，不再逐个成员重复。
let knownGroupBusyMembers = new Set<string>();
// 已打开房间流的群聊：完成提醒由 groupRoomStream 按成员回复发；没打开的群聊由 loadBots 按群卡 running 由真变假补发。
const liveGroupRooms = new Map<string, number>();

export function trackLiveGroupRoom(file: string, live: boolean) {
  const count = (liveGroupRooms.get(file) ?? 0) + (live ? 1 : -1);
  if (count > 0) liveGroupRooms.set(file, count);
  else liveGroupRooms.delete(file);
}

// 房间流已为这一轮发过完成提醒：之后列表刷新看到群卡停下也不再补发。
export function markGroupDoneNotified(file: string) {
  knownRunningGroups.delete(file);
}

export async function loadBots() {
  const current = ++generation;
  const list = await botRequest<{ bots: BotSummary[]; folders: BotFolder[]; dockOrder?: string[] }>("get", clientApi.botList.path);
  if (current === generation) {
    const groupBusyMembers = new Set(list.bots.flatMap(bot => bot.members && bot.running ? bot.members : []));
    if (initializedRunningSnapshot) {
      for (const bot of list.bots) {
        if (bot.members) {
          if (!bot.running && knownRunningGroups.has(bot.file) && !liveGroupRooms.has(bot.file)) {
            notifyAttention({
              kind: "done",
              title: `${bot.name} 已完成回复`,
              body: bot.preview || undefined,
              dedupeKey: `groupDone:${bot.file}`,
            });
          }
          continue;
        }
        if (knownGroupBusyMembers.has(bot.file) || groupBusyMembers.has(bot.file)) continue;
        if (!bot.running && knownRunningSingleBots.has(bot.file)) {
          notifyAttention({
            kind: "done",
            title: `${bot.name} 已完成回复`,
            body: bot.preview || undefined,
            dedupeKey: `done:${bot.file}`,
          });
        }
      }
    }
    knownRunningSingleBots.clear();
    knownRunningGroups.clear();
    for (const bot of list.bots) {
      if (bot.running) (bot.members ? knownRunningGroups : knownRunningSingleBots).add(bot.file);
    }
    knownGroupBusyMembers = groupBusyMembers;
    initializedRunningSnapshot = true;
    bots.value = list.bots;
    folders.value = list.folders;
    dockOrder.value = list.dockOrder ?? [];
  }
  return list.bots;
}

export function findBot(file: string) {
  return bots.value.find(bot => bot.file === file);
}

// 按 file、storeId（含 @名称(cd-...) 内嵌格式）或唯一精确名称查找 Coda（singleOnly 为 true 时仅匹配单个 Coda，排除群聊）。
export function findBotByRef(rawRef: string, options?: { singleOnly?: boolean }) {
  const trimmed = rawRef.trim();
  if (!trimmed) return undefined;
  const singleOnly = options?.singleOnly === true;
  const clean = trimmed.replace(/^[(@＠\s]+|[)）\s]+$/g, "").trim();
  const embeddedStoreId = /(?:^|[^\w-])(cd-[0-9a-f-]{8,})(?=$|[^\w-])/i.exec(trimmed)?.[1]?.toLowerCase();
  const byId = findBot(trimmed)
    ?? findBot(clean)
    ?? bots.value.find(item => item.storeId.toLowerCase() === clean.toLowerCase() || (embeddedStoreId !== undefined && item.storeId.toLowerCase() === embeddedStoreId));
  if (byId) return singleOnly && byId.members ? undefined : byId;
  const cleanName = trimmed.replace(/^[@＠]+/, "").trim().toLowerCase();
  const exact = bots.value.filter(item => (!singleOnly || !item.members) && item.name.trim().toLowerCase() === cleanName);
  return exact.length === 1 ? exact[0] : undefined;
}

// 会话文件名以创建时间开头：卡牌按创建先后排，新 bot 排在最后，回复时位置不跳动；默认 Coda 永远排在最前。
export function byCreation(left: BotSummary, right: BotSummary) {
  if (Boolean(left.isDefault) !== Boolean(right.isDefault)) return left.isDefault ? -1 : 1;
  return left.file.localeCompare(right.file);
}

export function isDefaultBot(file: string) {
  return Boolean(findBot(file)?.isDefault);
}

export function folderOf(file: string) {
  return folders.value.find(folder => folder.items.includes(file));
}

export function nextFolderName() {
  let index = folders.value.length + 1;
  while (folders.value.some(folder => folder.name === `分组 ${index}`)) index++;
  return `分组 ${index}`;
}

// 分组操作完成后重新读取列表；失败原样抛出，由调用方提示。
export async function createFolder(name: string, items: string[]) {
  const folder = await botRequest<BotFolder>("post", "/api/bot/folder/save", { name, items });
  await loadBots();
  return folder;
}

export async function renameFolder(id: string, name: string) {
  await botRequest("post", "/api/bot/folder/save", { id, name });
  await loadBots();
}

// 逐张移动，已在目标分组的跳过；中途失败时已移动的保留，列表照常刷新。
export async function moveToFolder(files: string[], folder: string | null) {
  try {
    for (const file of files.filter(item => (folderOf(item)?.id ?? null) !== folder)) {
      await botRequest("post", "/api/bot/folder/move", { file, folder });
    }
  } finally {
    await loadBots();
  }
}

export async function removeFolder(id: string) {
  await botRequest("delete", "/api/bot/folder/remove", { id });
  await loadBots();
}

// 卡牌栏顶层顺序：默认按创建先后（分组排在最早成员的位置），保存过的 dockOrder 在前，其余按默认补齐。
// 只含仍存在的 Coda 与至少有一个现存成员的分组；桌面卡牌栏与手机卡牌带共用。
export function effectiveDockKeys(): string[] {
  const placed = new Set<string>();
  const defaults: string[] = [];
  for (const bot of [...bots.value].sort(byCreation)) {
    if (placed.has(bot.file)) continue;
    const folder = folders.value.find(item => item.items.includes(bot.file));
    if (!folder) {
      defaults.push(bot.file);
      continue;
    }
    folder.items.forEach(file => placed.add(file));
    defaults.push(`folder:${folder.id}`);
  }
  if (!dockOrder.value.length) return defaults;
  const rest = new Set(defaults);
  const ordered = dockOrder.value.filter(key => rest.delete(key));
  return [...ordered, ...rest];
}

export async function saveDockOrder(options: { dockOrder?: string[]; folderId?: string; folderItems?: string[] }) {
  if (options.dockOrder) dockOrder.value = options.dockOrder;
  if (options.folderId && options.folderItems) {
    folders.value = folders.value.map(folder => folder.id === options.folderId ? { ...folder, items: options.folderItems! } : folder);
  }
  try {
    await botRequest("post", "/api/bot/dock/order", options);
  } finally {
    await loadBots();
  }
}

// 按住 Shift 点选的卡牌：一起拖动，或右键一起整理、删除；不改变正在对话的 bot。
export const selectedCards = ref<string[]>([]);

export function toggleCardSelection(file: string) {
  selectedCards.value = selectedCards.value.includes(file) ? selectedCards.value.filter(item => item !== file) : [...selectedCards.value, file];
}

// 是否停在新建页：卡牌栏的「+」和 macOS 菜单的新建 Coda 都打开它。
export const creatingBot = ref(false);

// 主人在 Coda 里手动选的模型与思考强度：存在应用设置 botLastModel（数据目录，重装和更新都不动），所有 Coda 共用。
// 新建 Coda、还没选过模型的会话和会话模型已不可用时沿用；是否仍可用由 modelPopover 按当前模型列表判断。
export type BotModelPick = { modelId: string; thinkingLevel: string; contextWindow?: number; maxOutputTokens?: number };
function isMagpiePick(modelId: unknown): boolean {
  return typeof modelId === "string" && parseCustomModelKey(modelId.trim())?.providerId === "magpie";
}
export const botLastModel = computed<BotModelPick | undefined>(() => {
  if (magpieDefaultModel.value) {
    return { modelId: magpieDefaultModel.value, thinkingLevel: "" };
  }
  const saved = settings.value.botLastModel as Partial<BotModelPick> | undefined;
  return saved?.modelId && !isMagpiePick(saved.modelId)
    ? { modelId: saved.modelId, thinkingLevel: saved.thinkingLevel ?? "" }
    : undefined;
});
export function rememberBotModel(pick: BotModelPick) {
  if (isMagpiePick(pick.modelId)) return;
  saveSettings(() => ({ botLastModel: pick })).catch(() => { toast.warning("模型选择没能保存，下次打开时可能不会沿用"); });
}

// 新建页选中的群聊成员：点选，或把底部单个 Coda 的卡牌拖到新建页；与服务端一致最多 12 位。
export const maxMembers = 12;
export const pickedMembers = ref<string[]>([]);

export function canPickMember(file: string) {
  const bot = findBot(file);
  return Boolean(bot && !bot.members) && !pickedMembers.value.includes(file) && pickedMembers.value.length < maxMembers;
}

// 正在卡牌上改名的 bot（`bot:<file>`）或分组（`folder:<id>`）：右键菜单「重命名」开始，回车或失焦保存，Esc 取消。
export const renamingCard = ref<string>();

export async function renameBot(directory: string | undefined, file: string, name: string) {
  await botRequest("patch", clientApi.agentRename.path, { directory, sessionFile: file, name });
  await loadBots();
}

export async function updateBotWorkspace(file: string, directory: string | null) {
  const updated = await botRequest<BotSummary>("post", "/api/bot/workspace/save", { file, directory });
  await loadBots();
  return updated;
}

export async function updateBotAvatar(
  file: string,
  input: { action?: "set" | "reset"; avatar?: string; dataBase64?: string },
) {
  const updated = await botRequest<BotSummary>("post", "/api/bot/avatar/save", { file, ...input });
  await loadBots();
  return updated;
}

export async function addGroupMembers(file: string, members: string[]) {
  const updated = await botRequest<BotSummary>("post", clientApi.botMembersSave.path, { file, members });
  await loadBots();
  return updated;
}

// 还有待执行的例行任务（已执行过的单次任务不算）。
export function hasPendingTimer(bot: BotSummary) {
  return bot.timers.some(timer => timer.enabled && timer.nextRunAt);
}

// 正在查看详情的 Coda 或群聊（会话文件名）：卡牌右键「详情」、群聊里右键成员头像「详情」打开，页面右侧空白够宽时直接显示，否则弹窗。
export const detailBot = ref<string>();

export function describeTimer(timer: BotTimer) {
  const { schedule } = timer;
  const plan = schedule.kind === "daily" ? `每天 ${schedule.time}`
    : schedule.kind === "once" ? `${formatBotTime(schedule.at)} 执行一次` : `每 ${schedule.minutes} 分钟检查一次`;
  if (!timer.enabled) return `${plan} · 已暂停`;
  if (timer.nextRunAt) return `${plan} · 下次 ${formatBotTime(timer.nextRunAt)}`;
  return timer.lastRunAt ? `${plan} · 已于 ${formatBotTime(timer.lastRunAt)} 执行` : plan;
}

// 今天、昨天只写时刻，更早的带日期。
export function formatBotTime(time: number | string) {
  const date = new Date(time);
  const clock = `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  const day = (value: Date) => new Date(value.getFullYear(), value.getMonth(), value.getDate()).getTime();
  const days = Math.round((day(new Date()) - day(date)) / 86400000);
  if (days === 0) return `今天 ${clock}`;
  if (days === 1) return `昨天 ${clock}`;
  if (days === -1) return `明天 ${clock}`;
  return `${date.getFullYear() === new Date().getFullYear() ? "" : `${date.getFullYear()}年`}${date.getMonth() + 1}月${date.getDate()}日 ${clock}`;
}

// 头像按会话文件名取色与形状，改名后不变。
export function botLook(file: string) {
  let hash = 0;
  for (const char of file) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return { color: hash % 12, shape: (hash >>> 4) % 5 };
}

// 卡面淡色跟着头像走：形象头像用发色，自定义图片或色块头像用会话哈希色；群聊取第一位成员。
export function botTint(file: string): string {
  const bot = findBot(file);
  if (bot?.members?.length) return botTint(bot.members[0]);
  const avatarId = bot?.avatar ?? (bot?.isDefault ? "codaAvatar" : "");
  const color = avatarFaces[avatarId]?.color;
  return color ?? `var(--uiNode${botLook(file).color}Mid)`;
}

// 分组的淡色渐变色标：取前四个成员的头像色（与卡面上的头像一致），去重后各自按 --uiFolderTintMix 淡入卡面底色；
// 只有一种颜色时重复一次，保证能组成渐变。没有成员时返回空串，由样式退回品牌淡底。
export function folderWashStops(files: readonly string[]): string {
  const colors = [...new Set(files.slice(0, 4).map(botTint))];
  if (!colors.length) return "";
  const stops = colors.map(color => `color-mix(in oklch, ${color} var(--uiFolderTintMix), var(--uiBgElevated))`);
  return (stops.length === 1 ? [stops[0], stops[0]] : stops).join(", ");
}

// 实时追踪当前页面已打开会话与群聊/跨 Coda 调用中正在运行的成员，不等待 4 秒列表轮询即可点亮对应卡牌状态。
const liveBotSessions = reactive(new Map<string, { running: boolean; members: Map<string, string> }>());

export function setLiveBotActivity(sessionFile: string, state: { running: boolean; members: Map<string, string> } | null) {
  if (!state || (!state.running && !state.members.size)) {
    liveBotSessions.delete(sessionFile);
    return;
  }
  liveBotSessions.set(sessionFile, state);
}

export function liveBotActivityLabel(file: string): string | undefined {
  for (const state of liveBotSessions.values()) {
    const label = state.members.get(file);
    if (label) return label;
  }
  return undefined;
}

export function isBotRunning(bot: Pick<BotSummary, "file" | "running">): boolean {
  if (bot.running) return true;
  if (liveBotSessions.get(bot.file)?.running) return true;
  return Boolean(liveBotActivityLabel(bot.file));
}

// 当前正在查看的 Coda 会话文件（桌面由 botMode 同步，手机由 mobileStage 同步；切走页面或停在新建页时为 undefined）。
export const activeBotFile = ref<string>();
const unreadBotFiles = ref<Set<string>>(new Set());

export function setActiveBot(file: string | undefined) {
  activeBotFile.value = file;
  if (file) clearBotUnread(file);
}

// 未读基线：每张卡上次看过时的预览与修改时间。卡牌结束运行后预览与修改时间都比基线新了，才算有新回复；
// 群聊成员与被别的 Coda 调用的成员卡也会显示运行中，但成员自己的会话没有新内容，不亮未读。
const seenBots = new Map<string, { modified: string; preview: string }>();

export function clearBotUnread(file: string) {
  const bot = bots.value.find(item => item.file === file);
  if (bot) seenBots.set(file, { modified: bot.modified, preview: bot.preview });
  if (!unreadBotFiles.value.has(file)) return;
  const next = new Set(unreadBotFiles.value);
  next.delete(file);
  unreadBotFiles.value = next;
}

export function isBotUnread(bot: Pick<BotSummary, "file" | "running">): boolean {
  if (isBotRunning(bot)) return false;
  return unreadBotFiles.value.has(bot.file);
}

watch(
  () => bots.value.map(bot => ({ file: bot.file, running: isBotRunning(bot), modified: bot.modified, preview: bot.preview })),
  list => {
    const valid = new Set(list.map(item => item.file));
    for (const file of seenBots.keys()) {
      if (!valid.has(file)) seenBots.delete(file);
    }
    const next = new Set([...unreadBotFiles.value].filter(file => valid.has(file)));
    for (const item of list) {
      const seen = seenBots.get(item.file);
      if (!seen || item.file === activeBotFile.value) {
        seenBots.set(item.file, { modified: item.modified, preview: item.preview });
      } else if (!item.running && item.preview && item.preview !== seen.preview && item.modified !== seen.modified) {
        next.add(item.file);
        seenBots.set(item.file, { modified: item.modified, preview: item.preview });
      }
    }
    if (next.size !== unreadBotFiles.value.size || [...next].some(file => !unreadBotFiles.value.has(file))) {
      unreadBotFiles.value = next;
    }
  },
  { immediate: true },
);

// 头像表情跟着对话状态：默认平静，回复或被调用协作中沉思，刚回完（2 分钟内）微笑。睡觉表情已支持，暂不按空闲时长自动切换。
export type BotMood = "calm" | "smile" | "think" | "sleep";
const smileWindowMs = 2 * 60_000;
export const moodClock = ref(Date.now());
setInterval(() => { moodClock.value = Date.now(); }, 30_000);

export function botMood(bot: Pick<BotSummary, "file" | "running" | "modified">): BotMood {
  if (isBotRunning(bot)) return "think";
  return moodClock.value - Date.parse(bot.modified) < smileWindowMs ? "smile" : "calm";
}

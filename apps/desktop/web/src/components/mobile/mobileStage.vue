<template>
  <main class="mobileStage" :class="{ keyboardUp: keyboardOpen, isPrintingUsage: usagePrinting }">
    <header class="stageBar">
      <button class="mobileIconButton profileButton" :class="{ isSignedIn: account.signedIn }" type="button" :aria-label="account.signedIn ? `设置（已登录 ${accountName}）` : '设置'" @click="openSettings()">
        <span v-if="account.signedIn" class="profileInitial">{{ accountInitial }}</span>
        <icon-user v-else :size="22" />
      </button>
      <div class="stageTitle">
        <button v-if="currentBot" class="titleButton" type="button" :aria-label="`${currentBot.name} 的操作`" @click="openActions({ kind: 'bot', file: currentBot.file })">
          <strong>{{ currentBot.name }}</strong>
        </button>
        <strong v-else class="titleButton">Coda</strong>
        <button class="hostChip" :class="hostState.tone" type="button" :aria-label="`运行位置：${hostState.label}，点按管理连接`" @click="connectVisible = true">
          <span class="hostDot" aria-hidden="true" />
          <span class="hostLabel">{{ hostState.label }}</span>
        </button>
      </div>
      <button v-if="mobileUpdate?.available" class="mobileIconButton updateButton" type="button" :aria-label="`下载新版本 v${mobileUpdate.version}`" @click="openMobileUpdate()"><icon-download :size="22" /></button>
      <button class="mobileIconButton" type="button" aria-label="新建 Coda" @click="openCreate"><icon-plus :size="24" /></button>
    </header>

    <!-- 已打开的会话保持挂载：切到别的牌、打开设置都不取消正在接收的回复。 -->
    <section class="stageChat" :aria-busy="loading">
      <botChat
        v-for="bot in openedBots"
        :key="bot.file"
        :ref="el => setChatRef(bot.file, el)"
        v-show="bot.file === current"
        :bot="bot"
        :active="screen === 'stage' && bot.file === current"
        @open="selectBot"
        @detail="file => openActions({ kind: 'bot', file })" />
      <div v-if="error" class="stageNotice" role="alert">
        <p>{{ error }}</p>
        <actionButton variant="secondary" size="medium" compactTouch @click="load">重试</actionButton>
      </div>
    </section>

    <cardRail class="stageRail" :inert="usagePrinting" :active="current" @select="selectBot" @create="openCreate" @action="openActions" />

    <!-- 设置是从底部滑到状态栏下方的卡片浮窗，舞台原位保留；点遮罩收起，二级面板在卡片内左右切换。 -->
    <transition name="mobileSheet">
      <div v-if="screen === 'settings'" class="mobileSheetLayer" @click.self="closeSettings">
        <mobileSettings class="mobileSheetCard" :panel="settingsPanel" @back="goBack" @close="closeSettings" @openPanel="openSettings" @connect="connectVisible = true" />
      </div>
    </transition>

    <modalDialog v-model="actionsVisible" width="360px">
      <template #header="{ titleId, titleClass }"><span :id="titleId" :class="titleClass">{{ actionTitle }}</span></template>
      <div v-if="actionTarget?.kind === 'bot' && actionBot" class="actionList">
        <button class="mobileRow" type="button" @click="runAction('rename')"><icon-pencil :size="22" /><span class="rowText">重命名</span></button>
        <button v-if="!actionBot.members && canEditAvatar" class="mobileRow" type="button" @click="runAction('avatar')"><icon-photo :size="22" /><span class="rowText">更换头像</span></button>
        <button class="mobileRow" type="button" @click="runAction('folder')"><icon-folder :size="22" /><span class="rowText">移到分组</span><span class="rowValue">{{ folderOf(actionBot.file)?.name ?? "未分组" }}</span></button>
        <button class="mobileRow" type="button" @click="runAction('library')"><icon-books :size="22" /><span class="rowText">资料库</span></button>
        <button v-if="actionBot.members" class="mobileRow" type="button" @click="runAction('members')"><icon-users :size="22" /><span class="rowText">成员</span><span class="rowValue">{{ actionBot.members.length }} 位</span></button>
        <button v-if="!actionBot.isDefault" class="mobileRow dangerRow" type="button" @click="runAction('remove')"><icon-trash :size="22" /><span class="rowText">删除</span></button>
      </div>
      <div v-else-if="actionTarget?.kind === 'folder'" class="actionList">
        <button class="mobileRow" type="button" @click="runAction('renameFolder')"><icon-pencil :size="22" /><span class="rowText">重命名分组</span></button>
        <button class="mobileRow" type="button" @click="runAction('ungroup')"><icon-folder-off :size="22" /><span class="rowText">解散分组</span><span class="rowValue">成员保留</span></button>
      </div>
    </modalDialog>

    <modalDialog v-model="createVisible" width="400px">
      <template #header="{ titleId, titleClass }"><span :id="titleId" :class="titleClass">新建 Coda</span></template>
      <form class="createForm" @submit.prevent="create">
        <button v-if="canEditAvatar" type="button" class="avatarTrigger" aria-label="选择或上传头像" :disabled="creating" @click="createAvatarPickerVisible = true">
          <botAvatar :neutral="!createDraftAvatarPreview" :avatar="createDraftAvatarPreview" :size="72" />
          <span class="avatarBadge" aria-hidden="true"><icon-camera :size="14" /></span>
        </button>
        <botAvatar v-else neutral :size="72" />
        <label for="mobileBotName">名称</label>
        <textInput id="mobileBotName" v-model="newName" :maxlength="40" :disabled="creating" aria-label="Coda 名称" />
        <label>模型</label>
        <modelPopover v-model="newModel" v-model:reasoningEffort="newThinking" :disabled="creating" :fallback="botLastModel" @picked="rememberBotModel" />
        <actionButton variant="ink" size="medium" nativeType="submit" :disabled="!newName.trim()" :loading="creating">创建</actionButton>
      </form>
    </modalDialog>

    <modalDialog v-model="folderVisible" width="320px">
      <template #header="{ titleId, titleClass }"><span :id="titleId" :class="titleClass">移到分组</span></template>
      <div class="actionList">
        <button class="mobileRow" type="button" @click="move(null)"><span class="rowText">未分组</span></button>
        <button v-for="folder in folders" :key="folder.id" class="mobileRow" type="button" @click="move(folder.id)"><span class="rowText">{{ folder.name }}</span></button>
        <button class="mobileRow" type="button" @click="newFolder"><icon-plus :size="20" /><span class="rowText">新建分组</span></button>
      </div>
    </modalDialog>
    <modalDialog v-model="membersVisible" width="420px">
      <template #header="{ titleId, titleClass }"><span :id="titleId" :class="titleClass">群聊成员</span></template>
      <botDetailBody v-if="actionBot && membersVisible" :bot="actionBot" membersOnly />
    </modalDialog>
    <modalDialog v-model="libraryVisible" width="420px">
      <template #header="{ titleId, titleClass }"><span :id="titleId" :class="titleClass">资料库</span></template>
      <botDetailBody v-if="actionBot && libraryVisible" :bot="actionBot" libraryOnly />
    </modalDialog>

    <mobileConnect v-model="connectVisible" @openAccount="openSettings('account')" />
    <mobileUpdateDialog />
    <dailyUsage v-if="directory" ref="dailyUsageRef" v-model:printing="usagePrinting" :covered="screen !== 'stage'" />
    <botAvatarPicker v-if="avatarTarget" :bot="avatarTarget" @close="avatarBot = undefined" />
    <botAvatarPicker
      v-if="createAvatarPickerVisible"
      :draftAvatar="createDraftAvatarPreview"
      @pickDraft="choice => { newAvatarDraft = choice ?? undefined; }"
      @close="createAvatarPickerVisible = false" />
    <botRemoveDialog ref="removeDialogRef" />
  </main>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import axios from "axios";
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, provide, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { IconBooks, IconCamera, IconDownload, IconFolder, IconFolderOff, IconPencil, IconPhoto, IconPlus, IconTrash, IconUser, IconUsers } from "@tabler/icons-vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { agentScopeKey } from "@/components/agent/scope";
import { ensureAiModelsLoaded, refreshAiModels, settings } from "@/stores/settings";
import { accountCacheRevision, currentAccountScopeKey, isStaleAccountError, peekDesktopAccount, readAccount, type DesktopAccount } from "@/lib/cloudClient";
import { fetchAccountDevices, mobileConnection, syncPrimaryWorkspace, type AccountDevicesResponse, type AccountRelayDevice } from "@/lib/mobile";
import { checkMobileUpdate, mobileUpdate, openMobileUpdate } from "@/lib/mobileUpdate";
import { isRemoteConnection } from "@/lib/platform";
import { keyboardOpen, registerMobileBack } from "@/lib/viewport";
import botAvatar from "@/components/bot/botAvatar.vue";
import botAvatarPicker, { type AvatarDraftChoice } from "@/components/bot/botAvatarPicker.vue";
import botChat from "@/components/bot/botChat.vue";
import botRemoveDialog from "@/components/bot/botRemoveDialog.vue";
import dailyUsage from "@/components/bot/dailyUsage.vue";
import modelPopover from "@/components/modelPopover.vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import textInput from "@/components/ui/textInput.vue";
import {
  botDirectory, botLastModel, botRequest, bots, createFolder, effectiveDockKeys, errorMessage, findBot, folderOf, folders, isBotRunning, loadBots, moveToFolder, nextFolderName,
  rememberBotModel, removeFolder, renameBot, renameFolder, setActiveBot, type BotSummary,
} from "@/components/bot/botState";
import cardRail, { type RailTarget } from "./cardRail.vue";
import mobileSettings from "./mobileSettings.vue";

// Android 卡牌舞台（docs/mobileCodaDesign.md M-D2）：一屏只有顶栏、当前会话、辉光输入浮岛与底部卡牌带。
// 会话在卡牌带上切换；设置是底部浮窗，挂在路由 query（view=settings、panel）上，系统返回与界面返回一致。
const mobileConnect = defineAsyncComponent(() => import("@/components/mobileConnect.vue"));
const mobileUpdateDialog = defineAsyncComponent(() => import("./mobileUpdate.vue"));
const botDetailBody = defineAsyncComponent(() => import("@/components/bot/botDetailBody.vue"));
const route = useRoute();
const router = useRouter();
const screen = computed<"stage" | "settings">(() => route.query.view === "settings" ? "settings" : "stage");
const settingsPanel = computed(() => typeof route.query.panel === "string" ? route.query.panel : undefined);
const directory = ref<string>();
const loading = ref(false);
const error = ref("");
// 昨日用量胶囊与「打印我今天的用量小票」口令：与桌面 Coda 页同一个组件，口令在页面里处理、不发给模型。
const dailyUsageRef = ref<InstanceType<typeof dailyUsage>>();
const usagePrinting = ref(false);
const removeDialogRef = ref<InstanceType<typeof botRemoveDialog>>();
provide(agentScopeKey, { kind: "bot", directory: () => directory.value, command: prompt => dailyUsageRef.value?.runCommand(prompt) ?? false });

// ---- 当前会话与保活 ----
const current = ref<string>();
const currentBot = computed(() => bots.value.find(bot => bot.file === current.value));
watch(
  () => (screen.value === "stage" ? current.value : undefined),
  file => setActiveBot(file),
  { immediate: true },
);
onBeforeUnmount(() => setActiveBot(undefined));
const maxIdleOpenedBots = 4;
const opened = ref<string[]>([]);
const chatRefs = new Map<string, InstanceType<typeof botChat>>();
const lastVisited = new Map<string, number>();
let visitSeq = 0;
const openedBots = computed(() => directory.value ? opened.value.flatMap(file => bots.value.filter(bot => bot.file === file)) : []);

function setChatRef(file: string, instance: unknown) {
  if (instance) chatRefs.set(file, instance as InstanceType<typeof botChat>);
  else chatRefs.delete(file);
}

// 超过上限的空闲会话按最近使用淘汰；正在回复、当前会话与正在换头像的不淘汰。
function pruneOpenedBots() {
  const protectedFiles = new Set([current.value, avatarBot.value]);
  const evictable = opened.value.filter(file => {
    if (protectedFiles.has(file)) return false;
    const bot = findBot(file);
    return Boolean(bot && !isBotRunning(bot) && chatRefs.get(file)?.canEvict());
  });
  if (evictable.length <= maxIdleOpenedBots) return;
  evictable.sort((left, right) => (lastVisited.get(left) ?? 0) - (lastVisited.get(right) ?? 0));
  const dropped = new Set(evictable.slice(0, evictable.length - maxIdleOpenedBots));
  for (const file of dropped) lastVisited.delete(file);
  opened.value = opened.value.filter(file => !dropped.has(file));
}

async function selectBot(file: string) {
  if (!findBot(file)) return;
  const previous = current.value;
  if (previous && previous !== file) lastVisited.set(previous, ++visitSeq);
  current.value = file;
  lastVisited.set(file, ++visitSeq);
  if (!opened.value.includes(file)) opened.value = [...opened.value, file];
  // 记在执行后端的设置里（手机本机端口每次启动都会变，不能用 localStorage），重开应用回到这张牌。
  if (settings.value.mobileLastChat !== file) settings.value = { ...settings.value, mobileLastChat: file };
  await nextTick();
  pruneOpenedBots();
}

// 启动或当前会话被删除时：上次的会话 → 默认 Coda → 卡牌栏第一张。
function pickInitialBot() {
  const saved = typeof settings.value.mobileLastChat === "string" ? settings.value.mobileLastChat : undefined;
  if (saved && findBot(saved)) return saved;
  const fallback = bots.value.find(bot => bot.isDefault)?.file ?? effectiveDockKeys().map(key => findBot(key)?.file).find(Boolean) ?? bots.value[0]?.file;
  return fallback;
}

watch(bots, list => {
  const valid = new Set(list.map(bot => bot.file));
  for (const file of lastVisited.keys()) if (!valid.has(file)) lastVisited.delete(file);
  opened.value = opened.value.filter(file => valid.has(file));
  if (!current.value || !valid.has(current.value)) {
    const next = pickInitialBot();
    if (next) void selectBot(next);
    else current.value = undefined;
  }
  pruneOpenedBots();
});

// ---- 设置浮窗与返回 ----
function openSettings(panel?: string) {
  void router.replace({ path: "/coda", query: { view: "settings", ...(panel ? { panel } : {}) } });
}
function closeSettings() {
  void router.replace({ path: "/coda" });
}
function goBack(): boolean {
  if (screen.value === "settings" && settingsPanel.value) {
    openSettings();
    return true;
  }
  if (screen.value === "settings") {
    closeSettings();
    return true;
  }
  return false;
}

// ---- 卡牌操作 ----
const actionsVisible = ref(false);
const actionTarget = ref<RailTarget>();
const actionBot = computed(() => actionTarget.value?.kind === "bot" ? findBot(actionTarget.value.file) : undefined);
const actionTitle = computed(() => actionTarget.value?.kind === "folder" ? actionTarget.value.folder.name : actionBot.value?.name ?? "");
const folderVisible = ref(false);
const membersVisible = ref(false);
const libraryVisible = ref(false);
const avatarBot = ref<string>();
const canEditAvatar = computed(() => (mobileConnection.value.mode === "local" || mobileConnection.value.kind === "relay") && (!isRemoteConnection || mobileConnection.value.kind === "relay"));
const avatarTarget = computed(() => canEditAvatar.value && avatarBot.value ? bots.value.find(item => item.file === avatarBot.value && !item.members) : undefined);
watch(canEditAvatar, editable => {
  if (!editable) {
    avatarBot.value = undefined;
    createAvatarPickerVisible.value = false;
  }
});

function openActions(target: RailTarget) {
  actionTarget.value = target;
  actionsVisible.value = true;
}

const renameRule = (value: string) => !!value.trim() && value.trim().length <= 40 || "请输入 1–40 个字符";

async function runAction(command: string) {
  const target = actionTarget.value;
  if (!target) return;
  actionsVisible.value = false;
  try {
    if (target.kind === "folder") {
      if (command === "renameFolder") {
        const answer = await confirmDialog.prompt("", "重命名分组", { inputValue: target.folder.name, confirmButtonText: "保存", cancelButtonText: "取消", inputValidator: renameRule });
        await renameFolder(target.folder.id, answer.value.trim());
      } else if (command === "ungroup") {
        await confirmDialog.confirm(`解散「${target.folder.name}」后，组内的 Coda 回到卡牌带，不会被删除。`, "解散分组", { confirmButtonText: "解散", cancelButtonText: "取消" });
        await removeFolder(target.folder.id);
      }
      return;
    }
    const bot = findBot(target.file);
    if (!bot) return;
    if (command === "folder") folderVisible.value = true;
    else if (command === "avatar") avatarBot.value = bot.file;
    else if (command === "library") libraryVisible.value = true;
    else if (command === "members") membersVisible.value = true;
    else if (command === "rename") {
      const answer = await confirmDialog.prompt("", "重命名", { inputValue: bot.name, confirmButtonText: "保存", cancelButtonText: "取消", inputValidator: renameRule });
      await renameBot(directory.value, bot.file, answer.value.trim());
    } else if (command === "remove" && !bot.isDefault) {
      const selection = await removeDialogRef.value?.open([bot]);
      if (!selection) return;
      await botRequest("delete", clientApi.botRemove.path, {
        file: bot.file,
        expectedRevision: selection.revisions[bot.file],
        retainMemoryIds: selection.retainMemoryIdsByBot[bot.file] ?? [],
        retainSkills: selection.retainSkillsByBot[bot.file] ?? [],
      });
      await loadBots();
    }
  } catch (cause) {
    if (cause !== "cancel" && cause !== "close") toast.error(errorMessage(cause, "操作失败"));
  }
}

async function move(folder: string | null) {
  const file = actionTarget.value?.kind === "bot" ? actionTarget.value.file : undefined;
  if (!file) return;
  try {
    await moveToFolder([file], folder);
    folderVisible.value = false;
  } catch (cause) { toast.error(errorMessage(cause, "移动失败")); }
}

async function newFolder() {
  const file = actionTarget.value?.kind === "bot" ? actionTarget.value.file : undefined;
  if (!file) return;
  try {
    const { value } = await confirmDialog.prompt("", "新建分组", { inputValue: nextFolderName(), confirmButtonText: "创建", cancelButtonText: "取消", inputValidator: renameRule });
    await createFolder(value.trim(), [file]);
    folderVisible.value = false;
  } catch (cause) { if (cause !== "cancel" && cause !== "close") toast.error(errorMessage(cause, "创建分组失败")); }
}

// ---- 新建 ----
const createVisible = ref(false);
const creating = ref(false);
const newName = ref("");
const newModel = ref("");
const newThinking = ref("");
const newAvatarDraft = ref<AvatarDraftChoice>();
const createAvatarPickerVisible = ref(false);
const createDraftAvatarPreview = computed(() => newAvatarDraft.value?.dataUrl ?? newAvatarDraft.value?.avatar);

function openCreate() {
  newName.value = "";
  newModel.value = "";
  newThinking.value = "";
  newAvatarDraft.value = undefined;
  createVisible.value = true;
}

async function create() {
  if (!newName.value.trim() || creating.value) return;
  creating.value = true;
  try {
    const bot = await botRequest<BotSummary>("post", clientApi.botCreate.path, {
      name: newName.value.trim(),
      ...(newAvatarDraft.value?.avatar ? { avatar: newAvatarDraft.value.avatar } : {}),
      ...(newAvatarDraft.value?.dataUrl ? { avatarDataBase64: newAvatarDraft.value.dataUrl } : {}),
      modelId: newModel.value || undefined,
      thinkingLevel: newThinking.value || undefined,
    });
    newAvatarDraft.value = undefined;
    await loadBots();
    createVisible.value = false;
    await selectBot(bot.file);
  } catch (cause) { toast.error(errorMessage(cause, "创建失败")); }
  finally { creating.value = false; }
}

// ---- 执行位置：账号接力主力机，否则本机（docs/mobileCodaDesign.md M-D7） ----
const connectVisible = ref(false);
const account = ref<DesktopAccount>({ enabled: true, signedIn: false });
const accountDevices = ref<AccountRelayDevice[]>([]);
const accountName = computed(() => account.value.user?.displayName || account.value.user?.username || "已登录");
const accountInitial = computed(() => [...(accountName.value || "C")][0]);
const onlineAccountDevices = computed(() => accountDevices.value.filter(item => item.online));
const primaryAccountDevice = computed(() => onlineAccountDevices.value.find(item => item.primary) ?? onlineAccountDevices.value.find(item => Boolean(item.primaryDirectory)));
const hostState = computed(() => {
  const connection = mobileConnection.value;
  if (connection.mode !== "remote") {
    const device = primaryAccountDevice.value ?? onlineAccountDevices.value[0];
    return { tone: "isLocal", label: device ? `本机 · 可接力 ${device.name}` : "本机" };
  }
  const name = connection.name || "电脑";
  if (connection.online === false) return { tone: "isOffline", label: `${name} 离线` };
  if (connection.kind !== "relay") return { tone: "isDirect", label: `本地直连 · ${name}` };
  const role = connection.primary ? "主力机" : "接力";
  return { tone: "isRelay", label: `${role} · ${name} · ${connection.transport === "lan" ? "内网" : "云端"}` };
});

let accountLoadGeneration = 0;
async function loadAccountState() {
  const currentGeneration = ++accountLoadGeneration;
  const startScope = currentAccountScopeKey();
  if (!peekDesktopAccount()) account.value = { enabled: true, signedIn: false };
  try {
    const revBefore = accountCacheRevision();
    const [currentAccount, devicesResult] = await Promise.all([
      readAccount().then(
        result => ({ ok: true as const, value: result, revAfterRead: accountCacheRevision() }),
        cause => ({ ok: false as const, error: cause }),
      ),
      fetchAccountDevices().catch((): AccountDevicesResponse => ({ signedIn: false, tenant: null, devices: [] })),
    ]);
    if (currentGeneration !== accountLoadGeneration || currentAccountScopeKey() !== startScope) return;
    if (currentAccount.ok) {
      // 等待设备列表期间若发生了外部账号失效 / 切换，丢弃旧结果。
      if (accountCacheRevision() !== currentAccount.revAfterRead && accountCacheRevision() !== revBefore) return;
      account.value = currentAccount.value;
      accountDevices.value = currentAccount.value.signedIn ? devicesResult.devices : [];
    } else if (isStaleAccountError(currentAccount.error)) {
      return;
    } else if (axios.isAxiosError(currentAccount.error) && currentAccount.error.response?.status === 401) {
      if (accountCacheRevision() !== revBefore && peekDesktopAccount()?.signedIn) return;
      account.value = { enabled: true, signedIn: false };
      accountDevices.value = [];
    } else {
      const latestSnapshot = peekDesktopAccount();
      if (latestSnapshot) account.value = latestSnapshot;
      if (account.value.signedIn) accountDevices.value = devicesResult.devices;
    }
    // 登录账号且识别到同账号在线主力机：自动接力过去；主人主动断开过就不再自动连回。
    if (mobileConnection.value.mode === "local" && !mobileConnection.value.manualDisconnect && onlineAccountDevices.value.length > 0) {
      void syncPrimaryWorkspace(false);
    }
  } catch {
    // 后台刷新失败不打断正在进行的对话。
  }
}

// ---- 加载与轮询 ----
async function load() {
  if (loading.value) return;
  loading.value = true;
  try {
    const state = await botRequest<{ directory: string }>("get", clientApi.botState.path);
    directory.value = state.directory;
    botDirectory.value = state.directory;
    await loadBots();
    error.value = "";
  } catch (cause) { error.value = errorMessage(cause, "无法读取会话"); }
  finally { loading.value = false; }
}

let polling = false;
let lastAccountRefreshAt = 0;
async function refreshAll(includeAccount = false) {
  if (document.hidden || loading.value || polling) return;
  polling = true;
  try {
    ensureAiModelsLoaded();
    const shouldRefreshAccount = includeAccount || !account.value.signedIn || Date.now() - lastAccountRefreshAt >= 30_000;
    if (shouldRefreshAccount) lastAccountRefreshAt = Date.now();
    const refreshList = !directory.value || error.value ? load() : loadBots();
    await Promise.all([refreshList, ...(shouldRefreshAccount ? [loadAccountState()] : [])]);
  } catch { /* 错误由主人主动操作时显示，不打断正在输入的内容。 */ }
  finally { polling = false; }
}
const poll = setInterval(() => { void refreshAll(false); }, 5000);
watch(() => mobileConnection.value.online, (isOnline, wasOnline) => {
  if (isOnline === true && wasOnline !== true) {
    void refreshAiModels().catch(() => {});
    void refreshAll(true);
  }
});

function handleVisibilityOrOnline() {
  if (document.hidden) return;
  ensureAiModelsLoaded();
  void refreshAll(true);
}
function handleAccountAuthenticated() {
  accountLoadGeneration += 1;
  void loadAccountState();
}
function handleAccountScopeChanged() {
  accountLoadGeneration += 1;
  void loadAccountState();
}
function handleAccountInvalidated() {
  accountLoadGeneration += 1;
  account.value = { enabled: true, signedIn: false };
  accountDevices.value = [];
}
function handleAccountReplaced() {
  const latest = peekDesktopAccount();
  if (!latest) return;
  accountLoadGeneration += 1;
  account.value = latest;
  accountDevices.value = [];
}

const accountEvents: [string, () => void][] = [
  ["coda:account-authenticated", handleAccountAuthenticated],
  ["coda:cloud-site-changed", handleAccountScopeChanged],
  ["coda:account-scope-changed", handleAccountScopeChanged],
  ["coda:account-replaced", handleAccountReplaced],
  ["coda:account-invalidated", handleAccountInvalidated],
];
let unregisterBack: (() => void) | undefined;
onMounted(() => {
  // 系统返回键先收起正在打印或展示的用量小票，再收起设置；舞台本身是最底层。
  unregisterBack = registerMobileBack(() => dailyUsageRef.value?.closeOverlay() || goBack());
  void load();
  void loadAccountState();
  void checkMobileUpdate().catch(() => {});
  document.addEventListener("visibilitychange", handleVisibilityOrOnline);
  window.addEventListener("pageshow", handleVisibilityOrOnline);
  window.addEventListener("online", handleVisibilityOrOnline);
  for (const [name, handler] of accountEvents) window.addEventListener(name, handler);
});
onBeforeUnmount(() => {
  unregisterBack?.();
  clearInterval(poll);
  document.removeEventListener("visibilitychange", handleVisibilityOrOnline);
  window.removeEventListener("pageshow", handleVisibilityOrOnline);
  window.removeEventListener("online", handleVisibilityOrOnline);
  for (const [name, handler] of accountEvents) window.removeEventListener(name, handler);
});
</script>

<style lang="scss">
.mobileStage {
  // 昨日用量胶囊放在顶栏下方；打印口不用让开悬浮按钮。
  --usagePillTop: calc(env(safe-area-inset-top, 0px) + 68px + var(--uiSpace8));
  --usagePrinterAvoid: 0px;
  position: fixed;
  top: var(--appTop);
  inset-inline: 0;
  display: flex;
  flex-direction: column;
  height: var(--appHeight);
  overflow: hidden;
  isolation: isolate;
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);

  // 界面控件长按不选中文字、不弹系统菜单，像原生控件；消息正文与输入框仍可选择和编辑。
  button, .stageBar, .cardRail, .botAvatar {
    -webkit-touch-callout: none;
    -webkit-user-select: none;
    user-select: none;
  }

  .stageBar {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    padding: calc(env(safe-area-inset-top, 0px) + var(--uiSpace12)) var(--uiSpace16) var(--uiSpace8);

    .stageTitle {
      display: flex;
      flex: 1;
      flex-direction: column;
      align-items: center;
      gap: 2px;
      min-width: 0;
    }

    .titleButton {
      max-width: 100%;
      padding: 0 var(--uiSpace8);
      border: 0;
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontTitle);
      font-weight: 600;
      line-height: var(--uiLineTitle);

      strong {
        display: block;
        overflow: hidden;
        font-weight: inherit;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    // 运行位置胶囊：主力机 / 接力用品牌色点，本地直连墨色，离线危险色，本机空心。
    .hostChip {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      max-width: 100%;
      height: 24px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontLabel);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

      &:active { background: var(--uiFillDefault); transform: scale(0.96); transition-duration: var(--uiDurationInstant); }

      .hostDot {
        flex-shrink: 0;
        width: 7px;
        height: 7px;
        box-sizing: border-box;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
      }

      .hostLabel {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      &.isLocal .hostDot { border: 1.5px solid var(--uiTextTertiary); background: transparent; }
      &.isDirect .hostDot { background: var(--uiInkFill); }
      &.isOffline .hostDot { background: var(--uiDangerIcon); }
      &.isRelay { color: var(--uiTextPrimary); }
    }

    .profileButton.isSignedIn {
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
      .profileInitial { font-size: var(--uiFontTitle); font-weight: 600; line-height: 1; }
    }

    .updateButton { color: var(--uiBrand); }
  }

  .mobileIconButton {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    &:active:not(:disabled) { background: var(--uiFillDefault); transform: scale(0.92); transition-duration: var(--uiDurationInstant); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .stageChat {
    position: relative;
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 0;

    > .botChat { flex: 1; min-height: 0; }

    .botChat .messageList {
      overscroll-behavior: contain;
      scrollbar-width: none;
      &::-webkit-scrollbar { display: none; }
    }
  }

  .stageNotice {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--uiSpace12);
    margin: auto;
    padding: var(--uiSpace24);
    color: var(--uiDangerText);
    font-size: var(--uiFontBody);
    text-align: center;
    overflow-wrap: anywhere;
  }

  // 卡牌带：软键盘打开时收起，让浮岛贴着键盘；打印用量小票时沉下让出打印口；语音胶囊时让位变淡。
  .stageRail {
    max-height: 140px;
    padding-bottom: env(safe-area-inset-bottom, 0px);
    transition:
      max-height var(--uiDurationSlow) var(--uiEaseOutExpo),
      transform var(--uiDurationSlow) var(--uiEaseOutExpo),
      opacity var(--uiDurationBase) var(--uiEaseStandard);
  }

  &.keyboardUp .stageRail {
    max-height: 0;
    opacity: 0;
    pointer-events: none;
  }

  &.isPrintingUsage .stageRail {
    opacity: 0;
    transform: translate3d(0, calc(100% + var(--uiSpace16)), 0);
    pointer-events: none;
  }

  // 触屏没有悬停：卡牌不因残留的 :hover 抬起，只有当前牌抬起。
  @media (hover: none) {
    .cardRail .botCard:hover:not(.active) { transform: none; }
  }

  // 设置卡片：遮罩淡入，卡片从底部滑到状态栏下方；收起时原路滑回底部。
  .mobileSheetLayer {
    position: absolute;
    inset: 0;
    z-index: 3;
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    background: var(--uiScrim);

    .mobileSheetCard {
      position: relative;
      flex: none;
      height: calc(100% - env(safe-area-inset-top, 0px) - var(--uiSpace16));
      overflow: hidden;
      border-radius: var(--uiRadiusLg) var(--uiRadiusLg) 0 0;
      box-shadow: var(--uiShadowModal);

      &::before {
        position: absolute;
        top: 8px;
        left: calc(50% - 18px);
        z-index: 2;
        width: 36px;
        height: 4px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillStrong);
        pointer-events: none;
        content: "";
      }

      .mobileHeader { min-height: 0; padding-top: var(--uiSpace20); }
    }
  }

  .mobileSheet-enter-active,
  .mobileSheet-leave-active {
    transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
    .mobileSheetCard { transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo); }
  }

  .mobileSheet-leave-active { pointer-events: none; }

  .mobileSheet-enter-from,
  .mobileSheet-leave-to {
    opacity: 0;
    .mobileSheetCard { transform: translate3d(0, 100%, 0); }
  }

  // 设置浮窗内页共用的顶栏、分组与行（mobileSettings、mobileAbout 等）。
  .mobileHeader {
    display: flex;
    flex-shrink: 0;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace12);
    min-height: 76px;
    padding: calc(env(safe-area-inset-top, 0px) + var(--uiSpace12)) var(--uiSpace16) var(--uiSpace12);

    h1 { margin: 0; font-size: var(--uiFontTitle); font-weight: 600; }
    .headerSpacer { width: 44px; height: 44px; }
  }

  .mobileGroup {
    margin-bottom: var(--uiSpace24);
    overflow: hidden;
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgElevated);
  }

  .mobileError { padding: var(--uiSpace12); color: var(--uiDangerText); font-size: var(--uiFontBody); overflow-wrap: anywhere; }
}

// 卡牌操作、移到分组等底部弹层里的行；弹层挂在 body 上，所以不放在 .mobileStage 下。
.mobileRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  width: 100%;
  min-height: 56px;
  padding: var(--uiSpace12) var(--uiSpace16);
  border: 0;
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontTitle);
  text-align: start;
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  -webkit-touch-callout: none;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

  & + .mobileRow { border-top: 1px solid var(--uiBorderSubtle); }
  > svg { flex-shrink: 0; color: var(--uiTextTertiary); }

  .rowText {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--uiSpace4);
    min-width: 0;

    strong { font-weight: 500; }
    small { color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); }
  }

  .rowValue {
    flex-shrink: 1;
    max-width: 45%;
    overflow: hidden;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  &.dangerRow, &.dangerRow > svg { color: var(--uiDangerText); }
  &:focus-visible { outline: none; background: var(--uiFillSubtle); }
  &:active:not(:disabled) { outline: none; background: var(--uiFillSubtle); transform: scale(0.99); }
  &:disabled { opacity: 0.4; cursor: not-allowed; }
}

.actionList {
  overflow: hidden;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
}

.createForm {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  label { margin-top: var(--uiSpace8); color: var(--uiTextSecondary); font-size: var(--uiFontBodySm); }
  > .actionButton { margin-top: var(--uiSpace16); }

  .avatarTrigger {
    position: relative;
    align-self: center;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;

    .avatarBadge {
      position: absolute;
      right: 0;
      bottom: 0;
      display: flex;
      align-items: center;
      justify-content: center;
      width: 26px;
      height: 26px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);
    }
  }

  > .botAvatar { align-self: center; }
}

// 手机语音胶囊（docs/mobileCodaDesign.md §3.3）进行中：卡牌带让位，避免误触换牌。
:root.codaVoiceCapsule .mobileStage .stageRail {
  opacity: 0.3;
  pointer-events: none;
}
</style>

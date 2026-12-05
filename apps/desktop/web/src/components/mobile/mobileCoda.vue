<template>
  <main class="mobileCoda">
    <section class="conversationList mobilePage" :class="{ isCovered: underlay !== 'list' }" :inert="screen !== 'list'" aria-label="Coda 会话">
      <header class="mobileHeader listHeader">
        <button class="mobileIconButton profileButton" :class="{ isSignedIn: account.signedIn }" type="button" :aria-label="account.signedIn ? `设置（已登录 ${accountName}）` : '设置'" @click="navigate('settings')">
          <span v-if="account.signedIn" class="profileInitial">{{ accountInitial }}</span>
          <icon-user v-else :size="23" />
        </button>
        <span class="headerSpacer" />
        <div class="headerActions">
          <button v-if="mobileUpdate?.available" class="mobileIconButton updateButton" type="button" :aria-label="`下载新版本 v${mobileUpdate.version}`" @click="openMobileUpdate()"><icon-download :size="23" /><span class="badgeDot" aria-hidden="true" /></button>
          <button class="mobileIconButton studioButton" type="button" :aria-label="studioRunning ? `创作图片、视频与音乐（${studioRunning} 个任务进行中）` : '创作图片、视频与音乐'" :disabled="!directory" @click="navigate('studio')">
            <icon-sparkles :size="24" /><span v-if="studioRunning" class="badgeDot isRunning" aria-hidden="true" />
          </button>
          <button class="mobileIconButton" type="button" aria-label="新建 Coda" @click="openCreate"><icon-plus :size="26" /></button>
        </div>
      </header>
      <div ref="listScroll" class="listScroll" :aria-busy="loading">
        <div v-if="mobileConnection.mode === 'local' && onlineAccountDevices.length" class="syncBanner" role="region" aria-label="同账号在线电脑">
          <icon-device-desktop :size="20" aria-hidden="true" />
          <div class="syncBannerText">
            <strong>{{ primaryAccountDevice ? `已识别主工作区「${primaryAccountDevice.name}」` : onlineAccountDevices.length === 1 ? `已识别电脑「${onlineAccountDevices[0]!.name}」` : `已识别 ${onlineAccountDevices.length} 台同账号在线电脑` }}</strong>
            <span>{{ primaryAccountDevice ? '可直接接力同步主工作区会话（内网自动直连，外出走 Relay）' : '可直接接力连接并同步电脑上的 Coda 会话' }}</span>
          </div>
          <actionButton variant="ink" size="medium" compactTouch :loading="quickConnecting" @click="quickConnectAccountDevice">
            {{ primaryAccountDevice ? '同步主工作区' : onlineAccountDevices.length === 1 ? '连接同步' : '选择连接' }}
          </actionButton>
        </div>
        <p v-if="error" class="mobileError" role="alert">{{ error }}<actionButton size="medium" compactTouch @click="load">重试</actionButton></p>
        <section
          v-for="group in visibleGroups" :key="group.id" class="conversationGroup" :data-sort-id="canReorder && group.id !== 'ungrouped' ? group.id : undefined"
          :class="{
            isCollapsed: collapsed.has(group.id) && !search,
            isDragging: reorder.draggingId.value === group.id,
            isDropBefore: reorder.dropBefore.value === group.id,
            isDropAfter: reorder.dropBefore.value === 'end' && group.id === lastSortableId,
          }"
          :style="reorder.draggingId.value === group.id ? { transform: `translateY(${reorder.dragOffset.value}px)` } : undefined">
          <button
            class="groupHeading" type="button" :aria-expanded="!collapsed.has(group.id) || !!search"
            :aria-description="canReorder && group.id !== 'ungrouped' ? '长按后上下拖动可调整分组顺序' : undefined"
            @pointerdown="event => canReorder && group.id !== 'ungrouped' && reorder.press(event, group.id)"
            @contextmenu.prevent
            @click="!reorder.consumeClick() && toggleGroup(group.id)">
            <span>{{ group.name }}</span><small>{{ group.bots.length }}</small><icon-chevron-down class="groupChevron" :size="17" />
          </button>
          <div class="groupCollapse" :inert="collapsed.has(group.id) && !search">
            <div class="groupCollapseInner">
              <button v-for="bot in group.bots" :key="bot.file" class="conversationRow" type="button" @click="openChat(bot.file)">
                <span class="listAvatar"><botAvatar :file="bot.file" :members="bot.members" :mood="botMood(bot)" :animate="isBotRunning(bot)" :size="48" /><span v-if="isBotRunning(bot)" class="runningDot" role="img" :aria-label="liveBotActivityLabel(bot.file) ?? '正在回复'" /></span>
                <span class="conversationText"><strong>{{ bot.name }}</strong><span v-if="bot.preview">{{ bot.preview }}</span></span>
                <time :datetime="bot.modified">{{ timeLabel(bot.modified) }}</time>
              </button>
            </div>
          </div>
        </section>
      </div>
      <footer class="listFooter">
        <button class="mobileIconButton connectButton" :class="{ isConnected: mobileConnection.mode === 'remote' && mobileConnection.online === true }" type="button" aria-label="连接电脑" @click="connectVisible = true">
          <icon-devices :size="23" />
          <span v-if="mobileConnection.mode === 'remote' || onlineAccountDevices.length" class="connectDot" :class="{ isOffline: mobileConnection.mode === 'remote' && mobileConnection.online === false }" />
        </button>
        <label class="conversationSearch"><icon-search :size="22" aria-hidden="true" /><input v-model="search" type="search" aria-label="搜索会话" placeholder="搜索" /></label>
      </footer>
    </section>

    <!-- 与桌面复用同一个聊天实例；返回列表、查看详情和设置不取消正在接收的回复。 -->
    <transition name="mobilePageSlide" @afterLeave="chatLeaving = false" @leaveCancelled="chatLeaving = false">
      <section v-show="chatVisible" class="mobileChatPage mobilePage" :class="{ isCovered: chatCovered }" :inert="screen !== 'chat' && !chatLeaving" aria-label="聊天">
        <header class="mobileHeader chatHeader">
          <button class="mobileIconButton" type="button" aria-label="返回会话列表" @click="goBack"><icon-chevron-left :size="26" /></button>
          <button v-if="currentBot" class="chatIdentity" type="button" @click="navigate('detail', currentBot.file)"><botAvatar :file="currentBot.file" :members="currentBot.members" :mood="botMood(currentBot)" :size="28" /><strong>{{ currentBot.name }}</strong></button>
          <span v-else class="headerSpacer" />
          <button class="mobileIconButton" type="button" aria-label="会话详情" :disabled="!currentBot" @click="navigate('detail', currentBot?.file)"><icon-dots :size="25" /></button>
        </header>
        <div class="chatStage">
          <botChat v-for="bot in openedBots" :key="bot.file" :ref="el => setChatRef(bot.file, el)" v-show="bot.file === current" :bot="bot" :active="(screen === 'chat' || chatLeaving) && bot.file === current" @open="openChat" @detail="file => navigate('detail', file)" />
        </div>
      </section>
    </transition>

    <transition name="mobilePageSlide">
      <section v-if="detailVisible && currentBot" class="mobileDetail mobilePage overlayPage" :class="{ isCovered: underlay !== 'detail' }" :inert="screen !== 'detail'" :aria-label="`${currentBot.name} 的详情`">
        <header class="mobileHeader"><button type="button" class="mobileIconButton" aria-label="返回聊天" @click="goBack"><icon-chevron-left :size="26" /></button><span class="headerSpacer" /><dropdownMenu trigger="click" placement="bottom-end" @command="runCommand">
          <button class="mobileIconButton" type="button" aria-label="会话操作"><icon-dots :size="25" /></button>
          <template #dropdown><dropdownItem command="rename" :icon="IconPencil">重命名</dropdownItem><dropdownItem v-if="!currentBot.members && canEditAvatar" command="avatar" :icon="IconPhoto">更换头像</dropdownItem><dropdownItem command="folder" :icon="IconFolder">移到分组</dropdownItem><dropdownItem v-if="!currentBot.isDefault" command="remove" :icon="IconTrash" danger>删除</dropdownItem></template>
        </dropdownMenu></header>
        <div class="detailScroll">
          <div class="detailHero">
            <button v-if="!currentBot.members && canEditAvatar" type="button" class="mobileAvatarTrigger" aria-label="更换头像" @click="avatarBot = currentBot.file">
              <botAvatar :file="currentBot.file" :size="88" />
              <span class="avatarBadge" aria-hidden="true"><icon-camera :size="15" /></span>
            </button>
            <botAvatar v-else :file="currentBot.file" :members="currentBot.members" :size="88" />
            <h1>{{ currentBot.name }}</h1>
            <actionButton variant="secondary" size="medium" compactTouch @click="runCommand('rename')">编辑</actionButton>
          </div>
          <div class="mobileGroup">
            <button v-if="currentBot.members" class="mobileRow" type="button" @click="membersVisible = true"><icon-users :size="23" /><span class="rowText">成员</span><span class="rowValue">{{ currentBot.members.length }} 位</span><icon-chevron-right :size="20" /></button>
            <button class="mobileRow" type="button" @click="libraryVisible = true"><icon-books :size="23" /><span class="rowText">资料库</span><icon-chevron-right :size="20" /></button>
            <button class="mobileRow" type="button" @click="connectVisible = true"><icon-device-desktop :size="23" /><span class="rowText">电脑</span><span class="rowValue">{{ computerLabel }}</span><icon-chevron-right :size="20" /></button>
            <button class="mobileRow" type="button" @click="openSettingsPanel('permissions')"><icon-shield-check :size="23" /><span class="rowText">权限</span><span class="rowValue">{{ permissionModeLabels[permission].label }}</span><icon-chevron-right :size="20" /></button>
          </div>
        </div>
      </section>
    </transition>

    <transition name="mobilePageSlide">
      <mobileStudio v-if="screen === 'studio' && directory" ref="studioRef" key="studio" class="mobilePage overlayPage" :directory="directory" :focusTask="typeof route.query.task === 'string' ? route.query.task : undefined" @back="onStudioBack" />
      <section v-else-if="screen === 'create'" key="create" class="mobileCreate mobilePage overlayPage" aria-label="新建 Coda">
        <header class="mobileHeader"><button class="mobileIconButton" type="button" aria-label="取消新建" :disabled="creating" @click="goBack"><icon-chevron-left :size="26" /></button><h1>新建 Coda</h1><span class="headerSpacer" /></header>
        <form class="createForm" @submit.prevent="create">
          <button v-if="canEditAvatar" type="button" class="mobileAvatarTrigger createAvatarTrigger" aria-label="选择或上传头像" :disabled="creating" @click="createAvatarPickerVisible = true">
            <botAvatar :neutral="!createDraftAvatarPreview" :avatar="createDraftAvatarPreview" :size="88" />
            <span class="avatarBadge" aria-hidden="true"><icon-camera :size="15" /></span>
          </button>
          <botAvatar v-else neutral :size="88" />
          <label for="mobileBotName">名称</label><textInput id="mobileBotName" v-model="newName" :maxlength="40" :disabled="creating" aria-label="Coda 名称" />
          <label>模型</label><modelPopover v-model="newModel" v-model:reasoningEffort="newThinking" :disabled="creating" :fallback="botLastModel" @picked="rememberBotModel" />
          <actionButton variant="ink" size="medium" nativeType="submit" :disabled="!newName.trim()" :loading="creating">创建</actionButton>
        </form>
      </section>
    </transition>

    <!-- 设置是从底部滑到接近顶部的卡片浮窗，下层页面原位保留；点遮罩收起，二级面板在卡片内左右切换。 -->
    <transition name="mobileSheet">
      <div v-if="screen === 'settings'" class="mobileSheetLayer" @click.self="closeSettings">
        <mobileSettings class="mobileSheetCard" :panel="settingsPanel" @back="goBack" @close="closeSettings" @openPanel="openSettingsPanel" @connect="connectVisible = true" />
      </div>
    </transition>

    <mobileConnect v-model="connectVisible" @openAccount="openSettingsPanel('account')" />
    <mobileUpdateDialog />
    <modalDialog v-model="membersVisible" width="420px">
      <template #header="{ titleId, titleClass }"><span class="dialogBadge"><icon-users /></span><span :id="titleId" :class="titleClass">群聊成员</span></template>
      <botDetailBody v-if="currentBot && membersVisible" :bot="currentBot" membersOnly />
    </modalDialog>
    <modalDialog v-model="libraryVisible" width="420px">
      <template #header="{ titleId, titleClass }"><span class="dialogBadge"><icon-books /></span><span :id="titleId" :class="titleClass">资料库</span></template>
      <botDetailBody v-if="currentBot && libraryVisible" :bot="currentBot" libraryOnly />
    </modalDialog>
    <modalDialog v-model="folderVisible" width="300px">
      <template #header="{ titleId, titleClass }"><span class="dialogBadge"><icon-folder /></span><span :id="titleId" :class="titleClass">移到分组</span></template>
      <div class="folderChoices">
        <button class="mobileRow" type="button" @click="move(null)">未分组</button>
        <button v-for="folder in folders" :key="folder.id" class="mobileRow" type="button" @click="move(folder.id)">{{ folder.name }}</button>
        <button class="mobileRow" type="button" @click="newFolder"><icon-plus :size="20" />新建分组</button>
      </div>
    </modalDialog>
    <dailyUsage v-if="directory" ref="dailyUsageRef" :covered="screen !== 'list' && screen !== 'chat'" />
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
import axios from "axios";
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, provide, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { IconBooks, IconCamera, IconChevronDown, IconChevronLeft, IconChevronRight, IconDeviceDesktop, IconDevices, IconDots, IconDownload, IconFolder, IconPencil, IconPhoto, IconPlus, IconSearch, IconShieldCheck, IconSparkles, IconTrash, IconUser, IconUsers } from "@tabler/icons-vue";
import { parsePermissionMode, permissionModeLabels } from "@coda/bot";
import { agentScopeKey } from "@/components/agent/scope";
import { ensureAiModelsLoaded, refreshAiModels, settings } from "@/stores/settings";
import { accountCacheRevision, currentAccountScopeKey, isStaleAccountError, peekDesktopAccount, readAccount, type DesktopAccount } from "@/lib/cloudClient";
import { changeDeviceConnection, fetchAccountDevices, mobileConnection, syncPrimaryWorkspace, type AccountDevicesResponse, type AccountRelayDevice } from "@/lib/mobile";
import { checkMobileUpdate, mobileUpdate, openMobileUpdate } from "@/lib/mobileUpdate";
import { isRemoteConnection } from "@/lib/platform";
import { registerMobileBack } from "@/lib/viewport";
import botAvatar from "@/components/bot/botAvatar.vue";
import botAvatarPicker, { type AvatarDraftChoice } from "@/components/bot/botAvatarPicker.vue";
import botChat from "@/components/bot/botChat.vue";
import botRemoveDialog from "@/components/bot/botRemoveDialog.vue";
import dailyUsage from "@/components/bot/dailyUsage.vue";
import modelPopover from "@/components/modelPopover.vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import {
  botDirectory, botLastModel, botMood, botRequest, bots, createFolder, effectiveDockKeys, errorMessage, folders, isBotRunning, liveBotActivityLabel, loadBots, moveToFolder, nextFolderName,
  rememberBotModel, renameBot, reorderFolders, type BotSummary,
} from "@/components/bot/botState";
import mobileSettings from "./mobileSettings.vue";
import mobileStudio from "./mobileStudio.vue";
import { useStudioMonitor } from "./studioMonitor";
import { useGroupReorder } from "./groupReorder";

const mobileConnect = defineAsyncComponent(() => import("@/components/mobileConnect.vue"));
const mobileUpdateDialog = defineAsyncComponent(() => import("./mobileUpdate.vue"));
const botDetailBody = defineAsyncComponent(() => import("@/components/bot/botDetailBody.vue"));
const route = useRoute();
const router = useRouter();
type Screen = "list" | "chat" | "detail" | "settings" | "create" | "studio";
const screen = computed<Screen>(() => ["chat", "detail", "settings", "create", "studio"].includes(String(route.query.view)) ? route.query.view as Screen : "list");
const settingsPanel = computed(() => typeof route.query.panel === "string" ? route.query.panel : undefined);
const directory = ref<string>();
// 昨日用量胶囊与「打印我今天的用量小票」口令：与桌面 Coda 页同一个组件，口令在页面里处理、不发给模型。
const dailyUsageRef = ref<InstanceType<typeof dailyUsage>>();
const removeDialogRef = ref<InstanceType<typeof botRemoveDialog>>();
provide(agentScopeKey, { kind: "bot", directory: () => directory.value, command: prompt => dailyUsageRef.value?.runCommand(prompt) ?? false });
const { running: studioRunning } = useStudioMonitor({
  directory, studioOpen: () => screen.value === "studio",
  openStudio: requestId => void router.replace({ path: "/coda", query: { view: "studio", task: requestId } }),
});
const current = ref<string>();
const studioRef = ref<InstanceType<typeof mobileStudio>>();
const currentBot = computed(() => bots.value.find(bot => bot.file === current.value));
const chatVisible = computed(() => screen.value === "chat" || Boolean(currentBot.value && (screen.value === "detail" || (screen.value === "settings" && route.query.chat))));
const detailVisible = computed(() => Boolean(currentBot.value && (screen.value === "detail" || (screen.value === "settings" && route.query.from === "detail"))));
// 设置卡片下面的那一页：它保持原位，只有被新页面盖住的才左移。
const underlay = computed<Screen>(() => screen.value !== "settings" ? screen.value : detailVisible.value ? "detail" : chatVisible.value ? "chat" : "list");
const chatCovered = computed(() => chatVisible.value && underlay.value !== "chat");
const chatLeaving = ref(false);
watch(chatVisible, (visible, wasVisible) => { chatLeaving.value = wasVisible && !visible; }, { flush: "sync" });
const maxIdleOpenedBots = 4;
const opened = ref<string[]>([]);
const chatRefs = new Map<string, InstanceType<typeof botChat>>();
const lastVisited = new Map<string, number>();
let visitSeq = 0;

function setChatRef(file: string, instance: unknown) {
  if (instance) chatRefs.set(file, instance as InstanceType<typeof botChat>);
  else chatRefs.delete(file);
}

const openedBots = computed(() => directory.value ? opened.value.flatMap(file => bots.value.filter(bot => bot.file === file)) : []);
const loading = ref(false);
const error = ref("");
const search = ref("");
// 折叠的分组保存在执行后端的设置里（手机本机端口每次启动都会变，不能用 localStorage），重新打开后保持折叠。
const collapsed = computed(() => {
  const saved = settings.value.mobileCollapsedGroups;
  return new Set(Array.isArray(saved) ? saved.filter((item): item is string => typeof item === "string") : []);
});
const connectVisible = ref(false);
const membersVisible = ref(false);
const libraryVisible = ref(false);
const folderVisible = ref(false);
const creating = ref(false);
const newName = ref("");
const newModel = ref("");
const newThinking = ref("");
const newAvatarDraft = ref<AvatarDraftChoice>();
const createAvatarPickerVisible = ref(false);
const avatarBot = ref<string>();
const canEditAvatar = computed(() => (mobileConnection.value.mode === "local" || mobileConnection.value.kind === "relay") && (!isRemoteConnection || mobileConnection.value.kind === "relay"));
const avatarTarget = computed(() => (
  canEditAvatar.value && avatarBot.value
    ? bots.value.find(item => item.file === avatarBot.value && !item.members)
    : undefined
));
watch(canEditAvatar, editable => {
  if (!editable) {
    avatarBot.value = undefined;
    createAvatarPickerVisible.value = false;
  }
});
const createDraftAvatarPreview = computed(() => newAvatarDraft.value?.dataUrl ?? newAvatarDraft.value?.avatar);
const account = ref<DesktopAccount>({ enabled: true, signedIn: false });
const accountDevices = ref<AccountRelayDevice[]>([]);
const quickConnecting = ref(false);
const accountName = computed(() => account.value.user?.displayName || account.value.user?.username || "已登录");
const accountInitial = computed(() => [...(accountName.value || "C")][0]);
const onlineAccountDevices = computed(() => accountDevices.value.filter(item => item.online));
const primaryAccountDevice = computed(() => onlineAccountDevices.value.find(item => item.primary) ?? onlineAccountDevices.value.find(item => Boolean(item.primaryDirectory)));
const permission = computed(() => parsePermissionMode(settings.value.botPermissionMode));
const computerLabel = computed(() => {
  const connection = mobileConnection.value;
  if (connection.mode !== "remote") {
    return onlineAccountDevices.value.length ? `可接力 ${onlineAccountDevices.value[0]!.name}` : "未连接";
  }
  if (!connection.online) return "离线";
  const prefix = connection.kind === "relay" ? (connection.transport === "lan" ? "内网接力" : "云端接力") : "本地直连";
  return `${prefix} · ${connection.name || "已连接"}`;
});
// 分组按卡牌栏顶层顺序排列（与桌面一致），长按拖动后写回同一份顺序；「未分组」固定在最后。
const orderedFolders = computed(() => effectiveDockKeys().flatMap(key => folders.value.filter(folder => `folder:${folder.id}` === key)));
const visibleGroups = computed(() => {
  const assigned = new Set(folders.value.flatMap(folder => folder.items));
  const entries = [...orderedFolders.value.map(folder => ({ id: folder.id, name: folder.name, bots: bots.value.filter(bot => folder.items.includes(bot.file)) })),
    { id: "ungrouped", name: folders.value.length ? "未分组" : "Coda", bots: bots.value.filter(bot => !assigned.has(bot.file)) }];
  const query = search.value.trim().toLocaleLowerCase();
  return entries.map(group => ({ ...group, bots: group.bots.filter(bot => !query || `${bot.name} ${bot.preview}`.toLocaleLowerCase().includes(query))
    .sort((left, right) => Number(Boolean(right.isDefault)) - Number(Boolean(left.isDefault)) || right.modified.localeCompare(left.modified)) }))
    .filter(group => group.bots.length);
});
const listScroll = ref<HTMLElement>();
const reordering = ref(false);
const canReorder = computed(() => !search.value.trim() && !reordering.value && visibleGroups.value.filter(group => group.id !== "ungrouped").length > 1);
const lastSortableId = computed(() => visibleGroups.value.filter(group => group.id !== "ungrouped").at(-1)?.id);
const reorder = useGroupReorder({
  scroller: listScroll,
  enabled: () => canReorder.value,
  onDrop: async ids => {
    reordering.value = true;
    try { await reorderFolders(ids); }
    catch (cause) { toast.error(errorMessage(cause, "调整分组顺序失败，请重试")); }
    finally { reordering.value = false; }
  },
});
function pruneOpenedBots() {
  if (chatLeaving.value) return;
  const protectedFiles = new Set([current.value, avatarBot.value]);
  const evictable = opened.value.filter(file => {
    if (protectedFiles.has(file)) return false;
    const bot = bots.value.find(item => item.file === file);
    if (!bot || isBotRunning(bot)) return false;
    const instance = chatRefs.get(file);
    return Boolean(instance?.canEvict());
  });
  if (evictable.length <= maxIdleOpenedBots) return;
  evictable.sort((left, right) => (lastVisited.get(left) ?? 0) - (lastVisited.get(right) ?? 0));
  const dropped = new Set(evictable.slice(0, evictable.length - maxIdleOpenedBots));
  for (const file of dropped) lastVisited.delete(file);
  opened.value = opened.value.filter(file => !dropped.has(file));
}

watch(() => route.query.chat, async file => {
  if (typeof file !== "string") return;
  const previous = current.value;
  if (previous && previous !== file) lastVisited.set(previous, ++visitSeq);
  current.value = file;
  lastVisited.set(file, ++visitSeq);
  if (!opened.value.includes(file)) opened.value = [...opened.value, file];
  await nextTick();
  pruneOpenedBots();
}, { immediate: true });
watch(chatLeaving, leaving => {
  if (!leaving) pruneOpenedBots();
});
watch(bots, list => {
  const valid = new Set(list.map(bot => bot.file));
  for (const file of lastVisited.keys()) {
    if (!valid.has(file)) lastVisited.delete(file);
  }
  opened.value = opened.value.filter(file => valid.has(file));
  pruneOpenedBots();
});
function navigate(view: Screen, file?: string) {
  return router.replace({ path: "/coda", query: { ...(view === "list" ? {} : { view }), ...(file && view !== "list" ? { chat: file } : {}) } });
}
function goBack(): boolean {
  if (screen.value === "settings" && settingsPanel.value) {
    if (route.query.from === "detail" && current.value) {
      void navigate("detail", current.value);
      return true;
    }
    void router.replace({ path: "/coda", query: { view: "settings", ...(route.query.chat ? { chat: route.query.chat } : {}), ...(route.query.from === "detail" ? { from: "detail" } : {}) } });
    return true;
  }
  if (screen.value === "settings" && route.query.from === "detail" && current.value) {
    void navigate("detail", current.value);
    return true;
  }
  if ((screen.value === "detail" || (screen.value === "settings" && route.query.chat)) && current.value) {
    void navigate("chat", current.value);
    return true;
  }
  if (screen.value === "studio" && studioRef.value) {
    void studioRef.value.requestLeave();
    return true;
  }
  if (screen.value !== "list") {
    void navigate("list");
    return true;
  }
  return false;
}
function onStudioBack() {
  if (screen.value === "studio") void navigate("list");
}
function openChat(file: string) { void navigate("chat", file); }
// 整张设置卡片收起，回到打开它之前的页面（与在设置首页返回相同）。
function closeSettings() {
  if (route.query.from === "detail" && current.value) void navigate("detail", current.value);
  else if (route.query.chat && current.value) void navigate("chat", current.value);
  else void navigate("list");
}
function openSettingsPanel(panel: string) {
  const fromDetail = screen.value === "detail" || route.query.from === "detail";
  const chat = screen.value === "list" ? undefined : route.query.chat;
  void router.replace({ path: "/coda", query: { view: "settings", panel, ...(chat ? { chat } : {}), ...(fromDetail ? { from: "detail" } : {}) } });
}
function openCreate() { newName.value = ""; newModel.value = ""; newThinking.value = ""; newAvatarDraft.value = undefined; void navigate("create"); }
function removed() { current.value = undefined; void router.replace("/coda"); }
function toggleGroup(id: string) {
  const known = new Set(["ungrouped", ...folders.value.map(folder => folder.id)]);
  const next = new Set([...collapsed.value].filter(item => known.has(item)));
  if (next.has(id)) next.delete(id); else next.add(id);
  settings.value = { ...settings.value, mobileCollapsedGroups: [...next] };
}
function timeLabel(value: string) {
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return "";
  return date.toDateString() === new Date().toDateString()
    ? date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : `${date.getMonth() + 1}/${date.getDate()}`;
}
let accountLoadGeneration = 0;
async function loadAccountState() {
  const currentGeneration = ++accountLoadGeneration;
  const startScope = currentAccountScopeKey();
  const snapshot = peekDesktopAccount();
  if (!snapshot) {
    account.value = { enabled: true, signedIn: false };
  }
  try {
    const revBefore = accountCacheRevision();
    const [currentAccount, devicesResult] = await Promise.all([
      readAccount().then(
        result => ({ ok: true as const, value: result, revAfterRead: accountCacheRevision() }),
        error => ({ ok: false as const, error }),
      ),
      fetchAccountDevices().catch((): AccountDevicesResponse => ({ signedIn: false, tenant: null, devices: [] })),
    ]);
    if (currentGeneration !== accountLoadGeneration || currentAccountScopeKey() !== startScope) return;
    if (currentAccount.ok) {
      // 等待设备列表期间若发生了外部账号失效/切换，丢弃旧结果。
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
    if (mobileConnection.value.mode === "local" && !mobileConnection.value.manualDisconnect && onlineAccountDevices.value.length > 0) {
      void syncPrimaryWorkspace(false);
    }
  } catch {
    // 忽略后台状态刷新异常
  }
}
async function quickConnectAccountDevice() {
  const target = primaryAccountDevice.value ?? (onlineAccountDevices.value.length === 1 ? onlineAccountDevices.value[0] : undefined);
  if (!target) {
    connectVisible.value = true;
    return;
  }
  if (quickConnecting.value) return;
  quickConnecting.value = true;
  try {
    await changeDeviceConnection("connect", { deviceId: target.deviceId });
  } catch (cause) {
    quickConnecting.value = false;
    toast.error(errorMessage(cause, "连接电脑失败"));
  }
}
async function load() {
  if (loading.value) return;
  loading.value = true;
  try {
    const state = await botRequest<{ directory: string }>("get", "/api/bot/state");
    directory.value = state.directory;
    botDirectory.value = state.directory;
    await loadBots();
    error.value = "";
  } catch (cause) { error.value = errorMessage(cause, "无法读取会话"); }
  finally { loading.value = false; }
}
async function create() {
  if (!newName.value.trim() || creating.value) return;
  creating.value = true;
  try {
    const bot = await botRequest<BotSummary>("post", "/api/bot/create", {
      name: newName.value.trim(),
      ...(newAvatarDraft.value?.avatar ? { avatar: newAvatarDraft.value.avatar } : {}),
      ...(newAvatarDraft.value?.dataUrl ? { avatarDataBase64: newAvatarDraft.value.dataUrl } : {}),
      modelId: newModel.value || undefined,
      thinkingLevel: newThinking.value || undefined,
    });
    newAvatarDraft.value = undefined;
    await loadBots();
    await router.replace({ path: "/coda", query: { view: "chat", chat: bot.file } });
  } catch (cause) { toast.error(errorMessage(cause, "创建失败")); }
  finally { creating.value = false; }
}
async function runCommand(command: string) {
  const bot = currentBot.value;
  if (!bot) return;
  if (command === "folder") { folderVisible.value = true; return; }
  if (command === "avatar") { avatarBot.value = bot.file; return; }
  try {
    if (command === "rename") {
      const answer = await confirmDialog.prompt("", "重命名", { inputValue: bot.name, confirmButtonText: "保存", cancelButtonText: "取消", inputValidator: value => !!value.trim() && value.trim().length <= 40 || "请输入 1–40 个字符" });
      await renameBot(directory.value, bot.file, answer.value.trim());
    } else if (command === "remove" && !bot.isDefault) {
      const selection = await removeDialogRef.value?.open([bot]);
      if (!selection) return;
      await botRequest("delete", "/api/bot/remove", {
        file: bot.file,
        retainMemoryIds: selection.retainMemoryIdsByBot[bot.file] ?? [],
        retainSkills: selection.retainSkillsByBot[bot.file] ?? [],
      });
      await loadBots();
      removed();
    }
  } catch (cause) { if (cause !== "cancel" && cause !== "close") toast.error(errorMessage(cause, "操作失败")); }
}
async function move(folder: string | null) {
  if (!current.value) return;
  try { await moveToFolder([current.value], folder); folderVisible.value = false; }
  catch (cause) { toast.error(errorMessage(cause, "移动失败")); }
}
async function newFolder() {
  if (!current.value) return;
  try {
    const { value } = await confirmDialog.prompt("", "新建分组", { inputValue: nextFolderName(), confirmButtonText: "创建", cancelButtonText: "取消", inputValidator: name => !!name.trim() && name.trim().length <= 40 || "请输入 1–40 个字符" });
    await createFolder(value.trim(), [current.value]);
    folderVisible.value = false;
  } catch (cause) { if (cause !== "cancel" && cause !== "close") toast.error(errorMessage(cause, "创建分组失败")); }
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
    if (!directory.value || error.value) {
      await Promise.all([load(), ...(shouldRefreshAccount ? [loadAccountState()] : [])]);
    } else {
      await Promise.all([loadBots(), ...(shouldRefreshAccount ? [loadAccountState()] : [])]);
    }
  } catch { /* 错误由用户主动操作时显示，不打断正在输入的内容。 */ }
  finally { polling = false; }
}
const poll = setInterval(() => {
  void refreshAll(false);
}, 5000);
watch(() => mobileConnection.value.online, (isOnline, wasOnline) => {
  if (isOnline === true && wasOnline !== true) {
    void refreshAiModels().catch(() => {});
    void refreshAll(true);
  }
});
function handleVisibilityOrOnline() {
  if (!document.hidden) {
    ensureAiModelsLoaded();
    void refreshAll(true);
  }
}
async function handleAccountAuthenticated() {
  accountLoadGeneration += 1;
  await loadAccountState();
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
let unregisterBack: (() => void) | undefined;
onMounted(() => {
  // 系统返回键先收起正在打印或展示的用量小票，再按页面层级返回；页头的返回按钮仍直接走 goBack。
  unregisterBack = registerMobileBack(() => dailyUsageRef.value?.closeOverlay() || goBack());
  void load();
  void loadAccountState();
  void checkMobileUpdate().catch(() => {});
  document.addEventListener("visibilitychange", handleVisibilityOrOnline);
  window.addEventListener("pageshow", handleVisibilityOrOnline);
  window.addEventListener("online", handleVisibilityOrOnline);
  window.addEventListener("coda:account-authenticated", handleAccountAuthenticated);
  window.addEventListener("coda:cloud-site-changed", handleAccountScopeChanged);
  window.addEventListener("coda:account-scope-changed", handleAccountScopeChanged);
  window.addEventListener("coda:account-replaced", handleAccountReplaced);
  window.addEventListener("coda:account-invalidated", handleAccountInvalidated);
});
onBeforeUnmount(() => {
  unregisterBack?.();
  clearInterval(poll);
  document.removeEventListener("visibilitychange", handleVisibilityOrOnline);
  window.removeEventListener("pageshow", handleVisibilityOrOnline);
  window.removeEventListener("online", handleVisibilityOrOnline);
  window.removeEventListener("coda:account-authenticated", handleAccountAuthenticated);
  window.removeEventListener("coda:cloud-site-changed", handleAccountScopeChanged);
  window.removeEventListener("coda:account-scope-changed", handleAccountScopeChanged);
  window.removeEventListener("coda:account-replaced", handleAccountReplaced);
  window.removeEventListener("coda:account-invalidated", handleAccountInvalidated);
});
</script>

<style lang="scss">
.mobileCoda {
  // 昨日用量胶囊放在页头（76 + 状态栏安全区）下方；打印口不用让开悬浮按钮。
  --usagePillTop: calc(env(safe-area-inset-top, 0px) + 76px + var(--uiSpace8));
  --usagePrinterAvoid: 0px;
  position: fixed;
  top: var(--appTop);
  inset-inline: 0;
  height: var(--appHeight);
  overflow: hidden;
  isolation: isolate;
  background: var(--uiBgSurface);
  color: var(--uiTextPrimary);

  .mobilePage {
    position: relative;
    z-index: 0;
    isolation: isolate;
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    min-height: 0;
    transform: translate3d(0, 0, 0);
    backface-visibility: hidden;
  }

  // 原生页面栈的层次：新页面从右侧盖上来时，下层页面同步向左退约四分之一；退出向右滑出（从哪来到哪去），下层按同一时长与曲线回位。
  .conversationList, .mobileChatPage, .mobileDetail {
    transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);

    &.isCovered { transform: translate3d(-24%, 0, 0); }
  }

  // 界面控件长按不选中文字、不弹系统菜单，像原生控件；消息正文与输入框仍可选择和编辑。
  button, .mobileHeader, .listFooter, .groupHeading, .botAvatar {
    -webkit-touch-callout: none;
    -webkit-user-select: none;
    user-select: none;
  }

  .listScroll, .detailScroll, .botChat .messageList, .createForm {
    overscroll-behavior: contain;
    scrollbar-width: none;
    &::-webkit-scrollbar { display: none; }
  }

  .mobileChatPage {
    position: absolute;
    inset: 0;
    z-index: 1;
    background: var(--uiBgCanvas);
    box-shadow: var(--uiShadowDialog);
  }

  .overlayPage {
    position: absolute;
    inset: 0;
    z-index: 2;
    background: var(--uiBgCanvas);
    box-shadow: var(--uiShadowDialog);
  }

  // 进入会话、详情、新建与创作：滑入同时渐显，退出滑出同时渐隐。
  .mobilePage.mobilePageSlide-enter-active,
  .mobilePage.mobilePageSlide-leave-active {
    transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo), opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
  }

  .mobilePage.mobilePageSlide-leave-active { pointer-events: none; }

  .mobilePage.mobilePageSlide-enter-from,
  .mobilePage.mobilePageSlide-leave-to {
    opacity: 0;
    transform: translate3d(100%, 0, 0);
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
      box-shadow: var(--uiShadowDialog);

      &::before {
        content: "";
        position: absolute;
        top: 8px;
        left: calc(50% - 18px);
        z-index: 2;
        width: 36px;
        height: 4px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillStrong);
        pointer-events: none;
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

  .mobileHeader {
    display: flex; align-items: center; justify-content: space-between; gap: var(--uiSpace12);
    // 顶栏在状态栏下方再留出间距，不贴着状态栏。
    flex-shrink: 0; min-height: 76px; padding: calc(env(safe-area-inset-top, 0px) + var(--uiSpace12)) var(--uiSpace16) var(--uiSpace12);
    h1 { margin: 0; font-size: var(--uiFontTitle); font-weight: 600; }
    .headerSpacer { width: 44px; height: 44px; }
    .headerActions { display: flex; gap: var(--uiSpace12); }
  }
  .mobileIconButton {
    display: inline-flex; align-items: center; justify-content: center; flex-shrink: 0;
    width: 44px; height: 44px; padding: 0; border: 0; border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated); color: var(--uiTextPrimary); box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat); cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
    &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
    &:active:not(:disabled) { background: var(--uiFillDefault); transform: scale(0.92); transition-duration: var(--uiDurationInstant); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }
  .mobileGroup { margin-bottom: var(--uiSpace24); border-radius: var(--uiRadiusMd); overflow: hidden; background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim); }
  @at-root .mobileRow {
    display: flex; align-items: center; gap: var(--uiSpace12); width: 100%; min-height: 60px; padding: var(--uiSpace16);
    border: 0; background: transparent; color: var(--uiTextPrimary); font: inherit; font-size: var(--uiFontTitle); text-align: start; cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);
    & + .mobileRow { border-top: 1px solid var(--uiBorderSubtle); }
    > svg { flex-shrink: 0; color: var(--uiTextTertiary); }
    .rowText { display: flex; flex: 1; min-width: 0; flex-direction: column; gap: var(--uiSpace4); strong { font-weight: 500; } small { color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); line-height: var(--uiLineBodySm); } }
    .rowValue { flex-shrink: 1; max-width: 45%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--uiTextTertiary); font-size: var(--uiFontBodySm); }
    &:focus-visible { outline: none; background: var(--uiFillSubtle); }
    &:active:not(:disabled) { outline: none; background: var(--uiFillSubtle); transform: scale(0.99); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }
  .mobileError { padding: var(--uiSpace12); color: var(--uiDangerText); font-size: var(--uiFontBody); overflow-wrap: anywhere; }
  .conversationList, .mobileChatPage, .mobileDetail, .mobileCreate { display: flex; flex-direction: column; height: 100%; min-height: 0; }
  .listHeader {
    padding-bottom: var(--uiSpace20);
    .profileButton.isSignedIn {
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
      .profileInitial { font-size: var(--uiFontTitle); font-weight: 600; line-height: 1; }
    }
    .updateButton, .studioButton { position: relative; }
    .updateButton { color: var(--uiBrand); }
    .badgeDot {
      position: absolute; top: 8px; right: 8px; width: 8px; height: 8px; border-radius: var(--uiRadiusFull); background: var(--uiDangerIcon);
      &.isRunning { background: var(--uiSuccessIcon); animation: studioPulse var(--uiDurationPulse) var(--uiEaseStandard) infinite; }
    }
  }
  .listScroll {
    flex: 1; min-height: 0; overflow: auto; padding: 0 var(--uiSpace16) var(--uiSpace16); overscroll-behavior: contain;
    .syncBanner {
      display: flex; align-items: center; gap: var(--uiSpace12); margin-bottom: var(--uiSpace12); padding: var(--uiSpace12) var(--uiSpace16);
      border-radius: var(--uiRadiusMd); background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      > svg { flex-shrink: 0; color: var(--uiBrand); }
      .syncBannerText {
        display: flex; flex: 1; flex-direction: column; gap: 2px; min-width: 0;
        strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--uiFontBody); font-weight: 600; }
        span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--uiTextTertiary); font-size: var(--uiFontLabel); }
      }
    }
  }
  .conversationGroup {
    .groupHeading {
      display: flex; align-items: center; gap: var(--uiSpace8); min-height: 44px; padding: var(--uiSpace12) var(--uiSpace4); border: 0; background: transparent; color: var(--uiTextTertiary); font: inherit; font-weight: 500; cursor: pointer;
      small { font: inherit; }
      .groupChevron { transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo); }
      &:focus-visible { outline: none; background: var(--uiFillSubtle); border-radius: var(--uiRadiusSm); }
    }
    .groupCollapse {
      display: grid; grid-template-rows: 1fr; transition: grid-template-rows var(--uiDurationSlow) var(--uiEaseOutExpo);
      .groupCollapseInner { min-height: 0; overflow: hidden; }
    }
    &.isCollapsed {
      .groupHeading .groupChevron { transform: rotate(-90deg); }
      .groupCollapse { grid-template-rows: 0fr; }
    }
    &[data-sort-id] .groupHeading { user-select: none; -webkit-user-select: none; -webkit-touch-callout: none; }
    // 拖动中的分组浮起跟随手指，插入位置用品牌色细线标出。
    &.isDragging {
      position: relative; z-index: 2; border-radius: var(--uiRadiusMd); background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      .groupHeading { color: var(--uiTextPrimary); }
    }
    &.isDropBefore, &.isDropAfter { position: relative; }
    &.isDropBefore::before, &.isDropAfter::after {
      content: ""; position: absolute; right: var(--uiSpace4); left: var(--uiSpace4); height: 3px; border-radius: var(--uiRadiusFull); background: var(--uiBrand);
    }
    &.isDropBefore::before { top: -2px; }
    &.isDropAfter::after { bottom: -2px; }
  }
  .conversationRow {
    display: flex; align-items: center; gap: var(--uiSpace12); width: 100%; min-height: 88px; padding: var(--uiSpace12) 0;
    border: 0; border-radius: var(--uiRadiusMd); background: transparent; text-align: start; color: inherit; font: inherit; cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);
    &:focus-visible { outline: none; background: var(--uiFillSubtle); }
    &:active { outline: none; background: var(--uiFillSubtle); transform: scale(0.98); }
    .listAvatar { position: relative; flex-shrink: 0; .runningDot { position: absolute; right: 0; bottom: 0; width: 10px; height: 10px; background: var(--uiSuccessIcon); border-radius: var(--uiRadiusFull); } }
    .conversationText { display: flex; flex: 1; flex-direction: column; gap: var(--uiSpace4); min-width: 0; strong { font-size: var(--uiFontTitle); font-weight: 600; } > span { color: var(--uiTextTertiary); font-size: var(--uiFontBody); } > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; } }
    time { align-self: flex-start; flex-shrink: 0; padding-top: var(--uiSpace4); color: var(--uiTextTertiary); font-size: var(--uiFontLabel); }
  }
  .listFooter {
    display: flex; align-items: center; gap: var(--uiSpace12); flex-shrink: 0; padding: var(--uiSpace12) var(--uiSpace16) max(var(--uiSpace16), env(safe-area-inset-bottom));
    .connectButton {
      position: relative;
      &.isConnected { color: var(--uiBrand); }
      .connectDot {
        position: absolute; top: 8px; right: 8px; width: 8px; height: 8px; border-radius: var(--uiRadiusFull); background: var(--uiSuccessIcon);
        &.isOffline { background: var(--uiDangerText); }
      }
    }
    .conversationSearch {
      display: flex; align-items: center; flex: 1; gap: var(--uiSpace8); min-width: 0; height: 48px; padding: 0 var(--uiSpace16); background: var(--uiBgElevated); border-radius: var(--uiRadiusFull); box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);
      input { flex: 1; min-width: 0; border: 0; background: transparent; color: inherit; caret-color: var(--uiBrand); font-size: var(--uiFontTitle); outline: none; }
      &:focus-within { box-shadow: var(--uiSurfaceRim), var(--uiShadowNode); background: var(--uiBgElevated); }
    }
  }
  .mobileChatPage { background: var(--uiBgCanvas); }
  .chatHeader {
    .chatIdentity {
      display: flex; align-items: center; gap: var(--uiSpace8); min-width: 0; min-height: 44px; padding: var(--uiSpace6) var(--uiSpace12); border: 0; border-radius: var(--uiRadiusFull); background: var(--uiBgElevated); box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat); color: inherit; font: inherit; cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
      strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--uiFontTitle); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &:active { transform: scale(0.96); transition-duration: var(--uiDurationInstant); }
    }
  }
  .chatStage { position: relative; flex: 1; min-height: 0; > .botChat { position: absolute; inset: 0; padding-top: 0; padding-bottom: env(safe-area-inset-bottom); } }
  .botChat .composerDock.covering {
    background: transparent;
    pointer-events: none;
    > * { pointer-events: auto; }
    > .botProgress {
      justify-content: flex-end;
      height: 44px;
      margin: 0 var(--uiSpace16) calc(-44px - var(--uiSpace8));
      padding: 0 var(--uiSpace6) 0 56px;
      text-align: right;
      pointer-events: none;

      .progressTextSlot {
        flex: 0 1 auto;
        justify-content: flex-end;
      }

      .progressSwap-leave-active {
        inset-inline-start: auto;
        inset-inline-end: 0;
      }
    }
  }
  .botChat .chatBody {
    width: 100%;
    .messageContent .messageMarkdown, .messageContent .messageText { font-size: var(--uiFontTitle); line-height: 1.65; }
    .chatEntry.assistant > .chatDetail > .messageContent > .messageMarkdown {
      max-width: 94%;
      padding: var(--uiSpace12) var(--uiSpace16);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillDefault);

      & + .messageMarkdown { margin-top: var(--uiSpace2); }
    }
    .messageContent .memberBubbles {
      max-width: 94%;
      .memberBody { background: var(--uiFillDefault); }
    }
    .messageContent .memberMessage > .memberBody {
      max-width: 94%;
      background: var(--uiFillDefault);
    }
    .chatEntry.user .chatDetail {
      max-width: 88%; padding: var(--uiSpace12) var(--uiSpace16); border-radius: var(--uiRadiusMd); background: var(--uiInkFill); color: var(--uiTextOnInk);
      .messageText, .messageMarkdown { color: var(--uiTextOnInk); }
    }
    .messageRow { padding-inline: var(--uiSpace16); }
    .messageActions { min-height: 24px; }
  }
  .mobileAvatarTrigger {
    position: relative;
    display: inline-flex;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    cursor: pointer;

    .avatarBadge {
      position: absolute;
      right: 0;
      bottom: 0;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 28px;
      height: 28px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      color: var(--uiTextSecondary);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    }
  }
  .mobileDetail { background: var(--uiBgCanvas); .detailScroll { flex: 1; min-height: 0; overflow-y: auto; padding: var(--uiSpace16); } .detailHero { display: flex; flex-direction: column; align-items: center; gap: var(--uiSpace16); padding: var(--uiSpace24) 0 var(--uiSpace32); h1 { margin: 0; font-size: var(--uiFontHeading); font-weight: 600; } } }
  .createForm { display: flex; flex-direction: column; align-items: stretch; gap: var(--uiSpace16); padding: var(--uiSpace24); overflow-y: auto; > .botAvatar, > .createAvatarTrigger { align-self: center; margin-block: var(--uiSpace16); } > .modelPopover { width: 100%; } > .actionButton { margin-top: var(--uiSpace16); min-height: 44px; } }
}
.folderChoices .mobileRow { min-height: 44px; }
@keyframes studioPulse { 50% { opacity: 0.35; } }
@media (prefers-reduced-motion: reduce) { .mobileCoda .badgeDot.isRunning { animation: none; } }
</style>

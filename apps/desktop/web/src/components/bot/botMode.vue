<template>
  <main
    ref="root"
    class="botMode"
    :class="{ withDocument: docDocked }"
    tabindex="-1"
    aria-label="Coda"
    :style="{
      '--detailWidth': `${detailWidth}px`,
      '--chatRightReserve': `${chatRightReserve}px`,
      '--chatLocatorRight': detailTarget && roomForDetail ? 'calc(var(--detailWidth) + var(--uiSpace24))' : undefined,
    }">
    <div v-if="hasInsetTitlebar" class="dragStrip electrobun-webkit-app-region-drag" aria-hidden="true" />
    <section ref="stage" class="botStage">
      <template v-if="directory">
        <botCreate v-if="showCreate" @created="selectCreated" @cancel="creating = false" />
        <botChat
          v-for="bot in openedBots"
          :key="bot.file"
          :ref="el => setChatRef(bot.file, el)"
          v-show="!showCreate && bot.file === current"
          :bot="bot"
          :active="codaPane.isVisible() && !showCreate && bot.file === current"
          @open="select"
          @detail="showDetail" />
        <botDetail v-if="detailTarget" :bot="detailTarget" :inline="roomForDetail" @avatar="avatarBot = $event" @timers="timerBot = $event" @close="detailBot = undefined" />
        <botTimers v-if="timerTarget" :bot="timerTarget" @close="timerBot = undefined" />
        <botAvatarPicker v-if="avatarTarget" :bot="avatarTarget" @close="avatarBot = undefined" />
      </template>
      <liteCoda v-else-if="cloudOpen" />
      <div v-else-if="!hostCapabilities.agent" class="stageNotice editionChoice">
        <section class="edition" aria-labelledby="fullEditionTitle">
          <h2 id="fullEditionTitle">完整版</h2>
          <p>Coda 运行在你自己的设备上，可读写工程、使用本机工具和多个 Coda。</p>
          <ol class="steps">
            <li>在电脑上安装 Coda Bot 桌面版</li>
            <li>在桌面版登录同一账号</li>
            <li>在这里连接该电脑并开启接力</li>
          </ol>
          <div class="actions">
            <actionButton variant="secondary" size="medium" compactTouch href="https://codabot.app/#download" target="_blank" rel="noopener noreferrer">下载桌面版</actionButton>
            <actionButton variant="ink" size="medium" compactTouch @click="relayVisible = requireLogin()">连接电脑</actionButton>
          </div>
        </section>
        <section class="edition" aria-labelledby="liteEditionTitle">
          <h2 id="liteEditionTitle">Coda Cloud</h2>
          <p>无需安装，登录后直接在线使用账号可用的模型：对话聊天，异步生成图片、视频与音乐；仅一个会话。</p>
          <div class="actions">
            <actionButton variant="ink" size="medium" compactTouch @click="enterLite">进入 Coda Cloud</actionButton>
          </div>
        </section>
        <relayDialog v-model="relayVisible" />
      </div>
      <div v-else-if="error" class="stageNotice" role="alert">
        <p>{{ error }}</p>
        <actionButton variant="secondary" size="medium" compactTouch :loading="loading" @click="load">重试</actionButton>
      </div>
      <div v-else class="stageNotice" aria-busy="true" aria-label="正在准备">
        <botAvatar neutral size="var(--heroSize)" />
      </div>
      <div v-if="previewDocFile && docMinimized" class="resumeDocument">
        <actionButton variant="secondary" size="small" :title="previewDocFile.path" @click="docMinimized = false">
          返回文档提问
        </actionButton>
        <actionButton iconOnly aria-label="关闭文档并清空引用" @click="previewDocFile = undefined">
          <icon-x :size="14" aria-hidden="true" />
        </actionButton>
      </div>
      <botDocPreviewDrawer
        v-if="previewDocFile"
        :key="previewOwner"
        :file="previewDocFile"
        :minimized="docMinimized"
        @minimize="minimizeDocument"
        @navigate="previewDocFile = $event"
        :appendDraft="previewBot && !previewBot.members ? appendDocumentDraft : undefined"
        :canDock="canDockDoc"
        :docked="docDocked"
        @toggleDock="toggleDocDock"
        @applied="onDraftApplied"
        @close="previewDocFile = undefined" />
    </section>
    <!-- Coda Cloud 只有一个会话，卡牌栏只放这一张牌，版式与桌面端一致。 -->
    <nav v-if="cloudOpen" class="cloudDock" aria-label="Coda">
      <botCard kind="bot" :bot="cloudCard" active />
    </nav>
    <botDock
      v-if="hostCapabilities.agent"
      :class="{ docked: usagePrinting }"
      :inert="usagePrinting"
      :active="showCreate ? undefined : current"
      :creating="creating"
      :menuOpen="menuOpen"
      @select="select"
      @create="creating = true"
      @menu="openMenu" />
    <dailyUsage v-if="directory" ref="dailyUsageRef" v-model:printing="usagePrinting" />
    <workspacePicker v-if="hostCapabilities.agentTools" ref="workspacePickerRef" hideTrigger />
    <userMenu coda />
    <dropdownMenu ref="menu" trigger="contextmenu" virtualTriggering :virtualRef="menuAnchor" placement="top" :menuLabel="menuBot ? menuBot.name : menuTarget?.kind === 'bots' ? `已选 ${menuTarget.files.length} 项` : menuTarget?.kind === 'folder' ? menuTarget.folder.name : undefined" @command="runCommand" @visibleChange="menuOpen = $event">
      <template #dropdown>
        <template v-if="menuBot">
          <dropdownItem command="detail" :icon="IconInfoCircle">详情</dropdownItem>
          <dropdownItem v-if="menuBot.file === current && !showCreate" command="find" :icon="IconSearch">查找对话<span class="findHint">{{ appShortcutHintFor("bot.find") }}</span></dropdownItem>
          <dropdownItem command="rename" :icon="IconPencil">重命名</dropdownItem>
          <dropdownItem v-if="!menuBot.members && hostCapabilities.agentTools" command="bindWorkspace" :icon="IconFolder">{{ menuBot.workspace ? `更换工作区（${workspaceDisplayName(menuBot.workspace)}）` : "绑定工作区" }}</dropdownItem>
          <dropdownItem v-if="!menuBot.members && menuBot.workspace && hostCapabilities.agentTools" command="clearWorkspace" :icon="IconFolderOff">解绑工作区</dropdownItem>
          <dropdownSubmenu v-if="otherFolders.length" :icon="IconFolderShare" label="移动到分组" menuLabel="移动到分组" divided>
            <dropdownItem v-for="folder in otherFolders" :key="folder.id" :command="`move:${folder.id}`" :icon="IconFolder">
              <span class="folderMenuName">{{ folder.name }}</span>
              <span class="folderMenuCount">{{ folder.items.length }}</span>
            </dropdownItem>
          </dropdownSubmenu>
          <dropdownItem command="newFolder" :icon="IconFolderPlus" :divided="!otherFolders.length">新建分组</dropdownItem>
          <dropdownItem v-if="menuFolder" command="leaveFolder" :icon="IconFolderMinus">移出「{{ menuFolder.name }}」</dropdownItem>
          <dropdownItem v-if="!menuBot.isDefault" command="remove" :icon="IconTrash" divided danger>删除</dropdownItem>
        </template>
        <template v-else-if="menuTarget?.kind === 'bots'">
          <dropdownSubmenu v-if="folders.length" :icon="IconFolderShare" label="移动到分组" menuLabel="移动到分组">
            <dropdownItem v-for="folder in folders" :key="folder.id" :command="`move:${folder.id}`" :icon="IconFolder">
              <span class="folderMenuName">{{ folder.name }}</span>
              <span class="folderMenuCount">{{ folder.items.length }}</span>
            </dropdownItem>
          </dropdownSubmenu>
          <dropdownItem command="newFolder" :icon="IconFolderPlus">新建分组</dropdownItem>
          <dropdownItem v-if="menuTarget.files.some(folderOf)" command="leaveFolder" :icon="IconFolderMinus">移出分组</dropdownItem>
          <dropdownItem v-if="batchRemovable.length" command="remove" :icon="IconTrash" divided danger>删除 {{ batchRemovable.length }} 项</dropdownItem>
        </template>
        <template v-else-if="menuTarget?.kind === 'folder'">
          <dropdownItem command="folderRename" :icon="IconPencil">重命名分组</dropdownItem>
          <dropdownItem command="folderRemove" :icon="IconFolderOpen">解散分组</dropdownItem>
        </template>
      </template>
    </dropdownMenu>
    <botRemoveDialog ref="removeDialogRef" />
  </main>
</template>

<script setup lang="ts">
import { clientApi } from "@coda/contracts/clientApi";
import { computed, nextTick, onBeforeUnmount, onMounted, provide, ref, shallowRef, watch } from "vue";
import { IconFolder, IconFolderMinus, IconFolderOff, IconFolderOpen, IconFolderPlus, IconFolderShare, IconInfoCircle, IconPencil, IconSearch, IconTrash, IconX } from "@tabler/icons-vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import type { ResolvedDialogFile } from "@/lib/codaFiles";
import { canPreviewDocumentInDrawer } from "@/lib/docPreview";
import botDocPreviewDrawer from "./botDocPreviewDrawer.vue";
import { workspaceDisplayName } from "@/lib/codaFiles";
import { hostCapabilities } from "@/lib/host";
import { requireLogin, sessionUser } from "@/lib/webSession";
import { hasInsetTitlebar } from "@/lib/platform";
import { appShortcutHintFor } from "@/lib/appShortcuts";
import { appMode, pendingBotFile, pendingBotNewsDraft, pendingCfDeployPrompt, workbenchAvailable } from "@/lib/appMode";
import { paneContext } from "@/lib/paneContext";
import { agentScopeKey } from "@/components/agent/scope";
import relayDialog from "@/components/relayDialog.vue";
import workspacePicker from "@/components/workspacePicker.vue";
import botAvatar from "./botAvatar.vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownSubmenu from "@/components/ui/dropdownSubmenu.vue";
import botAvatarPicker from "./botAvatarPicker.vue";
import botChat from "./botChat.vue";
import botCreate from "./botCreate.vue";
import botDetail from "./botDetail.vue";
import botCard from "./botCard.vue";
import botDock, { type DockMenuTarget } from "./botDock.vue";
import liteCoda from "./liteCoda.vue";
import botTimers from "./botTimers.vue";
import botRemoveDialog from "./botRemoveDialog.vue";
import dailyUsage from "./dailyUsage.vue";
import userMenu from "./userMenu.vue";
import {
  botDirectory, botRequest, bots, createFolder, creatingBot, detailBot, errorMessage, findBot, folderOf, folders, isBotRunning, isDefaultBot, loadBots, moveToFolder, nextFolderName,
  removeFolder, renamingCard, selectedCards, setActiveBot, updateBotWorkspace, type BotSummary,
} from "./botState";

// bot 模式：上方是直接嵌在背景上的对话（或正中一个头像用来新建），下方是所有 bot、群聊与分组排成的一手牌；点一张牌直接切到它。
const directory = ref<string>();
const workspacePickerRef = ref<InstanceType<typeof workspacePicker>>();
const removeDialogRef = ref<InstanceType<typeof botRemoveDialog>>();
const error = ref("");
const loading = ref(false);
const relayVisible = ref(false);
// 打印昨日用量小票时卡牌栏沉下去，把位置让给打印口。
const usagePrinting = ref(false);
// 线上 Web 轻量版：进入后未登录先弹登录框；选择记在本浏览器，登录跳转回来直接打开。
const liteKey = "coda.liteCoda";
const signedIn = Boolean(sessionUser());
const liteActive = ref((() => { try { return localStorage.getItem(liteKey) === "1"; } catch { return false; } })());
watch(liteActive, value => { try { if (value) localStorage.setItem(liteKey, "1"); else localStorage.removeItem(liteKey); } catch { /* 只在本页生效 */ } });
const cloudOpen = computed(() => !hostCapabilities.agent && liteActive.value && signedIn);
const cloudCard: BotSummary = { file: "codaCloud", storeId: "codaCloud", name: "Coda Cloud", modified: "", preview: "", running: false, timers: [], isDefault: true };
function enterLite() {
  liteActive.value = true;
  requireLogin();
}
const root = ref<HTMLElement>();
// Coda 页在屏上（分屏时非活动分区也算）：对话渲染、已读与轮询按它；聚焦与交接待办仍只认活动分区（appMode）。
const codaPane = paneContext("bot");
const creating = creatingBot;
const showCreate = computed(() => creating.value || !bots.value.length);

// 上次对话的 bot 按设备记在本地存储，下次进入直接抽出它。
const currentKey = "coda.botCurrent";
function savedCurrent() {
  try { return localStorage.getItem(currentKey) ?? undefined; } catch { return undefined; }
}
const current = ref<string | undefined>(savedCurrent());
watch(current, file => {
  try { if (file) localStorage.setItem(currentKey, file); } catch { /* 只在本次会话生效 */ }
});
watch(
  () => (codaPane.isVisible() && !showCreate.value ? current.value : undefined),
  file => setActiveBot(file),
  { immediate: true },
);
onBeforeUnmount(() => setActiveBot(undefined));

// harness 层变为 inert 后焦点会落回 body，工作台快捷键以 body 为目标仍会响应；切入时由 bot 层接管焦点。
watch(() => appMode.value === "bot", async active => {
  if (!active) return;
  await nextTick();
  if (!root.value?.contains(document.activeElement)) root.value?.focus({ preventScroll: true });
}, { immediate: true });

// 会话在 Coda 工作区，与 Work 互不相通：不提供 canvas，也不借用 Work 打开的工作台。
// 任意 Coda 对话里发「打印我今天的用量小票」由打印组件在页面里处理，不发给模型。
const dailyUsageRef = ref<InstanceType<typeof dailyUsage>>();
const previewDocFile = shallowRef<ResolvedDialogFile>();
const previewOwner = ref<string>();
const preferDock = ref(false);
const docMinimized = ref(false);
const canDockDoc = computed(() => codaPane.size().width >= 1440);
const docDocked = computed(() => Boolean(previewDocFile.value && !docMinimized.value && preferDock.value && canDockDoc.value));

function toggleDocDock() {
  preferDock.value = !docDocked.value;
  if (preferDock.value) detailBot.value = undefined;
}

function minimizeDocument() {
  detailBot.value = undefined;
  docMinimized.value = true;
}

function onDraftApplied(propose: boolean) {
  detailBot.value = undefined;
  // 修订请求交回原生文档工具，释放只读预览对会话的占用。
  if (propose || !canDockDoc.value) minimizeDocument();
  else preferDock.value = true;
}

const previewBot = computed(() => previewOwner.value && previewOwner.value === current.value
  ? findBot(previewOwner.value) : undefined);

function openPreviewDocument(file: ResolvedDialogFile, botFile?: string): boolean {
  if (!canPreviewDocumentInDrawer(file.path)) return false;
  if (!previewDocFile.value) preferDock.value = false;
  docMinimized.value = false;
  previewOwner.value = botFile;
  previewDocFile.value = file;
  return true;
}

async function appendDocumentDraft(prompt: string) {
  const owner = previewBot.value;
  if (!owner || owner.members) return false;
  return await chatRefs.get(owner.file)?.appendDocumentDraft(prompt) ?? false;
}

watch([current, directory, showCreate, codaPane.isVisible], () => { previewDocFile.value = undefined; });
provide(agentScopeKey, {
  kind: "bot",
  directory: () => directory.value,
  command: prompt => dailyUsageRef.value?.runCommand(prompt) ?? false,
  previewDocument: openPreviewDocument,
});

// 详情：对话区居中 820px（见 botChat），右侧空白足够时竖向停靠在对话右侧；宽度不足以舒适容纳时改用宽松弹窗。
const chatWidth = 820;
const minChatWidth = 680;
const detailWidth = 340;
const detailGap = 16;
const detailReserve = detailWidth + detailGap * 2;
const stage = ref<HTMLElement>();
const stageWidth = ref(0);
const roomForDetail = computed(() => !docDocked.value && stageWidth.value >= minChatWidth + detailReserve + 48);
const chatRightReserve = computed(() => {
  if (!detailTarget.value || !roomForDetail.value) return 0;
  const naturalRightBlank = Math.max(0, (stageWidth.value - chatWidth) / 2);
  const extraNeeded = Math.max(0, detailReserve - naturalRightBlank);
  return Math.min(detailReserve, Math.round(extraNeeded * 2));
});
const detailTarget = computed(() => detailBot.value ? findBot(detailBot.value) : undefined);
const timerBot = ref<string>();
const timerTarget = computed(() => timerBot.value ? findBot(timerBot.value) : undefined);
const avatarBot = ref<string>();
const avatarTarget = computed(() => avatarBot.value ? findBot(avatarBot.value) : undefined);

// 打开过的 bot 保留进行中、待答卡或带草稿的实例，其余按最近使用最多保留 6 个热实例（保持 DOM 顺序不重排，避免重置滚动位置）。
const maxIdleOpenedBots = 6;
const opened = ref<string[]>([]);
const chatRefs = new Map<string, InstanceType<typeof botChat>>();
const lastVisited = new Map<string, number>();
let visitSeq = 0;

function setChatRef(file: string, instance: unknown) {
  if (instance) chatRefs.set(file, instance as InstanceType<typeof botChat>);
  else chatRefs.delete(file);
}

const openedBots = computed(() => opened.value.flatMap(file => bots.value.filter(bot => bot.file === file)));

function pruneOpenedBots() {
  const protectedFiles = new Set([current.value, detailBot.value, timerBot.value, avatarBot.value]);
  const evictable = opened.value.filter(file => {
    if (protectedFiles.has(file)) return false;
    const bot = findBot(file);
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

watch(current, async (file, previous) => {
  if (previous) lastVisited.set(previous, ++visitSeq);
  if (file) {
    lastVisited.set(file, ++visitSeq);
    if (!opened.value.includes(file)) opened.value = [...opened.value, file];
  }
  await nextTick();
  pruneOpenedBots();
}, { immediate: true });

// 删除或在别处移除的 bot 关闭对话；后台回复结束转为空闲时顺带按上限回收；没有选中时抽出最近活跃的那个。
watch(bots, list => {
  const valid = new Set(list.map(bot => bot.file));
  for (const file of lastVisited.keys()) {
    if (!valid.has(file)) lastVisited.delete(file);
  }
  opened.value = opened.value.filter(file => valid.has(file));
  if (selectedCards.value.some(file => !findBot(file))) selectedCards.value = selectedCards.value.filter(findBot);
  if (!current.value || !valid.has(current.value)) current.value = list[0]?.file;
  pruneOpenedBots();
});
const stageObserver = new ResizeObserver(([entry]) => { stageWidth.value = entry.contentRect.width; });
onMounted(() => { if (stage.value) stageObserver.observe(stage.value); });
onBeforeUnmount(() => stageObserver.disconnect());

function showDetail(file: string) {
  detailBot.value = file;
}

function select(file: string) {
  creating.value = false;
  current.value = file;
}

async function selectCreated(bot: BotSummary) {
  bots.value = [bot, ...bots.value.filter(item => item.file !== bot.file)];
  select(bot.file);
  await loadBots().catch(() => {});
}

let consumingCfDeployGuide = false;
let consumingBotJump = false;
let consumingNewsDraft = false;

async function ensureWorkspaceDeployerBot(): Promise<BotSummary | undefined> {
  const existing = bots.value.find(bot => bot.preset === "workspaceDeployer" && !bot.members);
  if (existing) return existing;
  if (workbenchAvailable.value) {
    try {
      const created = await botRequest<BotSummary>("post", clientApi.botCreate.path, {
        name: "协作空间向导",
        preset: "workspaceDeployer",
      });
      await selectCreated(created);
      return created;
    } catch {
      await loadBots().catch(() => {});
      const afterReload = bots.value.find(bot => bot.preset === "workspaceDeployer" && !bot.members);
      if (afterReload) return afterReload;
    }
  }
  return bots.value.find(bot => bot.isDefault) ?? bots.value[0];
}

watch(() => [appMode.value === "bot", directory.value, pendingCfDeployPrompt.value] as const, async ([isBotMode, dir, pending]) => {
  if (!isBotMode || !dir || !pending || consumingCfDeployGuide) return;
  consumingCfDeployGuide = true;
  try {
    pendingCfDeployPrompt.value = undefined;
    const targetBot = await ensureWorkspaceDeployerBot();
    if (!targetBot) return;
    select(targetBot.file);
    await nextTick();
    const workspaceName = pending.workspaceName?.trim();
    const starterPrompt = workspaceName
      ? `请一步步带我创建并部署一个新的在线 Cloudflare 协作空间（空间名称：${workspaceName}）。我对 Cloudflare 不熟，请用通俗易懂的话带我确认配置、检查权限并完成一键部署。`
      : "请一步步带我创建并部署一个新的在线 Cloudflare 协作空间。我对 Cloudflare 不熟，请用通俗易懂的话带我确认配置、检查权限并完成一键部署。";
    chatRefs.get(targetBot.file)?.queueStarterPrompt(starterPrompt);
  } finally {
    consumingCfDeployGuide = false;
  }
}, { immediate: true });

watch(() => [appMode.value === "bot", directory.value, bots.value.length, pendingBotFile.value] as const, async ([isBotMode, dir]) => {
  if (!isBotMode || !dir || !pendingBotFile.value || consumingBotJump) return;
  consumingBotJump = true;
  try {
    while (appMode.value === "bot" && directory.value && pendingBotFile.value) {
      const targetFile = pendingBotFile.value;
      pendingBotFile.value = undefined;
      let hit = findBot(targetFile);
      if (!hit) {
        await loadBots().catch(() => {});
        if (appMode.value !== "bot" || !directory.value) break;
        if (pendingBotFile.value) continue;
        hit = findBot(targetFile);
      }
      if (hit) select(hit.file);
    }
  } finally {
    consumingBotJump = false;
  }
}, { immediate: true });

watch(() => [appMode.value === "bot", directory.value, pendingBotNewsDraft.value] as const, async ([isBotMode, dir]) => {
  if (!isBotMode || !dir || !pendingBotNewsDraft.value || consumingNewsDraft) return;
  consumingNewsDraft = true;
  try {
    while (appMode.value === "bot" && directory.value && pendingBotNewsDraft.value) {
      const pending = pendingBotNewsDraft.value;
      pendingBotNewsDraft.value = undefined;
      let targetBot = pending.botFile ? findBot(pending.botFile) : undefined;
      if (pending.botFile && !targetBot) {
        await loadBots().catch(() => {});
        if (appMode.value !== "bot" || !directory.value) break;
        if (pendingBotNewsDraft.value) continue;
        targetBot = findBot(pending.botFile);
      }
      targetBot ??= (current.value ? findBot(current.value) : undefined)
        ?? bots.value.find(bot => bot.isDefault)
        ?? bots.value[0];
      if (!targetBot) continue;
      select(targetBot.file);
      await nextTick();
      if (appMode.value !== "bot" || !directory.value) break;
      if (pendingBotNewsDraft.value) continue;
      chatRefs.get(targetBot.file)?.queueDraftPrompt(pending.prompt);
    }
  } finally {
    consumingNewsDraft = false;
  }
}, { immediate: true });

type DropdownMenuHandle = { handleOpen: () => void; handleClose: () => void };
const menu = ref<DropdownMenuHandle>();
const menuAnchor = shallowRef({ getBoundingClientRect: () => new DOMRect() });
const menuTarget = shallowRef<DockMenuTarget>();
const menuOpen = ref(false);
const menuBot = computed(() => menuTarget.value?.kind === "bot" ? findBot(menuTarget.value.file) : undefined);
const menuFolder = computed(() => menuBot.value && folderOf(menuBot.value.file));
const otherFolders = computed(() => folders.value.filter(folder => folder !== menuFolder.value));
// 默认 Coda 无法删除（服务端也会拒绝）：批量菜单里不算它，选中里只有它时不显示删除。
const batchRemovable = computed(() => menuTarget.value?.kind === "bots" ? menuTarget.value.files.filter(file => !isDefaultBot(file)) : []);

// 右键或再点当前卡牌打开操作菜单，不切换当前对话。
async function openMenu(anchor: DOMRect, target: DockMenuTarget) {
  menu.value?.handleClose();
  menuTarget.value = target;
  menuAnchor.value = { getBoundingClientRect: () => anchor };
  await nextTick();
  menu.value?.handleOpen();
}

async function promptName(title: string, initial: string) {
  try {
    const { value } = await confirmDialog.prompt("", title, {
      inputValue: initial, confirmButtonText: "保存", cancelButtonText: "取消",
      inputValidator: text => (text.trim().length >= 1 && text.trim().length <= 40) || "请输入 1–40 个字符",
    });
    return value.trim();
  } catch {
    return undefined;
  }
}

async function removeBot(file: string) {
  const bot = findBot(file);
  if (!bot || bot.isDefault) return;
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

// 批量删除逐个进行：正在回复的会被服务端拒绝（409），其余照常删除，最后一起提示。
async function removeBots(files: string[]) {
  const targets = files.flatMap(file => {
    const found = findBot(file);
    return found && !found.isDefault ? [found] : [];
  });
  if (!targets.length) return;
  const selection = await removeDialogRef.value?.open(targets);
  if (!selection) return;
  const failures: unknown[] = [];
  for (const target of targets) {
    await botRequest("delete", clientApi.botRemove.path, {
      file: target.file,
      expectedRevision: selection.revisions[target.file],
      retainMemoryIds: selection.retainMemoryIdsByBot[target.file] ?? [],
      retainSkills: selection.retainSkillsByBot[target.file] ?? [],
    }).catch(err => failures.push(err));
  }
  await loadBots();
  if (failures.length) toast.error(`${failures.length} 项未删除：${errorMessage(failures[0], "请稍后重试")}`);
}

async function runBatchCommand(command: string, files: string[]) {
  selectedCards.value = [];
  if (command === "remove") await removeBots(files.filter(file => !isDefaultBot(file)));
  else if (command.startsWith("move:")) await moveToFolder(files, command.slice(5));
  else if (command === "leaveFolder") await moveToFolder(files, null);
  else if (command === "newFolder") {
    const name = await promptName("新建分组", nextFolderName());
    if (name) await createFolder(name, files);
  }
}

async function runCommand(command: unknown) {
  if (typeof command !== "string") return;
  const target = menuTarget.value;
  if (!target) return;
  try {
    if (target.kind === "bots") return await runBatchCommand(command, target.files);
    // 重命名在卡牌的名称处就地输入，由卡牌保存。
    if (target.kind === "folder") {
      if (command === "folderRemove") await removeFolder(target.folder.id);
      else if (command === "folderRename") renamingCard.value = `folder:${target.folder.id}`;
      return;
    }
    const { file } = target;
    if (command === "detail") showDetail(file);
    else if (command === "find" && current.value === file) chatRefs.get(file)?.openFind();
    else if (command === "rename") renamingCard.value = `bot:${file}`;
    else if (command === "bindWorkspace") {
      const chosen = await workspacePickerRef.value?.chooseDirectory();
      if (chosen) {
        await updateBotWorkspace(file, chosen);
        toast.success(`已绑定工作区：${workspaceDisplayName(chosen)}`);
      }
    } else if (command === "clearWorkspace") {
      await updateBotWorkspace(file, null);
      toast.success("已恢复默认专属工作区");
    } else if (command === "remove") await removeBot(file);
    else if (command.startsWith("move:")) await moveToFolder([file], command.slice(5));
    else if (command === "leaveFolder") await moveToFolder([file], null);
    else if (command === "newFolder") {
      const name = await promptName("新建分组", nextFolderName());
      if (name) await createFolder(name, [file]);
    }
  } catch (err) {
    toast.error(errorMessage(err, "操作失败，请重试"));
  }
}

async function load() {
  if (!hostCapabilities.agent || loading.value) return;
  loading.value = true;
  error.value = "";
  try {
    const state = await botRequest<{ directory: string }>("get", clientApi.botState.path);
    botDirectory.value = state.directory;
    await loadBots();
    directory.value = state.directory;
  } catch (err) {
    error.value = errorMessage(err, "Coda 暂时不可用，请重试");
  } finally {
    loading.value = false;
  }
}
void load();

// ACT: 每 4 秒轮询列表来发现后台进展（例行任务、bot 间转达）；以后可改为服务端推送。
const pollInterval = 4000;
let polling = false;
const poll = setInterval(() => {
  if (!directory.value || loading.value || polling || !codaPane.isVisible() || document.visibilityState !== "visible") return;
  polling = true;
  void loadBots().catch(() => {}).finally(() => { polling = false; });
}, pollInterval);
onBeforeUnmount(() => clearInterval(poll));
</script>

<style scoped lang="scss">
.findHint {
  margin-left: auto;
  padding-left: var(--uiSpace16);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
}
.botMode {
  --heroSize: 116px;
  position: fixed;
  inset: 0;
  top: var(--appTop);
  bottom: auto;
  height: var(--appHeight);
  z-index: var(--uiZModeLayer);
  display: grid;
  // 列宽锁定视口：卡牌再多也只在卡牌栏里横向滚动，不把对话区和卡牌栏撑出屏幕。
  grid-template-columns: minmax(0, 1fr);
  grid-template-rows: minmax(0, 1fr) auto;
  overflow: hidden;
  background: var(--uiBgApp);
  outline: none;
  transition: background-color var(--uiDurationBase) var(--uiEaseStandard);

  // 圆形切换期间保持玻璃通透底色（不叠实色灰底），仅隔离合成层以消除子层裁切边角伪影。
  &.modeWiping {
    isolation: isolate;
    contain: paint;
    transition: none;
  }

  // 窄布局：不分屏时看视口，分屏时看分区宽度（codaPane 容器查询）；:where 不增加优先级，单屏层叠不变。
  @media (max-width: 760px) { :where(:root:not(.moduleSplit)) & { --heroSize: 90px; } }
  @container codaPane (max-width: 760px) { --heroSize: 90px; }

  .dragStrip {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 2;
    height: var(--windowInsetTop);
  }

  // 对话与新建叠放在同一区域，切换时不挤动版面。
  .botStage {
    position: relative;
    min-height: 0;

    > * {
      position: absolute;
      inset: 0;
    }
  }

  .botStage > .resumeDocument {
    inset: auto;
    inset-block-start: calc(var(--windowInsetTop) + var(--uiSpace12));
    inset-inline-start: 50%;
    transform: translateX(-50%);
    z-index: var(--uiZFloatingPanel);
    display: flex;
    align-items: center;
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowFloat);
    border-radius: var(--uiRadiusFull);
  }

  &.withDocument {
    --docWidth: min(54%, 1080px);
    .botStage > .botChat { width: calc(100% - var(--docWidth)); }
    :deep(.usagePill) { right: calc(var(--docWidth) + var(--uiSpace16)); }
  }

  .stageNotice {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace12);
    padding: var(--uiSpace24);
    color: var(--uiTextSecondary);
    text-align: center;

    h2 {
      margin: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontTitle);
    }

    p { max-width: 420px; margin: 0; }
  }

  // 卡牌栏让位给打印口：沉下用 Exit 曲线；收起小票后等小票撕走（Slow）再用弹簧弹回。
  .botDock {
    transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle) var(--uiDurationSlow), opacity var(--uiDurationBase) var(--uiEaseOutExpo) var(--uiDurationSlow);

    &.docked {
      opacity: 0;
      transform: translateY(100%);
      transition: transform var(--uiDurationSlow) var(--uiEaseExit), opacity var(--uiDurationSlow) var(--uiEaseExit);
    }
  }

  .cloudDock {
    display: flex;
    justify-content: center;
    padding: var(--uiSpace32) var(--uiSpace16) calc(var(--uiSpace24) + env(safe-area-inset-bottom));
  }

  // 完整版与轻量版并排，窄屏上下排列；完整版强调需要桌面版与接力。
  .editionChoice {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: stretch;
    gap: var(--uiSpace16);
    overflow-y: auto;

    .edition {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace12);
      width: min(360px, 100%);
      padding: var(--uiSpace24);
      border: none;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: none;
      text-align: left;

      &:first-child { box-shadow: var(--uiShadowFloat); }
      p { max-width: none; }

      .steps {
        display: grid;
        gap: var(--uiSpace6);
        margin: 0;
        padding-left: var(--uiSpace20);
        color: var(--uiTextPrimary);
      }

      .actions { display: flex; flex-wrap: wrap; gap: var(--uiSpace8); margin-top: auto; }
    }
  }
}

// 菜单弹层挂载至 body，分组项样式置于顶层作用域以匹配 Teleport 节点。
.folderMenuName {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.folderMenuCount {
  flex-shrink: 0;
  margin-left: auto;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  font-variant-numeric: tabular-nums;
}
</style>

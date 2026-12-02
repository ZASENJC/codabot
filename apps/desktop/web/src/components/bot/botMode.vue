<template>
  <main ref="root" class="botMode" tabindex="-1" aria-label="Coda" :style="{ '--detailWidth': `${detailWidth}px`, '--chatLocatorRight': detailTarget && roomForDetail ? 'calc(var(--detailWidth) + var(--uiSpace20))' : undefined }">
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
          :active="appMode === 'bot' && !showCreate && bot.file === current"
          @open="select"
          @detail="showDetail" />
        <botDetail v-if="detailTarget" :bot="detailTarget" :inline="roomForDetail" @avatar="avatarBot = $event" @close="detailBot = undefined" />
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
          <dropdownItem command="rename" :icon="IconPencil">重命名</dropdownItem>
          <dropdownItem command="detail" :icon="IconInfoCircle">详情</dropdownItem>
          <dropdownItem v-if="!menuBot.members && canEditAvatar" command="avatar" :icon="IconPhoto">更换头像</dropdownItem>
          <dropdownItem command="timers" :icon="IconClock">例行任务{{ menuBot.timers.length ? `（${menuBot.timers.length}）` : "" }}</dropdownItem>
          <dropdownItem v-if="!menuBot.members && hostCapabilities.agentTools" command="bindWorkspace" :icon="IconFolder">{{ menuBot.workspace ? `更换工作区（${workspaceDisplayName(menuBot.workspace)}）` : "绑定工作区" }}</dropdownItem>
          <dropdownItem v-if="!menuBot.members && menuBot.workspace && hostCapabilities.agentTools" command="clearWorkspace" :icon="IconFolderOff">解绑工作区</dropdownItem>
          <dropdownItem v-for="(folder, index) in otherFolders" :key="folder.id" :command="`move:${folder.id}`" :icon="IconFolderShare" :divided="index === 0">移到「{{ folder.name }}」</dropdownItem>
          <dropdownItem command="newFolder" :icon="IconFolderPlus" :divided="!otherFolders.length">新建分组</dropdownItem>
          <dropdownItem v-if="menuFolder" command="leaveFolder" :icon="IconFolderMinus">移出「{{ menuFolder.name }}」</dropdownItem>
          <dropdownItem v-if="!menuBot.isDefault" command="remove" :icon="IconTrash" divided danger>删除</dropdownItem>
        </template>
        <template v-else-if="menuTarget?.kind === 'bots'">
          <dropdownItem v-for="folder in folders" :key="folder.id" :command="`move:${folder.id}`" :icon="IconFolderShare">移到「{{ folder.name }}」</dropdownItem>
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
  </main>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, provide, ref, shallowRef, watch } from "vue";
import { IconClock, IconFolder, IconFolderMinus, IconFolderOff, IconFolderOpen, IconFolderPlus, IconFolderShare, IconInfoCircle, IconPencil, IconPhoto, IconTrash } from "@tabler/icons-vue";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { workspaceDisplayName } from "@/lib/codaFiles";
import { hostCapabilities } from "@/lib/host";
import { requireLogin, sessionUser } from "@/lib/webSession";
import { mobileConnection } from "@/lib/mobile";
import { hasInsetTitlebar, isRemoteConnection } from "@/lib/platform";
import { appMode, pendingCfDeployPrompt, workbenchAvailable } from "@/lib/appMode";
import { agentScopeKey } from "@/components/agent/scope";
import relayDialog from "@/components/relayDialog.vue";
import workspacePicker from "@/components/workspacePicker.vue";
import botAvatar from "./botAvatar.vue";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import botAvatarPicker from "./botAvatarPicker.vue";
import botChat from "./botChat.vue";
import botCreate from "./botCreate.vue";
import botDetail from "./botDetail.vue";
import botCard from "./botCard.vue";
import botDock, { type DockMenuTarget } from "./botDock.vue";
import liteCoda from "./liteCoda.vue";
import botTimers from "./botTimers.vue";
import dailyUsage from "./dailyUsage.vue";
import userMenu from "./userMenu.vue";
import {
  botDirectory, botRequest, bots, createFolder, creatingBot, detailBot, errorMessage, findBot, folderOf, folders, isBotRunning, isDefaultBot, loadBots, moveToFolder, nextFolderName,
  removeFolder, renamingCard, selectedCards, updateBotWorkspace, type BotSummary,
} from "./botState";

// bot 模式：上方是直接嵌在背景上的对话（或正中一个头像用来新建），下方是所有 bot、群聊与分组排成的一手牌；点一张牌直接切到它。
const canEditAvatar = computed(() => !isRemoteConnection || mobileConnection.value.kind === "relay");
const directory = ref<string>();
const workspacePickerRef = ref<InstanceType<typeof workspacePicker>>();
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

// harness 层变为 inert 后焦点会落回 body，工作台快捷键以 body 为目标仍会响应；切入时由 bot 层接管焦点。
watch(() => appMode.value === "bot", async active => {
  if (!active) return;
  await nextTick();
  if (!root.value?.contains(document.activeElement)) root.value?.focus({ preventScroll: true });
}, { immediate: true });

// 会话在 Coda 工作区，与 Work 互不相通：不提供 canvas，也不借用 Work 打开的工作台。
// 任意 Coda 对话里发「打印我今天的用量小票」由打印组件在页面里处理，不发给模型。
const dailyUsageRef = ref<InstanceType<typeof dailyUsage>>();
provide(agentScopeKey, { kind: "bot", directory: () => directory.value, command: prompt => dailyUsageRef.value?.runCommand(prompt) ?? false });

// 详情：对话区居中 820px（见 botChat），两侧各有一块空白；右侧空白放得下面板时贴在对话右边，放不下就弹窗。
const chatWidth = 820;
const detailWidth = 300;
const detailGap = 16;
const stage = ref<HTMLElement>();
const stageWidth = ref(0);
const roomForDetail = computed(() => stageWidth.value >= chatWidth + 2 * (detailWidth + detailGap));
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

async function ensureWorkspaceDeployerBot(): Promise<BotSummary | undefined> {
  const existing = bots.value.find(bot => bot.preset === "workspaceDeployer" && !bot.members);
  if (existing) return existing;
  if (workbenchAvailable.value) {
    try {
      const created = await botRequest<BotSummary>("post", "/api/bot/create", {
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
      ? `请引导我部署一个新的在线 Cloudflare 协作空间（空间名称：${workspaceName}），先帮我确认 Worker 名称与是否开启 R2 附件存储，然后弹出 Cloudflare 安全预检卡。`
      : "请引导我部署一个新的在线 Cloudflare 协作空间，先帮我确认空间名称、Worker 名称与是否开启 R2 附件存储，然后弹出 Cloudflare 安全预检卡。";
    chatRefs.get(targetBot.file)?.queueStarterPrompt(starterPrompt);
  } finally {
    consumingCfDeployGuide = false;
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
  try {
    await confirmDialog.confirm(`删除后「${bot.name}」的对话记录和例行任务都会删除，无法恢复。`, bot.members ? "删除群聊" : "删除 Coda", {
      type: "warning", confirmButtonText: "删除", cancelButtonText: "取消",
    });
  } catch { return; }
  await botRequest("delete", "/api/bot/remove", { file: bot.file });
  await loadBots();
}

// 批量删除逐个进行：正在回复的会被服务端拒绝（409），其余照常删除，最后一起提示。
async function removeBots(files: string[]) {
  try {
    await confirmDialog.confirm(`删除后这 ${files.length} 项的对话记录和例行任务都会删除，无法恢复。`, `删除 ${files.length} 项`, {
      type: "warning", confirmButtonText: "删除", cancelButtonText: "取消",
    });
  } catch { return; }
  const failures: unknown[] = [];
  for (const file of files) await botRequest("delete", "/api/bot/remove", { file }).catch(err => failures.push(err));
  await loadBots();
  if (failures.length) toast.error(`${failures.length} 项未删除：${errorMessage(failures[0], "请稍后重试")}`);
}

async function runBatchCommand(command: string, files: string[]) {
  selectedCards.value = [];
  if (command === "remove") await removeBots(files.filter(file => !isDefaultBot(file)));
  else if (command.startsWith("move:")) await moveToFolder(files, command.slice("move:".length));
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
    if (command === "rename") renamingCard.value = `bot:${file}`;
    else if (command === "detail") showDetail(file);
    else if (command === "avatar") avatarBot.value = file;
    else if (command === "timers") timerBot.value = file;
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
    else if (command.startsWith("move:")) await moveToFolder([file], command.slice("move:".length));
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
    const state = await botRequest<{ directory: string }>("get", "/api/bot/state");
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
  if (!directory.value || loading.value || polling || appMode.value !== "bot" || document.visibilityState !== "visible") return;
  polling = true;
  void loadBots().catch(() => {}).finally(() => { polling = false; });
}, pollInterval);
onBeforeUnmount(() => clearInterval(poll));
</script>

<style scoped lang="scss">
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

  @media (max-width: 760px) { --heroSize: 90px; }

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
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      text-align: left;

      &:first-child { box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat); }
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
</style>

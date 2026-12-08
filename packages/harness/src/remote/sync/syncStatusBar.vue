<template>
  <section class="syncBar" aria-label="同步状态">
    <template v-if="status">
      <!-- 状态条在终端下方：提醒卡排在它上面，紧贴终端底边 -->
      <syncAlerts v-model:overreachOpen="overreachOpen" :status="status" />
      <div class="barMain">
        <!-- 分支（远端工作树）选择放最左：先看在哪个分支上，再看同步关系 -->
        <worktreeMenu :status="status" />
        <span class="toneDot" :data-tone="tone" :title="toneTexts[tone]" aria-hidden="true" />
        <span class="barText" :title="barTitle">
          <span v-if="stateText" class="stateText">{{ stateText }}</span>{{ barText }}
        </span>
        <button
          v-if="writer"
          type="button"
          class="writerChip"
          :disabled="Boolean(busy) || status.state === 'offline' || paused"
          :title="writerTitle"
          @click="switchWriter">
          <icon-arrows-exchange :size="12" aria-hidden="true" />{{ busy === "writer" ? "交接中…" : writer }}
        </button>
        <button v-if="overreachCount" type="button" class="count attention" :title="overreachTitle" @click="overreachOpen = !overreachOpen">越权写 {{ overreachCount }}</button>
        <button v-if="status.counts.conflicts" type="button" class="count attention" title="两端都改过、需要你选择保留哪一版" @click="store.openDetail(id, 'conflict')">冲突 {{ status.counts.conflicts }}</button>
        <button v-if="status.counts.pendingReview" type="button" class="count attention" :title="reviewTitle" @click="store.openDetail(id, 'review')">待审 {{ status.counts.pendingReview }}</button>
        <button v-if="status.counts.pendingPush" type="button" class="count" title="本机改动还没推回远端" @click="store.openDetail(id, 'push')">待推回 {{ status.counts.pendingPush }}</button>
        <button v-if="link?.active" type="button" class="count linkChip" :class="{ attention: linkAttention }" :title="linkTitle" @click="linkStore.panelId.value = id">
          <icon-plug-connected :size="12" aria-hidden="true" />{{ linkText }}
        </button>
        <span v-if="transfer" class="barMeta" :title="transfer">{{ transferShort }}</span>

        <div class="barActions">
          <div ref="menuRef" class="buildWrap">
            <button
              type="button"
              class="barIcon"
              :class="{ active: presetMenu }"
              :disabled="Boolean(busy) || isBuilding"
              :aria-label="buildTitle"
              :title="buildTitle"
              @click="onBuildClick">
              <icon-hammer :size="15" aria-hidden="true" />
            </button>
            <div v-if="presetMenu" class="presetMenu" role="menu">
              <button v-for="item in status.binding.buildPresets" :key="item.presetId" type="button" role="menuitem" class="presetItem" :title="item.command" @click="startBuild(item)">
                <span class="presetName">{{ item.name }}</span>
                <span class="presetCommand">{{ item.command }}</span>
              </button>
            </div>
          </div>
          <button v-if="paused" type="button" class="barIcon" aria-label="继续同步" title="继续同步" :disabled="Boolean(busy)" @click="resume">
            <icon-player-play :size="15" aria-hidden="true" />
          </button>
          <button v-else type="button" class="barIcon" aria-label="暂停同步" title="暂停同步" :disabled="Boolean(busy) || status.state === 'offline'" @click="pause">
            <icon-player-pause :size="15" aria-hidden="true" />
          </button>
          <dropdownMenu placement="top-end" menuLabel="更多同步操作" @command="onMore">
            <button type="button" class="barIcon" aria-label="更多同步操作" title="更多">
              <icon-dots :size="15" aria-hidden="true" />
            </button>
            <template #dropdown>
              <dropdownItem v-if="!workspaceOpen" command="openLeft" :icon="IconLayoutSidebarLeftExpand">在左侧 Harness 打开</dropdownItem>
              <dropdownItem v-if="pinnedAway" command="unpin" :icon="IconArrowBackUp">回到工程 {{ baseName(store.workspaceDirectory.value) }}</dropdownItem>
              <dropdownItem command="gitReview" :icon="IconGitCompare">查看远端 Git 改动</dropdownItem>
              <dropdownItem command="reveal" :icon="IconFolderOpen">{{ revealLabel }}</dropdownItem>
              <dropdownItem command="trash" :icon="IconTrash">回收站</dropdownItem>
              <dropdownItem command="link" :icon="IconPlugConnected" divided>{{ link?.active ? "远程联调…" : "开启远程联调…" }}</dropdownItem>
              <dropdownItem command="settings" :icon="IconSettings">同步设置</dropdownItem>
            </template>
          </dropdownMenu>
        </div>
      </div>
    </template>
    <template v-else>
      <div class="barMain">
        <span class="toneDot" aria-hidden="true" />
        <span class="barText">独立远端会话 · 未与当前本地工作区同步</span>
        <div class="barActions">
          <button type="button" class="chip primary" @click="openDialog">开启同步到本地</button>
        </div>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconArrowBackUp, IconArrowsExchange, IconDots, IconFolderOpen, IconGitCompare, IconHammer, IconLayoutSidebarLeftExpand, IconPlayerPause, IconPlayerPlay, IconPlugConnected, IconSettings, IconTrash } from "@tabler/icons-vue";
import type { HarnessSyncBuildPreset } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { useRemoteSession } from "../remoteSession";
import { requestGitReview } from "../git/gitEntry";
import { commandModeText } from "../link/linkMode";
import { useLinkStore } from "../link/linkStore";
import { requestSyncDialog } from "../syncEntry";
import { handoff, pauseBinding, resumeBinding } from "./syncApi";
import { useSyncAction } from "./syncActions";
import syncAlerts from "./syncAlerts.vue";
import { syncAndBuild } from "./syncBuild";
import { baseName, normalizePath, pathWithin, syncTone, toneTexts, transferText, writerText } from "./syncFormat";
import { useSyncStore } from "./syncStore";
import worktreeMenu from "./worktreeMenu.vue";

const props = defineProps<{ hostId: string }>();
const { remote, toast, components: { dropdownMenu, dropdownItem } } = useHost();
const session = useRemoteSession();
const store = useSyncStore();
const { busy, run } = useSyncAction();
// 远程联调入口：「⋯」里开启，联调中显示一枚状态签，点开联调面板
const linkStore = useLinkStore();

const host = computed(() => session.hosts.value.find(item => item.hostId === props.hostId));
// 点了不在当前工程同步处的终端标签后改看该终端所在的绑定（`syncStore.pin`），否则是当前工程的绑定。
const status = computed(() => store.shownForHost(props.hostId, host.value?.defaultRemoteDir));
// 正在改看别的工程的绑定：「⋯」里给出回到当前工程。
const pinnedAway = computed(() => {
  const pinned = store.pinnedFor(props.hostId);
  return Boolean(store.workspaceDirectory.value && pinned && pinned.binding.bindingId !== store.pickForHost(props.hostId)?.binding.bindingId);
});
const id = computed(() => status.value?.binding.bindingId ?? "");
const link = computed(() => (id.value ? linkStore.links.value[id.value] : undefined));
const linkStuck = computed(() => linkStore.stuckBindings.value.has(id.value));
const linkAttention = computed(() => Boolean(link.value && (link.value.pendingCards || link.value.paused || linkStuck.value)));
const linkText = computed(() => {
  const current = link.value;
  if (!current) return "";
  const parts = ["联调中"];
  if (current.settings.commandMode && current.settings.commandMode !== "ask") parts.push(commandModeText(current));
  if (current.runs.length) parts.push(`命令 ${current.runs.length}`);
  if (current.pendingCards) parts.push(`待批 ${current.pendingCards}`);
  if (current.paused) parts.push("已暂停");
  else if (linkStuck.value) parts.push("来信待投递");
  else if (current.queuedMessages) parts.push(`来信 ${current.queuedMessages}`);
  return parts.join(" · ");
});
const linkTitle = computed(() => (link.value?.paused
  ? "连续 10 轮远端来信之间没有你的消息，已暂停自动来回：点开后选择「继续联调」"
  : linkStuck.value
    ? "有远端来信等着投到联调会话，但它不在当前工程或尚未打开：点开处理"
    : `远程联调中：这台主机上的进程可以读本机同步工作区、请求在本机跑命令（${commandModeHint[link.value?.settings.commandMode ?? "ask"]}）。点开看命令、来信与审计`));
const commandModeHint = {
  ask: "每条需你批准",
  smart: "智能允许：规则与判断模型放行常规命令，其余需你批准",
  full: "完全访问：不再逐条确认",
} as const;
const tone = computed(() => (status.value ? syncTone(status.value) : "offline"));
const paused = computed(() => status.value?.state === "paused");
const transfer = computed(() => (status.value ? transferText(status.value) : ""));
const isBuilding = computed(() => ["syncing", "sending"].includes(store.buildProgress.value[id.value]?.phase ?? ""));
// 镜像目录是当前工程本身或其中的子目录时视为已在左侧打开
const workspaceOpen = computed(() => Boolean(status.value && pathWithin(status.value.binding.localDirectory, store.workspaceDirectory.value)));
const writer = computed(() => (status.value ? writerText(status.value) : ""));
const writerTitle = computed(() => (status.value?.binding.writer === "local"
  ? "写者在本机：本机改动是预期写入，远端的写入会被记为越权写。\n点击交回远端写（先排空两端并核对一致，存在冲突时不切换）"
  : "写者在远端：远端改动是预期写入，本机的写入会被记为越权写。\n点击切换为本机写（先排空两端并核对一致，存在冲突时不切换）"));
const reviewTitle = computed(() => `${status.value?.counts.pendingReview ?? 0} 个远端改动命中可执行配置或 Agent 指令文件，确认前本机运行命令会先弹卡；点击审阅`);
const overreachCount = computed(() => status.value?.overreach.count ?? 0);
const overreachTitle = computed(() => `非写者一侧写入了 ${overreachCount.value} 处，已照常同步；点击查看样本`);
const overreachOpen = ref(false);
const menuRef = ref<HTMLElement>();
const presetMenu = ref(false);

const revealLabel = /Mac/i.test(navigator.platform) ? "在访达中打开" : /Win/i.test(navigator.platform) ? "在资源管理器中打开" : "打开文件夹";

// 只在需要注意的状态下用文字点明（其余由状态点与计数表达）
const stateText = computed(() => (["paused", "offline", "error"].includes(tone.value) ? `${toneTexts[tone.value]} · ` : ""));
// 简短标签：本机一侧写当前工程的名字（落在工程子目录时写「工程名/子目录」）；远端只写主机与目录名，完整路径放在悬停提示
const barText = computed(() => {
  const current = status.value;
  if (!current) return "";
  const sub = workspaceOpen.value ? normalizePath(current.binding.localDirectory).slice(normalizePath(store.workspaceDirectory.value).length).replace(/^\//, "") : "";
  const local = workspaceOpen.value ? [baseName(store.workspaceDirectory.value), sub].filter(Boolean).join("/") : baseName(current.binding.localDirectory);
  return `${local} ⇄ ${current.hostAlias}:${baseName(current.binding.remotePath)}`;
});
const barTitle = computed(() => (status.value ? `${toneTexts[tone.value]}\n本机 ${status.value.binding.localDirectory}${workspaceOpen.value ? "（当前工程）" : ""}\n远端 ${status.value.hostAlias}:${status.value.binding.remotePath}` : ""));
const transferShort = computed(() => transfer.value.split(" · ").slice(0, 2).join(" · "));
const buildTitle = computed(() => (status.value?.binding.buildPresets.length ? "同步并在本地构建：先拉齐远端最新改动，再让左侧 Harness 在本机构建" : "同步并在本地构建：尚未配置构建预设，点击前往设置"));

function openDialog() {
  const remotePath = host.value?.defaultRemoteDir ?? "";
  if (!requestSyncDialog({ hostId: props.hostId, remotePath })) toast.warning("同步界面尚未就绪");
}

function onMore(command: unknown) {
  if (command === "openLeft") void openLeft();
  else if (command === "unpin") store.pin(props.hostId, "");
  else if (command === "gitReview") reviewRemote();
  else if (command === "reveal") reveal();
  else if (command === "trash") store.openDetail(id.value, "trash");
  else if (command === "settings") store.openSettings(id.value);
  else if (command === "link") {
    if (link.value?.active) linkStore.panelId.value = id.value;
    else linkStore.dialogId.value = id.value;
  }
}

function reviewRemote() {
  const current = status.value;
  if (current && !requestGitReview({ hostId: current.binding.hostId, path: current.binding.remotePath })) toast.warning("审阅界面尚未就绪");
}

function onBuildClick() {
  const presets = status.value?.binding.buildPresets ?? [];
  if (!presets.length) { store.openSettings(id.value); return; }
  if (presets.length === 1) { void startBuild(presets[0]!); return; }
  presetMenu.value = !presetMenu.value;
}

function startBuild(preset: HarnessSyncBuildPreset) {
  presetMenu.value = false;
  if (status.value) void syncAndBuild(status.value, preset);
}

async function openLeft() {
  if (!status.value || !store.hooks.openWorkspace) return;
  // 绑定落在工程子目录里时打开工程本身
  await store.hooks.openWorkspace(store.projectFor(status.value.binding.localDirectory));
}

function reveal() {
  if (!status.value) return;
  void remote.revealInFileManager(status.value.binding.localDirectory).catch(() => toast.error("无法打开本机目录"));
}

/** 切换写者 = 同步屏障：排空两端、核对一致后才交接。 */
async function switchWriter() {
  if (!status.value) return;
  const to = status.value.binding.writer === "local" ? "remote" : "local";
  const result = await run("writer", () => handoff(id.value, { to }), "切换写者失败");
  if (!result) return;
  store.setRecord(store.lastHandoff, id.value, result);
  if (result.writer === to) toast.success(to === "local" ? "写者已切换为本机" : "写者已交回远端");
  else toast.warning(result.conflicts.length ? "存在未决冲突，写者未切换" : "两端未能核对一致，写者未切换");
}

async function pause() {
  const result = await run("pause", () => pauseBinding(id.value), "暂停同步失败");
  if (result) store.apply(result);
}

async function resume() {
  const result = await run("resume", () => resumeBinding(id.value), "继续同步失败");
  if (result) store.apply(result);
}

function closeMenuOutside(event: PointerEvent) {
  if (presetMenu.value && !menuRef.value?.contains(event.target as Node)) presetMenu.value = false;
}
onMounted(() => document.addEventListener("pointerdown", closeMenuOutside));
onBeforeUnmount(() => document.removeEventListener("pointerdown", closeMenuOutside));
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

// 终端下方的状态栏（参照 IDE 底部状态栏）：不加底板，单行 28 高，左缘与终端文字对齐。
.syncBar {
  display: flex;
  flex-shrink: 0;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: 0 0 0 var(--uiSpace6);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

// 一行放不下（窄侧栏、计数多）时换行，图标按钮始终靠右
.barMain {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace4) var(--uiSpace6);
  min-width: 0;
  min-height: 28px;
}

.toneDot { @include toneDot; }

.barText {
  flex: 0 1 auto;
  min-width: 48px;
  overflow: hidden;
  color: var(--uiTextPrimary);
  text-overflow: ellipsis;
  white-space: nowrap;

  .stateText { color: var(--uiTextSecondary); }
}

.barMeta {
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextTertiary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.writerChip {
  @include chipButton;
  height: 20px;
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
}

.count {
  @include chipButton;
  height: 20px;
  padding: 0 var(--uiSpace6);
  &.attention { color: var(--uiWarningText); background: var(--uiWarningTint); }
}

.linkChip { color: var(--uiInfoText, var(--uiTextPrimary)); }

.barActions {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace2);
  margin-left: auto;
}

.barIcon {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextSecondary);
  cursor: pointer;

  &:hover:not(:disabled),
  &.active {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    color: var(--uiTextDisabled);
    cursor: default;
  }
}

.chip { @include chipButton; background: var(--uiFillDefault); &.primary { background: var(--uiInkFill); } }

.buildWrap { position: relative; }

// 状态栏在面板底部，构建预设往上展开。
.presetMenu {
  position: absolute;
  bottom: calc(100% + var(--uiSpace4));
  right: 0;
  z-index: 20;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 220px;
  max-width: 320px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: none;
}

.presetItem {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  padding: var(--uiSpace6) var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  text-align: left;
  cursor: pointer;

  &:hover, &:focus-visible { outline: none; background: var(--uiFillDefault); }
  .presetName { font-size: var(--uiFontBodySm); font-weight: 600; }
  .presetCommand { overflow: hidden; color: var(--uiTextTertiary); font-family: var(--uiFontMono); text-overflow: ellipsis; white-space: nowrap; }
}
</style>

<template>
  <section class="syncBar" aria-label="同步状态">
    <template v-if="status">
      <!-- 状态条在终端下方：提醒卡排在它上面，紧贴终端底边 -->
      <syncAlerts :status="status" />
      <div class="barMain">
        <!-- 分支（远端工作树）选择放最左：先看在哪个分支上，再看同步关系 -->
        <worktreeMenu :status="status" />
        <span class="toneDot" :data-tone="tone" :title="stateLabelText" aria-hidden="true" />
        <span class="barText" :title="barTitle">
          <span v-if="stateText" class="stateText">{{ stateText }}</span>{{ barText }}
        </span>
        <button v-if="commitText" type="button" class="count" :title="commitTitle" @click="store.setRecord(store.hiddenCommits, id, undefined)">{{ commitText }}</button>
        <span v-if="changesText" class="barMeta" title="未提交的改动不会同步，提交后才会">{{ changesText }}</span>
        <button v-if="status.counts.conflicts" type="button" class="count attention" title="两端都改过、需要你选择保留哪一版" @click="store.openDetail(id, 'conflict')">冲突 {{ status.counts.conflicts }}</button>
        <button v-if="status.counts.pendingReview" type="button" class="count attention" :title="reviewTitle" @click="store.openDetail(id, 'review')">待审 {{ status.counts.pendingReview }}</button>
        <span v-if="transfer" class="barMeta" :title="transfer">{{ transferShort }}</span>

        <div class="barActions">
          <button
            type="button"
            class="linkButton"
            :class="{ on: link?.active, attention: linkAttention }"
            :disabled="!link?.active && status.state === 'offline'"
            :aria-label="link?.active ? `远程${linkText}` : '开启远程联调'"
            :title="linkTitle"
            @click="openLink">
            <icon-plug-connected :size="14" aria-hidden="true" /><span class="linkLabel">{{ linkText }}</span>
          </button>
          <button v-if="paused" type="button" class="barIcon" aria-label="恢复同步" title="恢复同步：重新检测两端提交（同步仍要你手动点）" :disabled="Boolean(busy)" @click="resume">
            <icon-player-play :size="15" aria-hidden="true" />
          </button>
          <button v-else type="button" class="barIcon" aria-label="停止同步" title="停止同步：不再检测两端提交，重启 Coda 或重新连接主机后仍保持停止" :disabled="Boolean(busy) || status.state === 'offline'" @click="pause">
            <icon-player-pause :size="15" aria-hidden="true" />
          </button>
          <dropdownMenu placement="top-end" menuLabel="更多同步操作" @command="onMore">
            <button type="button" class="barIcon" aria-label="更多同步操作" title="更多">
              <icon-dots :size="15" aria-hidden="true" />
            </button>
            <template #dropdown>
              <dropdownItem v-for="item in buildItems" :key="item.command" :command="item.command" :icon="IconHammer" :disabled="Boolean(busy) || isBuilding" :title="item.title">{{ item.label }}</dropdownItem>
              <dropdownItem v-if="!workspaceOpen" command="openLeft" :icon="IconLayoutSidebarLeftExpand">在左侧 Harness 打开</dropdownItem>
              <dropdownItem v-if="pinnedAway" command="unpin" :icon="IconArrowBackUp">回到工程 {{ baseName(store.workspaceDirectory.value) }}</dropdownItem>
              <dropdownItem command="gitReview" :icon="IconGitCompare">查看远端 Git 改动</dropdownItem>
              <dropdownItem command="reveal" :icon="IconFolderOpen">{{ revealLabel }}</dropdownItem>
              <dropdownItem command="trash" :icon="IconTrash">回收站</dropdownItem>
              <dropdownItem command="settings" :icon="IconSettings" divided>同步设置</dropdownItem>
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
import { computed } from "vue";
import { IconArrowBackUp, IconDots, IconFolderOpen, IconGitCompare, IconHammer, IconLayoutSidebarLeftExpand, IconPlayerPause, IconPlayerPlay, IconPlugConnected, IconSettings, IconTrash } from "@tabler/icons-vue";
import { useHost } from "../../host";
import { useRemoteSession } from "../remoteSession";
import { requestGitReview } from "../git/gitEntry";
import { commandModeText } from "../link/linkMode";
import { useLinkStore } from "../link/linkStore";
import { requestSyncDialog } from "../syncEntry";
import { pauseBinding, resumeBinding } from "./syncApi";
import { useSyncAction } from "./syncActions";
import syncAlerts from "./syncAlerts.vue";
import { syncAndBuild } from "./syncBuild";
import { baseName, headText, normalizePath, pathWithin, stateLabel, syncTone, transferText } from "./syncFormat";
import { useSyncStore } from "./syncStore";
import worktreeMenu from "./worktreeMenu.vue";

const props = defineProps<{ hostId: string }>();
const { remote, toast, components: { dropdownMenu, dropdownItem } } = useHost();
const session = useRemoteSession();
const store = useSyncStore();
const { busy, run } = useSyncAction();
// 远程联调按钮常驻右侧：未开启时点开开启弹窗，联调中在原位显示状态、点开联调面板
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
const linkAttention = computed(() => Boolean(link.value?.active && (link.value.pendingCards || link.value.paused || linkStuck.value)));
const linkText = computed(() => {
  const current = link.value;
  if (!current?.active) return "联调";
  const parts = ["联调中"];
  if (current.settings.commandMode && current.settings.commandMode !== "ask") parts.push(commandModeText(current));
  if (current.runs.length) parts.push(`命令 ${current.runs.length}`);
  if (current.pendingCards) parts.push(`待批 ${current.pendingCards}`);
  if (current.paused) parts.push("已暂停");
  else if (linkStuck.value) parts.push("来信待投递");
  else if (current.queuedMessages) parts.push(`来信 ${current.queuedMessages}`);
  return parts.join(" · ");
});
const linkTitle = computed(() => (!link.value?.active
  ? "开启远程联调：让选中的终端读本机工作区、在本机跑命令"
  : link.value.paused
  ? "连续 10 轮远端来信之间没有你的消息，已暂停自动来回：点开后选择「继续联调」"
  : linkStuck.value
    ? "有远端来信等着投到联调会话，但它不在当前工程或尚未打开：点开处理"
    : `远程联调中：选中的终端可以读本机同步工作区、请求在本机跑命令（${commandModeHint[link.value?.settings.commandMode ?? "ask"]}）。点开看命令、来信与审计`));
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
const reviewTitle = computed(() => `${status.value?.counts.pendingReview ?? 0} 个远端改动命中可执行配置或 Agent 指令文件，确认前本机运行命令会先弹卡；点击审阅`);

const revealLabel = /Mac/i.test(navigator.platform) ? "在访达中打开" : /Win/i.test(navigator.platform) ? "在资源管理器中打开" : "打开文件夹";

// 只在需要注意的状态下用文字点明（其余由状态点与计数表达）
const stateLabelText = computed(() => (status.value ? stateLabel(status.value, tone.value) : ""));
const stateText = computed(() => (["paused", "offline", "error"].includes(tone.value) ? `${stateLabelText.value} · ` : ""));
// 简短标签：本机一侧写当前工程的名字（落在工程子目录时写「工程名/子目录」）；远端只写主机与目录名，完整路径放在悬停提示
const barText = computed(() => {
  const current = status.value;
  if (!current) return "";
  const sub = workspaceOpen.value ? normalizePath(current.binding.localDirectory).slice(normalizePath(store.workspaceDirectory.value).length).replace(/^\//, "") : "";
  const local = workspaceOpen.value ? [baseName(store.workspaceDirectory.value), sub].filter(Boolean).join("/") : baseName(current.binding.localDirectory);
  return `${local} ⇄ ${current.hostAlias}:${baseName(current.binding.remotePath)}`;
});
const barTitle = computed(() => (status.value ? `${stateLabelText.value}\n本机 ${status.value.binding.localDirectory}${workspaceOpen.value ? "（当前工程）" : ""}\n远端 ${status.value.hostAlias}:${status.value.binding.remotePath}` : ""));
// 两端提交不同时的计数；没有 Git 的目录写明只能靠联调传文件
const commitText = computed(() => {
  const git = status.value?.git;
  if (!git) return "";
  if (git.problem) return "无 Git";
  if (git.relation === "otherBranch") return "分支不同";
  return [git.behind ? `↓${git.behind}` : "", git.ahead ? `↑${git.ahead}` : ""].filter(Boolean).join(" ");
});
const commitTitle = computed(() => {
  const current = status.value;
  if (!current) return "";
  if (current.git.problem) return `${current.git.problem}。开启联调后，选中的终端跑本机命令前仍会直接同步文件`;
  return `本机 ${headText(current.localHead)}，远端 ${headText(current.remoteHead)}\n远端多 ${current.git.behind} 个提交，本机多 ${current.git.ahead} 个提交`;
});
const changesText = computed(() => {
  const git = status.value?.git;
  if (!git) return "";
  return [git.localChanges ? `本机未提交 ${git.localChanges}` : "", git.remoteChanges ? `远端未提交 ${git.remoteChanges}` : ""].filter(Boolean).join(" · ");
});
const transferShort = computed(() => transfer.value.split(" · ").slice(0, 2).join(" · "));
// 「同步并在本地构建」收在「⋯」里：每个预设一项，没有预设时带去设置
const buildPrefix = "build:";
const buildItems = computed(() => {
  const presets = status.value?.binding.buildPresets ?? [];
  if (!presets.length) return [{ command: "settings", label: "设置本地构建…", title: "还没有构建预设：填好命令后可以同步并在本机构建" }];
  return presets.map(item => ({
    command: `${buildPrefix}${item.presetId}`,
    label: presets.length === 1 ? "同步并在本地构建" : `同步并构建「${item.name}」`,
    title: `先把远端提交同步到本机，再让左侧 Harness 在本机执行：${item.command}`,
  }));
});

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
  else if (typeof command === "string" && command.startsWith(buildPrefix)) startBuild(command.slice(buildPrefix.length));
}

function openLink() {
  if (link.value?.active) linkStore.panelId.value = id.value;
  else linkStore.dialogId.value = id.value;
}

function reviewRemote() {
  const current = status.value;
  if (current && !requestGitReview({ hostId: current.binding.hostId, path: current.binding.remotePath })) toast.warning("审阅界面尚未就绪");
}

function startBuild(presetId: string) {
  const preset = status.value?.binding.buildPresets.find(item => item.presetId === presetId);
  if (status.value && preset) void syncAndBuild(status.value, preset);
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

async function pause() {
  const result = await run("pause", () => pauseBinding(id.value), "停止同步失败");
  if (result) store.apply(result);
}

async function resume() {
  const result = await run("resume", () => resumeBinding(id.value), "恢复同步失败");
  if (result) store.apply(result);
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

// 终端下方的状态栏（参照 IDE 底部状态栏）：不加底板，单行 28 高，左缘与终端文字对齐。
.syncBar {
  container-type: inline-size;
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

.count {
  @include chipButton;
  height: 20px;
  padding: 0 var(--uiSpace6);
  &.attention { color: var(--uiWarningText); background: var(--uiWarningTint); }
}

// 联调按钮：未开启时与旁边的图标按钮同样安静，联调中才有底色
.linkButton {
  @include chipButton;
  flex-shrink: 1;
  min-width: 0;
  height: 26px;
  background: transparent;

  &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
  &:disabled { color: var(--uiTextDisabled); cursor: default; }
  &.on { background: var(--uiFillSubtle); color: var(--uiInfoText, var(--uiTextPrimary)); }
  &.on:hover { background: var(--uiFillDefault); }
  &.on.attention { background: var(--uiWarningTint); color: var(--uiWarningText); }
  > svg { flex-shrink: 0; }
}

.linkLabel { overflow: hidden; text-overflow: ellipsis; }

// 窄侧栏里未开启时只留图标，尽量不换行
@container (max-width: 440px) {
  .linkButton:not(.on) {
    justify-content: center;
    width: 26px;
    padding: 0;
    .linkLabel { display: none; }
  }
}

.barActions {
  display: flex;
  max-width: 100%;
  min-width: 0;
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

  &:hover:not(:disabled) {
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
</style>

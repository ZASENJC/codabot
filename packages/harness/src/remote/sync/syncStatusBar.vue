<template>
  <section class="syncBar" :class="{ independent: !status }" aria-label="同步状态">
    <template v-if="status">
      <div class="barMain">
        <span class="toneDot" :data-tone="tone" aria-hidden="true" />
        <span class="barText" :title="barTitle">{{ barText }}</span>
        <span v-if="transfer" class="barMeta">{{ transfer }}</span>
        <button v-if="status.counts.pendingPush" type="button" class="count" @click="store.openDetail(id, 'push')">待推回 {{ status.counts.pendingPush }}</button>
        <button v-if="status.counts.pendingReview" type="button" class="count attention" @click="store.openDetail(id, 'review')">待审 {{ status.counts.pendingReview }}</button>
        <button v-if="status.counts.conflicts" type="button" class="count attention" @click="store.openDetail(id, 'conflict')">冲突 {{ status.counts.conflicts }}</button>
        <button type="button" class="count" title="查看回收目录" @click="store.openDetail(id, 'trash')">回收站</button>
      </div>
      <div class="barActions">
        <div ref="menuRef" class="buildWrap">
          <button type="button" class="chip primary" :disabled="Boolean(busy) || isBuilding" :title="buildTitle" @click="onBuildClick">
            <icon-hammer :size="12" aria-hidden="true" />同步并在本地构建
          </button>
          <div v-if="presetMenu" class="presetMenu" role="menu">
            <button v-for="item in status.binding.buildPresets" :key="item.presetId" type="button" role="menuitem" class="presetItem" :title="item.command" @click="startBuild(item)">
              <span class="presetName">{{ item.name }}</span>
              <span class="presetCommand">{{ item.command }}</span>
            </button>
          </div>
        </div>
        <button type="button" class="chip" :disabled="workspaceOpen" :title="workspaceOpen ? '已在左侧打开' : '在左侧 Harness 打开该镜像工程'" @click="openLeft">在左侧 Harness 打开</button>
        <button type="button" class="chip" @click="reveal">{{ revealLabel }}</button>
        <button v-if="paused" type="button" class="chip" :disabled="Boolean(busy)" @click="resume">继续</button>
        <button v-else type="button" class="chip" :disabled="Boolean(busy) || status.state === 'offline'" @click="pause">暂停</button>
        <button type="button" class="chip" @click="store.openSettings(id)">同步设置</button>
      </div>
      <syncAlerts :status="status" />
    </template>
    <template v-else>
      <div class="barMain">
        <span class="toneDot" aria-hidden="true" />
        <span class="barText">独立远端会话 · 未与当前本地工作区同步</span>
        <button type="button" class="chip primary" @click="openDialog">开启同步到本地</button>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconHammer } from "@tabler/icons-vue";
import type { HarnessSyncBuildPreset } from "@coda/contracts/harnessRemote";
import { useHost } from "../../host";
import { useRemoteSession } from "../remoteSession";
import { requestSyncDialog } from "../syncEntry";
import { pauseBinding, resumeBinding } from "./syncApi";
import { useSyncAction } from "./syncActions";
import syncAlerts from "./syncAlerts.vue";
import { syncAndBuild } from "./syncBuild";
import { baseName, samePath, syncTone, toneTexts, transferText } from "./syncFormat";
import { useSyncStore } from "./syncStore";

const props = defineProps<{ hostId: string }>();
const { remote, toast } = useHost();
const session = useRemoteSession();
const store = useSyncStore();
const { busy, run } = useSyncAction();

const host = computed(() => session.hosts.value.find(item => item.hostId === props.hostId));
const status = computed(() => store.pickForHost(props.hostId, host.value?.defaultRemoteDir));
const id = computed(() => status.value?.binding.bindingId ?? "");
const tone = computed(() => (status.value ? syncTone(status.value) : "offline"));
const paused = computed(() => status.value?.state === "paused");
const transfer = computed(() => (status.value ? transferText(status.value) : ""));
const isBuilding = computed(() => ["syncing", "sending"].includes(store.buildProgress.value[id.value]?.phase ?? ""));
const workspaceOpen = computed(() => Boolean(status.value && samePath(store.workspaceDirectory.value, status.value.binding.localDirectory)));
const menuRef = ref<HTMLElement>();
const presetMenu = ref(false);

const revealLabel = /Mac/i.test(navigator.platform) ? "在访达中打开" : /Win/i.test(navigator.platform) ? "在资源管理器中打开" : "打开文件夹";

const barText = computed(() => {
  const current = status.value;
  if (!current) return "";
  const local = workspaceOpen.value ? "本机工作区" : baseName(current.binding.localDirectory);
  return `${toneTexts[tone.value]} · ${local} ↔ ${current.hostAlias}:${current.binding.remotePath}`;
});
const barTitle = computed(() => (status.value ? `${status.value.binding.localDirectory} ↔ ${status.value.hostAlias}:${status.value.binding.remotePath}` : ""));
const buildTitle = computed(() => (status.value?.binding.buildPresets.length ? "先拉齐远端最新改动，再让左侧 Harness 在本机构建" : "尚未配置构建预设，点击前往设置"));

function openDialog() {
  const remotePath = host.value?.defaultRemoteDir ?? "";
  if (!requestSyncDialog({ hostId: props.hostId, remotePath })) toast.warning("同步界面尚未就绪");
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
  await store.hooks.openWorkspace(status.value.binding.localDirectory);
}

function reveal() {
  if (!status.value) return;
  void remote.revealInFileManager(status.value.binding.localDirectory).catch(() => toast.error("无法打开本机目录"));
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

.syncBar {
  display: flex;
  flex-shrink: 0;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);

  &.independent { background: transparent; }
}

.barMain,
.barActions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
}

.toneDot { @include toneDot; }

.barText {
  min-width: 0;
  max-width: 100%;
  overflow: hidden;
  color: var(--uiTextPrimary);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.barMeta { color: var(--uiTextTertiary); white-space: nowrap; }

.chip { @include chipButton; background: var(--uiFillDefault); &.primary { background: var(--uiInkFill); } }

.count {
  @include chipButton;
  height: 20px;
  padding: 0 var(--uiSpace6);
  &.attention { color: var(--uiWarningText); background: var(--uiWarningTint); }
}

.buildWrap { position: relative; }

.presetMenu {
  position: absolute;
  top: calc(100% + var(--uiSpace4));
  left: 0;
  z-index: 20;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 220px;
  max-width: 320px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowNode);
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

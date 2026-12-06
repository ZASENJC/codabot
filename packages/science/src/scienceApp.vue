<template>
  <div ref="rootRef" class="scienceAppRoot">
    <transition name="sciPage" mode="out-in">
      <workspaceEntry v-if="!displayProject" ref="entryRef" key="entry" @enterWorkspace="onEnterWorkspace" />
      <scienceWorkspace
        v-else
        :key="displayProject.directory"
        ref="workspaceRef"
        :directory="displayProject.directory"
        :initialProject="displayProject"
        @exitWorkspace="handleExitToEntry" />
    </transition>
    <userMenu externalSettings @openSettings="openSettingsPanel" />
    <settings v-model="settingsVisible" :panel="settingsPanel" @closed="settingsPanel = undefined" />
  </div>
</template>

<script setup lang="ts">
import { computed, getCurrentInstance, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { onBeforeRouteLeave, useRoute } from "vue-router";
import "./motion.scss";
import { scienceApi, scienceErrorMessage, type ScienceProjectSummary } from "./api";
import workspaceEntry from "./entry/workspaceEntry.vue";
import { useScienceHost } from "./host";
import scienceWorkspace from "./workspace/scienceWorkspace.vue";

const {
  toast,
  confirmDialog,
  appMode,
  useMenuCommand,
  acquireLease,
  releaseLease,
  registerLeaveGuard,
  pendingDirectory,
  components: { userMenu, settings },
} = useScienceHost();

const rootRef = ref<HTMLElement>();
const entryRef = ref<InstanceType<typeof workspaceEntry>>();
const activeProject = ref<ScienceProjectSummary | null>(null);
const workspaceRef = ref<InstanceType<typeof scienceWorkspace>>();
const settingsVisible = ref(false);
const settingsPanel = ref<string>();

function isScienceActive(): boolean {
  if (rootRef.value?.closest("[inert]")) return false;
  return !appMode || appMode.value === "science";
}

useMenuCommand?.("settings", () => {
  if (isScienceActive()) openSettingsPanel();
});

useMenuCommand?.("new", () => {
  if (!isScienceActive()) return;
  if (activeProject.value) {
    void workspaceRef.value?.createNewSession?.();
  } else {
    entryRef.value?.openCreateDialog?.();
  }
});

let leaseLost = false;
let leaseReleased = false;
let pendingLeaveGuard: Promise<boolean> | null = null;

function openSettingsPanel(panel?: string) {
  settingsPanel.value = panel;
  settingsVisible.value = true;
}

function onEnterWorkspace(project: ScienceProjectSummary) {
  leaseLost = false;
  leaseReleased = false;
  activeProject.value = project;
}

async function runLeaveChecks(): Promise<boolean> {
  if (!activeProject.value || leaseLost || leaseReleased) return true;

  if (workspaceRef.value?.isStreaming()) {
    const confirmed = await confirmDialog
      .confirm("当前仍有单模型或圆桌研讨正在生成中，离开后将停止当前生成。是否继续离开工作区？", "研讨正在进行", {
        confirmButtonText: "停止并离开",
        cancelButtonText: "留在工作区",
        type: "warning",
      })
      .then(() => true, () => false);
    if (!confirmed) return false;
    workspaceRef.value.stopStream();
  }

  if (workspaceRef.value?.isMarkdownDirty()) {
    await workspaceRef.value.flushMarkdownSave();
    if (workspaceRef.value?.isMarkdownDirty()) {
      const discard = await confirmDialog
        .confirm("当前 Markdown 文档尚未成功保存，继续离开将丢弃尚未保存的修改。", "文档尚未保存", {
          confirmButtonText: "仍然离开",
          cancelButtonText: "留在工作区",
          type: "warning",
        })
        .then(() => true, () => false);
      if (!discard) return false;
    }
  }

  await releaseLease().catch(() => {});
  leaseReleased = true;
  return true;
}

function leaveGuard(): Promise<boolean> {
  if (!activeProject.value || leaseLost || leaseReleased) return Promise.resolve(true);
  if (pendingLeaveGuard) return pendingLeaveGuard;
  pendingLeaveGuard = runLeaveChecks().finally(() => {
    pendingLeaveGuard = null;
  });
  return pendingLeaveGuard;
}

async function openRequestedDirectory(rawDirectory: string) {
  const directory = rawDirectory.trim();
  if (!directory || activeProject.value?.directory === directory) return;
  if (activeProject.value) {
    const ok = await leaveGuard();
    if (!ok) return;
    activeProject.value = null;
  }
  try {
    const opened = await scienceApi.openProject(directory);
    const leased = await acquireLease(opened.directory);
    if (!leased) return;
    onEnterWorkspace(opened);
  } catch (error) {
    toast.error(scienceErrorMessage(error, "无法打开论文工作区，请重试"));
  }
}

async function handleExitToEntry() {
  const ok = await leaveGuard();
  if (ok) activeProject.value = null;
}

function onLeaseLost(event: Event) {
  if (leaseLost || !activeProject.value) return;
  leaseLost = true;
  leaseReleased = true;
  workspaceRef.value?.stopStream();
  activeProject.value = null;
  const message = (event as CustomEvent<{ message?: string }>).detail?.message || "论文工作区已在其他客户端打开";
  void confirmDialog
    .alert(`${message}。本端已停止编辑，接管前已保存的内容保留在本地工作区中。`, "工作区已被其他客户端接管", {
      type: "warning",
    })
    .catch(() => {});
}

const hasRouter = Boolean(getCurrentInstance()?.appContext.config.globalProperties.$router);
const route = hasRouter ? useRoute() : undefined;
const isGuidePreview = computed(() => route?.query.guidePreview === "1");
const previewScienceProject: ScienceProjectSummary = {
  directory: "guidePreview://science-demo",
  title: "Cross-Modal Evidence Alignment",
  topicSeed: "多模态跨基准消融对照、PDF 三审 OCR 校对与异构三席位圆桌推演",
  literatureCount: 48,
  knowledgeCount: 16,
  figureCount: 6,
  updatedAt: Date.now() - 20 * 60_000,
};
const displayProject = computed(() => activeProject.value ?? (isGuidePreview.value ? previewScienceProject : null));
if (hasRouter) {
  onBeforeRouteLeave(async () => leaveGuard());
}

watch(
  () => pendingDirectory?.value,
  directory => {
    if (!directory) return;
    if (pendingDirectory) pendingDirectory.value = undefined;
    void openRequestedDirectory(directory);
  },
  { immediate: true },
);

onMounted(() => {
  registerLeaveGuard?.(leaveGuard);
  window.addEventListener("coda:lease-lost", onLeaseLost);
  const queryDirectory = typeof route?.query.directory === "string" ? route.query.directory.trim() : "";
  if (queryDirectory && !activeProject.value) {
    void openRequestedDirectory(queryDirectory);
  }
});

onBeforeUnmount(() => {
  registerLeaveGuard?.(null);
  window.removeEventListener("coda:lease-lost", onLeaseLost);
  if (activeProject.value && !leaseLost && !leaseReleased) {
    workspaceRef.value?.stopStream();
    void releaseLease().catch(() => {});
  }
});
</script>

<style scoped lang="scss">
.scienceAppRoot {
  position: relative;
  width: 100%;
  min-height: var(--appHeight);
  background: var(--uiBgApp);
}
</style>

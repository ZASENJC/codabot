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
  pane,
  useMenuCommand,
  acquireLease,
  releaseLease,
  registerLeaveGuard,
  staysOnScreen,
  pendingDirectory,
  components: { userMenu, settings },
} = useScienceHost();

const rootRef = ref<HTMLElement>();
const entryRef = ref<InstanceType<typeof workspaceEntry>>();
const activeProject = ref<ScienceProjectSummary | null>(null);
const workspaceRef = ref<InstanceType<typeof scienceWorkspace>>();
const settingsVisible = ref(false);
const settingsPanel = ref<string>();

// 切到其他一级入口时页面留在后台（宿主隐藏保留），切回时原样继续：离开时照常停流、保存并释放占用，回来再重新领取。
// 分屏时切到另一个分区不算离开（staysOnScreen），照常运行并持有占用。
const pageActive = computed(() => !appMode || appMode.value === "science");
// 页面在屏上（分屏时在任一可见分区里，不论是否活动分区）：打开 Coda 转来的目录、重新领取占用按它；菜单命令仍按 pageActive。
const pageVisible = computed(() => pane?.isVisible() ?? pageActive.value);

function isScienceActive(): boolean {
  if (rootRef.value?.closest("[inert]")) return false;
  return pageActive.value;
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
let reclaiming: Promise<void> | null = null;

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
  if (!reclaiming && (!activeProject.value || leaseLost || leaseReleased)) return Promise.resolve(true);
  if (pendingLeaveGuard) return pendingLeaveGuard;
  // 正在重新领取占用时先等它落定，领到了再照常停流、保存并释放。
  pendingLeaveGuard = (reclaiming ?? Promise.resolve()).then(runLeaveChecks).finally(() => {
    pendingLeaveGuard = null;
  });
  return pendingLeaveGuard;
}

// 切回 Science 时重新领取离开时释放的占用；其他客户端已占用且主人不接管，或领取失败时回到入口页。
function reclaimLease() {
  const project = activeProject.value;
  if (!project || !leaseReleased || leaseLost || reclaiming) return reclaiming;
  reclaiming = (async () => {
    let leased = false;
    try {
      leased = await acquireLease(project.directory);
    } catch (error) {
      toast.error(scienceErrorMessage(error, "无法重新占用论文工作区，请重新打开"));
    }
    if (activeProject.value !== project) return;
    if (leased) leaseReleased = false;
    else activeProject.value = null;
  })().finally(() => {
    reclaiming = null;
  });
  return reclaiming;
}

async function openRequestedDirectory(rawDirectory: string) {
  const directory = rawDirectory.trim();
  if (!directory) return;
  if (activeProject.value?.directory === directory) {
    await reclaimLease();
    return;
  }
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
  // 留在后台时本页已释放占用，失去的是别的页面的占用；分屏时画布工作台的占用单独一个槽位，只处理本工作区目录。
  if (leaseLost || leaseReleased || !activeProject.value) return;
  const lostDirectory = (event as CustomEvent<{ directory?: string }>).detail?.directory;
  if (lostDirectory && lostDirectory !== activeProject.value.directory) return;
  leaseLost = true;
  leaseReleased = true;
  workspaceRef.value?.stopStream();
  activeProject.value = null;
  // 失去占用不一定是被他端接管（也可能是占用失效），标题保持中性，原因以服务端说明为准。
  const message = (event as CustomEvent<{ message?: string }>).detail?.message || "论文工作区占用已失效";
  void confirmDialog
    .alert(`${message}。此前已保存的内容保留在本地工作区中。`, "已停止编辑此工作区", {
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
  onBeforeRouteLeave(async to => staysOnScreen?.(to) || leaveGuard());
}

// Coda 请求打开的目录与重新领取占用都等页面回到前台再做，留在后台时不碰占用。
watch(
  [() => pendingDirectory?.value, pageVisible],
  ([directory, active]) => {
    if (!active) return;
    if (!directory) {
      void reclaimLease();
      return;
    }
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
  height: var(--appHeight);
  overflow: hidden;
  background: var(--uiBgApp);
}
</style>

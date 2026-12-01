<template>
  <div class="scienceAppRoot">
    <workspaceEntry v-if="!activeProject" @enterWorkspace="onEnterWorkspace" />
    <scienceWorkspace
      v-else
      ref="workspaceRef"
      :directory="activeProject.directory"
      :initialProject="activeProject"
      @exitWorkspace="handleExitToEntry" />
    <userMenu externalSettings @openSettings="openSettingsPanel" />
    <settings v-model="settingsVisible" :panel="settingsPanel" @closed="settingsPanel = undefined" />
  </div>
</template>

<script setup lang="ts">
import { getCurrentInstance, onBeforeUnmount, onMounted, ref } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import type { ScienceProjectSummary } from "./api";
import workspaceEntry from "./entry/workspaceEntry.vue";
import { useScienceHost } from "./host";
import scienceWorkspace from "./workspace/scienceWorkspace.vue";

const {
  confirmDialog,
  releaseLease,
  registerLeaveGuard,
  components: { userMenu, settings },
} = useScienceHost();

const activeProject = ref<ScienceProjectSummary | null>(null);
const workspaceRef = ref<InstanceType<typeof scienceWorkspace>>();
const settingsVisible = ref(false);
const settingsPanel = ref<string>();

let leaseLost = false;
let pendingLeaveGuard: Promise<boolean> | null = null;

function openSettingsPanel(panel?: string) {
  settingsPanel.value = panel;
  settingsVisible.value = true;
}

function onEnterWorkspace(project: ScienceProjectSummary) {
  leaseLost = false;
  activeProject.value = project;
}

async function runLeaveChecks(): Promise<boolean> {
  if (!activeProject.value || leaseLost) return true;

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
  return true;
}

function leaveGuard(): Promise<boolean> {
  if (!activeProject.value || leaseLost) return Promise.resolve(true);
  if (pendingLeaveGuard) return pendingLeaveGuard;
  pendingLeaveGuard = runLeaveChecks().finally(() => {
    pendingLeaveGuard = null;
  });
  return pendingLeaveGuard;
}

async function handleExitToEntry() {
  const ok = await leaveGuard();
  if (ok) activeProject.value = null;
}

function onLeaseLost(event: Event) {
  leaseLost = true;
  workspaceRef.value?.stopStream();
  activeProject.value = null;
  const message = (event as CustomEvent<{ message?: string }>).detail?.message || "论文工作区已在其他客户端打开";
  void confirmDialog
    .alert(`${message}。本端已停止编辑，接管前已保存的内容保留在本地工作区中。`, "工作区已被其他客户端接管", {
      type: "warning",
    })
    .catch(() => {});
}

if (getCurrentInstance()?.appContext.config.globalProperties.$router) {
  onBeforeRouteLeave(async () => leaveGuard());
}

onMounted(() => {
  registerLeaveGuard?.(leaveGuard);
  window.addEventListener("coda:lease-lost", onLeaseLost);
});

onBeforeUnmount(() => {
  registerLeaveGuard?.(null);
  window.removeEventListener("coda:lease-lost", onLeaseLost);
  if (activeProject.value && !leaseLost) {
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
  background: var(--uiBgCanvas);
}
</style>

<template>
  <main class="collabWorkspace">
    <div class="collabBackdrop" aria-hidden="true">
      <bg class="collabTide" />
    </div>
    <section class="collabShell" aria-labelledby="collabTitle">
      <header class="collabHeader">
        <actionButton variant="secondary" size="medium" compactTouch @click="backToWorkHome">
          <icon-arrow-left :size="16" aria-hidden="true" />
          <span>返回 Work 首页</span>
        </actionButton>
      </header>
      <div class="collabCard">
        <span class="collabIcon" aria-hidden="true">
          <icon-users-group :size="24" />
        </span>
        <div class="collabInfo">
          <h1 id="collabTitle" class="collabTitle">Workspace 协作空间</h1>
          <p v-if="activeWorkspaceId" class="collabMeta">空间标识：{{ activeWorkspaceId }}</p>
          <p class="collabDesc">
            {{ activeWorkspace ? activeWorkspace.name : "团队协作空间容器已就绪，支持离线本地目录与自定义 Cloudflare Worker 协作。" }}
          </p>
        </div>
      </div>
    </section>
    <userMenu />
  </main>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, shallowRef, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { IconArrowLeft, IconUsersGroup } from "@tabler/icons-vue";
import type { WorkspaceSummary } from "@coda/contracts/workspace";
import { useHost } from "../host";

const {
  pendingWorkspaceId,
  registerCollabLeaveGuard,
  components: { actionButton, bg, userMenu },
} = useHost();

const route = useRoute();
const router = useRouter();
const activeWorkspace = shallowRef<WorkspaceSummary>();

const activeWorkspaceId = computed(() => {
  const raw = route.params.id;
  const value = Array.isArray(raw) ? raw[0] : raw;
  return typeof value === "string" && value.trim() ? value.trim() : undefined;
});

watch(
  () => pendingWorkspaceId.value,
  targetId => {
    const id = targetId?.trim();
    if (!id) return;
    pendingWorkspaceId.value = undefined;
    if (activeWorkspaceId.value !== id) {
      void router.replace(`/workspace/${encodeURIComponent(id)}`);
    }
  },
  { immediate: true },
);

async function leaveCollabGuard(): Promise<boolean> {
  return true;
}

onMounted(() => {
  registerCollabLeaveGuard(leaveCollabGuard);
});

onBeforeUnmount(() => {
  registerCollabLeaveGuard(null);
});

function backToWorkHome() {
  void router.push("/work");
}
</script>

<style scoped lang="scss">
.collabWorkspace {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight);
  padding: calc(var(--uiSpace24) + var(--windowInsetTop)) var(--uiSpace24) var(--uiSpace64);
  overflow: hidden;
  background: var(--uiBgCanvas);
  color: var(--uiTextPrimary);

  .collabBackdrop {
    position: absolute;
    inset: 0;
    z-index: 0;
    pointer-events: none;

    .collabTide { z-index: 0; }
  }

  .collabShell {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
    width: min(560px, 100%);
  }

  .collabHeader {
    display: flex;
    align-items: center;
  }

  .collabCard {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace16);
    padding: var(--uiSpace24);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
  }

  .collabIcon {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 44px;
    height: 44px;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiBrand);
  }

  .collabInfo {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
    min-width: 0;
  }

  .collabTitle {
    margin: 0;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
  }

  .collabMeta {
    margin: 0;
    color: var(--uiTextTertiary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    overflow-wrap: anywhere;
  }

  .collabDesc {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }
}
</style>

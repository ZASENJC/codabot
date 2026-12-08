<template>
  <transition name="bannerSlide">
    <div
      v-if="isRemoteDesktopHostClient && activeSession"
      class="hostActiveBanner"
      role="status"
      aria-live="polite"
    >
      <span class="bannerBadge" aria-hidden="true">
        <icon-eye :size="16" />
      </span>
      <span class="bannerText">
        正在被远程查看（{{ activeSession.selfReportedName || "查看端" }} · {{ formatSessionModeLabel(activeSession.mode) }} · {{ formatMediaPathLabel(activeSession.mediaPath) }}）
      </span>
      <actionButton
        variant="danger"
        size="compact"
        compactTouch
        :loading="disconnecting"
        @click="disconnect"
      >
        <icon-plug-connected-x v-if="!disconnecting" :size="14" aria-hidden="true" />
        <span>断开</span>
      </actionButton>
    </div>
  </transition>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { IconEye, IconPlugConnectedX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import {
  disconnectHostSession,
  formatMediaPathLabel,
  formatSessionModeLabel,
  getApiErrorMessage,
} from "./remoteDesktopApi";
import {
  acquireHostEventSubscription,
  clearLocalActiveSession,
  hostRemoteDesktopState,
  isRemoteDesktopHostClient,
} from "./remoteDesktopState";

const activeSession = computed(() => hostRemoteDesktopState.value.activeSession);
const disconnecting = ref(false);
let releaseSubscription: (() => void) | undefined;

async function disconnect() {
  const session = activeSession.value;
  if (!session || disconnecting.value) return;
  disconnecting.value = true;
  try {
    await disconnectHostSession(session.sessionId);
    clearLocalActiveSession(session.sessionId);
    toast.success("已断开远程查看会话");
  } catch (cause) {
    toast.error(getApiErrorMessage(cause, "断开远程查看会话失败，请重试"));
  } finally {
    disconnecting.value = false;
  }
}

onMounted(() => {
  if (isRemoteDesktopHostClient) {
    releaseSubscription = acquireHostEventSubscription();
  }
});

onBeforeUnmount(() => {
  releaseSubscription?.();
  releaseSubscription = undefined;
});
</script>

<style lang="scss" scoped>
.hostActiveBanner {
  position: fixed;
  top: calc(var(--windowInsetTop, 0px) + var(--uiSpace8));
  left: 50%;
  z-index: var(--uiZModeOverlay);
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace10);
  max-width: calc(100vw - var(--windowInsetLeft, 0px) - var(--windowInsetRight, 0px) - 32px);
  padding: var(--uiSpace6) var(--uiSpace8) var(--uiSpace6) var(--uiSpace10);
  border-radius: var(--uiRadiusFull);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiShadowFloat);
  color: var(--uiTextPrimary);
  transform: translateX(-50%);
  -webkit-backdrop-filter: blur(20px) saturate(160%);
  backdrop-filter: blur(20px) saturate(160%);

  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }

  .bannerBadge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 24px;
    height: 24px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningIcon);
  }

  .bannerText {
    overflow: hidden;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.bannerSlide-enter-active {
  transition:
    opacity var(--uiDurationBase) var(--uiEaseEnter),
    transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
}

.bannerSlide-leave-active {
  transition:
    opacity var(--uiDurationFast) var(--uiEaseExit),
    transform var(--uiDurationFast) var(--uiEaseExit);
}

.bannerSlide-enter-from,
.bannerSlide-leave-to {
  opacity: 0;
  transform: translate(-50%, -8px);
}

@media (prefers-reduced-motion: reduce) {
  .bannerSlide-enter-active,
  .bannerSlide-leave-active {
    transition: none;
  }

  .bannerSlide-enter-from,
  .bannerSlide-leave-to {
    transform: translateX(-50%);
  }
}
</style>

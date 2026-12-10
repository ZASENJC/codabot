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
        <template v-if="!activeSession.connected">
          {{ activeSession.mode === "control" ? "正在等待连接或密码验证" : "正在建立远程查看连接" }}
        </template>
        <template v-else>
          {{ activeSession.mode === "control" ? "正在被远程控制" : "正在被远程查看" }}
        </template>
        （{{ activeSession.selfReportedName || "查看端" }} · {{ activeSession.hostPausedControl ? "已暂停控制" : formatSessionModeLabel(activeSession.mode) }} · {{ formatMediaPathLabel(activeSession.mediaPath) }}）
      </span>
      <actionButton
        v-if="activeSession.controlAllowed || activeSession.mode === 'control'"
        variant="secondary"
        size="compact"
        compactTouch
        :loading="togglingMode"
        :disabled="disconnecting"
        @click="toggleHostControl"
      >
        <icon-player-pause v-if="!togglingMode && activeSession.mode === 'control'" :size="14" aria-hidden="true" />
        <icon-player-play v-else-if="!togglingMode" :size="14" aria-hidden="true" />
        <span>{{ activeSession.mode === "control" ? "暂停控制" : "恢复控制" }}</span>
      </actionButton>
      <actionButton
        variant="danger"
        size="compact"
        compactTouch
        :loading="disconnecting"
        :disabled="togglingMode"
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
import { IconEye, IconPlayerPause, IconPlayerPlay, IconPlugConnectedX } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import {
  disconnectHostSession,
  formatMediaPathLabel,
  formatSessionModeLabel,
  getApiErrorMessage,
  setHostRemoteDesktopMode,
} from "./remoteDesktopApi";
import {
  acquireHostEventSubscription,
  clearLocalActiveSession,
  hostRemoteDesktopState,
  isRemoteDesktopHostClient,
  updateLocalActiveSession,
} from "./remoteDesktopState";

const activeSession = computed(() => hostRemoteDesktopState.value.activeSession);
const disconnecting = ref(false);
const togglingMode = ref(false);
let releaseSubscription: (() => void) | undefined;

async function toggleHostControl() {
  const session = activeSession.value;
  if (!session || togglingMode.value || disconnecting.value) return;
  if (!session.controlAllowed && session.mode !== "control") return;
  const nextMode = session.mode === "control" ? "viewOnly" : "control";
  togglingMode.value = true;
  try {
    const updated = await setHostRemoteDesktopMode({
      sessionId: session.sessionId,
      mode: nextMode,
    });
    updateLocalActiveSession(updated);
    toast.info(nextMode === "viewOnly" ? "已暂停远程控制，当前仅允许查看" : "已恢复远程控制");
  } catch (cause) {
    toast.error(getApiErrorMessage(cause, "切换远程控制状态失败，请重试"));
  } finally {
    togglingMode.value = false;
  }
}

async function disconnect() {
  const session = activeSession.value;
  if (!session || disconnecting.value) return;
  disconnecting.value = true;
  try {
    await disconnectHostSession(session.sessionId);
    clearLocalActiveSession(session.sessionId);
    toast.success("已断开远程桌面会话");
  } catch (cause) {
    toast.error(getApiErrorMessage(cause, "断开远程桌面会话失败，请重试"));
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

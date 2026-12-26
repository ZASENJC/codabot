<template>
  <!-- 右栏的面板动作：检视面与远程面的顶栏最右共用同一组（桌面停靠时放大与收放由工作区最右侧的固定按钮负责，窄屏抽屉盖住了它们，在这里另放一组） -->
  <div class="dockActions">
    <button
      v-if="maximized"
      type="button"
      class="chatToggle"
      :class="{ active: chatDrawerOpen }"
      :aria-pressed="Boolean(chatDrawerOpen)"
      title="从右侧滑出或收起 Harness 对话抽屉"
      @click="emit('toggleChatDrawer')">
      <span v-if="streaming" class="liveDot" aria-hidden="true" />
      <icon-message-circle :size="14" aria-hidden="true" />
      <span>{{ chatDrawerOpen ? "收起对话" : "唤出对话" }}</span>
    </button>
    <button
      v-if="canSwap && !maximized"
      type="button"
      class="dockIconBtn"
      :class="{ active: swapped }"
      :aria-pressed="Boolean(swapped)"
      :aria-label="swapped ? '恢复对话居中、右栏居右' : '互换对话与右栏位置'"
      :title="swapped ? '恢复对话居中、右栏居右' : '互换对话与右栏位置'"
      @click="emit('toggleSwap')">
      <icon-arrows-exchange :size="16" aria-hidden="true" />
    </button>
    <button
      v-if="closable"
      type="button"
      class="dockIconBtn"
      :class="{ active: drawerMaximized }"
      :aria-pressed="Boolean(drawerMaximized)"
      :aria-label="drawerMaximized ? '还原右栏' : '放大右栏'"
      :title="maximizeTitle"
      @click="emit('toggleMaximize')">
      <icon-arrows-minimize v-if="drawerMaximized" :size="16" aria-hidden="true" />
      <icon-arrows-maximize v-else :size="16" aria-hidden="true" />
    </button>
    <button
      v-if="closable"
      type="button"
      class="dockIconBtn"
      aria-label="收起右栏"
      title="收起右栏"
      @click="emit('close')">
      <icon-layout-sidebar-right :size="16" aria-hidden="true" />
    </button>
  </div>
</template>

<script setup lang="ts">
import { IconArrowsExchange, IconArrowsMaximize, IconArrowsMinimize, IconLayoutSidebarRight, IconMessageCircle } from "@tabler/icons-vue";

defineProps<{
  maximized?: boolean;
  canSwap?: boolean;
  swapped?: boolean;
  chatDrawerOpen?: boolean;
  streaming?: boolean;
  /** 窄屏抽屉：显示放大与收起。 */
  closable?: boolean;
  drawerMaximized?: boolean;
  maximizeTitle?: string;
}>();

const emit = defineEmits<{
  toggleChatDrawer: [];
  toggleSwap: [];
  toggleMaximize: [];
  close: [];
}>();
</script>

<style scoped lang="scss">
.dockActions {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace2);

  .chatToggle {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    height: 28px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:active { transform: scale(0.97); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }

    .liveDot {
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
    }
  }

  .dockIconBtn {
    display: grid;
    flex-shrink: 0;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &:active { transform: scale(0.94); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
    &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
  }
}
</style>

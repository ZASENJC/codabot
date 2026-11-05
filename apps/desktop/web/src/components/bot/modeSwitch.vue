<template>
  <button
    ref="button"
    type="button"
    class="modeSwitch"
    :aria-label="label"
    :title="`${label}（${shortcutLabel}）`"
    @click="toggle">
    <botAvatar v-if="appMode === 'harness'" neutral :size="20" />
    <icon-layout-grid v-else :size="20" aria-hidden="true" />
  </button>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { IconLayoutGrid } from "@tabler/icons-vue";
import { appMode, modeChosen } from "@/lib/appMode";
import { enterMode } from "@/lib/modeRoute";
import { useMenuCommand } from "@/lib/menuCommand";
import botAvatar from "./botAvatar.vue";
import { creatingBot } from "./botState";
import { setModeOrigin } from "./modeMotion";

// 全局只有这一个开关，固定在左下角、盖在两层之上，切换时位置不变；图标显示要去的模式，切换动画从它的中心展开或收拢。
const button = ref<HTMLButtonElement>();
const label = computed(() => appMode.value === "bot" ? "切到 Work" : "切到 Coda");
const mac = /mac|iphone|ipad/i.test(navigator.platform);
const shortcutLabel = mac ? "⌘⇧B" : "Ctrl+Shift+B";

function toggle() {
  if (button.value) setModeOrigin(button.value);
  void enterMode(appMode.value === "bot" ? "harness" : "bot");
}

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || event.altKey || !event.shiftKey || event.code !== "KeyB" || !modeChosen.value) return;
  if (!(mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey)) return;
  event.preventDefault();
  toggle();
}
window.addEventListener("keydown", onKeydown);
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown));

// 新建 Coda 在 Work 里也能用：先回到 Coda，再打开新建页。
useMenuCommand("newCoda", () => {
  if (!modeChosen.value) return;
  creatingBot.value = true;
  void enterMode("bot");
});
</script>

<style scoped lang="scss">
.modeSwitch {
  position: fixed;
  left: max(var(--uiSpace16), env(safe-area-inset-left));
  bottom: max(var(--uiSpace16), env(safe-area-inset-bottom));
  z-index: 1001;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 44px;
  height: 44px;
  padding: 0;
  border: none;
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  backdrop-filter: blur(16px);
  color: var(--uiTextPrimary);
  cursor: pointer;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSlow) cubic-bezier(0.34, 1.56, 0.64, 1);

  &:hover { background: var(--uiFillDefault); transform: scale(1.08); }
  &:active { transform: scale(0.94); }

  &:focus-visible {
    outline: 2px solid var(--uiBrand);
    outline-offset: 2px;
  }
}
</style>

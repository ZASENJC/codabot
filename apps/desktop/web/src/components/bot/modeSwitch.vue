<template>
  <button
    ref="button"
    type="button"
    class="modeSwitch floatButton"
    :class="{ avatarFill: appMode === 'harness' }"
    :aria-label="label"
    :title="`${label}（${shortcutLabel}）`"
    @click="toggle">
    <botAvatar v-if="appMode === 'harness'" neutral :size="44" />
    <workMark v-else :size="20" />
  </button>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { isNavigationFailure, NavigationFailureType } from "vue-router";
import { appMode, workbenchAvailable } from "@/lib/appMode";
import { enterMode, modeChoosing, onCoda } from "@/lib/modeRoute";
import { useMenuCommand } from "@/lib/menuCommand";
import botAvatar from "./botAvatar.vue";
import { creatingBot } from "./botState";
import { setModeOrigin } from "./modeMotion";
import workMark from "./workMark.vue";

// 全局只有这一个开关，固定在左下角、盖在两层之上，切换时位置不变；图标显示要去的模式，切换动画从它的中心展开或收拢。
const button = ref<HTMLButtonElement>();
const label = computed(() => appMode.value === "bot" ? "切到 Work" : "切到 Coda");
const mac = /mac|iphone|ipad/i.test(navigator.platform);
const shortcutLabel = mac ? "⌘⇧B" : "Ctrl+Shift+B";

async function switchTo(target: "bot" | "harness") {
  if (button.value) setModeOrigin(button.value);
  try {
    const failure = await enterMode(target);
    if (isNavigationFailure(failure) && !isNavigationFailure(failure, NavigationFailureType.cancelled)) {
      setModeOrigin(undefined);
    }
  } catch {
    setModeOrigin(undefined);
  }
}

function toggle() {
  void switchTo(appMode.value === "bot" ? "harness" : "bot");
}

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || event.altKey || !event.shiftKey || event.code !== "KeyB" || modeChoosing.value || !workbenchAvailable.value) return;
  if (!(mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey)) return;
  event.preventDefault();
  toggle();
}
window.addEventListener("keydown", onKeydown);
onBeforeUnmount(() => window.removeEventListener("keydown", onKeydown));

// 新建 Coda 在 Work 里也能用：先回到 Coda，再打开新建页。
// 关闭工作台时按钮隐藏但组件保留，菜单的新建 Coda 照常可用。
useMenuCommand("newCoda", () => {
  if (modeChoosing.value) return;
  creatingBot.value = true;
  if (!onCoda.value) void switchTo("bot");
});
</script>

<style scoped lang="scss">
.modeSwitch {
  position: fixed;
  left: max(var(--uiSpace16), env(safe-area-inset-left));
  bottom: max(var(--uiSpace16), env(safe-area-inset-bottom));
  z-index: 1001;

  // 切到 Coda 时头像自身就是按钮：去掉玻璃底与内边距，让 Q 版形象铺满整个圆形。
  &.avatarFill {
    padding: 0;
    overflow: hidden;
    background: var(--uiFillDefault);
  }
}
</style>

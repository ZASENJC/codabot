<template>
  <nav ref="navElement" class="modeSwitch" aria-label="一级入口">
    <button
      v-for="entry in primaryEntries"
      :key="entry.id"
      type="button"
      class="entryButton"
      :class="{ active: appMode === entry.id }"
      :aria-current="appMode === entry.id ? 'page' : undefined"
      :aria-label="entryAriaLabel(entry.id, entry.label)"
      :title="entryTitle(entry.id, entry.label)"
      @click="switchTo(entry.id, $event.currentTarget as HTMLElement)">
      <botAvatar v-if="entry.id === 'bot'" neutral :size="16" />
      <workMark v-else-if="entry.id === 'work'" :size="16" />
      <icon-terminal-2 v-else-if="entry.id === 'harness'" :size="16" aria-hidden="true" />
      <icon-flask v-else :size="16" aria-hidden="true" />
      <span>{{ entry.label }}</span>
    </button>
  </nav>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { IconFlask, IconTerminal2 } from "@tabler/icons-vue";
import { isNavigationFailure, NavigationFailureType } from "vue-router";
import { appMode, availableProductModules, hasAvailableModules, lastModule, primaryEntries, type AppMode } from "@/lib/appMode";
import { enterMode, onCoda } from "@/lib/modeRoute";
import { useMenuCommand } from "@/lib/menuCommand";
import botAvatar from "./botAvatar.vue";
import { creatingBot } from "./botState";
import { setModeOrigin } from "./modeMotion";
import workMark from "./workMark.vue";

// 固定在左下角的一级入口胶囊（Coda → Work → Harness → Science）；没有可用模块时由外层隐藏。
const navElement = ref<HTMLElement>();
const mac = /mac|iphone|ipad/i.test(navigator.platform);
const shortcutLabel = mac ? "⌘⇧B" : "Ctrl+Shift+B";

const toggleTarget = computed<AppMode | undefined>(() => {
  if (!hasAvailableModules.value) return undefined;
  if (appMode.value !== "bot") return "bot";
  const recent = lastModule.value;
  if (recent && availableProductModules.value.some(item => item.id === recent)) return recent;
  return availableProductModules.value[0]?.id;
});

function entryAriaLabel(id: AppMode, label: string) {
  return appMode.value === id ? `${label}（当前）` : `切换到 ${label}`;
}

function entryTitle(id: AppMode, label: string) {
  if (appMode.value === id) return label;
  return toggleTarget.value === id ? `切换到 ${label}（${shortcutLabel}）` : `切换到 ${label}`;
}

async function switchTo(target: AppMode, originElement?: HTMLElement) {
  if (target === appMode.value) return;
  const origin = originElement ?? navElement.value;
  if (origin && (target === "bot" || appMode.value === "bot")) setModeOrigin(origin);
  else setModeOrigin(undefined);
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
  const target = toggleTarget.value;
  if (!target) return;
  const targetButton = navElement.value?.querySelectorAll<HTMLElement>(".entryButton")[primaryEntries.value.findIndex(item => item.id === target)];
  void switchTo(target, targetButton ?? navElement.value);
}

function syncWidthVariable() {
  if (!hasAvailableModules.value) {
    document.documentElement.style.setProperty("--modeSwitchWidth", "44px");
    return;
  }
  const width = navElement.value?.getBoundingClientRect().width ?? 0;
  if (width > 0) document.documentElement.style.setProperty("--modeSwitchWidth", `${Math.ceil(width)}px`);
}

let resizeObserver: ResizeObserver | undefined;
onMounted(() => {
  if (typeof ResizeObserver !== "undefined" && navElement.value) {
    resizeObserver = new ResizeObserver(syncWidthVariable);
    resizeObserver.observe(navElement.value);
  }
  syncWidthVariable();
});
watch([hasAvailableModules, primaryEntries], syncWidthVariable, { flush: "post" });

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || event.altKey || !event.shiftKey || event.code !== "KeyB" || !hasAvailableModules.value) return;
  if (!(mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey)) return;
  event.preventDefault();
  toggle();
}
window.addEventListener("keydown", onKeydown);
onBeforeUnmount(() => {
  window.removeEventListener("keydown", onKeydown);
  resizeObserver?.disconnect();
  document.documentElement.style.removeProperty("--modeSwitchWidth");
});

// 新建 Coda 在其他入口里也能用：先回到 Coda，再打开新建页。
// 没有可用模块时按钮隐藏但组件保留，菜单的新建 Coda 照常可用。
useMenuCommand("newCoda", () => {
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
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace2);
  box-sizing: border-box;
  height: 40px;
  max-width: calc(100vw - max(var(--uiSpace16), env(safe-area-inset-left)) - max(var(--uiSpace16), env(safe-area-inset-right)));
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiShadowFloat);
  -webkit-backdrop-filter: blur(20px) saturate(180%);
  backdrop-filter: blur(20px) saturate(180%);

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
    background: var(--uiBgElevated);
  }

  @media (prefers-reduced-transparency: reduce) {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }

  .entryButton {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace6);
    height: 32px;
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    font-weight: 500;
    line-height: var(--uiLineBodySm);
    white-space: nowrap;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover:not(.active) {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &:active {
      transform: scale(0.97);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }

    &.active {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
      font-weight: 600;
    }
  }
}

@media (max-width: 640px), (hover: none) and (pointer: coarse) {
  .modeSwitch {
    height: 44px;

    .entryButton {
      height: 36px;
      padding: 0 var(--uiSpace10);

      &:not(.active) span {
        display: none;
      }
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .modeSwitch .entryButton {
    transition: none;
  }
}
</style>

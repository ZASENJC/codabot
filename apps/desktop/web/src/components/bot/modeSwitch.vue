<template>
  <nav ref="navElement" class="modeSwitch" aria-label="一级入口">
    <span v-if="activeIndex >= 0" class="activePill" aria-hidden="true" :style="pillStyle" />
    <button
      v-for="entry in primaryEntries"
      :key="entry.id"
      type="button"
      class="entryButton"
      :class="{ active: appMode === entry.id }"
      :aria-current="appMode === entry.id ? 'page' : undefined"
      :aria-label="entryAriaLabel(entry.id, entry.label)"
      @click="switchTo(entry.id, $event.currentTarget as HTMLElement)">
      <botAvatar v-if="entry.id === 'bot'" neutral :size="20" />
      <workMark v-else-if="entry.id === 'work'" :size="20" />
      <harnessMark v-else-if="entry.id === 'harness'" :size="20" />
      <scienceMark v-else :size="20" />
      <span class="entryTooltip" aria-hidden="true">
        <span class="entryTooltipLabel">{{ entry.label }}</span>
        <kbd v-if="toggleTarget === entry.id" class="entryShortcut">{{ shortcutLabel }}</kbd>
      </span>
    </button>
  </nav>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { isNavigationFailure, NavigationFailureType } from "vue-router";
import { appMode, availableProductModules, hasAvailableModules, lastModule, primaryEntries, type AppMode } from "@/lib/appMode";
import { enterMode, onCoda } from "@/lib/modeRoute";
import { useMenuCommand } from "@/lib/menuCommand";
import botAvatar from "./botAvatar.vue";
import { creatingBot } from "./botState";
import harnessMark from "./harnessMark.vue";
import { setModeOrigin } from "./modeMotion";
import scienceMark from "./scienceMark.vue";
import workMark from "./workMark.vue";

// 固定在视口左侧垂直居中的竖向一级入口胶囊（Coda → Work → Harness → Science，规范 §11.2、D56）；没有可用模块时由外层隐藏。
const navElement = ref<HTMLElement>();
const mac = /mac|iphone|ipad/i.test(navigator.platform);
const shortcutLabel = mac ? "⌘⇧B" : "Ctrl+Shift+B";

const activeIndex = computed(() => primaryEntries.value.findIndex(item => item.id === appMode.value));
const pillStyle = computed(() => ({ "--activeIndex": String(Math.max(activeIndex.value, 0)) }));

const toggleTarget = computed<AppMode | undefined>(() => {
  if (!hasAvailableModules.value) return undefined;
  if (appMode.value !== "bot") return "bot";
  const recent = lastModule.value;
  if (recent && availableProductModules.value.some(item => item.id === recent)) return recent;
  return availableProductModules.value[0]?.id;
});

function entryAriaLabel(id: AppMode, label: string) {
  if (appMode.value === id) return `${label}（当前）`;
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

let unmounted = false;
function syncRailVariables() {
  if (unmounted) return;
  const rootStyle = document.documentElement.style;
  rootStyle.setProperty("--modeSwitchWidth", "44px");
  if (!hasAvailableModules.value) {
    rootStyle.setProperty("--modeSwitchRailOffset", "0px");
    rootStyle.setProperty("--moduleRailWidth", "0px");
    return;
  }
  const rect = navElement.value?.getBoundingClientRect();
  const width = rect && rect.width > 0 ? Math.ceil(rect.width) : 44;
  rootStyle.setProperty(
    "--modeSwitchRailOffset",
    `calc(max(var(--uiSpace16), env(safe-area-inset-left)) + ${width}px + var(--uiSpace12))`,
  );
  // 家族产品左侧专用预留轨宽（左 16 + 胶囊 44 + 右 16 = 76px，恰好对齐 macOS 红黄绿窗口按钮区）。
  rootStyle.setProperty(
    "--moduleRailWidth",
    `calc(max(var(--uiSpace16), env(safe-area-inset-left)) + ${width}px + var(--uiSpace16))`,
  );
}

function scheduleRailSync() {
  syncRailVariables();
  void nextTick(syncRailVariables);
}

let resizeObserver: ResizeObserver | undefined;
onMounted(() => {
  if (typeof ResizeObserver !== "undefined" && navElement.value) {
    resizeObserver = new ResizeObserver(syncRailVariables);
    resizeObserver.observe(navElement.value);
  }
  scheduleRailSync();
});
watch([hasAvailableModules, primaryEntries], scheduleRailSync, { flush: "post" });

function onKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.isComposing || event.altKey || !event.shiftKey || event.code !== "KeyB" || !hasAvailableModules.value) return;
  if (!(mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey)) return;
  event.preventDefault();
  toggle();
}
window.addEventListener("keydown", onKeydown);
onBeforeUnmount(() => {
  unmounted = true;
  window.removeEventListener("keydown", onKeydown);
  resizeObserver?.disconnect();
  document.documentElement.style.removeProperty("--modeSwitchRailOffset");
  document.documentElement.style.removeProperty("--moduleRailWidth");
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
  --entrySize: 36px;
  position: fixed;
  left: max(var(--uiSpace16), env(safe-area-inset-left));
  top: 50%;
  transform: translateY(-50%);
  z-index: var(--uiZModeSwitch);
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace2);
  box-sizing: border-box;
  width: 44px;
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiMaterialGlass);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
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

  .activePill {
    position: absolute;
    top: var(--uiSpace4);
    left: var(--uiSpace4);
    z-index: 0;
    width: var(--entrySize);
    height: var(--entrySize);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    box-shadow: var(--uiSurfaceRim);
    pointer-events: none;
    transform: translateY(calc(var(--activeIndex, 0) * (var(--entrySize) + var(--uiSpace2))));
    transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
  }

  .entryButton {
    position: relative;
    z-index: 1;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: var(--entrySize);
    height: var(--entrySize);
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

    &:hover:not(.active) {
      background: var(--uiFillSubtle);
    }

    &:active {
      transform: scale(0.94);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
    }

    &:hover .entryTooltip,
    &:focus-visible .entryTooltip {
      opacity: 1;
      transform: translate(0, -50%);
    }
  }

  .entryTooltip {
    position: absolute;
    left: calc(100% + var(--uiSpace10));
    top: 50%;
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace4) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiGlassMenu);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
    line-height: var(--uiLineLabel);
    white-space: nowrap;
    pointer-events: none;
    opacity: 0;
    transform: translate(-4px, -50%);
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseOutExpo);

    .entryShortcut {
      color: var(--uiTextTertiary);
      font-family: inherit;
      font-size: var(--uiFontCaption);
      font-weight: 400;
      line-height: var(--uiLineCaption);
    }
  }
}

@media (max-width: 640px), (hover: none) and (pointer: coarse) {
  .modeSwitch {
    .entryButton {
      &::before {
        content: "";
        position: absolute;
        inset: -4px;
      }

      .entryTooltip {
        display: none;
      }
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .modeSwitch {
    .activePill,
    .entryButton,
    .entryTooltip {
      transition: none;
    }
  }
}
</style>

<template>
  <nav ref="navElement" class="modeSwitch" aria-label="一级入口">
    <span v-if="activeIndex >= 0" class="activePill" aria-hidden="true" :style="pillStyle" />
    <button
      v-for="entry in primaryEntries"
      :key="entry.id"
      type="button"
      class="entryButton"
      :class="{ active: appMode === entry.id, loading: loadingMode === entry.id, onPane: isSplit && paneModules.includes(entry.id), inWindow: windowModules.includes(entry.id as WindowModule) }"
      :aria-current="appMode === entry.id ? 'page' : undefined"
      :aria-busy="loadingMode === entry.id ? 'true' : undefined"
      :aria-label="entryAriaLabel(entry.id, entry.label)"
      aria-haspopup="menu"
      @pointerdown="beginModuleDrag($event, entry.id, 'rail')"
      @click="!consumeDragClick() && switchTo(entry.id, $event.currentTarget as HTMLElement)"
      @contextmenu.prevent="openEntryMenu(entry.id, $event.currentTarget as HTMLElement)">
      <spinnerIcon v-if="loadingMode === entry.id" :size="18" />
      <botAvatar v-else-if="entry.id === 'bot'" neutral :size="20" />
      <workMark v-else-if="entry.id === 'work'" :size="20" />
      <harnessMark v-else-if="entry.id === 'harness'" :size="20" />
      <scienceMark v-else-if="entry.id === 'science'" :size="20" />
      <newsMark v-else :size="20" />
      <span v-if="windowModules.includes(entry.id as WindowModule)" class="windowDot" aria-hidden="true" />
      <span class="entryTooltip" aria-hidden="true">
        <span class="entryTooltipLabel">{{ loadingMode === entry.id ? `正在加载 ${entry.label}…` : entry.label }}</span>
        <kbd v-if="loadingMode !== entry.id && entryHint(entry.id)" class="entryShortcut">{{ entryHint(entry.id) }}</kbd>
      </span>
    </button>
    <!-- 入口右键菜单（键盘菜单键 / Shift+F10 同样打开）：分屏、关闭分区与退出分屏（docs/moduleSplitDesign.md §2.1）。 -->
    <dropdownMenu ref="entryMenu" trigger="contextmenu" virtualTriggering :virtualRef="entryMenuAnchor" placement="right-start" :menuLabel="entryMenuLabel" @command="runEntryCommand">
      <template #dropdown>
        <dropdownItem v-for="item in entryMenuItems" :key="item.command" :command="item.command" :icon="item.icon" :disabled="item.disabled" :divided="item.divided">
          {{ item.label }}
        </dropdownItem>
      </template>
    </dropdownMenu>
  </nav>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch, type Component } from "vue";
import { isNavigationFailure, NavigationFailureType } from "vue-router";
import { IconAppWindow, IconArrowBackUp, IconLayoutBottombar, IconLayoutSidebarRight, IconSquare, IconX } from "@tabler/icons-vue";
import { appMode, availableProductModules, hasAvailableModules, lastModule, primaryEntries, type AppMode } from "@/lib/appMode";
import { closePane, enterMode, exitSplit, loadingMode, modeLabel, onCoda } from "@/lib/modeRoute";
import { isSplit, maxPanes, paneCount, paneModules, railInset, splitLayout } from "@/lib/moduleLayout";
import { splitWith } from "@/lib/moduleSplit";
import { beginModuleDrag, consumeDragClick } from "@/lib/moduleDrag";
import { moduleWindowsSupported, openInWindow, recallToMain } from "@/lib/moduleWindows";
import { windowModules, type WindowModule } from "@/lib/windowHandoff";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import { appShortcutHintFor } from "@/lib/appShortcuts";
import { useMenuCommand } from "@/lib/menuCommand";
import spinnerIcon from "@/components/ui/spinnerIcon.vue";
import { toast } from "@/components/ui/toast";
import botAvatar from "./botAvatar.vue";
import { creatingBot } from "./botState";
import harnessMark from "./harnessMark.vue";
import { setModeOrigin } from "./modeMotion";
import newsMark from "./newsMark.vue";
import scienceMark from "./scienceMark.vue";
import workMark from "./workMark.vue";

// 固定在视口左侧垂直居中的竖向一级入口胶囊（Coda → Work → Harness → Science → News，规范 §11.2、D56）；没有可用模块时由外层隐藏。
const navElement = ref<HTMLElement>();
const switchEntryCommands = ["switchEntry1", "switchEntry2", "switchEntry3", "switchEntry4", "switchEntry5"] as const;

const activeIndex = computed(() => primaryEntries.value.findIndex(item => item.id === appMode.value));
const pillStyle = computed(() => ({ "--activeIndex": String(Math.max(activeIndex.value, 0)) }));

const toggleTarget = computed<AppMode | undefined>(() => {
  if (!hasAvailableModules.value) return undefined;
  if (appMode.value !== "bot") return "bot";
  const recent = lastModule.value;
  if (recent && availableProductModules.value.some(item => item.id === recent)) return recent;
  return availableProductModules.value[0]?.id;
});

// 提示里的快捷键：Coda 与最近模块互切的目标优先显示 ⇧⌘B，其余显示各自的 ⌘1…（随「设置 → 通用 → 快捷键」变化）。
function entryHint(id: AppMode) {
  const toggleHint = toggleTarget.value === id ? appShortcutHintFor("toggleRecentModule") : "";
  const index = primaryEntries.value.findIndex(item => item.id === id);
  return toggleHint || (switchEntryCommands[index] ? appShortcutHintFor(switchEntryCommands[index]) : "");
}

function entryAriaLabel(id: AppMode, label: string) {
  if (loadingMode.value === id) return `正在加载 ${label}…`;
  if (appMode.value === id) return `${label}（当前）`;
  if (isSplit.value && paneModules.value.includes(id)) return `切换到 ${label}（在分区中）`;
  if (windowModules.value.includes(id as WindowModule)) return `切换到 ${label}（在独立窗口中）`;
  const hint = entryHint(id);
  return hint ? `切换到 ${label}（${hint}）` : `切换到 ${label}`;
}

let switchingTarget: AppMode | undefined;

async function switchTo(target: AppMode, originElement?: HTMLElement) {
  if (target === appMode.value || target === loadingMode.value || target === switchingTarget) return;
  switchingTarget = target;
  const origin = originElement ?? navElement.value;
  if (origin && (target === "bot" || appMode.value === "bot")) setModeOrigin(origin);
  else setModeOrigin(undefined);
  try {
    const failure = await enterMode(target);
    if (isNavigationFailure(failure) && !isNavigationFailure(failure, NavigationFailureType.cancelled)) {
      setModeOrigin(undefined);
    }
  } catch (error) {
    if (!loadingMode.value || loadingMode.value === target) setModeOrigin(undefined);
    if (!isNavigationFailure(error, NavigationFailureType.cancelled) && !isNavigationFailure(error, NavigationFailureType.aborted)) {
      const detail = error instanceof Error && error.message.trim() ? error.message.trim() : "";
      toast.error(detail || `加载 ${modeLabel(target)} 失败，请重试`);
    }
  } finally {
    if (switchingTarget === target) switchingTarget = undefined;
  }
}

function toggle() {
  const target = toggleTarget.value;
  if (!target) return;
  const targetButton = navElement.value?.querySelectorAll<HTMLElement>(".entryButton")[primaryEntries.value.findIndex(item => item.id === target)];
  void switchTo(target, targetButton ?? navElement.value);
}

// 入口右键菜单：不在屏上的模块可向右 / 向下分屏；在分区里的模块可关闭其分区；分屏时都可退出分屏（只留当前活动分区）；
// Coda 以外的模块可在新窗口打开，已在独立窗口的可收回到主窗口（docs/moduleSplitDesign.md §2.1、§2.6）。
type EntryCommand = "splitRight" | "splitDown" | "closePane" | "exitSplit" | "openWindow" | "recall";
type EntryMenuItem = { command: EntryCommand; label: string; icon: Component; disabled?: boolean; divided?: boolean };
type DropdownMenuHandle = { handleOpen: () => void; handleClose: () => void };
const entryMenu = ref<DropdownMenuHandle>();
const entryMenuAnchor = shallowRef<{ getBoundingClientRect: () => DOMRect }>({ getBoundingClientRect: () => new DOMRect() });
const menuEntry = ref<AppMode>();
const entryMenuLabel = computed(() => (menuEntry.value ? modeLabel(menuEntry.value) : undefined));

function entryMenuItemsFor(id: AppMode | undefined): EntryMenuItem[] {
  if (!id) return [];
  const items: EntryMenuItem[] = [];
  if (id !== "bot" && windowModules.value.includes(id)) {
    return [{ command: "recall", label: "收回到主窗口", icon: IconArrowBackUp }];
  }
  const onScreen = id === appMode.value || (isSplit.value && paneModules.value.includes(id));
  if (!onScreen) {
    const full = paneCount(splitLayout.value) >= maxPanes;
    const busy = Boolean(loadingMode.value);
    items.push(
      { command: "splitRight", label: "向右分屏", icon: IconLayoutSidebarRight, disabled: full || busy },
      { command: "splitDown", label: "向下分屏", icon: IconLayoutBottombar, disabled: full || busy },
    );
  } else if (isSplit.value) {
    items.push({ command: "closePane", label: "关闭此分区", icon: IconX });
  }
  if (id !== "bot" && moduleWindowsSupported) {
    items.push({ command: "openWindow", label: "在新窗口打开", icon: IconAppWindow, disabled: Boolean(loadingMode.value), divided: items.length > 0 });
  }
  if (isSplit.value) items.push({ command: "exitSplit", label: "退出分屏", icon: IconSquare, divided: items.length > 0 });
  return items;
}
const entryMenuItems = computed(() => entryMenuItemsFor(menuEntry.value));

function openEntryMenu(id: AppMode, button: HTMLElement) {
  if (!entryMenuItemsFor(id).length) return;
  menuEntry.value = id;
  const rect = button.getBoundingClientRect();
  entryMenu.value?.handleClose();
  entryMenuAnchor.value = { getBoundingClientRect: () => rect };
  void nextTick(() => entryMenu.value?.handleOpen());
}

async function runEntryCommand(command: EntryCommand) {
  const id = menuEntry.value;
  if (!id) return;
  try {
    if (command === "splitRight") await splitWith(id, "right");
    else if (command === "splitDown") await splitWith(id, "bottom");
    else if (command === "closePane") await closePane(id);
    else if (command === "openWindow") { if (id !== "bot") await openInWindow(id); }
    else if (command === "recall") { if (id !== "bot" && await recallToMain(id)) await enterMode(id); }
    else await exitSplit();
  } catch (error) {
    if (!isNavigationFailure(error, NavigationFailureType.cancelled) && !isNavigationFailure(error, NavigationFailureType.aborted)) {
      toast.error(error instanceof Error && error.message.trim() ? error.message.trim() : "分屏操作未完成，请重试");
    }
  }
}

let unmounted = false;
function syncRailVariables() {
  if (unmounted) return;
  const rootStyle = document.documentElement.style;
  rootStyle.setProperty("--modeSwitchWidth", "44px");
  if (!hasAvailableModules.value) {
    rootStyle.setProperty("--modeSwitchRailOffset", "0px");
    rootStyle.removeProperty("--modeSwitchHeight");
    railInset.value = 0;
    return;
  }
  const rect = navElement.value?.getBoundingClientRect();
  rootStyle.setProperty("--modeSwitchHeight", `${rect?.height ?? 0}px`);
  const width = rect && rect.width > 0 ? Math.ceil(rect.width) : 44;
  // 分屏时导航轨单独占的左侧列：导航轨右缘 + 12（同 --modeSwitchRailOffset）。
  railInset.value = rect && rect.width > 0 ? Math.ceil(rect.right) + 12 : 0;
  rootStyle.setProperty(
    "--modeSwitchRailOffset",
    `calc(max(var(--uiSpace16), env(safe-area-inset-left)) + ${width}px + var(--uiSpace12))`,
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

// 快捷键由 lib/appShortcuts.ts 统一识别：⇧⌘B 在 Coda 与最近模块间切换，⌘1… 按入口栏顺序直达。
useMenuCommand("toggleRecentModule", toggle);
switchEntryCommands.forEach((command, index) => useMenuCommand(command, () => {
  const target = primaryEntries.value[index];
  if (!target) return;
  void switchTo(target.id, navElement.value?.querySelectorAll<HTMLElement>(".entryButton")[index] ?? navElement.value);
}));
onBeforeUnmount(() => {
  unmounted = true;
  resizeObserver?.disconnect();
  railInset.value = 0;
  document.documentElement.style.removeProperty("--modeSwitchRailOffset");
  document.documentElement.style.removeProperty("--modeSwitchWidth");
  document.documentElement.style.removeProperty("--modeSwitchHeight");
});

// 仅在 Coda Bot 主页响应新建命令，不在 Work / Harness / Science / News 等其他页面抢占或跳回 Bot。
useMenuCommand("new", () => {
  if (appMode.value === "bot" && onCoda.value) creatingBot.value = true;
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

  .activePill {
    position: absolute;
    top: var(--uiSpace4);
    left: var(--uiSpace4);
    z-index: 0;
    width: var(--entrySize);
    height: var(--entrySize);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    box-shadow: none;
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

    &:hover:not(.active):not(.loading) {
      background: var(--uiFillSubtle);
    }

    // 分屏时在其他分区里的模块：比普通入口略亮，与当前活动分区的高亮胶囊区分。
    &.onPane:not(.active) {
      color: var(--uiTextPrimary);
    }

    &.loading {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      cursor: progress;
    }

    &:active:not(.loading) {
      transform: scale(0.94);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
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
    box-shadow: var(--uiShadowFloat);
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

// 拖动入口时（指针捕获让被拖的入口一直处于 :hover）不显示提示胶囊，免得它挂在导航轨旁边。
// 祖先选择器直接写：scoped 只给最后一段加属性；写成 :global(html.x) .y 时 Vue 会丢掉后半段，规则落到整个 html 上。
html.moduleDragging .modeSwitch .entryButton .entryTooltip {
  opacity: 0;
}

// 模块在独立窗口中：入口右下角一个小点（品牌色），点入口把那个窗口带到前台。
.modeSwitch .entryButton .windowDot {
  position: absolute;
  right: 5px;
  bottom: 5px;
  width: 6px;
  height: 6px;
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrand);
  pointer-events: none;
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

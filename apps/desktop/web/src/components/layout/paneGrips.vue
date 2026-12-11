<template>
  <div
    v-for="[module, frame] in grips"
    :key="module"
    class="paneGripZone"
    :class="{ open: openModule === module }"
    :style="zoneStyle(frame)">
    <div class="paneGrip" role="toolbar" :aria-label="`${modeLabel(module)} 分区`">
      <button
        type="button"
        class="gripHandle"
        :aria-label="`拖动 ${modeLabel(module)} 分区`"
        :title="`拖动以移动 ${modeLabel(module)} 分区`"
        @pointerdown="beginModuleDrag($event, module, 'pane')"
        @click="onHandleClick(module)">
        <moduleMark :module="module" :size="16" />
      </button>
      <dropdownMenu placement="bottom" menuLabel="分区操作" @command="command => runCommand(module, command as GripCommand)" @visibleChange="(open: boolean) => onMenuVisible(module, open)">
        <button type="button" class="gripMore" :aria-label="`${modeLabel(module)} 分区操作`" aria-haspopup="menu">
          <icon-dots :size="16" aria-hidden="true" />
        </button>
        <template #dropdown>
          <dropdownItem command="maximize" :icon="maximizedPane === module ? IconArrowsMinimize : IconArrowsMaximize">
            {{ maximizedPane === module ? "还原分区" : "最大化" }}
          </dropdownItem>
          <dropdownItem v-if="swapTarget(module)" command="swap" :icon="IconArrowsExchange" :disabled="Boolean(maximizedPane)">
            与 {{ modeLabel(swapTarget(module)!) }} 交换位置
          </dropdownItem>
          <dropdownItem v-if="module !== 'bot' && moduleWindowsSupported" command="window" :icon="IconAppWindow">在新窗口打开</dropdownItem>
          <dropdownItem command="close" :icon="IconX" divided>关闭分区</dropdownItem>
        </template>
      </dropdownMenu>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { isNavigationFailure, NavigationFailureType } from "vue-router";
import { IconAppWindow, IconArrowsExchange, IconArrowsMaximize, IconArrowsMinimize, IconDots, IconX } from "@tabler/icons-vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import { toast } from "@/components/ui/toast";
import { closePane, modeLabel } from "@/lib/modeRoute";
import { beginModuleDrag, consumeDragClick } from "@/lib/moduleDrag";
import { layoutGeometry, maximizedPane, splitLayout, swapPartner, type PaneFrame, type PaneModule } from "@/lib/moduleLayout";
import { activatePane, swapWith, toggleMaximize } from "@/lib/moduleSplit";
import { moduleWindowsSupported, openInWindow } from "@/lib/moduleWindows";
import moduleMark from "./moduleMark.vue";

// 分区把手（docs/moduleSplitDesign.md §2.5）：每个分区顶边中央一条窄的感应带，悬停时浮出「模块标志 + ⋯」小胶囊。
// 拖标志可把分区移到别的落点或拖出窗口；「⋯」里是最大化 / 还原、交换位置、在新窗口打开与关闭分区。
type GripCommand = "maximize" | "swap" | "window" | "close";

const openModule = ref<PaneModule>();
const grips = computed(() => [...(layoutGeometry.value?.panes ?? new Map<PaneModule, PaneFrame>())]);

function zoneStyle(frame: PaneFrame) {
  return { left: `${frame.left + frame.width / 2}px`, top: `${frame.top}px` };
}

function swapTarget(module: PaneModule) {
  return swapPartner(splitLayout.value, module);
}

function onHandleClick(module: PaneModule) {
  if (consumeDragClick()) return;
  activatePane(module);
}

function onMenuVisible(module: PaneModule, open: boolean) {
  if (open) openModule.value = module;
  else if (openModule.value === module) openModule.value = undefined;
}

async function runCommand(module: PaneModule, command: GripCommand) {
  try {
    if (command === "maximize") await toggleMaximize(module);
    else if (command === "swap") {
      const other = swapTarget(module);
      if (other) swapWith(module, other);
    } else if (command === "window") {
      if (module !== "bot") await openInWindow(module);
    } else await closePane(module);
  } catch (error) {
    if (isNavigationFailure(error, NavigationFailureType.cancelled) || isNavigationFailure(error, NavigationFailureType.aborted)) return;
    toast.error(error instanceof Error && error.message.trim() ? error.message.trim() : "分区操作未完成，请重试");
  }
}
</script>

<style scoped lang="scss">
// 感应带：分区顶边中央 120×10，不挡分区内容；悬停感应带或把手时把手浮出。
.paneGripZone {
  position: fixed;
  z-index: var(--uiZModeLayer);
  width: 120px;
  height: 10px;
  transform: translateX(-50%);

  .paneGrip {
    position: absolute;
    top: 4px;
    left: 50%;
    display: flex;
    align-items: center;
    gap: var(--uiSpace2);
    padding: var(--uiSpace2);
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    box-shadow: var(--uiShadowFloat);
    opacity: 0;
    pointer-events: none;
    transform: translate(-50%, -4px);
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);

    @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
      background: var(--uiBgElevated);
    }
  }

  // 键盘聚焦时保持浮出；鼠标点过按钮后留下的普通焦点不算，否则菜单关掉后把手一直挂着。
  &:hover,
  &:has(:focus-visible),
  &.open {
    height: 40px;

    .paneGrip {
      opacity: 1;
      pointer-events: auto;
      transform: translate(-50%, 0);
    }
  }

  .gripHandle,
  .gripMore {
    display: grid;
    place-items: center;
    width: 28px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover,
    &:focus-visible {
      background: var(--uiFillDefault);
      outline: none;
    }
  }

  .gripHandle {
    cursor: grab;
  }
}

// 拖动或调节分隔条时不浮出把手。
// 祖先选择器直接写（不用 :global(...)，否则 Vue 只留下 html.x，整页失去指针事件）。
html.moduleDragging .paneGripZone,
html.paneResizing .paneGripZone {
  pointer-events: none;
}

@media (prefers-reduced-motion: reduce) {
  .paneGripZone .paneGrip {
    transition: none;
  }
}
</style>

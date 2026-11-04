<template>
  <nav ref="dock" class="homeDock" aria-label="首页入口" @pointermove="magnify" @pointerleave="resetScale" @keydown="moveFocus">
    <ul class="dockList">
      <template v-for="item in items" :key="item.id">
        <li v-if="item.separator" class="dockSeparator" aria-hidden="true" />
        <li class="dockItem" :style="{ '--dockScale': scales[item.id] ?? 1 }">
          <button
            type="button"
            class="dockButton"
            :class="{ active: item.active }"
            :data-dock-id="item.id"
            :aria-label="item.label"
            :aria-current="item.active ? 'location' : undefined"
            :aria-haspopup="item.dialog ? 'dialog' : undefined"
            @click="emit('select', item.id, $event.currentTarget as HTMLElement)">
            <component :is="item.icon" class="dockIcon" :size="22" aria-hidden="true" />
            <span v-if="item.dot" class="dockDot" :class="item.dot" />
          </button>
          <span class="dockLabel" aria-hidden="true">{{ item.label }}</span>
        </li>
      </template>
    </ul>
  </nav>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, type Component } from "vue";
import { reducedMotion } from "./dockMotion";

export type DockItem = { id: string; label: string; icon: Component; active?: boolean; dialog?: boolean; dot?: "connected" | "update"; separator?: boolean };
defineProps<{ items: DockItem[] }>();
const emit = defineEmits<{ select: [id: string, origin: HTMLElement] }>();
const dock = ref<HTMLElement>();
const scales = ref<Record<string, number>>({});
let frame = 0;

// 仅在精确指针设备上放大；离指针越近越大，最多 1.6 倍，影响约 3 个按钮宽度。
function magnify(event: PointerEvent) {
  if (event.pointerType !== "mouse" || reducedMotion()) return;
  const x = event.clientX;
  cancelAnimationFrame(frame);
  frame = requestAnimationFrame(() => {
    const next: Record<string, number> = {};
    for (const button of dock.value?.querySelectorAll<HTMLElement>(".dockButton") ?? []) {
      const rect = button.getBoundingClientRect();
      const reach = Math.max(0, 1 - Math.abs(x - (rect.left + rect.width / 2)) / 150);
      next[button.dataset.dockId!] = 1 + 0.6 * reach * reach;
    }
    scales.value = next;
  });
}

function resetScale() {
  cancelAnimationFrame(frame);
  scales.value = {};
}

function moveFocus(event: KeyboardEvent) {
  const buttons = [...dock.value?.querySelectorAll<HTMLElement>(".dockButton") ?? []];
  const index = buttons.indexOf(document.activeElement as HTMLElement);
  if (index < 0) return;
  const next = { ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: buttons.length - 1 }[event.key];
  if (next === undefined) return;
  event.preventDefault();
  buttons[(next + buttons.length) % buttons.length]?.focus();
}

onBeforeUnmount(() => cancelAnimationFrame(frame));
</script>

<style lang="scss" scoped>
// 不设底板：只有等距的圆形按钮，以及「创建与模块」和「设置区」之间的分隔线。
.homeDock {
  --dockSize: 48px;
  --dockGap: 12px;
  position: fixed;
  left: 50%;
  bottom: calc(20px + env(safe-area-inset-bottom));
  z-index: 10;
  max-width: calc(100vw - 32px);
  transform: translateX(-50%);

  .dockList {
    display: flex;
    align-items: flex-end;
    gap: var(--dockGap);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .dockSeparator {
    align-self: center;
    width: 2px;
    height: calc(var(--dockSize) * 0.6);
    border-radius: var(--uiRadiusFull);
    background: var(--uiTextTertiary);
  }

  .dockItem {
    position: relative;
    display: flex;
    justify-content: center;

    .dockButton {
      position: relative;
      display: grid;
      place-items: center;
      width: calc(var(--dockSize) * var(--dockScale));
      height: calc(var(--dockSize) * var(--dockScale));
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowNode);
      color: var(--uiTextPrimary);
      cursor: pointer;
      transition: width var(--uiDurationInstant) linear, height var(--uiDurationInstant) linear, background-color var(--uiDurationFast) var(--uiEaseStandard);

      .dockIcon { width: 46%; height: 46%; }

      .dockDot {
        position: absolute;
        top: 6%;
        inset-inline-end: 6%;
        width: 9px;
        height: 9px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiSuccessIcon);
        box-shadow: 0 0 0 2px var(--uiBgElevated);

        &.update { background: var(--uiDangerIcon); }
      }

      &:hover { background: var(--uiFillStrong); }
      &:focus-visible { outline: 2px solid var(--uiBrandFill); outline-offset: 2px; }
      &.active { background: var(--uiBrandTint); color: var(--uiBrandText); }
    }

    .dockLabel {
      position: absolute;
      bottom: calc(100% + 10px);
      padding: 4px 10px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowMenu);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      white-space: nowrap;
      opacity: 0;
      pointer-events: none;
      transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
    }

    &:hover .dockLabel, &:has(.dockButton:focus-visible) .dockLabel { opacity: 1; }
  }

  @media (max-width: 560px) {
    --dockSize: 44px;
    --dockGap: 10px;
    padding: 4px;
    overflow-x: auto;
    scrollbar-width: none;

    .dockLabel { display: none; }
  }

  @media (prefers-reduced-motion: reduce) {
    .dockItem .dockButton, .dockItem .dockLabel { transition: none; }
  }
}
</style>

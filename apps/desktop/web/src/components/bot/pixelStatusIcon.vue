<template>
  <svg
    class="pixelStatusIcon"
    :style="tones"
    :class="[kind, { active }]"
    viewBox="0 0 15 15"
    width="15"
    height="15"
    shape-rendering="crispEdges"
    aria-hidden="true">
    <template v-for="cell in cells" :key="cell.key">
      <rect
        v-if="cell.hollow"
        :x="cell.col * 3 + 0.45"
        :y="cell.row * 3 + 0.45"
        width="2.1"
        height="2.1"
        fill="none"
        :stroke="cell.color"
        stroke-width="0.7"
        :opacity="cell.opacity" />
      <rect
        v-else
        :x="cell.col * 3"
        :y="cell.row * 3"
        width="3"
        height="3"
        :fill="cell.color"
        :opacity="cell.opacity" />
    </template>
  </svg>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { reducedMotion } from "@/lib/reducedMotion";

import { pixelFrameMs, pixelPalettes, pixelCells, staticPhaseMs, type PixelStatusKind } from "@coda/tokens/pixelStatus";
export type { PixelStatusKind } from "@coda/tokens/pixelStatus";

const props = defineProps<{ kind: PixelStatusKind; active: boolean }>();
const tones = computed(() => {
  const colors = pixelPalettes[props.kind];
  return Object.fromEntries(colors.light.flatMap((value, slot) => [
    [`--lightTone${slot + 1}`, value], [`--darkTone${slot + 1}`, colors.dark[slot]],
  ]));
});

const elapsed = ref(staticPhaseMs[props.kind]);
let rafId = 0;
let originMs = 0;
let lastTickMs = 0;

function stopLoop() {
  if (!rafId) return;
  cancelAnimationFrame(rafId);
  rafId = 0;
}

function tick(now: number) {
  if (!props.active || reducedMotion() || document.hidden) {
    rafId = 0;
    return;
  }
  if (!originMs) originMs = now;
  if (now - lastTickMs >= pixelFrameMs) {
    lastTickMs = now;
    elapsed.value = Math.max(0, now - originMs);
  }
  rafId = requestAnimationFrame(tick);
}

function syncLoop() {
  stopLoop();
  if (!props.active) return;
  if (reducedMotion()) {
    elapsed.value = staticPhaseMs[props.kind];
    return;
  }
  if (document.hidden) return;
  originMs = 0;
  lastTickMs = 0;
  elapsed.value = 0;
  rafId = requestAnimationFrame(tick);
}

function handleVisibilityChange() {
  if (document.hidden) stopLoop();
  else if (props.active && !rafId) syncLoop();
}

document.addEventListener("visibilitychange", handleVisibilityChange);

watch(() => [props.active, props.kind] as const, () => {
  syncLoop();
}, { immediate: true });

onBeforeUnmount(() => {
  stopLoop();
  document.removeEventListener("visibilitychange", handleVisibilityChange);
});

const cells = computed(() => pixelCells(props.kind, elapsed.value));
</script>

<style scoped lang="scss">
// 5 组 5×5 像素状态色阶：浅色（暖纸底高对比墨阶）与深色（对齐参考视频发光色阶）。
.pixelStatusIcon {
  display: block;
  flex-shrink: 0;
  width: 15px;
  height: 15px;
  opacity: 0;
  transform: scale(0.84);
  transition: opacity var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);

  &.active {
    opacity: 1;
    transform: scale(1);
  }

  @for $tone from 1 through 5 {
    --pixelTone#{$tone}: var(--lightTone#{$tone});
  }
}

html.dark .pixelStatusIcon {
  @for $tone from 1 through 5 {
    --pixelTone#{$tone}: var(--darkTone#{$tone});
  }
}

@media (prefers-reduced-motion: reduce) {
  .pixelStatusIcon {
    transition: none;
  }
}
</style>

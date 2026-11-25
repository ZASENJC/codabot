<template>
  <div ref="tideContainer" class="bgArt" aria-hidden="true" />
</template>

<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from "vue";
import GlyphTide, { type GlyphTideHandle } from "./glyphTide.js";
import { touchInput } from "@/lib/viewport";

const tideContainer = ref<HTMLDivElement>();
let tide: GlyphTideHandle | undefined;
const glyphSize = 6.5;

onMounted(() => {
  const container = tideContainer.value;
  if (!container) return;
  tide = GlyphTide.mount(container, {
    rest: 0,
    windSpeed: 112,
    gustSize: 120,
    peak: 0.32,
    flick: 1,
    friction: 1,
    ripple: 1,
    cell: glyphSize,
    size: (glyphSize * 9) / 6.5,
    calm: container.parentElement?.querySelector(".artBrand") ?? null,
    budget: 8,
    fps: touchInput.value ? 30 : 0,
    maxDpr: touchInput.value ? 1.5 : 2,
  });
});

watch(touchInput, touch => tide?.set({ fps: touch ? 30 : 0, maxDpr: touch ? 1.5 : 2 }));

onUnmounted(() => tide?.destroy());
</script>

<style lang="scss" scoped>
// 颜色取自外观 token；字符用较淡的 disabled 文字色降低密集感，glyphTide 监听 html 的 class 变化后重新读取，随深浅色切换。
// 背景字符只用于观赏：禁止选中与文本光标，指针涟漪和拖尾照常响应。
.bgArt {
  --tide-glow: var(--uiInfoIcon);
  position: absolute;
  inset: 0;
  overflow: hidden;
  background: var(--uiBgAppNested);
  color: var(--uiTextDisabled);
  font-family: var(--uiFontMono);
  cursor: default;
  -webkit-user-select: none;
  user-select: none;
}
</style>

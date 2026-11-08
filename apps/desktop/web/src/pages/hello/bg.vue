<template>
  <div ref="tideContainer" class="bgArt" aria-hidden="true" />
</template>

<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from "vue";
import GlyphTide, { type GlyphTideHandle } from "./glyphTide.js";
import { tideSettings } from "@/stores/settings";
import { touchInput } from "@/lib/viewport";

const tideContainer = ref<HTMLDivElement>();
let tide: GlyphTideHandle | undefined;

// ACT: 字号按默认 6.5px 格宽对 9px 字号的比例随字符尺寸缩放，保持字形比例不变。
function tideOptions() {
  const { glyphSize, ...options } = tideSettings.value;
  return { ...options, cell: glyphSize, size: (glyphSize * 9) / 6.5 };
}

onMounted(() => {
  const container = tideContainer.value;
  if (!container) return;
  tide = GlyphTide.mount(container, {
    ...tideOptions(),
    calm: container.parentElement?.querySelector(".artBrand") ?? null,
    budget: 8,
    fps: touchInput.value ? 30 : 0,
    maxDpr: touchInput.value ? 1.5 : 2,
  });
});

// 任一设置保存都会生成新对象，按值比较，只在潮汐参数变化时重绘。
watch(() => JSON.stringify(tideSettings.value), () => tide?.set(tideOptions()));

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
  background: var(--uiBgCanvas);
  color: var(--uiTextDisabled);
  font-family: var(--uiFontMono);
  cursor: default;
  -webkit-user-select: none;
  user-select: none;
}
</style>

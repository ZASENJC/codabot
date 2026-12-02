<template>
  <svg class="harnessMark" :style="{ '--markSize': typeof size === 'number' ? `${size}px` : size }" viewBox="0 0 24 24" aria-hidden="true">
    <rect class="tile" x="1" y="1" width="22" height="22" rx="6.5" />
    <line class="slash" x1="6" y1="17.5" x2="9.25" y2="6.5" />
    <line class="slash" x1="10.25" y1="17.5" x2="13.5" y2="6.5" />
    <rect class="cursor" x="14.25" y="14.25" width="4.75" height="4.25" rx="1.4" />
  </svg>
</template>

<script setup lang="ts">
// Coda Harness 品牌 Mark（规范 §10.2、D52）：圆角方块内嵌双斜杠代码核 // 与右下油墨红执行光标块。
// size 可以是像素数，也可以是 CSS 长度（例如随断点变化的变量）。
const { size = 20 } = defineProps<{ size?: number | string }>();
</script>

<style scoped lang="scss">
.harnessMark {
  display: inline-block;
  flex-shrink: 0;
  width: var(--markSize);
  height: var(--markSize);

  .tile { fill: var(--uiTextPrimary); }
  .cursor { fill: var(--uiBrand); }

  .slash {
    fill: none;
    stroke: var(--uiBgCanvas);
    stroke-width: 2.1;
    stroke-linecap: round;
  }
}
</style>

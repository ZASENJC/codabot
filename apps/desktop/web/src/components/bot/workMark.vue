<template>
  <svg class="workMark" :style="{ '--markSize': typeof size === 'number' ? `${size}px` : size }" viewBox="0 0 24 24" aria-hidden="true">
    <rect class="tile" x="1" y="1" width="22" height="22" rx="6.5" />
    <path class="link" d="M11.25 7.625 C14.8 7.625 15.875 9.6 15.875 14.25" />
    <line class="link" x1="8.75" y1="16.375" x2="12.75" y2="16.375" />
    <rect class="node" x="4.75" y="5.25" width="6.75" height="4.75" rx="1.6" />
    <rect class="node" x="12.5" y="14" width="6.75" height="4.75" rx="1.6" />
    <circle class="accent" cx="7" cy="16.375" r="2.15" />
  </svg>
</template>

<script setup lang="ts">
// Coda for Work 品牌 Mark（规范 §10.2、D52）：圆角方块内嵌左上/右下双画布节点块与贝塞尔流线弧，左下油墨红源节点水平接入输出节点。
// size 可以是像素数，也可以是 CSS 长度（例如随断点变化的变量）。
const { size = 20 } = defineProps<{ size?: number | string }>();
</script>

<style scoped lang="scss">
.workMark {
  display: inline-block;
  flex-shrink: 0;
  width: var(--markSize);
  height: var(--markSize);

  .tile { fill: var(--uiTextPrimary); }
  .node { fill: var(--uiBgCanvas); }
  .accent { fill: var(--uiBrand); }

  .link {
    fill: none;
    stroke: var(--uiBgCanvas);
    stroke-width: 1.8;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
}
</style>

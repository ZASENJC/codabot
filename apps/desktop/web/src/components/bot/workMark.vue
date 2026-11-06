<template>
  <svg class="workMark" :style="{ '--markSize': typeof size === 'number' ? `${size}px` : size }" viewBox="0 0 24 24" aria-hidden="true">
    <rect class="tile" x="1" y="1" width="22" height="22" rx="6.5" />
    <polyline class="link" points="6.5,6.75 12,12 6.5,17.25" />
    <line class="link" x1="12.5" y1="17.25" x2="17.5" y2="17.25" />
    <circle class="node" cx="6.5" cy="6.75" r="1.75" />
    <circle class="node" cx="12" cy="12" r="1.75" />
    <circle class="node" cx="6.5" cy="17.25" r="1.75" />
    <circle class="node" cx="17.5" cy="17.25" r="1.75" />
  </svg>
</template>

<script setup lang="ts">
// Work 的标记：与 Coda 的中性头像同样是一块实心色块，圆角方块里是终端提示符与节点图的融合：`>` 的三个顶点是节点，光标下划线是一条连到节点的连线。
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

  .link {
    fill: none;
    stroke: var(--uiBgCanvas);
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
}
</style>

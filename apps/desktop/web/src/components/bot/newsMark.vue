<template>
  <svg class="newsMark" :style="{ '--markSize': typeof size === 'number' ? `${size}px` : size }" viewBox="0 0 24 24" aria-hidden="true">
    <rect class="tile" x="1" y="1" width="22" height="22" rx="6.5" />
    <rect class="sheet" x="5.25" y="5.75" width="10.25" height="12.5" rx="2" />
    <line class="line" x1="7.4" y1="9.25" x2="13.3" y2="9.25" />
    <line class="line" x1="7.4" y1="12.25" x2="13.3" y2="12.25" />
    <line class="lineShort" x1="7.4" y1="15.25" x2="11.2" y2="15.25" />
    <circle class="pulse" cx="17.85" cy="7.15" r="2.15" />
  </svg>
</template>

<script setup lang="ts">
// Coda News 品牌 Mark：圆角方块内嵌刊物版面线稿与右上角 Coda Blue 未读/脉搏圆点。
const { size = 20 } = defineProps<{ size?: number | string }>();
</script>

<style scoped lang="scss">
.newsMark {
  display: inline-block;
  flex-shrink: 0;
  width: var(--markSize);
  height: var(--markSize);

  .tile { fill: var(--uiTextPrimary); }
  .sheet { fill: var(--uiBgCanvas); }
  .pulse { fill: var(--uiBrand); }

  .line,
  .lineShort {
    fill: none;
    stroke: var(--uiTextPrimary);
    stroke-width: 1.5;
    stroke-linecap: round;
  }
}
</style>

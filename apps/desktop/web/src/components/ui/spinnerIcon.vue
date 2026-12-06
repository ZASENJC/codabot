<template>
  <svg class="spinnerIcon" :width="size" :height="size" viewBox="0 0 24 24" fill="none" aria-hidden="true">
    <line
      v-for="index in 8"
      :key="index"
      x1="12"
      y1="3"
      x2="12"
      y2="7.5"
      stroke="currentColor"
      stroke-width="2.25"
      stroke-linecap="round"
      :opacity="spokeOpacity(index)"
      :transform="`rotate(${(index - 1) * 45} 12 12)`" />
  </svg>
</template>

<script setup lang="ts">
// 设计规范 §11.4：8 根辐条逐格旋转（0.8s 一周，steps(8)），颜色继承 currentColor。
withDefaults(defineProps<{
  size?: number;
}>(), {
  size: 16,
});

function spokeOpacity(index: number) {
  return (0.16 + (0.84 * index) / 8).toFixed(2);
}
</script>

<style scoped>
/* 替换旧转圈图标的地方常沿用原类名（自带匀速旋转动画），这里用 !important 保证始终是逐格旋转；
   inline-block 与旧图标的行内 svg 一致，放进文字行内不会换行，在 flex 容器里与 block 无异。 */
.spinnerIcon {
  display: inline-block;
  flex: none;
  vertical-align: middle;
  animation: spinnerIconStep 0.8s steps(8) infinite !important;
}

@keyframes spinnerIconStep {
  to {
    transform: rotate(1turn);
  }
}

@media (prefers-reduced-motion: reduce) {
  .spinnerIcon {
    animation: none !important;
  }
}
</style>

<template>
  <img class="brandLogo" :class="{ draw }" src="/logoMark.svg" alt="Coda Bot" />
</template>

<script setup lang="ts">
// 透明底原图，深浅色主题都直接显示、不反色；默认静止，draw 时只播放一次淡入。
defineProps<{ draw?: boolean }>();
</script>

<style lang="scss" scoped>
.brandLogo {
  display: block;
  width: 100%;
  height: auto;

  &.draw { animation: logoIn 0.9s cubic-bezier(0.16, 1, 0.3, 1) both; }

  @media (prefers-reduced-motion: reduce) {
    &.draw { animation: none; }
  }
}

@keyframes logoIn {
  from { opacity: 0; transform: translateY(6px) scale(0.98); }
}
</style>

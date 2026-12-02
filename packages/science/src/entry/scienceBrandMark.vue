<template>
  <component :is="hostMark" v-if="hostMark" :size="size" />
  <svg
    v-else
    class="scienceBrandMark"
    :style="{ '--markSize': typeof size === 'number' ? `${size}px` : size }"
    viewBox="0 0 24 24"
    aria-hidden="true">
    <rect class="tile" x="1" y="1" width="22" height="22" rx="6.5" />
    <path class="orbit" d="M12 6.8 Q16.25 11.15 17.9 17 Q12 18.5 6.1 17 Q7.75 11.15 12 6.8 Z" />
    <circle class="vertex" cx="12" cy="6.8" r="1.7" />
    <circle class="vertex" cx="17.9" cy="17" r="1.7" />
    <circle class="vertex" cx="6.1" cy="17" r="1.7" />
    <circle class="core" cx="12" cy="13.6" r="2.1" />
  </svg>
</template>

<script setup lang="ts">
import { useScienceHost } from "../host";

const { size = 36 } = defineProps<{ size?: number | string }>();
const hostMark = useScienceHost().components.scienceMark;
</script>

<style scoped lang="scss">
.scienceBrandMark {
  display: inline-block;
  flex-shrink: 0;
  width: var(--markSize);
  height: var(--markSize);

  .tile { fill: var(--uiTextPrimary); }
  .vertex { fill: var(--uiBgCanvas); }
  .core { fill: var(--uiBrand); }

  .orbit {
    fill: none;
    stroke: var(--uiBgCanvas);
    stroke-width: 1.55;
    stroke-linejoin: round;
  }
}
</style>

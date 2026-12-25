<template>
  <component :is="hostMark" v-if="hostMark" :size="size" />
  <svg
    v-else
    class="scienceBrandMark"
    :style="{ '--markSize': typeof size === 'number' ? `${size}px` : size }"
    viewBox="0 0 24 24"
    aria-hidden="true">
    <g transform="translate(12 12) scale(1.31) translate(-12 -12)">
      <path class="flask" d="M9.15 5.2H14.85 M10.2 5.2V9.16Q10.2 9.66 9.92 10.1L5.98 16.23C5.2 17.45 6.03 18.8 7.44 18.8H16.56C17.97 18.8 18.8 17.45 18.02 16.23L14.08 10.1Q13.8 9.66 13.8 9.16V5.2" />
      <path class="liquid" d="M9.58 13.41C11.07 12.68 12.6 14.67 14.68 13.81L16.3 16.35Q16.75 17.05 15.9 17.05H8.1Q7.25 17.05 7.7 16.35Z" />
      <circle class="bubble" cx="11.44" cy="11.8" r="0.67" />
      <circle class="bubble" cx="12.45" cy="10.03" r="0.43" />
    </g>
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

  .bubble { fill: var(--uiTextPrimary); }
  .liquid { fill: var(--uiBrand); }

  .flask {
    fill: none;
    stroke: var(--uiTextPrimary);
    stroke-width: 1.73;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
}
</style>

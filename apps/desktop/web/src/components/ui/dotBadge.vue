<template>
  <span class="dotBadge">
    <slot />
    <span v-if="!hidden" class="dot" aria-hidden="true" />
  </span>
</template>

<script setup lang="ts">
withDefaults(defineProps<{
  hidden?: boolean;
}>(), {
  hidden: false,
});
</script>

<style scoped lang="scss">
.dotBadge {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;

  .dot {
    position: absolute;
    top: 0;
    right: 0;
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
    transform: translate(35%, -35%);
    pointer-events: none;
  }
}
</style>

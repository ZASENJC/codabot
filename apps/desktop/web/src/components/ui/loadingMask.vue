<template>
  <div v-if="loading" class="loadingMask" role="status" aria-busy="true" :aria-label="text || '加载中'">
    <spinnerIcon class="loadingMaskSpinner" :size="28" />
    <span v-if="text" class="loadingMaskText">{{ text }}</span>
  </div>
</template>

<script setup lang="ts">
import spinnerIcon from "./spinnerIcon.vue";

defineProps<{
  loading: boolean;
  text?: string;
}>();
</script>

<style scoped lang="scss">
.loadingMask {
  position: absolute;
  inset: 0;
  z-index: 10;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--uiSpace8);
  border-radius: inherit;
  background: var(--uiMaterialGlass);
  -webkit-backdrop-filter: blur(4px);
  backdrop-filter: blur(4px);
  color: var(--uiTextSecondary);
  -webkit-user-select: none;
  user-select: none;
}

.loadingMaskSpinner {
  flex-shrink: 0;
  color: var(--uiTextSecondary);
}

.loadingMaskText {
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  color: var(--uiTextSecondary);
}

@supports not ((backdrop-filter: blur(4px)) or (-webkit-backdrop-filter: blur(4px))) {
  .loadingMask {
    background: var(--uiBgElevated);
  }
}

@media (prefers-reduced-transparency: reduce) {
  .loadingMask {
    background: var(--uiBgElevated);
    -webkit-backdrop-filter: none;
    backdrop-filter: none;
  }
}

</style>

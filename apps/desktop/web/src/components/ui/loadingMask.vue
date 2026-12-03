<template>
  <div v-if="loading" class="loadingMask" role="status" aria-busy="true" :aria-label="text || '加载中'">
    <icon-loader-2 class="loadingMaskSpinner" :size="24" aria-hidden="true" />
    <span v-if="text" class="loadingMaskText">{{ text }}</span>
  </div>
</template>

<script setup lang="ts">
import { IconLoader2 } from "@tabler/icons-vue";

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
  color: var(--uiBrandText);
  animation: loadingMaskSpin 1s linear infinite;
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

@media (prefers-reduced-motion: reduce) {
  .loadingMaskSpinner {
    animation: none;
  }
}

@keyframes loadingMaskSpin {
  to { transform: rotate(1turn); }
}
</style>

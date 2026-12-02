<template>
  <nav v-if="items.length" class="homeRail" aria-label="素材与模块">
    <button
      v-for="item in items"
      :key="item.id"
      type="button"
      class="railButton floatButton"
      :class="{ active: item.active }"
      :aria-label="item.label"
      :aria-haspopup="item.dialog ? 'dialog' : undefined"
      :title="item.label"
      @click="emit('select', item.id, $event.currentTarget as HTMLElement)">
      <component :is="item.icon" :size="20" aria-hidden="true" />
    </button>
  </nav>
</template>

<script setup lang="ts">
import type { Component } from "vue";

export type RailItem = { id: string; label: string; icon: Component; active?: boolean; dialog?: boolean };

// Work 首页右下角的竖排按钮，与左下角的用户按钮及左侧垂直居中一级入口同一材质规格。
defineProps<{ items: RailItem[] }>();
const emit = defineEmits<{ select: [id: string, origin: HTMLElement] }>();
</script>

<style lang="scss" scoped>
.homeRail {
  position: fixed;
  right: max(var(--uiSpace16), env(safe-area-inset-right));
  bottom: max(var(--uiSpace16), env(safe-area-inset-bottom));
  z-index: 2;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  .railButton.active { background: var(--uiFillStrong); }
}
</style>

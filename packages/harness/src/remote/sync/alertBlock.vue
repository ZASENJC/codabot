<template>
  <!-- 状态条上方的一块提示：固定两行、宽度随内容（有上限）。第一行图标 + 一行标题（放不下省略，完整说明在悬停提示）+ 可选的关闭；
       第二行是简短补充与操作按钮，补充放不下时先省略补充，按钮不缩。 -->
  <div class="alertBlock" :data-tone="tone" :role="urgent ? 'alert' : 'status'">
    <component :is="icon" :size="14" class="blockIcon" aria-hidden="true" />
    <p class="blockTitle" :title="tip || title">{{ title }}</p>
    <button v-if="closeLabel" type="button" class="blockClose" :aria-label="closeLabel" :title="closeLabel" @click="emit('close')">
      <icon-x :size="12" aria-hidden="true" />
    </button>
    <div class="blockFoot">
      <span v-if="meta" class="blockMeta" :title="metaTip || meta" :dir="metaLtr ? 'ltr' : undefined">{{ meta }}</span>
      <div v-if="$slots.default" class="blockActions" :class="{ pushed: Boolean(meta) }">
        <slot />
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import type { Component } from "vue";
import { IconX } from "@tabler/icons-vue";

withDefaults(defineProps<{
  tone?: "info" | "warn" | "danger";
  icon: Component;
  title: string;
  /** 标题的悬停提示（完整说明）；缺省时为标题本身。 */
  tip?: string;
  meta?: string;
  metaTip?: string;
  /** 补充是路径等从左到右的内容。 */
  metaLtr?: boolean;
  /** 有值时右上角显示关闭，值即按钮的说明（如「不再提示」「忽略」）。 */
  closeLabel?: string;
  /** 需要处理才能继续的（出错、熔断暂停）用 `alert` 朗读。 */
  urgent?: boolean;
}>(), { tone: "info", tip: "", meta: "", metaTip: "", metaLtr: false, closeLabel: "", urgent: false });

const emit = defineEmits<{ close: [] }>();
</script>

<style lang="scss" scoped>
$footHeight: 22px;

.alertBlock {
  display: grid;
  flex: 0 1 auto;
  grid-template-columns: auto minmax(0, 1fr) auto;
  grid-template-rows: max(18px, var(--uiLineLabel)) $footHeight;
  align-items: center;
  gap: var(--uiSpace6) var(--uiSpace6);
  box-sizing: border-box;
  min-width: 0;
  max-width: min(100%, 360px);
  padding: var(--uiSpace8) var(--uiSpace8) var(--uiSpace8) var(--uiSpace10);
  border-radius: var(--uiRadiusSm);
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);

  --blockIcon: var(--uiInfoIcon);

  &[data-tone="warn"] {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    --blockIcon: var(--uiWarningIcon);
  }

  &[data-tone="danger"] {
    background: var(--uiDangerTint);
    color: var(--uiDangerText);
    --blockIcon: var(--uiDangerIcon);
  }
}

.blockIcon {
  color: var(--blockIcon);
}

.blockTitle {
  overflow: hidden;
  margin: 0;
  font-size: var(--uiFontLabel);
  font-weight: 600;
  line-height: var(--uiLineLabel);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.blockClose {
  display: grid;
  place-items: center;
  width: 18px;
  height: 18px;
  margin-right: -2px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: inherit;
  opacity: 0.7;
  cursor: pointer;

  &:hover {
    background: var(--uiFillDefault);
    opacity: 1;
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    opacity: 1;
  }
}

// 第二行与标题左缘对齐，延伸到关闭按钮下方
.blockFoot {
  display: flex;
  grid-column: 2 / 4;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  height: $footHeight;
}

.blockMeta {
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  opacity: 0.85;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.blockActions {
  display: flex;
  flex-shrink: 0;
  align-items: center;
  gap: var(--uiSpace4);

  // 有补充时按钮靠右；按钮与输入框的样式由使用方给（插槽内容属于使用方的作用域）
  &.pushed { margin-left: auto; }
}
</style>

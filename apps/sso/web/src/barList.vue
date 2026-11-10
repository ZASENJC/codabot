<template>
  <figure class="barList">
    <figcaption>{{ title }}</figcaption>
    <p v-if="!items.length" class="emptyText">暂无数据</p>
    <ol v-else>
      <li v-for="item in items" :key="item.key">
        <span class="itemLabel" :title="item.label">{{ item.label }}</span>
        <span class="itemTrack" aria-hidden="true">
          <span class="itemBar" :style="{ width: `${barWidth(item.value)}%` }" />
        </span>
        <span class="itemValue">
          <strong>{{ item.value.toLocaleString("zh-CN") }}</strong>
          <span v-if="item.hint" class="itemHint">{{ item.hint }}</span>
        </span>
      </li>
    </ol>
  </figure>
</template>

<script setup lang="ts">
import { computed } from "vue";

export type BarItem = { key: string; label: string; value: number; hint?: string };

const props = defineProps<{ title: string; items: BarItem[] }>();

const peak = computed(() => Math.max(1, ...props.items.map(item => item.value)));

// 有值的条至少留 2%，避免很小的数在长条旁边完全看不见。
function barWidth(value: number) {
  return value > 0 ? Math.max(2, (value / peak.value) * 100) : 0;
}
</script>

<style lang="scss" scoped>
.barList {
  margin: 0;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  figcaption {
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    font-weight: 600;
  }

  .emptyText {
    margin: 0;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
  }

  ol {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);
  }

  li {
    display: grid;
    grid-template-columns: minmax(64px, 30%) minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .itemLabel {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .itemTrack {
    height: 8px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    overflow: hidden;
  }

  .itemBar {
    display: block;
    height: 100%;
    border-radius: var(--uiRadiusFull);
    background: var(--vizSeries1);
  }

  .itemValue {
    display: inline-flex;
    align-items: baseline;
    gap: var(--uiSpace4);
    justify-content: flex-end;
    min-width: 48px;
    font-variant-numeric: tabular-nums;

    strong {
      color: var(--uiTextPrimary);
    }

    .itemHint {
      color: var(--uiTextTertiary);
    }
  }
}
</style>

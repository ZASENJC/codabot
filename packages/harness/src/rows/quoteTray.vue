<template>
  <div v-if="quotes.length" class="quoteTray" role="region" aria-label="已引用内容">
    <div v-if="quotes.length > 1" class="quoteTrayHead">
      <span class="quoteTrayCount tabularNums">已引用 {{ quotes.length }} 条片段</span>
      <button type="button" class="quoteTrayClear" :disabled="disabled" @click="emit('clear')">清空</button>
    </div>
    <div class="quoteTrayList">
      <div v-for="(item, index) in quotes" :key="item.id" class="quoteChip">
        <div class="quoteChipMain">
          <div class="quoteChipMeta">
            <span v-if="quotes.length > 1" class="quoteChipIndex tabularNums">#{{ index + 1 }}</span>
            <icon-quote v-else :size="12" class="quoteChipIcon" aria-hidden="true" />
            <span class="quoteChipSource">
              {{ item.source || "引用回复" }}{{ item.truncated ? `（已截取前 ${maxQuoteChars} 字）` : "" }}
            </span>
          </div>
          <p class="quoteChipText" :title="item.text">{{ item.text }}</p>
        </div>
        <button
          type="button"
          class="quoteChipRemove"
          :disabled="disabled"
          :aria-label="quotes.length > 1 ? `移除第 ${index + 1} 条引用` : '移除引用'"
          title="移除引用"
          @click="emit('remove', item.id)">
          <icon-x :size="13" aria-hidden="true" />
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { IconQuote, IconX } from "@tabler/icons-vue";
import type { HarnessQuoteItem } from "../host";
import { maxQuoteChars } from "./quoteReply";

defineProps<{
  quotes: readonly HarnessQuoteItem[];
  disabled?: boolean;
}>();

const emit = defineEmits<{
  remove: [id: string];
  clear: [];
}>();
</script>

<style lang="scss" scoped>
.quoteTray {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  padding: var(--uiSpace8) var(--uiSpace10) 0;
}

.quoteTrayHead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  padding: 0 var(--uiSpace2);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.quoteTrayCount {
  font-weight: 500;
}

.quoteTrayClear {
  height: 20px;
  padding: 0 var(--uiSpace6);
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  cursor: pointer;
  user-select: none;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover:not(:disabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.quoteTrayList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  max-height: 156px;
  overflow-y: auto;

  &::-webkit-scrollbar { width: 5px; }
  &::-webkit-scrollbar-track { background: transparent; }
  &::-webkit-scrollbar-thumb { border-radius: var(--uiRadiusFull); background: var(--uiFillStrong); }
}

.quoteChip {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace8);
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
}

.quoteChipMain {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
  padding-left: var(--uiSpace8);
  border-left: 2px solid var(--uiBorderControl);
}

.quoteChipMeta {
  display: flex;
  align-items: center;
  gap: var(--uiSpace4);
  min-width: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  user-select: none;
}

.quoteChipIcon {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

.quoteChipIndex {
  flex-shrink: 0;
  font-weight: 600;
  color: var(--uiTextSecondary);
}

.quoteChipSource {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.quoteChipText {
  display: -webkit-box;
  margin: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
}

.quoteChipRemove {
  display: inline-flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  padding: 0;
  border: 0;
  border-radius: var(--uiRadiusFull);
  background: transparent;
  color: var(--uiTextTertiary);
  cursor: pointer;
  user-select: none;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard),
    transform var(--uiDurationInstant) var(--uiEaseStandard);

  &:hover:not(:disabled) {
    background: var(--uiFillStrong);
    color: var(--uiTextPrimary);
  }

  &:active:not(:disabled) {
    transform: scale(0.92);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

@media (prefers-reduced-motion: reduce) {
  .quoteTrayClear,
  .quoteChipRemove {
    transition: none;
  }
}
</style>

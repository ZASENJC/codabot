<template>
  <div v-if="quotes.length" class="quoteTray" role="region" aria-label="已引用内容与对应回复">
    <div v-if="quotes.length > 1" class="quoteTrayHead">
      <span class="quoteTrayCount tabularNums">
        已引用 {{ quotes.length }} 条 · {{ repliedCount }}/{{ quotes.length }} 已填回复
      </span>
      <button type="button" class="quoteTrayClear" :disabled="disabled" @click="emit('clear')">清空</button>
    </div>
    <div class="quoteTrayList">
      <div v-for="(item, index) in quotes" :key="item.id" class="quoteChip">
        <div class="quoteChipTop">
          <span v-if="quotes.length > 1" class="quoteChipIndex tabularNums">#{{ index + 1 }}</span>
          <icon-quote v-else :size="13" class="quoteChipIcon" aria-hidden="true" />
          <span class="quoteChipSource">
            {{ item.source || "引用片段" }}{{ item.truncated ? `（已截取前 ${maxQuoteChars} 字）` : "" }}
          </span>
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
        <p class="quoteChipText" :title="item.text">{{ item.text }}</p>
        <div class="quoteReplyRow">
          <icon-corner-down-right :size="13" class="quoteReplyIcon" aria-hidden="true" />
          <textarea
            :ref="el => setReplyInputRef(item.id, el)"
            :value="item.reply ?? ''"
            rows="1"
            class="quoteReplyInput"
            :disabled="disabled"
            :placeholder="quotes.length > 1 ? `针对引用 #${index + 1} 的回复…` : '针对此引用的回复…（Enter 发送，Shift+Enter 换行）'"
            :aria-label="quotes.length > 1 ? `引用 #${index + 1} 的对应回复` : '该引用的对应回复'"
            @input="onReplyInput(item.id, $event)"
            @keydown="onReplyKeydown" />
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, watch, type ComponentPublicInstance } from "vue";
import { IconCornerDownRight, IconQuote, IconX } from "@tabler/icons-vue";
import { maxQuoteChars, type QuoteReplyItem } from "./quoteReply";

const props = defineProps<{
  quotes: readonly QuoteReplyItem[];
  disabled?: boolean;
}>();

const emit = defineEmits<{
  remove: [id: string];
  clear: [];
  updateReply: [id: string, reply: string];
  submit: [];
}>();

const replyInputs = new Map<string, HTMLTextAreaElement>();
const repliedCount = computed(() => props.quotes.filter(item => Boolean(item.reply?.trim())).length);

function resizeReplyInput(el: HTMLTextAreaElement) {
  el.style.height = "auto";
  el.style.height = `${Math.min(el.scrollHeight, 84)}px`;
}

function setReplyInputRef(id: string, el: Element | ComponentPublicInstance | null) {
  if (el instanceof HTMLTextAreaElement) {
    replyInputs.set(id, el);
    resizeReplyInput(el);
  } else {
    replyInputs.delete(id);
  }
}

function onReplyInput(id: string, event: Event) {
  const target = event.target as HTMLTextAreaElement | null;
  if (!target) return;
  emit("updateReply", id, target.value);
  resizeReplyInput(target);
}

function onReplyKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter" && event.altKey && !event.shiftKey && !event.ctrlKey && !event.metaKey) {
    event.preventDefault();
    const el = event.target;
    if (el instanceof HTMLTextAreaElement && !el.disabled && !el.readOnly) {
      const before = el.value;
      const start = el.selectionStart ?? before.length;
      const end = el.selectionEnd ?? before.length;
      const inserted = typeof document.execCommand === "function"
        && document.execCommand("insertText", false, "\n")
        && (el.value !== before || (before.slice(start, end) === "\n" && el.selectionStart === start + 1 && el.selectionEnd === start + 1));
      if (!inserted) {
        el.setRangeText("\n", start, end, "end");
        el.dispatchEvent(new Event("input", { bubbles: true }));
      }
    }
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    emit("submit");
  }
}

watch(
  () => props.quotes.map(item => `${item.id}\0${item.reply ?? ""}`),
  () => {
    void nextTick(() => {
      for (const el of replyInputs.values()) resizeReplyInput(el);
    });
  },
);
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
  gap: var(--uiSpace6);
  max-height: 224px;
  overflow-y: auto;

  &::-webkit-scrollbar { width: 5px; }
  &::-webkit-scrollbar-track { background: transparent; }
  &::-webkit-scrollbar-thumb { border-radius: var(--uiRadiusFull); background: var(--uiFillStrong); }
}

.quoteChip {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  padding: var(--uiSpace6) var(--uiSpace8) var(--uiSpace8);
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
}

.quoteChipTop {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  user-select: none;
}

.quoteChipIcon {
  flex-shrink: 0;
  color: var(--uiTextTertiary);
}

.quoteChipIndex {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  min-width: 22px;
  height: 18px;
  padding: 0 var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);
  font-size: var(--uiFontCaption);
  font-weight: 600;
}

.quoteChipSource {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.quoteChipText {
  display: -webkit-box;
  margin: 0;
  overflow: hidden;
  padding-left: var(--uiSpace8);
  border-left: 2px solid var(--uiBorderControl);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
}

.quoteReplyRow {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace6);
  padding: var(--uiSpace4) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiBgElevated);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  // 与 textInput 一致：聚焦只换底板，不加描边（D15、D64）。
  &:focus-within {
    background: var(--uiInputFocusBg);
  }

  .quoteReplyIcon {
    flex-shrink: 0;
    margin-top: 3px;
    color: var(--uiBrandText);
  }

  .quoteReplyInput {
    flex: 1;
    min-width: 0;
    min-height: 20px;
    max-height: 84px;
    padding: 0;
    border: 0;
    outline: none;
    resize: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    caret-color: var(--uiBrand);

    &::placeholder {
      color: var(--uiTextTertiary);
    }

    &:disabled {
      opacity: 0.5;
      cursor: not-allowed;
    }
  }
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
  .quoteChipRemove,
  .quoteReplyRow {
    transition: none;
  }
}
</style>

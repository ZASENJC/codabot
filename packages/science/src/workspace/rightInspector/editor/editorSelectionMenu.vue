<template>
  <teleport to="body">
    <transition name="sciToolbar">
      <div
        v-if="visible"
        ref="menuRef"
        class="editorSelectionMenu"
        :class="{ quoteBubbleMode: mode === 'quote' }"
        :role="mode === 'quote' ? 'dialog' : 'toolbar'"
        :aria-label="mode === 'quote' ? '文稿引用回复气泡' : '文稿 AI 改写与圆桌挑刺'"
        data-coda-floating-surface="1"
        :data-placement="menuLayout.placement"
        :style="menuLayout.style"
        @pointerdown.stop
        @mousedown.stop>
        <div v-if="mode === 'buttons'" class="menuButtonsRow">
            <button type="button" class="selActionBtn primary" aria-label="润色改写" @mousedown.prevent @click="emitRewrite('polish')">
              <icon-sparkles :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">润色改写</span>
            </button>
            <button type="button" class="selActionBtn" aria-label="精简" @mousedown.prevent @click="emitRewrite('condense')">
              <icon-scissors :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">精简</span>
            </button>
            <button type="button" class="selActionBtn" aria-label="自定义改写" @mousedown.prevent @click="mode = 'custom'">
              <icon-wand :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">自定义改写</span>
            </button>
            <button type="button" class="selActionBtn accent" aria-label="让圆桌挑刺" @mousedown.prevent @click="emitRoundtable">
              <icon-users-group :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">让圆桌挑刺</span>
            </button>
            <button type="button" class="selActionBtn" aria-label="引用回复" @mousedown.prevent @click="mode = 'quote'">
              <icon-quote :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">引用回复</span>
            </button>
          </div>

          <form v-else-if="mode === 'custom'" class="customPromptRow" @submit.prevent="submitCustom">
            <input
              ref="customInputRef"
              v-model="customInstruction"
              type="text"
              class="customInput"
              placeholder="输入改写要求（如：强化因果机制与数据口径）…"
              @keydown.esc.prevent="mode = 'buttons'" />
            <button type="submit" class="sendBtn" :disabled="!customInstruction.trim()">提交</button>
            <button type="button" class="cancelBtn" @click="mode = 'buttons'">取消</button>
          </form>

          <div v-else class="editorQuoteBubble">
            <div class="quoteBubbleExcerpt" :title="selectedText || ''" @click="quoteInputRef?.focus()">
              <span class="quoteExcerptBar" aria-hidden="true" />
              <span class="quoteExcerptText">{{ excerptPreview }}</span>
            </div>
            <div class="quoteBubbleInputRow">
              <textarea
                ref="quoteInputRef"
                v-model="quoteReply"
                rows="1"
                class="quoteBubbleInput"
                placeholder="回复这段内容…"
                aria-label="针对选中内容的回复"
                @input="resizeQuoteInput"
                @keydown="onQuoteKeydown" />
              <button
                type="button"
                class="quoteCommitBtn"
                :class="{ hasReply: Boolean(quoteReply.trim()) }"
                :aria-label="commitLabel"
                :title="commitLabel"
                @mousedown.prevent
                @click="submitQuote">
                <icon-message-circle-plus :size="18" stroke="1.75" aria-hidden="true" />
              </button>
            </div>
          </div>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconMessageCirclePlus, IconQuote, IconScissors, IconSparkles, IconUsersGroup, IconWand } from "@tabler/icons-vue";
import { rewritePresetInstructions, type RewritePresetId } from "../../../quote";

const props = defineProps<{
  visible: boolean;
  rect: { left: number; top: number; width: number; bottom: number } | null;
  selectedText?: string;
}>();

const emit = defineEmits<{
  rewrite: [instruction: string];
  roundtableCritique: [];
  quote: [comment?: string];
}>();

const menuRef = ref<HTMLElement>();
const customInputRef = ref<HTMLInputElement>();
const quoteInputRef = ref<HTMLTextAreaElement>();
const mode = ref<"buttons" | "custom" | "quote">("buttons");
const customInstruction = ref("");
const quoteReply = ref("");

const excerptPreview = computed(() => (props.selectedText ?? "").replace(/\s+/g, " ").trim());
const commitLabel = computed(() =>
  quoteReply.value.trim() ? "添加到引用列表（Enter）" : "仅添加引用（Enter）",
);

watch(
  () => props.visible,
  val => {
    if (!val) {
      mode.value = "buttons";
      customInstruction.value = "";
      quoteReply.value = "";
    }
  },
);

watch(mode, async next => {
  await nextTick();
  if (next === "custom") customInputRef.value?.focus();
  else if (next === "quote") {
    resizeQuoteInput();
    quoteInputRef.value?.focus();
  }
});

watch(customInputRef, el => {
  if (el && mode.value === "custom") el.focus();
});

watch(quoteInputRef, el => {
  if (el && mode.value === "quote") {
    resizeQuoteInput();
    el.focus();
  }
});

const menuLayout = computed(() => {
  if (!props.rect || typeof window === "undefined") {
    return { style: {}, placement: "top" as const };
  }
  const estWidth = mode.value === "custom" ? 390 : mode.value === "quote" ? 352 : 172;
  const estHeight = mode.value === "quote" ? 90 : 40;
  const centered = props.rect.left + props.rect.width / 2 - estWidth / 2;
  const left = Math.min(Math.max(8, centered), Math.max(8, window.innerWidth - estWidth - 8));
  const placeTop = props.rect.top > estHeight + 16;
  const top = placeTop
    ? props.rect.top - estHeight - 8
    : Math.min(window.innerHeight - estHeight - 8, props.rect.bottom + 8);
  return {
    style: { left: `${Math.round(left)}px`, top: `${Math.round(Math.max(8, top))}px` },
    placement: placeTop ? ("top" as const) : ("bottom" as const),
  };
});

function resizeQuoteInput() {
  const el = quoteInputRef.value;
  if (!el) return;
  el.style.height = "auto";
  el.style.height = `${Math.min(el.scrollHeight, 84)}px`;
}

function emitRewrite(preset: Exclude<RewritePresetId, "custom">) {
  emit("rewrite", rewritePresetInstructions[preset]);
}

function submitCustom() {
  const text = customInstruction.value.trim();
  if (!text) return;
  emit("rewrite", text);
  mode.value = "buttons";
  customInstruction.value = "";
}

function submitQuote() {
  const comment = quoteReply.value.trim() || undefined;
  emit("quote", comment);
  mode.value = "buttons";
  quoteReply.value = "";
}

function onQuoteKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    event.stopPropagation();
    submitQuote();
    return;
  }
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    mode.value = "buttons";
    quoteReply.value = "";
  }
}

function emitRoundtable() {
  emit("roundtableCritique");
}
</script>

<style scoped lang="scss">
.editorSelectionMenu {
  position: fixed;
  z-index: var(--uiZPopover);
  padding: var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  &.quoteBubbleMode {
    width: min(352px, calc(100vw - 16px));
    padding: var(--uiSpace10) var(--uiSpace12);
    box-sizing: border-box;
    border-radius: var(--uiRadiusMd);
  }

  .menuButtonsRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace2);

    .selActionBtn {
      position: relative;
      display: grid;
      place-items: center;
      width: 30px;
      height: 30px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextPrimary);
      cursor: pointer;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationFast) var(--uiEaseStandard);

      .selTooltip {
        position: absolute;
        left: 50%;
        bottom: calc(100% + 8px);
        z-index: 2;
        padding: 3px var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiInverseSurface, var(--uiTextPrimary));
        color: var(--uiInverseText, var(--uiBgCanvas));
        font-size: var(--uiFontCaption);
        line-height: 1.3;
        font-weight: 500;
        white-space: nowrap;
        pointer-events: none;
        opacity: 0;
        transform: translate(-50%, 3px);
        transition:
          opacity var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationFast) var(--uiEaseStandard);
      }

      &:hover,
      &:focus-visible {
        background: var(--uiFillDefault);

        .selTooltip {
          opacity: 1;
          transform: translate(-50%, 0);
        }
      }

      &:active {
        background: var(--uiFillStrong);
        transform: scale(0.95);
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
      }

      &.primary {
        color: var(--uiBrandText);

        &:hover,
        &:focus-visible {
          background: var(--uiBrandTint);
        }
      }

      &.accent {
        color: var(--uiInfoText);

        &:hover,
        &:focus-visible {
          background: var(--uiInfoTint);
        }
      }
    }
  }

  &[data-placement="bottom"] .menuButtonsRow .selActionBtn {
    .selTooltip {
      bottom: auto;
      top: calc(100% + 8px);
      transform: translate(-50%, -3px);
    }

    &:hover .selTooltip,
    &:focus-visible .selTooltip {
      transform: translate(-50%, 0);
    }
  }

  .customPromptRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: 0 var(--uiSpace4);

    .customInput {
      width: 240px;
      height: 28px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      outline: none;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

      // 与 textInput 一致：无描边，聚焦只换底板（D64）。
      &:focus {
        background: var(--uiInputFocusBg);
      }
    }

    .sendBtn,
    .cancelBtn {
      height: 26px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      font-size: var(--uiFontCaption);
      cursor: pointer;
    }

    .sendBtn {
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);

      &:disabled {
        opacity: 0.45;
        cursor: default;
      }
    }

    .cancelBtn {
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
    }
  }

  .editorQuoteBubble {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    min-width: 0;

    .quoteBubbleExcerpt {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
      cursor: text;

      .quoteExcerptBar {
        width: 2px;
        height: 15px;
        flex-shrink: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBorderControl);
      }

      .quoteExcerptText {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
        text-overflow: ellipsis;
        white-space: nowrap;
        user-select: none;
      }
    }

    .quoteBubbleInputRow {
      display: flex;
      align-items: flex-end;
      gap: var(--uiSpace8);
      min-width: 0;

      .quoteBubbleInput {
        flex: 1;
        min-width: 0;
        min-height: 24px;
        max-height: 84px;
        padding: 2px 0;
        border: 0;
        outline: none;
        resize: none;
        background: transparent;
        color: var(--uiTextPrimary);
        font: inherit;
        font-size: var(--uiFontControl);
        line-height: var(--uiLineControl);
        caret-color: var(--uiBrand);

        &::placeholder {
          color: var(--uiTextTertiary);
        }
      }

      .quoteCommitBtn {
        display: inline-flex;
        flex-shrink: 0;
        align-items: center;
        justify-content: center;
        width: 28px;
        height: 28px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        cursor: pointer;
        user-select: none;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &.hasReply {
          color: var(--uiTextPrimary);
        }

        &:hover {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }

        &:active {
          background: var(--uiFillStrong);
          transform: scale(0.94);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiTextPrimary);
        }
      }
    }
  }
}
</style>

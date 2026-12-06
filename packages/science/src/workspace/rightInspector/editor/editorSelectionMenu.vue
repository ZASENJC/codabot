<template>
  <teleport to="body">
    <transition name="sciToolbar">
      <div
        v-if="visible"
        ref="menuRef"
        class="editorSelectionMenu"
        role="toolbar"
        aria-label="文稿 AI 改写与圆桌挑刺"
        :data-placement="menuLayout.placement"
        :style="menuLayout.style"
        @pointerdown.stop
        @mousedown.stop>
        <transition name="sciPanel" mode="out-in">
          <div v-if="!customOpen" key="buttons" class="menuButtonsRow">
            <button type="button" class="selActionBtn primary" aria-label="润色改写" @mousedown.prevent @click="emitRewrite('polish')">
              <icon-sparkles :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">润色改写</span>
            </button>
            <button type="button" class="selActionBtn" aria-label="精简" @mousedown.prevent @click="emitRewrite('condense')">
              <icon-scissors :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">精简</span>
            </button>
            <button type="button" class="selActionBtn" aria-label="自定义改写" @mousedown.prevent @click="customOpen = true">
              <icon-wand :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">自定义改写</span>
            </button>
            <button type="button" class="selActionBtn accent" aria-label="让圆桌挑刺" @mousedown.prevent @click="emitRoundtable">
              <icon-users-group :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">让圆桌挑刺</span>
            </button>
            <button type="button" class="selActionBtn" aria-label="引用提问" @mousedown.prevent @click="emit('quote')">
              <icon-quote :size="15" aria-hidden="true" />
              <span class="selTooltip" aria-hidden="true">引用提问</span>
            </button>
          </div>

          <form v-else key="custom" class="customPromptRow" @submit.prevent="submitCustom">
            <input
              ref="customInputRef"
              v-model="customInstruction"
              type="text"
              class="customInput"
              placeholder="输入改写要求（如：强化因果机制与数据口径）…"
              @keydown.esc.prevent="customOpen = false" />
            <button type="submit" class="sendBtn" :disabled="!customInstruction.trim()">提交</button>
            <button type="button" class="cancelBtn" @click="customOpen = false">取消</button>
          </form>
        </transition>
      </div>
    </transition>
  </teleport>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconQuote, IconScissors, IconSparkles, IconUsersGroup, IconWand } from "@tabler/icons-vue";
import { rewritePresetInstructions, type RewritePresetId } from "../../../quote";

const props = defineProps<{
  visible: boolean;
  rect: { left: number; top: number; width: number; bottom: number } | null;
}>();

const emit = defineEmits<{
  rewrite: [instruction: string];
  roundtableCritique: [];
  quote: [];
}>();

const menuRef = ref<HTMLElement>();
const customInputRef = ref<HTMLInputElement>();
const customOpen = ref(false);
const customInstruction = ref("");

watch(
  () => props.visible,
  val => {
    if (!val) {
      customOpen.value = false;
      customInstruction.value = "";
    }
  },
);

watch(customOpen, async open => {
  if (!open) return;
  await nextTick();
  customInputRef.value?.focus();
});

const menuLayout = computed(() => {
  if (!props.rect || typeof window === "undefined") {
    return { style: {}, placement: "top" as const };
  }
  const estWidth = customOpen.value ? 390 : 172;
  const centered = props.rect.left + props.rect.width / 2 - estWidth / 2;
  const left = Math.min(Math.max(8, centered), Math.max(8, window.innerWidth - estWidth - 8));
  const placeTop = props.rect.top > 56;
  const top = placeTop ? props.rect.top - 46 : Math.min(window.innerHeight - 52, props.rect.bottom + 8);
  return {
    style: { left: `${Math.round(left)}px`, top: `${Math.round(top)}px` },
    placement: placeTop ? ("top" as const) : ("bottom" as const),
  };
});

function emitRewrite(preset: Exclude<RewritePresetId, "custom">) {
  emit("rewrite", rewritePresetInstructions[preset]);
}

function submitCustom() {
  const text = customInstruction.value.trim();
  if (!text) return;
  emit("rewrite", text);
  customOpen.value = false;
  customInstruction.value = "";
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
        background: var(--uiTextPrimary);
        color: var(--uiBgCanvas);
        font-size: var(--uiFontCaption);
        line-height: 1.3;
        font-weight: 500;
        white-space: nowrap;
        pointer-events: none;
        opacity: 0;
        transform: translate(-50%, 3px);
        box-shadow: var(--uiShadowFloat);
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
}
</style>

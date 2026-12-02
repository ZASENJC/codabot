<template>
  <div class="composerDock">
    <!-- 圆桌席位配置条（仅圆桌模式展开） -->
    <seatConfigBar
      v-if="mode === 'roundtable'"
      v-model:seats="roundtableSeats"
      v-model:moderator="roundtableModerator"
      v-model:enablePeerReview="enablePeerReview"
      :disabled="streaming" />

    <!-- 运行中实时插话 / 收束后 @席位提示条 -->
    <div v-if="streaming" class="steerHintBar" role="status">
      <span class="pulseDot" aria-hidden="true" />
      <span class="steerBannerText">
        {{
          mode === "roundtable"
            ? "圆桌运行中：发送消息即全局插话，或 @席位名 定向插话"
            : "模型生成中：可随时输入追加指令或点击停止"
        }}
      </span>
      <div v-if="mode === 'roundtable'" class="quickMentionChips">
        <button
          v-for="seat in activeMentionSeats"
          :key="seat.seatId"
          type="button"
          class="quickMentionBtn"
          @click="insertSeatMention(seat.roleName)">
          @{{ seat.roleName }}
        </button>
      </div>
    </div>

    <div v-else-if="detectedTargetSeat" class="followUpBanner" role="status">
      <icon-at :size="14" aria-hidden="true" />
      <span>将仅唤醒「{{ detectedTargetSeat.roleName }}」针对最近圆桌单独续答</span>
    </div>

    <!-- 一体化悬浮输入岛（与 Coda Bot 保持同一视觉家族） -->
    <div class="inputShell">
      <div v-if="mentionMenuOpen && filteredMentionSeats.length" class="mentionAutocomplete" role="listbox" aria-label="选择要 @ 的圆桌席位">
        <button
          v-for="(seat, idx) in filteredMentionSeats"
          :key="seat.seatId"
          type="button"
          class="mentionCandidate"
          :class="{ active: idx === mentionHighlightIndex }"
          role="option"
          :aria-selected="idx === mentionHighlightIndex"
          @mouseenter="mentionHighlightIndex = idx"
          @mousedown.prevent="applyMentionCandidate(seat.roleName)">
          <span class="mentionRole">@{{ seat.roleName }}</span>
          <span class="mentionModel">{{ displayModelId(seat.modelId) }}</span>
        </button>
      </div>

      <textarea
        ref="textareaRef"
        v-model="draft"
        class="composerTextarea"
        rows="2"
        :placeholder="inputPlaceholder"
        aria-label="学术研讨消息输入框"
        @input="onTextInput"
        @keydown="onTextareaKeydown" />

      <div class="composerBottomActions">
        <div class="composerControls">
          <div class="modeSegmented" role="tablist" aria-label="研讨模式切换">
            <button
              type="button"
              class="modeTabBtn"
              role="tab"
              :aria-selected="mode === 'single'"
              :disabled="streaming"
              @click="mode = 'single'">
              单模型
            </button>
            <button
              type="button"
              class="modeTabBtn"
              role="tab"
              :aria-selected="mode === 'roundtable'"
              :disabled="streaming"
              @click="mode = 'roundtable'">
              圆桌
            </button>
          </div>

          <template v-if="mode === 'single'">
            <selectBox
              :modelValue="singleModelId"
              size="small"
              filterable
              class="singleModelSelect"
              placeholder="选择模型"
              ariaLabel="选择单模型对话模型"
              :disabled="streaming"
              @change="selectSingleModel(String($event))">
              <template #prefix>
                <modelIcon v-if="singleModelId" :model="singleModelId" :size="14" />
              </template>
              <selectOption
                v-for="m in availableModels"
                :key="m.id"
                :label="m.label"
                :value="m.id" />
            </selectBox>

            <div class="thinkingPills" role="radiogroup" aria-label="思考强度档位" title="思考强度档位">
              <button
                v-for="lvl in activeModelThinkingLevels"
                :key="lvl"
                type="button"
                class="thinkingPill"
                role="radio"
                :aria-checked="singleThinkingLevel === lvl"
                :disabled="streaming"
                @click="singleThinkingLevel = lvl">
                {{ thinkingLevelLabels[lvl] }}
              </button>
            </div>
          </template>

          <span v-if="pinnedCount > 0" class="pinnedNotice tabularNums">
            已附带 {{ pinnedCount }} 份参考
          </span>
        </div>

        <div class="sendButtons">
          <actionButton
            v-if="streaming"
            variant="danger"
            size="small"
            compactTouch
            aria-label="停止生成"
            @click="emit('stop')">
            <icon-player-stop-filled :size="13" aria-hidden="true" />
            <span>停止</span>
          </actionButton>

          <actionButton
            :variant="submitVariant"
            size="small"
            compactTouch
            :disabled="!canSend"
            @click="submit">
            <icon-arrow-up :size="14" aria-hidden="true" />
            <span>{{ streaming ? "插话" : detectedTargetSeat ? "续答" : mode === "roundtable" ? "发起圆桌" : "发送" }}</span>
          </actionButton>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconArrowUp, IconAt, IconPlayerStopFilled } from "@tabler/icons-vue";
import { displayModelId } from "@coda/contracts/customModel";
import { modelIcon } from "@coda/model-icons";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { RoundtableModeratorConfig, RoundtableSeatConfig } from "../../api";
import { useScienceHost } from "../../host";
import {
  pickDistinctModelsForPreset,
  resolveActiveThinkingLevel,
  resolveModelThinkingLevels,
  roundtablePresets,
  thinkingLevelLabels,
} from "../../presets";
import seatConfigBar from "./seatConfigBar.vue";

const {
  availableModels,
  defaultModelId,
  defaultThinkingLevel,
  components: { actionButton, selectBox, selectOption },
} = useScienceHost();

const props = defineProps<{
  streaming: boolean;
  pinnedCount: number;
  lastRoundtableSeats?: readonly { seatId: string; roleName: string; modelId: string }[];
  canFollowUpLastRound?: boolean;
}>();

const emit = defineEmits<{
  sendSingle: [payload: { prompt: string; modelId: string; thinkingLevel: ThinkingLevel }];
  sendRoundtable: [payload: {
    prompt: string;
    seats: RoundtableSeatConfig[];
    moderator: RoundtableModeratorConfig;
    enablePeerReview: boolean;
  }];
  steer: [payload: { content: string; targetSeatId?: string; targetSeatName?: string }];
  followUp: [payload: { prompt: string; targetSeatId: string; targetSeatName: string }];
  stop: [];
}>();

const mode = ref<"single" | "roundtable">("single");
const draft = ref("");
const textareaRef = ref<HTMLTextAreaElement>();

const singleModelId = ref("");
const singleThinkingLevel = ref<ThinkingLevel>("medium");

const initialPreset = pickDistinctModelsForPreset(
  roundtablePresets[0]!,
  availableModels.value,
  defaultModelId.value,
  defaultThinkingLevel.value,
);
const roundtableSeats = ref<RoundtableSeatConfig[]>(initialPreset.seats);
const roundtableModerator = ref<RoundtableModeratorConfig>(initialPreset.moderator);
const enablePeerReview = ref<boolean>(initialPreset.enablePeerReview);

const mentionMenuOpen = ref(false);
const mentionQuery = ref("");
const mentionHighlightIndex = ref(0);

const selectedSingleModel = computed(() => availableModels.value.find(item => item.id === singleModelId.value));
const activeModelThinkingLevels = computed(() => resolveModelThinkingLevels(selectedSingleModel.value));

watch(
  [availableModels, defaultModelId, defaultThinkingLevel],
  ([models, defId, defThinking]) => {
    if (!singleModelId.value || (models.length && !models.some(m => m.id === singleModelId.value))) {
      const nextId = (defId && models.some(m => m.id === defId) ? defId : models[0]?.id) ?? "";
      singleModelId.value = nextId;
    }
    singleThinkingLevel.value = resolveActiveThinkingLevel(selectedSingleModel.value, singleThinkingLevel.value, defThinking);

    if (models.length && roundtableSeats.value.every(s => !s.modelId || !models.some(m => m.id === s.modelId))) {
      const nextPreset = pickDistinctModelsForPreset(roundtablePresets[0]!, models, defId, defThinking);
      roundtableSeats.value = nextPreset.seats;
      roundtableModerator.value = nextPreset.moderator;
    }
  },
  { immediate: true },
);

function selectSingleModel(modelId: string) {
  singleModelId.value = modelId;
  singleThinkingLevel.value = resolveActiveThinkingLevel(
    availableModels.value.find(m => m.id === modelId),
    singleThinkingLevel.value,
    defaultThinkingLevel.value,
  );
}

const activeMentionSeats = computed(() => {
  if (props.lastRoundtableSeats?.length && (props.streaming || props.canFollowUpLastRound)) {
    return props.lastRoundtableSeats;
  }
  return roundtableSeats.value;
});

const filteredMentionSeats = computed(() => {
  const q = mentionQuery.value.trim().toLowerCase();
  return activeMentionSeats.value.filter(seat => !q || seat.roleName.toLowerCase().includes(q));
});

const detectedTargetSeat = computed(() => {
  if (props.streaming || !props.canFollowUpLastRound || !props.lastRoundtableSeats?.length) return null;
  const match = /^[@＠](\S+)/.exec(draft.value.trimStart());
  if (!match) return null;
  const name = match[1]!;
  return props.lastRoundtableSeats.find(s => s.roleName === name) ?? null;
});

const inputPlaceholder = computed(() => {
  if (props.streaming) {
    return mode.value === "roundtable"
      ? "输入追加条件（全局插话），或 @席位名 定向插话… (Enter 发送)"
      : "输入追加说明… (Enter 发送)";
  }
  if (mode.value === "roundtable") {
    return "输入研究问题发起 2–4 席位异构圆桌；收束后可输入 @席位名 定向追问… (Enter 发送，Shift+Enter 换行)";
  }
  return "输入学术问题、文献研读或绘图分析需求… (Enter 发送，Shift+Enter 换行)";
});

const canSend = computed(() => {
  const text = draft.value.trim();
  if (!text) return false;
  if (props.streaming) return true;
  if (detectedTargetSeat.value) return true;
  if (mode.value === "single") return Boolean(singleModelId.value);
  return roundtableSeats.value.length >= 2 && roundtableSeats.value.every(s => Boolean(s.modelId));
});

const submitVariant = computed<"ink" | "brand">(() =>
  !props.streaming && !detectedTargetSeat.value && mode.value === "roundtable" ? "brand" : "ink",
);

function detectInlineTargetSeat(text: string) {
  const match = /^[@＠](\S+)/.exec(text.trimStart());
  if (!match) return undefined;
  const name = match[1]!;
  return activeMentionSeats.value.find(s => s.roleName === name);
}

function updateMentionState() {
  const el = textareaRef.value;
  if (!el) {
    mentionMenuOpen.value = false;
    return;
  }
  const cursor = el.selectionStart ?? draft.value.length;
  const before = draft.value.slice(0, cursor);
  const match = /(?:^|\s)[@＠]([^\s@＠]*)$/.exec(before);
  if (match && (mode.value === "roundtable" || props.canFollowUpLastRound)) {
    mentionQuery.value = match[1] ?? "";
    mentionMenuOpen.value = true;
    mentionHighlightIndex.value = 0;
  } else {
    mentionMenuOpen.value = false;
  }
}

function onTextInput() {
  updateMentionState();
}

function applyMentionCandidate(roleName: string) {
  const el = textareaRef.value;
  const cursor = el?.selectionStart ?? draft.value.length;
  const before = draft.value.slice(0, cursor);
  const after = draft.value.slice(cursor);
  const replaced = before.replace(/([@＠])([^\s@＠]*)$/, `@${roleName} `);
  draft.value = `${replaced}${after}`;
  mentionMenuOpen.value = false;
  void nextTick(() => {
    if (!el) return;
    el.focus();
    el.setSelectionRange(replaced.length, replaced.length);
  });
}

function insertSeatMention(roleName: string) {
  const prefix = `@${roleName} `;
  const cleaned = draft.value.replace(/^[@＠]\S*\s*/, "");
  draft.value = `${prefix}${cleaned}`;
  mentionMenuOpen.value = false;
  void nextTick(() => textareaRef.value?.focus());
}

function onTextareaKeydown(event: KeyboardEvent) {
  if (event.isComposing) return;
  if (mentionMenuOpen.value && filteredMentionSeats.value.length) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      mentionHighlightIndex.value = (mentionHighlightIndex.value + 1) % filteredMentionSeats.value.length;
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      mentionHighlightIndex.value = (mentionHighlightIndex.value - 1 + filteredMentionSeats.value.length) % filteredMentionSeats.value.length;
      return;
    }
    if (event.key === "Enter" || event.key === "Tab") {
      event.preventDefault();
      const picked = filteredMentionSeats.value[mentionHighlightIndex.value];
      if (picked) applyMentionCandidate(picked.roleName);
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      mentionMenuOpen.value = false;
      return;
    }
  }
  if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault();
    submit();
  }
}

function submit() {
  if (!canSend.value) return;
  const prompt = draft.value.trim();
  draft.value = "";
  mentionMenuOpen.value = false;

  if (props.streaming) {
    const target = detectInlineTargetSeat(prompt);
    emit("steer", {
      content: prompt,
      targetSeatId: target?.seatId,
      targetSeatName: target?.roleName,
    });
    return;
  }

  if (detectedTargetSeat.value) {
    const target = detectedTargetSeat.value;
    const stripped = prompt.replace(/^[@＠]\S+\s*/, "").trim() || prompt;
    emit("followUp", {
      prompt: stripped,
      targetSeatId: target.seatId,
      targetSeatName: target.roleName,
    });
    return;
  }

  if (mode.value === "single") {
    emit("sendSingle", {
      prompt,
      modelId: singleModelId.value,
      thinkingLevel: singleThinkingLevel.value,
    });
    return;
  }

  emit("sendRoundtable", {
    prompt,
    seats: roundtableSeats.value.map(item => ({ ...item, roleName: item.roleName.trim() || item.seatId })),
    moderator: { ...roundtableModerator.value },
    enablePeerReview: enablePeerReview.value,
  });
}

defineExpose({
  fillSeatMention: insertSeatMention,
  focus: () => textareaRef.value?.focus(),
});
</script>

<style scoped lang="scss">
.composerDock {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  flex-shrink: 0;
  width: min(100%, 784px);
  margin: 0 auto;
  padding: var(--uiSpace4) var(--uiSpace12) var(--uiSpace4);
  box-sizing: border-box;

  @media (max-width: 640px) {
    padding-bottom: calc(var(--uiSpace12) + env(safe-area-inset-bottom));
  }

  .steerHintBar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiBgNode);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    .pulseDot {
      position: relative;
      flex-shrink: 0;
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrand);
      animation: composerPulseCore var(--uiDurationPulse) var(--uiEaseInOut) infinite;

      &::after {
        position: absolute;
        inset: -4px;
        border-radius: var(--uiRadiusFull);
        background: color-mix(in oklch, var(--uiBrand) 32%, transparent);
        animation: composerPulseHalo var(--uiDurationPulse) var(--uiEaseOutExpo) infinite;
        content: "";
      }
    }

    .steerBannerText {
      flex: 1 1 200px;
    }

    .quickMentionChips {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace4);

      .quickMentionBtn {
        height: 22px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        font-weight: 600;
        cursor: pointer;
        &:hover { background: var(--uiBrandTint); color: var(--uiBrandText); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiBrandText); }
      }
    }
  }

  .followUpBanner {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace4) var(--uiSpace12);
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrandTint);
    color: var(--uiBrandText);
    font-size: var(--uiFontLabel);
  }

  .inputShell {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace8);
    padding: var(--uiSpace12) var(--uiSpace12) var(--uiSpace10);
    border-radius: var(--uiRadiusLg);
    background: var(--uiMaterialGlass);
    -webkit-backdrop-filter: blur(20px) saturate(180%);
    backdrop-filter: blur(20px) saturate(180%);
    box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    &:focus-within {
      background: var(--uiGlassMenu);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
    }

    .mentionAutocomplete {
      position: absolute;
      left: 0;
      bottom: calc(100% + var(--uiSpace6));
      z-index: var(--uiZPopover);
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      min-width: 220px;
      max-width: 320px;
      padding: var(--uiSpace6);
      border-radius: var(--uiRadiusLg);
      background: var(--uiGlassMenu);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);

      .mentionCandidate {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
        height: 34px;
        padding: 0 var(--uiMenuItemPaddingX);
        border: 0;
        border-radius: var(--uiRadiusMd);
        background: transparent;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

        &.active { background: var(--uiFillDefault); }
        &:focus-visible { outline: none; background: var(--uiFillDefault); }

        .mentionRole { font-weight: 600; color: var(--uiBrandText); }
        .mentionModel { color: var(--uiTextTertiary); font-size: var(--uiFontCaption); }
      }
    }

    .composerTextarea {
      width: 100%;
      min-height: 44px;
      max-height: 180px;
      padding: 0 var(--uiSpace4);
      box-sizing: border-box;
      border: 0;
      outline: none;
      resize: vertical;
      background: transparent;
      color: var(--uiTextPrimary);
      font-family: inherit;
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
      caret-color: var(--uiBrand);

      &::placeholder { color: var(--uiTextTertiary); }
    }

    .composerBottomActions {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .composerControls {
        display: flex;
        flex-wrap: wrap;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;
        flex: 1 1 auto;

        .modeSegmented {
          display: inline-flex;
          gap: var(--uiSpace2);
          padding: var(--uiSpace2);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);

          .modeTabBtn {
            height: 24px;
            padding: 0 var(--uiSpace10);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            cursor: pointer;
            transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover:not(:disabled) { color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
            &:disabled { opacity: 0.4; cursor: not-allowed; }
            &[aria-selected="true"] {
              background: var(--uiBgElevated);
              box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
              color: var(--uiTextPrimary);
            }
          }
        }

        .singleModelSelect {
          width: clamp(136px, 22vw, 196px);
        }

        .thinkingPills {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace2);
          padding: var(--uiSpace2);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);

          .thinkingPill {
            height: 22px;
            padding: 0 var(--uiSpace6);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            font-weight: 500;
            cursor: pointer;
            transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
            &[aria-checked="true"] {
              background: var(--uiBrandTint);
              color: var(--uiBrandText);
              font-weight: 600;
            }
            &:disabled { opacity: 0.4; cursor: not-allowed; }
          }
        }

        .pinnedNotice {
          padding: var(--uiSpace2) var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          font-variant-numeric: tabular-nums;
        }
      }

      .sendButtons {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        flex-shrink: 0;
        margin-left: auto;
      }
    }
  }
}

@keyframes composerPulseCore {
  0%, 100% { transform: scale(0.9); opacity: 0.8; }
  50% { transform: scale(1.12); opacity: 1; }
}

@keyframes composerPulseHalo {
  0% { transform: scale(0.7); opacity: 0.55; }
  100% { transform: scale(2.1); opacity: 0; }
}

@media (prefers-reduced-motion: reduce) {
  .composerDock .steerHintBar .pulseDot,
  .composerDock .steerHintBar .pulseDot::after {
    animation: none;
  }
}
</style>

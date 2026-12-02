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
    <div ref="inputShellRef" class="inputShell">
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

      <!-- 模型选择浮层 -->
      <div
        v-if="activePopover === 'model' && mode === 'single'"
        class="pickerPopover modelPopoverPanel"
        role="dialog"
        aria-label="选择单模型对话模型">
        <div v-if="availableModels.length > 6" class="popoverSearchRow">
          <icon-search :size="13" aria-hidden="true" />
          <input
            ref="modelSearchRef"
            v-model="modelSearchQuery"
            type="search"
            class="popoverSearchInput"
            placeholder="搜索模型…"
            aria-label="搜索模型"
            autocomplete="off"
            spellcheck="false" />
          <button
            v-if="modelSearchQuery"
            type="button"
            class="popoverSearchClear"
            aria-label="清空搜索"
            @click="modelSearchQuery = ''">
            <icon-x :size="12" aria-hidden="true" />
          </button>
        </div>
        <div class="popoverList" role="listbox" aria-label="可用模型列表">
          <div v-if="!filteredModels.length" class="popoverEmpty">未找到匹配模型</div>
          <button
            v-for="m in filteredModels"
            :key="m.id"
            type="button"
            role="option"
            class="popoverOption"
            :class="{ active: m.id === singleModelId }"
            :aria-selected="m.id === singleModelId"
            @click="pickSingleModel(m.id)">
            <modelIcon :model="m.id" :size="15" />
            <span class="optionLabel">{{ m.label }}</span>
            <icon-check v-if="m.id === singleModelId" :size="14" class="optionCheck" aria-hidden="true" />
          </button>
        </div>
      </div>

      <!-- 思考强度选择浮层 -->
      <div
        v-if="activePopover === 'thinking' && mode === 'single'"
        class="pickerPopover thinkingPopoverPanel"
        role="listbox"
        aria-label="思考强度档位">
        <div class="popoverHeader">思考强度</div>
        <div class="popoverList">
          <button
            v-for="lvl in activeModelThinkingLevels"
            :key="lvl"
            type="button"
            role="option"
            class="popoverOption"
            :class="{ active: singleThinkingLevel === lvl }"
            :aria-selected="singleThinkingLevel === lvl"
            @click="pickThinkingLevel(lvl)">
            <span class="optionLabel">{{ thinkingLevelLabels[lvl] }}</span>
            <icon-check v-if="singleThinkingLevel === lvl" :size="14" class="optionCheck" aria-hidden="true" />
          </button>
        </div>
      </div>

      <div v-if="attachedQuote" class="quoteChip">
        <icon-quote :size="14" class="quoteChipIcon" aria-hidden="true" />
        <div class="quoteChipBody">
          <span class="quoteChipSource">
            引用{{ quoteSourceLabel(attachedQuote) }}{{ attachedQuote.truncated ? `（已截取前 ${maxQuoteChars} 字）` : "" }}
          </span>
          <span class="quoteChipText">{{ attachedQuote.text }}</span>
        </div>
        <button type="button" class="quoteChipRemove" aria-label="移除引用" title="移除引用" @click="attachedQuote = null">
          <icon-x :size="13" aria-hidden="true" />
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
            <button
              type="button"
              class="iconPickerBtn"
              :class="{ open: activePopover === 'model' }"
              :disabled="streaming"
              aria-haspopup="listbox"
              :aria-expanded="activePopover === 'model'"
              :aria-label="`当前模型：${selectedModelLabel}，点击切换模型`"
              :title="`模型：${selectedModelLabel}`"
              @click="togglePopover('model')">
              <modelIcon v-if="singleModelId" :model="singleModelId" :size="16" />
              <icon-sparkles v-else :size="15" aria-hidden="true" />
            </button>

            <button
              type="button"
              class="iconPickerBtn"
              :class="{ open: activePopover === 'thinking', active: singleThinkingLevel !== 'off' }"
              :disabled="streaming"
              aria-haspopup="listbox"
              :aria-expanded="activePopover === 'thinking'"
              :aria-label="`思考强度：${thinkingLevelLabels[singleThinkingLevel]}，点击切换思考强度`"
              :title="`思考强度：${thinkingLevelLabels[singleThinkingLevel]}`"
              @click="togglePopover('thinking')">
              <icon-atom :size="15" aria-hidden="true" />
            </button>
          </template>

          <span
            v-if="pinnedCount > 0"
            class="pinnedNotice"
            :title="`已附带 ${pinnedCount} 份参考`"
            :aria-label="`已附带 ${pinnedCount} 份参考`">
            <icon-pin :size="12" aria-hidden="true" />
            <span class="pinnedText">已附带 </span>
            <span class="tabularNums">{{ pinnedCount }}</span>
            <span class="pinnedText"> 份参考</span>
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
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import {
  IconArrowUp,
  IconAt,
  IconAtom,
  IconCheck,
  IconPin,
  IconPlayerStopFilled,
  IconQuote,
  IconSearch,
  IconSparkles,
  IconX,
} from "@tabler/icons-vue";
import { displayModelId } from "@coda/contracts/customModel";
import { modelIcon } from "@coda/model-icons";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { RoundtableModeratorConfig, RoundtableSeatConfig } from "../../api";
import { buildQuotedPrompt, maxQuoteChars, quoteSourceLabel, type ScienceQuote } from "../../quote";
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
  components: { actionButton },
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
const attachedQuote = ref<ScienceQuote | null>(null);
const inputShellRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const modelSearchRef = ref<HTMLInputElement>();

const singleModelId = ref("");
const singleThinkingLevel = ref<ThinkingLevel>("medium");
const activePopover = ref<"model" | "thinking" | null>(null);
const modelSearchQuery = ref("");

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
const selectedModelLabel = computed(
  () => selectedSingleModel.value?.label || (singleModelId.value ? displayModelId(singleModelId.value) : "选择模型"),
);
const activeModelThinkingLevels = computed(() => resolveModelThinkingLevels(selectedSingleModel.value));
const filteredModels = computed(() => {
  const q = modelSearchQuery.value.trim().toLowerCase();
  if (!q) return availableModels.value;
  return availableModels.value.filter(
    item => item.label.toLowerCase().includes(q) || item.id.toLowerCase().includes(q),
  );
});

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

watch([mode, () => props.streaming, mentionMenuOpen], ([nextMode, isStreaming, mentionOpen]) => {
  if (nextMode !== "single" || isStreaming || mentionOpen) {
    activePopover.value = null;
  }
});

function togglePopover(kind: "model" | "thinking") {
  if (props.streaming) return;
  if (activePopover.value === kind) {
    activePopover.value = null;
    return;
  }
  activePopover.value = kind;
  if (kind === "model") {
    modelSearchQuery.value = "";
    void nextTick(() => modelSearchRef.value?.focus());
  }
}

function selectSingleModel(modelId: string) {
  singleModelId.value = modelId;
  singleThinkingLevel.value = resolveActiveThinkingLevel(
    availableModels.value.find(m => m.id === modelId),
    singleThinkingLevel.value,
    defaultThinkingLevel.value,
  );
}

function pickSingleModel(modelId: string) {
  selectSingleModel(modelId);
  activePopover.value = null;
}

function pickThinkingLevel(level: ThinkingLevel) {
  singleThinkingLevel.value = level;
  activePopover.value = null;
}

function onDocumentPointerDown(event: PointerEvent) {
  if (!activePopover.value) return;
  const target = event.target as Node | null;
  if (target && inputShellRef.value?.contains(target)) return;
  activePopover.value = null;
}

function onDocumentKeydown(event: KeyboardEvent) {
  if (event.key === "Escape" && activePopover.value) {
    activePopover.value = null;
  }
}

onMounted(() => {
  document.addEventListener("pointerdown", onDocumentPointerDown);
  document.addEventListener("keydown", onDocumentKeydown);
});

onBeforeUnmount(() => {
  document.removeEventListener("pointerdown", onDocumentPointerDown);
  document.removeEventListener("keydown", onDocumentKeydown);
});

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
  const quote = attachedQuote.value;
  // 清空草稿前先取续答目标：detectedTargetSeat 依赖草稿，清空后会变成 null。
  const followUpTarget = detectedTargetSeat.value;
  draft.value = "";
  attachedQuote.value = null;
  mentionMenuOpen.value = false;

  if (props.streaming) {
    const target = detectInlineTargetSeat(prompt);
    emit("steer", {
      content: buildQuotedPrompt(prompt, quote),
      targetSeatId: target?.seatId,
      targetSeatName: target?.roleName,
    });
    return;
  }

  if (followUpTarget) {
    const stripped = prompt.replace(/^[@＠]\S+\s*/, "").trim() || prompt;
    emit("followUp", {
      prompt: buildQuotedPrompt(stripped, quote),
      targetSeatId: followUpTarget.seatId,
      targetSeatName: followUpTarget.roleName,
    });
    return;
  }

  if (mode.value === "single") {
    emit("sendSingle", {
      prompt: buildQuotedPrompt(prompt, quote),
      modelId: singleModelId.value,
      thinkingLevel: singleThinkingLevel.value,
    });
    return;
  }

  emit("sendRoundtable", {
    prompt: buildQuotedPrompt(prompt, quote),
    seats: roundtableSeats.value.map(item => ({ ...item, roleName: item.roleName.trim() || item.seatId })),
    moderator: { ...roundtableModerator.value },
    enablePeerReview: enablePeerReview.value,
  });
}

function attachQuote(quote: ScienceQuote, prefill?: string) {
  attachedQuote.value = quote;
  if (prefill && !draft.value.trim()) draft.value = prefill;
  void nextTick(() => {
    const el = textareaRef.value;
    if (!el) return;
    el.focus();
    el.setSelectionRange(draft.value.length, draft.value.length);
  });
}

// 解释、翻译固定走单模型立即发送；生成中或尚未选模型时退回挂到输入框，返回是否已发送。
function sendQuickQuote(quote: ScienceQuote, instruction: string): boolean {
  if (props.streaming || !singleModelId.value) {
    attachQuote(quote, instruction);
    return false;
  }
  emit("sendSingle", {
    prompt: buildQuotedPrompt(instruction, quote),
    modelId: singleModelId.value,
    thinkingLevel: singleThinkingLevel.value,
  });
  return true;
}

defineExpose({
  fillSeatMention: insertSeatMention,
  focus: () => textareaRef.value?.focus(),
  attachQuote,
  sendQuickQuote,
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

    .pickerPopover {
      position: absolute;
      bottom: calc(100% + var(--uiSpace6));
      z-index: var(--uiZPopover);
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      box-sizing: border-box;
      padding: var(--uiSpace6);
      border-radius: var(--uiRadiusLg);
      background: var(--uiGlassMenu);
      -webkit-backdrop-filter: blur(20px) saturate(180%);
      backdrop-filter: blur(20px) saturate(180%);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);

      &.modelPopoverPanel {
        left: 0;
        width: min(280px, 100%);
      }

      &.thinkingPopoverPanel {
        left: clamp(0px, 116px, calc(100% - 176px));
        width: min(176px, 100%);
      }

      .popoverHeader {
        padding: var(--uiSpace2) var(--uiSpace8);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 500;
      }

      .popoverSearchRow {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        height: 30px;
        padding: 0 var(--uiSpace8);
        border-radius: var(--uiRadiusMd);
        background: var(--uiFillSubtle);
        color: var(--uiTextTertiary);

        .popoverSearchInput {
          flex: 1;
          min-width: 0;
          border: 0;
          outline: none;
          background: transparent;
          color: var(--uiTextPrimary);
          font-family: inherit;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);

          &::placeholder { color: var(--uiTextTertiary); }
        }

        .popoverSearchClear {
          display: grid;
          place-items: center;
          width: 18px;
          height: 18px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;

          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
        }
      }

      .popoverList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace2);
        max-height: 240px;
        overflow-y: auto;
        overscroll-behavior: contain;

        .popoverEmpty {
          padding: var(--uiSpace12) var(--uiSpace8);
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          text-align: center;
        }

        .popoverOption {
          display: flex;
          align-items: center;
          gap: var(--uiSpace8);
          width: 100%;
          min-height: 32px;
          padding: var(--uiSpace4) var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusMd);
          background: transparent;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          text-align: left;
          cursor: pointer;
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          .optionLabel {
            flex: 1;
            min-width: 0;
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }

          .optionCheck {
            flex-shrink: 0;
            color: var(--uiBrandText);
          }

          &:hover { background: var(--uiFillSubtle); }
          &:focus-visible { outline: none; background: var(--uiFillDefault); }
          &.active {
            background: var(--uiBrandTint);
            color: var(--uiBrandText);
            font-weight: 500;
          }
        }
      }
    }

    .quoteChip {
      display: flex;
      align-items: flex-start;
      gap: var(--uiSpace8);
      padding: var(--uiSpace6) var(--uiSpace6) var(--uiSpace6) var(--uiSpace10);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .quoteChipIcon {
        flex-shrink: 0;
        margin-top: var(--uiSpace2);
        color: var(--uiBrandText);
      }

      .quoteChipBody {
        display: flex;
        flex: 1;
        flex-direction: column;
        gap: var(--uiSpace2);
        min-width: 0;
      }

      .quoteChipSource {
        overflow: hidden;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .quoteChipText {
        display: -webkit-box;
        overflow: hidden;
        color: var(--uiTextPrimary);
        font-family: var(--uiFontSerif);
        font-size: var(--uiFontBodySm);
        line-height: var(--uiLineBodySm);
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
        width: 24px;
        height: 24px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiBrandTintStrong);
          color: var(--uiTextPrimary);
        }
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
      container-type: inline-size;
      container-name: composerBottom;
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace6) var(--uiSpace8);

      .composerControls {
        display: flex;
        flex-wrap: nowrap;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;
        flex: 1 1 auto;

        .modeSegmented {
          display: inline-flex;
          flex-shrink: 0;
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
            white-space: nowrap;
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

        .iconPickerBtn {
          display: grid;
          place-items: center;
          flex-shrink: 0;
          width: 28px;
          height: 28px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationFast) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:active:not(:disabled) { transform: scale(0.94); }
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }

          &.active {
            background: var(--uiBrandTint);
            color: var(--uiBrandText);

            &:hover:not(:disabled) { background: var(--uiBrandTintStrong); color: var(--uiBrandText); }
          }

          &.open {
            background: var(--uiBrandTintStrong);
            color: var(--uiBrandText);
          }
        }

        .pinnedNotice {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;
          height: 24px;
          padding: 0 var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
          font-size: var(--uiFontCaption);
          line-height: 1;
          font-weight: 500;
          font-variant-numeric: tabular-nums;
          white-space: nowrap;
        }
      }

      .sendButtons {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        flex-shrink: 0;
        margin-left: auto;
      }

      @container composerBottom (max-width: 440px) {
        .composerControls .pinnedNotice {
          padding: 0 var(--uiSpace6);

          .pinnedText {
            display: none;
          }
        }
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

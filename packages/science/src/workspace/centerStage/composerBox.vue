<template>
  <div class="composerDock">
    <!-- 圆桌席位配置浮卡（圆桌模式且未收起、非流式时展示） -->
    <transition name="sciPanel">
      <seatConfigBar
        v-if="mode === 'roundtable' && roundtableConfigOpen && !streaming"
        v-model:seats="roundtableSeats"
        v-model:moderator="roundtableModerator"
        v-model:openingMode="openingMode"
        v-model:enablePeerReview="enablePeerReview"
        v-model:enableSynthesis="enableSynthesis"
        v-model:maxIterations="maxIterations"
        v-model:stopOnConsensus="stopOnConsensus"
        v-model:workflowInstructions="workflowInstructions"
        v-model:presetLabel="roundtablePresetLabel"
        v-model:appliedPresetId="roundtablePresetId"
        v-model:appliedSignature="roundtablePresetSignature"
        :disabled="streaming"
        @collapse="roundtableConfigOpen = false" />
    </transition>

    <!-- 对话思考/加载/工具/流式动画状态条或收束后 @席位续答提示条（位于输入框正上方） -->
    <transition name="sciPanel" mode="out-in">
      <div v-if="statusActive && $slots.status" key="status" class="statusBannerSlot">
        <slot name="status" />
      </div>

      <div v-else-if="detectedTargetSeat" key="followUp" class="followUpBanner" role="status">
        <icon-at :size="14" aria-hidden="true" />
        <span>将仅唤醒「{{ detectedTargetSeat.roleName }}」针对最近圆桌单独续答</span>
      </div>
    </transition>

    <!-- 一体化悬浮输入岛（与 Coda Bot 保持同一视觉家族）；回复中浮岛下方亮起光云（§9.4 G2） -->
    <div class="inputHalo" :class="{ glowLit: streaming }">
    <component :is="glowField" v-if="glowField" class="inputGlowField" :on="streaming" :live="streaming" />
    <div ref="inputShellRef" class="inputShell">
      <transition name="sciPopover">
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
            <span class="mentionModel">{{ modelLabeler.labelOf(seat.modelId) }}</span>
          </button>
        </div>
      </transition>

      <transition name="sciPanel">
        <div v-if="attachedQuotes.length" class="quotesTray" aria-label="已附带引用列表">
          <div v-if="attachedQuotes.length > 1" class="quotesTrayHeader">
            <span class="trayCount tabularNums">
              已引用 {{ attachedQuotes.length }} 条 · {{ commentedQuoteCount }}/{{ attachedQuotes.length }} 已填回复
            </span>
            <button type="button" class="trayClearBtn" @click="attachedQuotes = []">清空</button>
          </div>

          <transition-group name="sciListItem" tag="div" class="quotesTrayList">
            <div v-for="(q, idx) in attachedQuotes" :key="q.id || idx" class="quoteChip">
              <div class="quoteChipTop">
                <icon-quote v-if="attachedQuotes.length === 1" :size="14" class="quoteChipIcon" aria-hidden="true" />
                <span v-else class="quoteIndexBadge tabularNums">#{{ idx + 1 }}</span>
                <span class="quoteChipSource">
                  {{ quoteSourceLabel(q) }}{{ q.truncated ? `（已截取前 ${maxQuoteChars} 字）` : "" }}
                </span>
                <button
                  type="button"
                  class="quoteChipRemove"
                  :aria-label="`移除第 ${idx + 1} 条引用`"
                  title="移除此引用"
                  @click="removeQuote(idx)">
                  <icon-x :size="13" aria-hidden="true" />
                </button>
              </div>
              <span class="quoteChipText">{{ q.text }}</span>
              <div class="quoteCommentRow">
                <icon-corner-down-right :size="13" class="quoteCommentIcon" aria-hidden="true" />
                <textarea
                  :ref="el => setQuoteCommentInputRef(q.id, el)"
                  :value="q.comment ?? ''"
                  rows="1"
                  class="quoteCommentInput"
                  :placeholder="attachedQuotes.length > 1 ? `针对引用 #${idx + 1} 的回复…` : '针对此引用的回复…（Enter 发送，Shift+Enter 换行）'"
                  :aria-label="`引用 #${idx + 1} 的对应回复`"
                  @input="onQuoteCommentInput(idx, $event)"
                  @keydown="onQuoteCommentKeydown($event)" />
              </div>
            </div>
          </transition-group>
        </div>
      </transition>

      <textarea
        ref="textareaRef"
        v-model="draft"
        class="composerTextarea"
        rows="2"
        :placeholder="inputPlaceholder"
        aria-label="学术研讨消息输入框"
        @input="onTextInput"
        @keydown="onTextareaKeydown" />

      <div ref="composerBottomRef" class="composerBottomActions">
        <div class="composerControls">
          <div class="modeSegmented" role="tablist" aria-label="研讨模式切换">
            <span class="modeSlider" :class="{ roundtable: mode === 'roundtable' }" aria-hidden="true" />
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

          <div
            v-if="mode === 'single'"
            class="singleModelSlot"
            :class="{ isCompact: compactSingleModel }"
            :style="compactSingleModel ? { '--scienceModelPillW': `${compactSingleModelPillWidth}px` } : undefined">
            <modelPopover
              :modelValue="singleModelId"
              :reasoningEffort="singleThinkingLevel"
              :compact="compactSingleModel"
              hideEffortBadge
              :active="singleModelActive"
              :disabled="streaming"
              :fallback="singleModelFallback"
              @update:modelValue="onSinglePopoverModelChange"
              @update:reasoningEffort="onSinglePopoverReasoningChange"
              @picked="onSingleModelPicked" />
          </div>

          <button
            v-else
            type="button"
            class="roundtableTriggerBtn"
            :class="{ open: roundtableConfigOpen, warn: hasDuplicateRoundtableModels }"
            :disabled="streaming"
            :aria-expanded="roundtableConfigOpen"
            :title="hasDuplicateRoundtableModels ? '存在重复模型，点击展开调整圆桌席位' : '展开或收起圆桌席位配置'"
            @click="roundtableConfigOpen = !roundtableConfigOpen">
            <span class="triggerDots" aria-hidden="true">
              <span
                v-for="(seat, idx) in roundtableSeats"
                :key="seat.seatId"
                class="triggerDot"
                :style="{ background: `var(--uiNode${roundtableSeatColorIndex(idx)}Mid)` }" />
            </span>
            <span class="triggerLabel">{{ roundtablePresetLabel }}</span>
            <span class="triggerCount tabularNums">{{ roundtableTriggerSummary }}</span>
            <icon-alert-triangle v-if="hasDuplicateRoundtableModels" :size="12" class="triggerWarnIcon" aria-hidden="true" />
            <icon-chevron-down :size="13" class="triggerChevron" :class="{ open: roundtableConfigOpen }" aria-hidden="true" />
          </button>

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
          <thinkingSlider
            v-if="mode === 'single' && showSingleThinkingSlider"
            :modelValue="singleThinkingLevel"
            :levels="activeModelThinkingLevels"
            :allowDefault="false"
            :active="mode === 'single'"
            :disabled="streaming"
            @update:modelValue="onThinkingLevelChange" />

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
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, type ComponentPublicInstance } from "vue";
import {
  IconAlertTriangle,
  IconArrowUp,
  IconAt,
  IconChevronDown,
  IconCornerDownRight,
  IconPin,
  IconPlayerStopFilled,
  IconQuote,
  IconX,
} from "@tabler/icons-vue";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { RoundtableModeratorConfig, RoundtableOpeningMode, RoundtableSeatConfig } from "../../api";
import {
  buildQuotedPrompt,
  maxAttachedQuotes,
  maxQuoteChars,
  quoteDedupKey,
  quoteSourceLabel,
  type ScienceQuote,
} from "../../quote";
import { createModelLabeler } from "../../format";
import { useScienceHost, type ScienceModelOption } from "../../host";
import {
  loadCustomRoundtablePresets,
  loadLastRoundtablePresetId,
  pickDistinctModelsForPreset,
  resolveActiveThinkingLevel,
  resolveCustomRoundtablePreset,
  resolveModelThinkingLevels,
  roundtableConfigSignature,
  roundtablePresets,
  roundtableSeatColorIndex,
  visibleBuiltInRoundtablePresets,
} from "../../presets";
import seatConfigBar from "./seatConfigBar.vue";

const {
  availableModels,
  defaultModelId,
  defaultThinkingLevel,
  appMode,
  pane,
  toast,
  components: { actionButton, modelPopover, thinkingSlider, glowField },
} = useScienceHost();

const props = defineProps<{
  streaming: boolean;
  statusActive?: boolean;
  pinnedCount: number;
  lastRoundtableSeats?: readonly { seatId: string; roleName: string; modelId: string }[];
  canFollowUpLastRound?: boolean;
}>();

const emit = defineEmits<{
  sendSingle: [payload: { prompt: string; quotes?: ScienceQuote[]; modelId: string; thinkingLevel: ThinkingLevel }];
  sendRoundtable: [payload: {
    prompt: string;
    quotes?: ScienceQuote[];
    seats: RoundtableSeatConfig[];
    moderator: RoundtableModeratorConfig;
    openingMode: RoundtableOpeningMode;
    enablePeerReview: boolean;
    enableSynthesis: boolean;
    maxIterations: number;
    stopOnConsensus: boolean;
    workflowInstructions?: string;
  }];
  steer: [payload: { content: string; quotes?: ScienceQuote[]; targetSeatId?: string; targetSeatName?: string }];
  followUp: [payload: { prompt: string; quotes?: ScienceQuote[]; targetSeatId: string; targetSeatName: string }];
  stop: [];
}>();

const mode = ref<"single" | "roundtable">("single");
const draft = ref("");
const attachedQuotes = ref<ScienceQuote[]>([]);
const quoteCommentInputs = new Map<string, HTMLTextAreaElement>();
const commentedQuoteCount = computed(() => attachedQuotes.value.filter(q => Boolean(q.comment?.trim())).length);
const hasQuoteComment = computed(() => attachedQuotes.value.some(q => Boolean(q.comment?.trim())));
const inputShellRef = ref<HTMLElement>();
const composerBottomRef = ref<HTMLElement>();
const composerBottomWidth = ref(0);
let composerBottomObserver: ResizeObserver | undefined;
const textareaRef = ref<HTMLTextAreaElement>();

const singleModelId = ref("");
const singleThinkingLevel = ref<ThinkingLevel>("medium");

const customRoundtableLabel = "自定义圆桌";

function resolveDefaultRoundtablePreset(
  models: readonly ScienceModelOption[],
  defId?: string,
  defThinking?: string,
  preferredId?: string,
) {
  const visibleBuiltIns = visibleBuiltInRoundtablePresets();
  const customList = loadCustomRoundtablePresets();
  const targetId = (preferredId ?? loadLastRoundtablePresetId()).trim();

  const wrapResolved = (
    id: string,
    label: string,
    resolved: {
      seats: RoundtableSeatConfig[];
      moderator: RoundtableModeratorConfig;
      openingMode: RoundtableOpeningMode;
      enablePeerReview: boolean;
      enableSynthesis: boolean;
      maxIterations: number;
      stopOnConsensus: boolean;
      workflowInstructions: string;
    },
    withSignature = true,
  ) => ({
    id,
    label,
    seats: resolved.seats,
    moderator: resolved.moderator,
    openingMode: resolved.openingMode,
    enablePeerReview: resolved.enablePeerReview,
    enableSynthesis: resolved.enableSynthesis,
    maxIterations: resolved.maxIterations,
    stopOnConsensus: resolved.stopOnConsensus,
    workflowInstructions: resolved.workflowInstructions,
    signature: withSignature
      ? roundtableConfigSignature(resolved.seats, resolved.moderator, {
        openingMode: resolved.openingMode,
        enablePeerReview: resolved.enablePeerReview,
        enableSynthesis: resolved.enableSynthesis,
        maxIterations: resolved.maxIterations,
        stopOnConsensus: resolved.stopOnConsensus,
        workflowInstructions: resolved.workflowInstructions,
      })
      : "",
  });

  if (targetId) {
    const matchedBuiltIn = visibleBuiltIns.find(item => item.id === targetId);
    if (matchedBuiltIn) {
      return wrapResolved(
        matchedBuiltIn.id,
        matchedBuiltIn.label,
        pickDistinctModelsForPreset(matchedBuiltIn, models, defId, defThinking),
      );
    }
    const matchedCustom = customList.find(item => item.id === targetId);
    if (matchedCustom) {
      return wrapResolved(
        matchedCustom.id,
        matchedCustom.label,
        resolveCustomRoundtablePreset(matchedCustom, models, defId, defThinking),
      );
    }
  }

  const firstBuiltIn = visibleBuiltIns[0];
  if (firstBuiltIn) {
    return wrapResolved(
      firstBuiltIn.id,
      firstBuiltIn.label,
      pickDistinctModelsForPreset(firstBuiltIn, models, defId, defThinking),
    );
  }
  const firstCustom = customList[0];
  if (firstCustom) {
    return wrapResolved(
      firstCustom.id,
      firstCustom.label,
      resolveCustomRoundtablePreset(firstCustom, models, defId, defThinking),
    );
  }
  return wrapResolved(
    "",
    customRoundtableLabel,
    pickDistinctModelsForPreset(roundtablePresets[0]!, models, defId, defThinking),
    false,
  );
}

const initialPreset = resolveDefaultRoundtablePreset(
  availableModels.value,
  defaultModelId.value,
  defaultThinkingLevel.value,
);
const roundtableSeats = ref<RoundtableSeatConfig[]>(initialPreset.seats);
const roundtableModerator = ref<RoundtableModeratorConfig>(initialPreset.moderator);
const openingMode = ref<RoundtableOpeningMode>(initialPreset.openingMode);
const enablePeerReview = ref<boolean>(initialPreset.enablePeerReview);
const enableSynthesis = ref<boolean>(initialPreset.enableSynthesis);
const maxIterations = ref<number>(initialPreset.maxIterations);
const stopOnConsensus = ref<boolean>(initialPreset.stopOnConsensus);
const workflowInstructions = ref<string>(initialPreset.workflowInstructions);
const roundtableConfigOpen = ref(true);
const roundtablePresetId = ref(initialPreset.id);
const roundtablePresetLabel = ref(initialPreset.label);
const roundtablePresetSignature = ref(initialPreset.signature);
const hasDuplicateRoundtableModels = computed(() => {
  const chosen = roundtableSeats.value.map(s => s.modelId).filter(Boolean);
  return chosen.length > 1 && new Set(chosen).size < chosen.length;
});
const roundtableTriggerSummary = computed(() => {
  const parts: string[] = [`${roundtableSeats.value.length}席`];
  if (maxIterations.value > 1) parts.push(`最多${maxIterations.value}轮`);
  if (openingMode.value === "sequential") parts.push("接力");
  if (!enableSynthesis.value) parts.push("无综合");
  return parts.join(" · ");
});

const mentionMenuOpen = ref(false);
const mentionQuery = ref("");
const mentionHighlightIndex = ref(0);

const selectedSingleModel = computed(() => availableModels.value.find(item => item.id === singleModelId.value));
const modelLabeler = computed(() => createModelLabeler(availableModels.value));
const activeModelThinkingLevels = computed(() => resolveModelThinkingLevels(selectedSingleModel.value));
const showSingleThinkingSlider = computed(() => {
  const levels = activeModelThinkingLevels.value;
  return levels.length > 0 && !(levels.length === 1 && levels[0] === "off");
});
// 只控制模型浮层是否保持打开：分屏时 Science 在屏上即可（不论是否活动分区）。
const singleModelActive = computed(() =>
  mode.value === "single" && !mentionMenuOpen.value && (pane?.isVisible() ?? (!appMode || appMode.value === "science")),
);
const singleModelFallback = computed(() =>
  defaultModelId.value
    ? { modelId: defaultModelId.value, thinkingLevel: String(defaultThinkingLevel.value ?? "") }
    : undefined,
);
// 窄宽自动把单模型选择器收成 28px 图标胶囊，保证底栏单行排布（与 Harness 一致）。
const compactSingleModel = computed(() => {
  if (composerBottomWidth.value <= 0) return false;
  const threshold = 340
    + (showSingleThinkingSlider.value ? 92 : 0)
    + (props.pinnedCount > 0 ? 92 : 0)
    + (props.streaming ? 68 : 0);
  return composerBottomWidth.value < threshold;
});
const compactSingleModelPillWidth = computed(() =>
  Math.max(140, Math.min(220, composerBottomWidth.value - 116)),
);

watch(
  [availableModels, defaultModelId, defaultThinkingLevel],
  ([models, defId, defThinking]) => {
    if (!singleModelId.value || (models.length && !models.some(m => m.id === singleModelId.value))) {
      const nextId = (defId && models.some(m => m.id === defId) ? defId : models[0]?.id) ?? "";
      singleModelId.value = nextId;
    }
    singleThinkingLevel.value = resolveActiveThinkingLevel(selectedSingleModel.value, singleThinkingLevel.value, defThinking);

    if (models.length && roundtableSeats.value.every(s => !s.modelId || !models.some(m => m.id === s.modelId))) {
      const nextPreset = resolveDefaultRoundtablePreset(
        models,
        defId,
        defThinking,
        roundtablePresetId.value || loadLastRoundtablePresetId(),
      );
      roundtableSeats.value = nextPreset.seats;
      roundtableModerator.value = nextPreset.moderator;
      openingMode.value = nextPreset.openingMode;
      enablePeerReview.value = nextPreset.enablePeerReview;
      enableSynthesis.value = nextPreset.enableSynthesis;
      maxIterations.value = nextPreset.maxIterations;
      stopOnConsensus.value = nextPreset.stopOnConsensus;
      workflowInstructions.value = nextPreset.workflowInstructions;
      roundtablePresetId.value = nextPreset.id;
      roundtablePresetLabel.value = nextPreset.label;
      roundtablePresetSignature.value = nextPreset.signature;
    }
  },
  { immediate: true },
);

function onSinglePopoverModelChange(value: unknown) {
  const nextId = typeof value === "string" ? value : "";
  if (!nextId) return;
  singleModelId.value = nextId;
  singleThinkingLevel.value = resolveActiveThinkingLevel(
    availableModels.value.find(m => m.id === nextId),
    singleThinkingLevel.value,
    defaultThinkingLevel.value,
  );
}

function onSinglePopoverReasoningChange(value: unknown) {
  const effort = typeof value === "string" ? value : "";
  singleThinkingLevel.value = resolveActiveThinkingLevel(
    selectedSingleModel.value,
    effort || undefined,
    defaultThinkingLevel.value,
  );
}

function onSingleModelPicked(pick: { modelId: string; thinkingLevel: string }) {
  if (pick.modelId) singleModelId.value = pick.modelId;
  singleThinkingLevel.value = resolveActiveThinkingLevel(
    availableModels.value.find(m => m.id === singleModelId.value),
    pick.thinkingLevel || undefined,
    defaultThinkingLevel.value,
  );
}

function onThinkingLevelChange(value: unknown) {
  if (typeof value === "string" && value) {
    singleThinkingLevel.value = value as ThinkingLevel;
  }
}

onMounted(() => {
  const el = composerBottomRef.value;
  if (!el) return;
  if (el.offsetWidth > 0) composerBottomWidth.value = el.offsetWidth;
  if (typeof ResizeObserver !== "undefined") {
    composerBottomObserver = new ResizeObserver(entries => {
      const width = Math.round(entries[0]?.contentRect.width ?? el.offsetWidth);
      if (width > 0) composerBottomWidth.value = width;
    });
    composerBottomObserver.observe(el);
  }
});

onBeforeUnmount(() => {
  composerBottomObserver?.disconnect();
  composerBottomObserver = undefined;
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
  if (attachedQuotes.value.length) {
    return props.streaming || mode.value === "roundtable" || props.canFollowUpLastRound
      ? "可选：补充对以上引用的整体说明或 @席位名…（各条引用均可在上方继续编辑）"
      : "可选：补充对以上引用的整体说明…（各条引用均可在上方继续编辑）";
  }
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

const roundtableReady = computed(() =>
  roundtableSeats.value.length >= 2
  && roundtableSeats.value.every(s => Boolean(s.modelId))
  && (!enableSynthesis.value || Boolean(roundtableModerator.value.modelId)),
);

const canSend = computed(() => {
  const hasContent = Boolean(draft.value.trim()) || hasQuoteComment.value;
  if (!hasContent) return false;
  if (props.streaming) return true;
  if (detectedTargetSeat.value) return true;
  if (mode.value === "single") return Boolean(singleModelId.value);
  return roundtableReady.value;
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

const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);

function onTextareaKeydown(event: KeyboardEvent) {
  if (event.isComposing || (isLinux && event.keyCode === 229)) return;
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

function setQuoteCommentInputRef(quoteId: string | undefined, el: Element | ComponentPublicInstance | null) {
  if (!quoteId) return;
  if (el instanceof HTMLTextAreaElement) {
    quoteCommentInputs.set(quoteId, el);
    resizeQuoteCommentInput(el);
  } else {
    quoteCommentInputs.delete(quoteId);
  }
}

function resizeQuoteCommentInput(el: HTMLTextAreaElement) {
  el.style.height = "auto";
  el.style.height = `${Math.min(el.scrollHeight, 84)}px`;
}

function onQuoteCommentInput(idx: number, event: Event) {
  const target = event.target as HTMLTextAreaElement | null;
  if (!target) return;
  const current = attachedQuotes.value[idx];
  if (!current) return;
  current.comment = target.value;
  resizeQuoteCommentInput(target);
}

function onQuoteCommentKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    event.preventDefault();
    submit();
  }
}

watch(
  () => attachedQuotes.value.map(item => `${item.id ?? ""}\0${item.comment ?? ""}`),
  () => {
    void nextTick(() => {
      for (const el of quoteCommentInputs.values()) resizeQuoteCommentInput(el);
    });
  },
);

function focusQuoteComment(quoteId?: string) {
  void nextTick(() => {
    if (quoteId) {
      const el = quoteCommentInputs.get(quoteId);
      if (el) {
        resizeQuoteCommentInput(el);
        el.focus();
        el.setSelectionRange(el.value.length, el.value.length);
        return;
      }
    }
    const el = textareaRef.value;
    if (!el) return;
    el.focus();
    el.setSelectionRange(draft.value.length, draft.value.length);
  });
}

function removeQuote(idx: number) {
  const targetId = attachedQuotes.value[idx]?.id;
  if (targetId) quoteCommentInputs.delete(targetId);
  attachedQuotes.value = attachedQuotes.value.filter((_, i) => i !== idx);
}

function submit() {
  if (!canSend.value) return;
  const prompt = draft.value.trim();
  const quotes = attachedQuotes.value.map(item => ({
    ...item,
    comment: item.comment?.trim() || undefined,
  }));
  // 清空草稿前先取续答目标：detectedTargetSeat 依赖草稿，清空后会变成 null。
  const followUpTarget = detectedTargetSeat.value;
  draft.value = "";
  attachedQuotes.value = [];
  quoteCommentInputs.clear();
  mentionMenuOpen.value = false;

  if (props.streaming) {
    const target = detectInlineTargetSeat(prompt);
    const stripped = target ? prompt.replace(/^[@＠]\S+\s*/, "").trim() : prompt;
    let overallPrompt = prompt;
    if (quotes.length === 1 && !quotes[0]!.comment && stripped) {
      quotes[0]!.comment = stripped;
      overallPrompt = "";
    }
    const boundQuotes = quotes.length ? quotes : undefined;
    emit("steer", {
      content: buildQuotedPrompt(overallPrompt, quotes),
      quotes: boundQuotes,
      targetSeatId: target?.seatId,
      targetSeatName: target?.roleName,
    });
    return;
  }

  if (followUpTarget) {
    const stripped = prompt.replace(/^[@＠]\S+\s*/, "").trim();
    let overallPrompt = stripped;
    if (quotes.length === 1 && !quotes[0]!.comment && stripped) {
      quotes[0]!.comment = stripped;
      overallPrompt = "";
    }
    const boundQuotes = quotes.length ? quotes : undefined;
    emit("followUp", {
      prompt: buildQuotedPrompt(overallPrompt, quotes),
      quotes: boundQuotes,
      targetSeatId: followUpTarget.seatId,
      targetSeatName: followUpTarget.roleName,
    });
    return;
  }

  let overallPrompt = prompt;
  if (quotes.length === 1 && !quotes[0]!.comment && prompt) {
    quotes[0]!.comment = prompt;
    overallPrompt = "";
  }
  const boundQuotes = quotes.length ? quotes : undefined;

  if (mode.value === "single") {
    emit("sendSingle", {
      prompt: buildQuotedPrompt(overallPrompt, quotes),
      quotes: boundQuotes,
      modelId: singleModelId.value,
      thinkingLevel: singleThinkingLevel.value,
    });
    return;
  }

  emit("sendRoundtable", {
    prompt: buildQuotedPrompt(overallPrompt, quotes),
    quotes: boundQuotes,
    seats: roundtableSeats.value.map(item => ({ ...item, roleName: item.roleName.trim() || item.seatId })),
    moderator: { ...roundtableModerator.value },
    openingMode: openingMode.value,
    enablePeerReview: enablePeerReview.value,
    enableSynthesis: enableSynthesis.value,
    maxIterations: maxIterations.value,
    stopOnConsensus: stopOnConsensus.value,
    workflowInstructions: workflowInstructions.value.trim() || undefined,
  });
}

function attachQuote(quote: ScienceQuote, prefill?: string, options?: { focus?: boolean }): "added" | "updated" | "duplicate" | "limit" {
  const key = quoteDedupKey(quote);
  const incomingComment = quote.comment?.trim() || prefill?.trim() || "";
  const shouldFocus = options?.focus !== false;
  const exactExisting = attachedQuotes.value.find(
    item => quoteDedupKey(item) === key && (item.comment?.trim() || "") === incomingComment,
  );
  if (exactExisting) {
    toast.info("该片段已在引用列表中");
    if (shouldFocus) focusQuoteComment(exactExisting.id);
    return "duplicate";
  }
  const emptyExisting = incomingComment
    ? attachedQuotes.value.find(item => quoteDedupKey(item) === key && !item.comment?.trim())
    : undefined;
  if (emptyExisting) {
    emptyExisting.comment = incomingComment;
    toast.info("已更新该引用的回复");
    if (shouldFocus) focusQuoteComment(emptyExisting.id);
    return "updated";
  }
  if (attachedQuotes.value.length >= maxAttachedQuotes) {
    toast.info(`单次最多附带 ${maxAttachedQuotes} 条引用`);
    return "limit";
  }
  const id = quote.id ?? `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
  const normalized: ScienceQuote = {
    ...quote,
    id,
    comment: incomingComment || undefined,
  };
  attachedQuotes.value = [...attachedQuotes.value, normalized];
  if (shouldFocus) focusQuoteComment(id);
  return "added";
}

// 解释、翻译固定走单模型立即发送；生成中或尚未选模型时退回挂到输入框，返回是否已发送。
function sendQuickQuote(quote: ScienceQuote, instruction: string): boolean {
  const normalized: ScienceQuote = {
    ...quote,
    id: quote.id ?? `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
    comment: instruction,
  };
  if (props.streaming || !singleModelId.value) {
    attachQuote(normalized, instruction);
    return false;
  }
  emit("sendSingle", {
    prompt: buildQuotedPrompt("", [normalized]),
    quotes: [normalized],
    modelId: singleModelId.value,
    thinkingLevel: singleThinkingLevel.value,
  });
  return true;
}

function sendQuickSingle(prompt: string): boolean {
  if (props.streaming || !singleModelId.value) {
    mode.value = "single";
    draft.value = prompt;
    void nextTick(() => textareaRef.value?.focus());
    return false;
  }
  emit("sendSingle", {
    prompt,
    modelId: singleModelId.value,
    thinkingLevel: singleThinkingLevel.value,
  });
  return true;
}

function sendQuickRoundtable(prompt: string): boolean {
  if (props.streaming || !roundtableReady.value) {
    mode.value = "roundtable";
    draft.value = prompt;
    void nextTick(() => textareaRef.value?.focus());
    return false;
  }
  emit("sendRoundtable", {
    prompt,
    seats: roundtableSeats.value.map(item => ({ ...item, roleName: item.roleName.trim() || item.seatId })),
    moderator: { ...roundtableModerator.value },
    openingMode: openingMode.value,
    enablePeerReview: enablePeerReview.value,
    enableSynthesis: enableSynthesis.value,
    maxIterations: maxIterations.value,
    stopOnConsensus: stopOnConsensus.value,
    workflowInstructions: workflowInstructions.value.trim() || undefined,
  });
  return true;
}

defineExpose({
  fillSeatMention: insertSeatMention,
  focus: () => textareaRef.value?.focus(),
  attachQuote,
  sendQuickQuote,
  sendQuickSingle,
  sendQuickRoundtable,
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
  padding: var(--uiSpace4) var(--uiSpace12) var(--uiSpace16);
  box-sizing: border-box;

  // 不分屏时按视口，分屏时按所在分区宽度（docs/moduleSplitDesign.md §4.3）。
  @media (max-width: 640px) {
    :where(:root:not(.moduleSplit)) & { padding-bottom: calc(var(--uiSpace12) + env(safe-area-inset-bottom)); }
  }
  @container codaPane (max-width: 640px) {
    padding-bottom: calc(var(--uiSpace12) + env(safe-area-inset-bottom));
  }

  .statusBannerSlot {
    min-width: 0;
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

  // 光云藏在浮岛卡片下方；亮起时卡片换成不透明叠加的 fillSubtle 底并卸下 Float 阴影，由光托起且在 bgSurface 中栏底板上保持轮廓清晰。
  .inputHalo {
    position: relative;
    isolation: isolate;
    border-radius: var(--uiRadiusLg);

    > .inputGlowField {
      z-index: 0;
    }

    > .inputShell {
      z-index: 1;
    }

    &.glowLit > .inputShell {
      background: linear-gradient(var(--uiFillSubtle), var(--uiFillSubtle)), var(--uiBgSurface);
      box-shadow: none;
    }

    @media (prefers-reduced-transparency: reduce), (forced-colors: active) {
      &.glowLit > .inputShell {
        background: var(--uiMaterialGlass);
        box-shadow: var(--uiShadowFloat);
      }
    }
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
    box-shadow: var(--uiShadowFloat);
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    &:focus-within {
      background: var(--uiGlassMenu);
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
      box-shadow: var(--uiShadowFloat);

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

    .quotesTray {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);

      .quotesTrayHeader {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: 0 var(--uiSpace4);
        font-size: var(--uiFontCaption);
        color: var(--uiTextSecondary);

        .trayCount { font-weight: 500; }

        .trayClearBtn {
          padding: 0 var(--uiSpace6);
          height: 20px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
          cursor: pointer;

          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
        }
      }

      .quotesTrayList {
        display: flex;
        flex-direction: column;
        gap: var(--uiSpace6);
        max-height: 260px;
        overflow-y: auto;
      }
    }

    .quoteChip {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace8) var(--uiSpace8) var(--uiSpace8) var(--uiSpace10);
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);

      .quoteChipTop {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);
        min-width: 0;
      }

      .quoteChipIcon {
        flex-shrink: 0;
        color: var(--uiBrandText);
      }

      .quoteIndexBadge {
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
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .quoteChipText {
        display: -webkit-box;
        overflow: hidden;
        padding-left: var(--uiSpace8);
        border-left: 2px solid var(--uiBorderControl);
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
        width: 22px;
        height: 22px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextTertiary);
        cursor: pointer;
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          color var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationInstant) var(--uiEaseStandard);

        &:hover {
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
        }

        &:active {
          transform: scale(0.92);
        }

        &:focus-visible {
          outline: none;
          background: var(--uiFocusPlate);
          color: var(--uiTextPrimary);
        }
      }

      .quoteCommentRow {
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

        .quoteCommentIcon {
          flex-shrink: 0;
          margin-top: 3px;
          color: var(--uiBrandText);
        }

        .quoteCommentInput {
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
          font-family: inherit;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
          caret-color: var(--uiBrand);

          &::placeholder {
            color: var(--uiTextTertiary);
          }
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
        min-width: min(100%, 160px);
        flex: 1 1 0;

        .modeSegmented {
          position: relative;
          display: inline-grid;
          grid-template-columns: repeat(2, minmax(0, 1fr));
          flex-shrink: 0;
          padding: var(--uiSpace2);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);

          .modeSlider {
            position: absolute;
            top: var(--uiSpace2);
            bottom: var(--uiSpace2);
            left: var(--uiSpace2);
            width: calc(50% - var(--uiSpace2));
            border-radius: var(--uiRadiusFull);
            background: var(--uiBgElevated);
            box-shadow: var(--uiShadowFloat);
            pointer-events: none;
            transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

            &.roundtable {
              transform: translateX(100%);
            }
          }

          .modeTabBtn {
            position: relative;
            z-index: 1;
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
            transition: color var(--uiDurationFast) var(--uiEaseStandard);

            &:hover:not(:disabled) { color: var(--uiTextPrimary); }
            &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
            &:disabled { opacity: 0.4; cursor: not-allowed; }
            &[aria-selected="true"] {
              color: var(--uiTextPrimary);
            }
          }
        }

        .singleModelSlot {
          flex: 1 1 0;
          min-width: 0;
          max-width: 196px;

          :deep(.modelPopover) {
            width: 100%;
            max-width: 196px;
            margin-right: 0;
          }

          &.isCompact {
            position: relative;
            z-index: 14;
            flex: 0 0 28px;
            width: 28px;
            height: 28px;
            max-width: 28px;

            :deep(.modelPopover.compact) {
              position: absolute;
              bottom: 0;
              left: 0;
              width: var(--scienceModelPillW, 200px);
              max-width: none;
              height: 28px;
              clip-path: inset(0 calc(100% - 28px) 0 0 round var(--uiRadiusFull));

              &:hover,
              &:focus-within,
              &.expanded {
                background: var(--uiBgElevated);
                box-shadow: none;
                clip-path: inset(0 0 0 0 round var(--uiRadiusFull));
              }

              .modelSelectInput .selectTrigger {
                gap: 6px;
                min-height: 28px;
                padding: 0 8px 0 6px;
              }
            }
          }
        }

        .roundtableTriggerBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;
          height: 28px;
          max-width: 300px;
          padding: 0 var(--uiSpace10);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          white-space: nowrap;
          cursor: pointer;
          user-select: none;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationFast) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:active:not(:disabled) { transform: scale(0.97); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
          &.open { background: var(--uiBrandTint); color: var(--uiBrandText); }
          &.warn:not(.open) { background: var(--uiWarningTint); color: var(--uiWarningText); }

          .triggerDots {
            display: inline-flex;
            align-items: center;
            gap: 3px;
            flex-shrink: 0;

            .triggerDot {
              width: 6px;
              height: 6px;
              border-radius: var(--uiRadiusFull);
            }
          }

          .triggerLabel {
            overflow: hidden;
            text-overflow: ellipsis;
          }

          .triggerCount {
            color: var(--uiTextTertiary);
            flex-shrink: 0;
          }

          &.open .triggerCount {
            color: inherit;
            opacity: 0.8;
          }

          .triggerWarnIcon {
            flex-shrink: 0;
            color: var(--uiWarningIcon);
          }

          .triggerChevron {
            flex-shrink: 0;
            transition: transform var(--uiDurationFast) var(--uiEaseStandard);
            &.open { transform: rotate(180deg); }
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
        .composerControls .roundtableTriggerBtn .triggerDots {
          display: none;
        }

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

html.macGlass .composerDock .inputHalo.glowLit > .inputShell {
  background: var(--uiGlassMenu);
  box-shadow: inset 0 0 0 0.5px var(--uiBorderSubtle);
}

@media (prefers-reduced-motion: reduce) {
  .composerDock .inputShell .composerBottomActions .composerControls .modeSegmented .modeSlider,
  .composerDock .inputShell .composerBottomActions .composerControls .roundtableTriggerBtn {
    transition: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  .composerDock {
    .quoteChipRemove,
    .quoteCommentRow {
      transition: none;
    }
  }
}
</style>

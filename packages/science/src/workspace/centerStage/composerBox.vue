<template>
  <div class="composerDock">
    <!-- 圆桌席位配置浮卡（圆桌模式且未收起、非流式时展示） -->
    <transition name="sciPanel">
      <seatConfigBar
        v-if="mode === 'roundtable' && roundtableConfigOpen && !streaming"
        v-model:seats="roundtableSeats"
        v-model:moderator="roundtableModerator"
        v-model:enablePeerReview="enablePeerReview"
        v-model:presetLabel="roundtablePresetLabel"
        :disabled="streaming"
        @collapse="roundtableConfigOpen = false" />
    </transition>

    <!-- 运行中实时插话 / 收束后 @席位提示条 -->
    <transition name="sciPanel" mode="out-in">
      <div v-if="streaming" key="steer" class="steerHintBar" role="status">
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

      <div v-else-if="detectedTargetSeat" key="followUp" class="followUpBanner" role="status">
        <icon-at :size="14" aria-hidden="true" />
        <span>将仅唤醒「{{ detectedTargetSeat.roleName }}」针对最近圆桌单独续答</span>
      </div>
    </transition>

    <!-- 一体化悬浮输入岛（与 Coda Bot 保持同一视觉家族） -->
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
            <span class="mentionModel">{{ displayModelId(seat.modelId) }}</span>
          </button>
        </div>
      </transition>

      <!-- 模型选择与思考强度浮层（Teleport 至 body 并按按钮精确锚定） -->
      <teleport to="body">
        <transition name="sciPopover" mode="out-in">
          <div
            v-if="activePopover === 'model' && mode === 'single'"
            key="model"
            ref="popoverRef"
            class="scienceComposerPopover modelPopoverPanel"
            :data-placement="popoverPlacement"
            role="dialog"
            aria-label="选择单模型对话模型"
            :style="popoverStyle">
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

          <div
            v-else-if="activePopover === 'thinking' && mode === 'single'"
            key="thinking"
            ref="popoverRef"
            class="scienceComposerPopover thinkingPopoverPanel"
            :data-placement="popoverPlacement"
            role="listbox"
            aria-label="思考强度档位"
            :style="popoverStyle">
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
        </transition>
      </teleport>

      <transition name="sciPanel">
        <div v-if="attachedQuotes.length" class="quotesTray" aria-label="已附带引用列表">
          <div v-if="attachedQuotes.length > 1" class="quotesTrayHeader">
            <span class="trayCount tabularNums">
              已附带 {{ attachedQuotes.length }} 条引用 · {{ commentedQuoteCount }}/{{ attachedQuotes.length }} 已填评论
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
                  :placeholder="attachedQuotes.length > 1 ? `针对引用 #${idx + 1} 的评论或问题…` : '针对此引用的评论或问题…（Enter 发送，Shift+Enter 换行）'"
                  :aria-label="`引用 #${idx + 1} 的对应评论`"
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

      <div class="composerBottomActions">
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

          <template v-if="mode === 'single'">
            <button
              ref="modelBtnRef"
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
              ref="thinkingBtnRef"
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
            <span class="triggerCount tabularNums">{{ roundtableSeats.length }}席</span>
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
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, type ComponentPublicInstance } from "vue";
import {
  IconAlertTriangle,
  IconArrowUp,
  IconAt,
  IconAtom,
  IconCheck,
  IconChevronDown,
  IconCornerDownRight,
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
import {
  buildQuotedPrompt,
  maxAttachedQuotes,
  maxQuoteChars,
  quoteDedupKey,
  quoteSourceLabel,
  type ScienceQuote,
} from "../../quote";
import { useScienceHost } from "../../host";
import {
  pickDistinctModelsForPreset,
  resolveActiveThinkingLevel,
  resolveModelThinkingLevels,
  roundtablePresets,
  roundtableSeatColorIndex,
  thinkingLevelLabels,
} from "../../presets";
import seatConfigBar from "./seatConfigBar.vue";

const {
  availableModels,
  defaultModelId,
  defaultThinkingLevel,
  toast,
  components: { actionButton },
} = useScienceHost();

const props = defineProps<{
  streaming: boolean;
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
    enablePeerReview: boolean;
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
const textareaRef = ref<HTMLTextAreaElement>();
const modelSearchRef = ref<HTMLInputElement>();
const modelBtnRef = ref<HTMLButtonElement>();
const thinkingBtnRef = ref<HTMLButtonElement>();
const popoverRef = ref<HTMLElement>();

const singleModelId = ref("");
const singleThinkingLevel = ref<ThinkingLevel>("medium");
const activePopover = ref<"model" | "thinking" | null>(null);
const popoverPlacement = ref<"top" | "bottom">("top");
const popoverStyle = ref<Record<string, string>>({});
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
const roundtableConfigOpen = ref(true);
const roundtablePresetLabel = ref(roundtablePresets[0]!.label);
const hasDuplicateRoundtableModels = computed(() => {
  const chosen = roundtableSeats.value.map(s => s.modelId).filter(Boolean);
  return chosen.length > 1 && new Set(chosen).size < chosen.length;
});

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

function updatePopoverPosition() {
  if (typeof window === "undefined" || !activePopover.value) return;
  const anchor = activePopover.value === "model" ? modelBtnRef.value : thinkingBtnRef.value;
  if (!anchor) return;
  const rect = anchor.getBoundingClientRect();
  const preferredWidth = activePopover.value === "model" ? 280 : 176;
  const width = Math.min(preferredWidth, window.innerWidth - 16);
  const left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
  const spaceAbove = rect.top - 16;
  const spaceBelow = window.innerHeight - rect.bottom - 16;
  const openBelow = spaceAbove < 140 && spaceBelow > spaceAbove;
  popoverPlacement.value = openBelow ? "bottom" : "top";

  const nextStyle: Record<string, string> = {
    position: "fixed",
    left: `${Math.round(left)}px`,
    width: `${Math.round(width)}px`,
  };
  if (openBelow) {
    nextStyle.top = `${Math.round(rect.bottom + 8)}px`;
    nextStyle.maxHeight = `${Math.min(320, Math.max(120, Math.floor(spaceBelow)))}px`;
  } else {
    nextStyle.bottom = `${Math.round(window.innerHeight - rect.top + 8)}px`;
    nextStyle.maxHeight = `${Math.min(320, Math.max(120, Math.floor(spaceAbove)))}px`;
  }
  popoverStyle.value = nextStyle;
}

watch(activePopover, (open, _, onCleanup) => {
  if (!open || typeof window === "undefined") return;
  const onViewportChange = () => updatePopoverPosition();
  window.addEventListener("resize", onViewportChange, { passive: true });
  window.addEventListener("scroll", onViewportChange, { capture: true, passive: true });
  onCleanup(() => {
    window.removeEventListener("resize", onViewportChange);
    window.removeEventListener("scroll", onViewportChange, true);
  });
});

function togglePopover(kind: "model" | "thinking") {
  if (props.streaming) return;
  if (activePopover.value === kind) {
    activePopover.value = null;
    return;
  }
  activePopover.value = kind;
  updatePopoverPosition();
  if (kind === "model") {
    modelSearchQuery.value = "";
  }
  void nextTick(() => {
    updatePopoverPosition();
    if (kind === "model") modelSearchRef.value?.focus();
  });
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
  if (
    target &&
    (popoverRef.value?.contains(target) ||
      modelBtnRef.value?.contains(target) ||
      thinkingBtnRef.value?.contains(target))
  ) {
    return;
  }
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
  if (attachedQuotes.value.length) {
    return props.streaming || mode.value === "roundtable" || props.canFollowUpLastRound
      ? "可选：补充对以上引用的整体说明或 @席位名…（各条引用均可在上方独立填写评论）"
      : "可选：补充对以上引用的整体提问…（各条引用均可在上方独立填写评论）";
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

const canSend = computed(() => {
  const hasContent = Boolean(draft.value.trim()) || hasQuoteComment.value;
  if (!hasContent) return false;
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

function setQuoteCommentInputRef(quoteId: string | undefined, el: Element | ComponentPublicInstance | null) {
  if (!quoteId) return;
  if (el instanceof HTMLTextAreaElement) {
    quoteCommentInputs.set(quoteId, el);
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
  if (event.isComposing) return;
  if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault();
    submit();
  }
}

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
    enablePeerReview: enablePeerReview.value,
  });
}

function attachQuote(quote: ScienceQuote, prefill?: string) {
  const key = quoteDedupKey(quote);
  const existing = attachedQuotes.value.find(item => quoteDedupKey(item) === key);
  if (!existing) {
    if (attachedQuotes.value.length >= maxAttachedQuotes) {
      toast.info(`单次最多附带 ${maxAttachedQuotes} 条引用`);
      return;
    }
    const id = quote.id ?? `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    const normalized: ScienceQuote = {
      ...quote,
      id,
      comment: quote.comment?.trim() || prefill || undefined,
    };
    attachedQuotes.value = [...attachedQuotes.value, normalized];
    focusQuoteComment(id);
    return;
  }
  if (prefill && !existing.comment?.trim()) {
    existing.comment = prefill;
  }
  toast.info("该片段已在引用列表中");
  focusQuoteComment(existing.id);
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
  const ready = roundtableSeats.value.length >= 2 && roundtableSeats.value.every(s => Boolean(s.modelId));
  if (props.streaming || !ready) {
    mode.value = "roundtable";
    draft.value = prompt;
    void nextTick(() => textareaRef.value?.focus());
    return false;
  }
  emit("sendRoundtable", {
    prompt,
    seats: roundtableSeats.value.map(item => ({ ...item, roleName: item.roleName.trim() || item.seatId })),
    moderator: { ...roundtableModerator.value },
    enablePeerReview: enablePeerReview.value,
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
        border-left: 2px solid var(--uiBrand);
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
          background: var(--uiBrandTintStrong);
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
        box-shadow: var(--uiSurfaceRim);
        transition:
          background-color var(--uiDurationFast) var(--uiEaseStandard),
          box-shadow var(--uiDurationFast) var(--uiEaseStandard);

        &:focus-within {
          background: var(--uiBgSurface);
          box-shadow: 0 0 0 1px var(--uiBrandTintStrong), var(--uiSurfaceRim);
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
        min-width: 0;
        flex: 1 1 auto;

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
            box-shadow: var(--uiSurfaceRim), var(--uiShadowFloat);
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
            &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiTextPrimary); }
            &:disabled { opacity: 0.4; cursor: not-allowed; }
            &[aria-selected="true"] {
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

        .roundtableTriggerBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace6);
          height: 28px;
          max-width: 240px;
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
          &:focus-visible { outline: none; background: var(--uiBrandTintStrong); color: var(--uiBrandText); }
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

  .composerDock .inputShell .composerBottomActions .composerControls .modeSegmented .modeSlider,
  .composerDock .inputShell .composerBottomActions .composerControls .roundtableTriggerBtn,
  .composerDock .inputShell .composerBottomActions .composerControls .iconPickerBtn {
    transition: none;
  }
}

.scienceComposerPopover {
  position: fixed;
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

  .popoverHeader {
    flex-shrink: 0;
    padding: var(--uiSpace2) var(--uiSpace8);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-weight: 500;
  }

  .popoverSearchRow {
    display: flex;
    flex-shrink: 0;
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
      caret-color: var(--uiBrand);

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
    flex: 1 1 auto;
    min-height: 0;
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

@media (prefers-reduced-motion: reduce) {
  .composerDock {
    .quoteChipRemove,
    .quoteCommentRow {
      transition: none;
    }
  }
}
</style>

<template>
  <div ref="rootRef" class="modelPopover" :class="{ compact, circle, expanded: modelOpen, isMobilePopover: isMobile }">
    <template v-if="isMobile">
      <button
        v-if="circle || compact"
        type="button"
        class="mobileModelCircleBtn"
        :class="{ isActive: mobileSheetOpen }"
        :disabled="disabled"
        :aria-label="selectedModelChoice ? `当前模型：${selectedModelChoice.label}，点击切换模型与思考强度` : (isOfflineModel ? '当前模型已下线，点击重新选择模型' : '选择模型')"
        :aria-expanded="mobileSheetOpen"
        @pointerdown.prevent
        @click="openMobileSheet">
        <modelIcon v-if="displayModelId" :model="displayModelId" :size="20" />
        <icon-sparkles v-else :size="20" aria-hidden="true" />
      </button>
      <button
        v-else
        type="button"
        class="mobileModelFieldBtn"
        :disabled="disabled"
        :aria-expanded="mobileSheetOpen"
        @click="openMobileSheet">
        <modelIcon v-if="displayModelId" :model="displayModelId" :size="18" />
        <icon-sparkles v-else :size="18" aria-hidden="true" />
        <span class="mobileModelFieldName">{{ selectedModelChoice?.label || (isOfflineModel ? "模型已下线，请重选" : "选择模型") }}</span>
        <span
          v-if="activeThinkingBadge"
          class="mobileModelEffortTag"
          :class="{ isExplicit: activeThinkingBadge.explicit }"
          :title="activeThinkingBadge.title">
          {{ activeThinkingBadge.label }}
        </span>
        <icon-chevron-down :size="16" aria-hidden="true" />
      </button>
      <teleport to="body">
        <transition name="mobileModelSheetFade">
          <div v-if="mobileSheetOpen" class="mobileModelSplitOverlay" :style="{ zIndex: mobileSheetZIndex }" @click.self="closeMobileSheet">
            <section class="mobileModelSplitPanel" :class="{ isEmpty: !modelGroups.length }" role="dialog" aria-modal="true" aria-label="选择模型与思考强度">
              <div class="mobileModelListPane" role="listbox" aria-label="模型列表">
                <div v-if="modelChoices.length" class="mobileModelSearchBar">
                  <icon-search :size="15" aria-hidden="true" />
                  <input
                    v-model="mobileSearchQuery"
                    type="search"
                    class="mobileModelSearchInput"
                    placeholder="搜索模型…"
                    aria-label="搜索模型"
                    autocomplete="off"
                    spellcheck="false" />
                  <button
                    v-if="mobileSearchQuery"
                    type="button"
                    class="mobileModelClearBtn"
                    aria-label="清空搜索"
                    @click="mobileSearchQuery = ''">
                    <icon-x :size="14" aria-hidden="true" />
                  </button>
                </div>
                <div v-if="!modelGroups.length" class="mobileModelEmpty">当前没有可用模型，可在「设置 → 账号」登录或在「模型供应商」添加</div>
                <template v-else-if="isMobileSearching">
                  <div v-if="!mobileRankedModels.length" class="mobileModelEmpty">没有匹配的模型</div>
                  <button
                    v-for="entry in mobileRankedModels"
                    :key="entry.model.id"
                    type="button"
                    role="option"
                    class="mobileModelItem"
                    :class="{ isSelected: effectiveSelectedId === entry.model.modelId }"
                    :aria-selected="effectiveSelectedId === entry.model.modelId"
                    @click="pickMobileModel(entry.model)">
                    <modelIcon :model="entry.model.id" :size="16" />
                    <span class="mobileModelItemName">
                      <template v-for="(part, partIndex) in highlightModelText(entry.model.label, mobileSearchQuery)" :key="partIndex">
                        <span :class="{ modelMatchMark: part.matched }">{{ part.text }}</span>
                      </template>
                    </span>
                    <span v-if="showGroupHint" class="modelGroupHint">{{ entry.groupLabel }}</span>
                    <span v-if="ratioLabels.get(entry.model.modelId)" class="mobileModelRatio" :aria-label="ratioLabels.get(entry.model.modelId)!.aria">
                      <s v-if="ratioLabels.get(entry.model.modelId)!.original" aria-hidden="true">{{ ratioLabels.get(entry.model.modelId)!.original }}</s>
                      <span :class="{ isDiscounted: ratioLabels.get(entry.model.modelId)!.original }" aria-hidden="true">{{ ratioLabels.get(entry.model.modelId)!.current }}</span>
                    </span>
                  </button>
                </template>
                <template v-else>
                  <div v-for="provider in modelGroups" :key="provider.id" class="mobileModelGroup">
                    <div class="mobileModelGroupTitle">{{ provider.label }}</div>
                    <button
                      v-for="model in provider.models"
                      :key="model.id"
                      type="button"
                      role="option"
                      class="mobileModelItem"
                      :class="{ isSelected: effectiveSelectedId === model.modelId }"
                      :aria-selected="effectiveSelectedId === model.modelId"
                      @click="pickMobileModel(model)">
                      <modelIcon :model="model.id" :size="16" />
                      <span class="mobileModelItemName">{{ model.label }}</span>
                      <span v-if="ratioLabels.get(model.modelId)" class="mobileModelRatio" :aria-label="ratioLabels.get(model.modelId)!.aria">
                        <s v-if="ratioLabels.get(model.modelId)!.original" aria-hidden="true">{{ ratioLabels.get(model.modelId)!.original }}</s>
                        <span :class="{ isDiscounted: ratioLabels.get(model.modelId)!.original }" aria-hidden="true">{{ ratioLabels.get(model.modelId)!.current }}</span>
                      </span>
                    </button>
                  </div>
                </template>
              </div>
              <aside v-if="modelGroups.length" class="mobileModelSidePane" aria-label="思考强度与上下文配置">
                <modelDetails v-if="hoveredDetail" :detail="hoveredDetail" :limits="limits" @reasoning="pickReasoning" @limit="pickLimit" />
                <div v-else class="mobileModelEmpty">在左侧点选模型</div>
              </aside>
            </section>
          </div>
        </transition>
      </teleport>
    </template>
    <template v-else>
      <div class="modelSelectHost" @keydown.capture="handleSelectKeydown">
        <selectBox
          ref="selectRef"
          :modelValue="selectedModelChoice?.modelId ?? selectedModel"
          class="modelSelectInput"
          filterable
          defaultFirstOption
          :filterMethod="handleFilter"
          fitInputWidth
          :disabled="disabled"
          :placeholder="modelOpen ? '搜索模型…' : (isOfflineModel ? '模型已下线，请重选' : '选择模型')"
          ariaLabel="选择模型"
          :noDataText="isSearching ? '没有匹配的模型' : '当前站点没有可用模型'"
          noMatchText="没有匹配的模型"
          placement="top-start"
          :popperClass="`codaModelSelectPopper ${popperId}`"
          :isInsidePopper="isInsideDetail"
          @update:modelValue="handleModelChange"
          @visibleChange="handleVisibleChange">
          <template #prefix>
            <modelIcon v-if="isSearching && topRankedModel" :model="topRankedModel.model.id" :size="compact ? 16 : 15" />
            <icon-search v-else-if="modelOpen" :size="compact ? 16 : 15" aria-hidden="true" />
            <modelIcon v-else-if="selectedModelChoice" :model="selectedModelChoice.modelId" :size="compact ? 16 : 15" />
            <icon-sparkles v-else-if="compact" :size="16" aria-hidden="true" />
          </template>
          <template #label="{ label }">
            <span class="modelSelectLabel">
              <span v-if="modelOpen">{{ "搜索模型…" }}</span>
              <span v-else class="modelLabelMain">
                <span class="modelLabelViewport"><span ref="selectedTextRef" class="modelScrollText">{{ isOfflineModel ? "模型已下线，请重选" : label }}</span></span>
                <span
                  v-if="activeThinkingBadge && !hideEffortBadge"
                  class="modelEffortBadge"
                  :class="{ isExplicit: activeThinkingBadge.explicit }"
                  :title="activeThinkingBadge.title">
                  {{ activeThinkingBadge.label }}
                </span>
              </span>
            </span>
          </template>
          <template v-if="isSearching">
            <selectOption
              v-for="entry in rankedModels"
              :key="entry.model.id"
              :label="entry.model.label"
              :value="entry.model.id">
              <div
                class="modelOptionRow"
                @mouseenter="showDetail(entry.model, $event)"
                @mouseleave="scheduleHideDetail">
                <modelIcon :model="entry.model.id" :size="16" />
                <span class="modelOptionName">
                  <span class="modelScrollText">
                    <template v-for="(part, partIndex) in highlightModelText(entry.model.label, searchQuery)" :key="partIndex">
                      <span :class="{ modelMatchMark: part.matched }">{{ part.text }}</span>
                    </template>
                  </span>
                </span>
                <span v-if="showGroupHint" class="modelGroupHint">{{ entry.groupLabel }}</span>
                <span v-if="ratioLabels.get(entry.model.modelId)" class="modelGroupRatio" :aria-label="ratioLabels.get(entry.model.modelId)!.aria">
                  <s v-if="ratioLabels.get(entry.model.modelId)!.original" aria-hidden="true">{{ ratioLabels.get(entry.model.modelId)!.original }}</s>
                  <span :class="{ isDiscounted: ratioLabels.get(entry.model.modelId)!.original }" aria-hidden="true">{{ ratioLabels.get(entry.model.modelId)!.current }}</span>
                </span>
              </div>
            </selectOption>
          </template>
          <template v-else>
            <selectGroup v-for="provider in modelGroups" :key="provider.id" :label="provider.label">
              <selectOption
                v-for="model in provider.models"
                :key="model.id"
                :label="model.label"
                :value="model.id">
                <div
                  class="modelOptionRow"
                  @mouseenter="showDetail(model, $event)"
                  @mouseleave="scheduleHideDetail">
                  <modelIcon :model="model.id" :size="16" />
                  <span class="modelOptionName">
                    <span class="modelScrollText">{{ model.label }}</span>
                  </span>
                  <span v-if="ratioLabels.get(model.modelId)" class="modelGroupRatio" :aria-label="ratioLabels.get(model.modelId)!.aria">
                    <s v-if="ratioLabels.get(model.modelId)!.original" aria-hidden="true">{{ ratioLabels.get(model.modelId)!.original }}</s>
                    <span :class="{ isDiscounted: ratioLabels.get(model.modelId)!.original }" aria-hidden="true">{{ ratioLabels.get(model.modelId)!.current }}</span>
                  </span>
                </div>
              </selectOption>
            </selectGroup>
          </template>
        </selectBox>
      </div>
      <!-- 侧边详情卡保留按模型预览与调节思考强度；对话栏右侧另有共享思考滑块，可传 hideEffortBadge 避免重复展示标签。 -->
      <!-- 侧边详情直接挂载到 body（避免被带 backdrop-filter 与 overflow-y 的 selectPopper 形成 fixed 包含块并裁切），通过 isInsidePopper 通知 selectBox 保持下拉展开。 -->
      <popoverPanel
        v-if="modelOpen && hoveredDetail && activeRowEl"
        v-model:visible="detailVisible"
        :virtualRef="activeRowEl"
        virtualTriggering
        trigger="manual"
        placement="left-start"
        :fallbackPlacements="['right-start', 'left-start']"
        :offset="14"
        :width="256"
        :popperStyle="{ padding: '0' }"
        :popperClass="`codaModelDetailPopover ${popperId}`"
        panelLabel="模型详情与思考强度">
        <div
          ref="detailPanelRef"
          class="modelDetailContent"
          @mouseenter="keepDetailOpen"
          @mouseleave="scheduleHideDetail"
          @pointerdown="pinDetail">
          <modelDetails :detail="hoveredDetail" :limits="limits" @reasoning="pickReasoning" @limit="pickLimit" />
        </div>
      </popoverPanel>
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, useId, watch } from "vue";
import { IconChevronDown, IconSearch, IconSparkles, IconX } from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import { modelThinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { buildModelPricingRows, readNodeModelId } from "@coda/nodes-scaffold/nodeAi";
import { aiModelGroups, ensureAiModelsLoaded, modelChoices, parseLegacyUuidModelId, resolveModelChoice, type ResolvedAiModel } from "@/stores/settings";
import { acquireOverlayZIndex, registerEscDismiss } from "@/lib/floating";
import { filterAndRankModels, highlightModelText, suggestModelCompletion } from "@/lib/modelSearch";
import { isMobile } from "@/lib/platform";
import { reasoningLabels, resolveThinkingBadge, supportsThinkingAdjustment } from "@/lib/thinkingLevel";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import selectBox, { type SelectValue } from "@/components/ui/selectBox.vue";
import selectGroup from "@/components/ui/selectGroup.vue";
import selectOption from "@/components/ui/selectOption.vue";
import modelDetails from "./modelDetails.vue";

const selectedModel = defineModel<string>({ default: "" });
const reasoningEffort = defineModel<string>("reasoningEffort", { default: "" });
// 本会话自选的上下文窗口与最大输出，未设置（undefined）即按模型上限；只有传 limits 的调用方在侧边详情里显示这两个滑动条。
const contextLimit = defineModel<number | undefined>("contextLimit");
const outputLimit = defineModel<number | undefined>("outputLimit");
// 主人亲手修改模型、思考强度或上限时发送完整快照；打开会话时的回填不算。
type ModelPick = { modelId: string; thinkingLevel: string; contextWindow?: number; maxOutputTokens?: number };
const emit = defineEmits<{ picked: [pick: ModelPick] }>();
// compact：平时只露出模型图标，指向或聚焦时向右展开显示当前模型，点击打开选择弹层。
// fallback：当前模型不可用时优先换成的模型与思考强度，不算主人亲手选。
const props = withDefaults(defineProps<{ active?: boolean; disabled?: boolean; compact?: boolean; circle?: boolean; limits?: boolean; hideEffortBadge?: boolean; fallback?: { modelId: string; thinkingLevel: string } }>(), { active: true, disabled: false, compact: false, circle: false, limits: false, hideEffortBadge: false, fallback: undefined });
// 侧边详情与下拉弹层用唯一类名配对，便于 isInsidePopper 判断弹层内交互。
const popperId = `codaModelPopper${useId().replace(/[^\w-]/g, "")}`;
const tokenStep = 1024;
const rootRef = ref<HTMLElement>();
const modelOpen = ref(false);
const selectRef = ref<InstanceType<typeof selectBox>>();
const selectedTextRef = ref<HTMLElement>();
const detailPanelRef = ref<HTMLElement>();
const reasoningHint = "思考越深，回答前想得越久，速度更慢、用量更多；默认按模型自身设置。";
const modelGroups = aiModelGroups;
const searchQuery = ref("");
const mobileSearchQuery = ref("");
const isSearching = computed(() => Boolean(searchQuery.value.trim()));
const isMobileSearching = computed(() => Boolean(mobileSearchQuery.value.trim()));
const rankedModels = computed(() => filterAndRankModels(modelGroups.value, searchQuery.value));
const mobileRankedModels = computed(() => filterAndRankModels(modelGroups.value, mobileSearchQuery.value));
const topRankedModel = computed(() => rankedModels.value[0]);
const showGroupHint = computed(() => modelGroups.value.length > 1);
const selectedModelChoice = computed(() => resolveModelChoice(readNodeModelId(selectedModel.value), modelChoices.value));
const effectiveSelectedId = computed(() => selectedModelChoice.value?.modelId || readNodeModelId(selectedModel.value));
const isOfflineModel = computed(() => {
  const current = readNodeModelId(selectedModel.value);
  return Boolean(current) && modelChoices.value.length > 0 && !selectedModelChoice.value;
});
const displayModelId = computed(() => selectedModelChoice.value?.modelId || (isOfflineModel.value ? "" : readNodeModelId(selectedModel.value)));
// 目录里给出档位（手动声明、上游或官方目录）用它，都没有时用通用档位。
const reasoningLevels = computed(() => selectedModelChoice.value ? modelThinkingLevels(selectedModelChoice.value.reasoningLevels) : []);
const activeThinkingBadge = computed(() =>
  selectedModelChoice.value ? resolveThinkingBadge(selectedModelChoice.value.reasoningLevels, reasoningEffort.value) : undefined,
);
// 只有 off 表示模型不支持思考，不给可选档位。
function levelOptions(levels: readonly ThinkingLevel[]) {
  if (!supportsThinkingAdjustment(levels)) return [];
  return [{ label: "默认", value: "" }, ...levels.map(value => ({ label: reasoningLabels[value], value }))];
}

const hoveredModel = ref<ResolvedAiModel>();
const detailVisible = ref(false);
const mobileSheetOpen = ref(false);
const mobileSheetZIndex = ref(2050);
let releaseMobileOverlay: (() => void) | undefined;
let releaseMobileEsc: (() => void) | undefined;
const activeRowEl = shallowRef<HTMLElement>();
let detailPinned = false;
let hideTimer: ReturnType<typeof setTimeout> | undefined;
let overflowFrame = 0;
let resizeObserver: ResizeObserver | undefined;

// 模型所属分组的倍率显示在列表行右侧，详情卡里不再重复；价格已按倍率算好。
// 分组打折时 SSO 另给折扣前倍率：原倍率划线在前、折后倍率在后。打折时按 6 位有效数字显示（折扣基点最细 0.01%，
// 两者必能区分、正值不会显示成 0），不用科学计数法。
const discountRatioFormat = new Intl.NumberFormat("en-US", { maximumSignificantDigits: 6, useGrouping: false });
function groupRatioLabel(model: ResolvedAiModel) {
  const ratio = model.pricing?.groupRatio;
  if (typeof ratio !== "number" || !Number.isFinite(ratio) || ratio <= 0) return undefined;
  const rawOriginal = model.pricing?.originalGroupRatio;
  const originalRatio = typeof rawOriginal === "number" && Number.isFinite(rawOriginal) && rawOriginal > ratio ? rawOriginal : undefined;
  const format = (value: number) => `${originalRatio === undefined ? Number(value.toFixed(2)) : discountRatioFormat.format(value)}x`;
  const current = format(ratio);
  const original = originalRatio === undefined ? "" : format(originalRatio);
  return { current, original, aria: original ? `分组倍率 ${current}，原倍率 ${original}` : `分组倍率 ${current}` };
}
const ratioLabels = computed(() => new Map(modelChoices.value.flatMap(model => {
  const label = groupRatioLabel(model);
  return label ? [[model.modelId, label] as const] : [];
})));


const hoveredDetail = computed(() => {
  const model = hoveredModel.value;
  if (!model) return undefined;
  const badges: string[] = [];
  if (model.streaming !== false) badges.push("流式输出");
  if (model.toolCalls) badges.push("工具调用");
  if (model.reasoningLevels?.some(level => level !== "off")) badges.push("深度思考");

  // 分类并进副标题；上下文与最大输出由下方的上限行显示，不再单独列一遍。
  const specs: { label: string; value: string }[] = [];
  const groupText = model.groups?.length ? model.groups.join("、") : model.group;
  if (groupText) specs.push({ label: "可用分组", value: groupText });

  const current = effectiveSelectedId.value === model.modelId;
  const sliders = [
    { key: "context" as const, label: "上下文", max: model.contextWindow, value: current ? contextLimit.value : undefined },
    { key: "output" as const, label: "最大输出", max: model.maxOutputTokens, value: current ? outputLimit.value : undefined },
  ].flatMap(({ max, value, ...slider }) => max ? [{ ...slider, max, min: Math.min(tokenStep, max), value: Math.min(value ?? max, max) }] : []);
  const protocol = model.protocol === "anthropic-messages"
    ? "Anthropic Compatible"
    : model.protocol === "google-generative-ai"
      ? "Google Gemini"
      : model.protocol === "openai-responses"
        ? "OpenAI Responses"
        : model.protocol === "openai-completions"
          ? "OpenAI Compatible"
          : "";
  const category = model.category || model.vendor || model.providerLabel;

  return {
    label: model.label,
    subtitle: [protocol, category].filter(Boolean).join(" · "),
    reasoningOptions: levelOptions(modelThinkingLevels(model.reasoningLevels)),
    // 指向的不是当前模型时，选它会回到默认档位，所以圆点落在“默认”。
    effort: current ? reasoningEffort.value : "",
    reasoningHint,
    sliders,
    badges,
    specs,
    pricingRows: buildModelPricingRows(model.pricing, { mergeLongContext: true, hideGroupRatio: true }),
  };
});

// 上下文与最大输出滑动条拖动中只改本地值，松手才通知父组件；Coda 每次通知都会保存一次，跟手通知会一格一个请求。
// 拖动途中详情被收起或组件卸载时补发最后一次，不丢已经拖出的值。
let pendingPick: ModelPick | undefined;

// 先从事件参数构造快照，再通知父组件；不能同步读回刚赋值的 defineModel。
function pickModel(modelId: string, changes: Partial<Omit<ModelPick, "modelId">> = {}, commit = true) {
  if (props.disabled) return;
  const current = effectiveSelectedId.value === modelId;
  const pick: ModelPick = {
    modelId,
    thinkingLevel: current ? reasoningEffort.value : "",
    contextWindow: current ? contextLimit.value : undefined,
    maxOutputTokens: current ? outputLimit.value : undefined,
    ...changes,
  };
  displaced = undefined;
  selectedModel.value = pick.modelId;
  reasoningEffort.value = pick.thinkingLevel;
  contextLimit.value = pick.contextWindow;
  outputLimit.value = pick.maxOutputTokens;
  if (!commit) {
    pendingPick = pick;
    return;
  }
  pendingPick = undefined;
  emit("picked", pick);
}

function flushPendingPick() {
  const pick = pendingPick;
  pendingPick = undefined;
  if (pick) emit("picked", pick);
}

function pickReasoning(value: string) {
  const model = hoveredModel.value;
  if (model) pickModel(model.modelId, { thinkingLevel: value });
}

// 拖到上限即恢复为未设置，以后模型上限变化时跟着变。
function pickLimit(key: "context" | "output", value: number | number[], commit: boolean) {
  const model = hoveredModel.value;
  if (typeof value !== "number" || !model) return;
  const max = key === "context" ? model.contextWindow : model.maxOutputTokens;
  const next = max && value < max ? value : undefined;
  pickModel(model.modelId, key === "context" ? { contextWindow: next } : { maxOutputTokens: next }, commit);
}

// 拖动滑动条时指针可能移出详情卡，松开或被系统中断前不收起。
function clearDetailPin() {
  detailPinned = false;
  window.removeEventListener("pointerup", unpinDetail);
  window.removeEventListener("pointercancel", unpinDetail);
}

function pinDetail() {
  clearDetailPin();
  detailPinned = true;
  keepDetailOpen();
  window.addEventListener("pointerup", unpinDetail, { once: true });
  window.addEventListener("pointercancel", unpinDetail, { once: true });
}

function unpinDetail(event: PointerEvent) {
  clearDetailPin();
  if (!detailPanelRef.value?.contains(event.target as Node)) scheduleHideDetail();
}

// 列表可能只是暂时不全（网关未就绪、登录未恢复）：记下被换掉的模型，它回到列表时换回，主人亲手选过就作废。
let displaced: { wanted: string; effort: string; shown: string } | undefined;

// 旧值 ["providerId","modelId"] 规范为模型 ID；不在当前列表里才替换，优先调用方给的 fallback，其次第一个模型。
// 绑定 v-model 时，defineModel 的写入只通知父组件，同一轮里读回的仍是旧值，所以先算出结果，只写一次。
function normalizeSelectedModel(items: readonly ResolvedAiModel[]) {
  const current = readNodeModelId(selectedModel.value);
  const resolved = (modelId: string) => resolveModelChoice(modelId, items);
  if (displaced?.shown === current && resolved(displaced.wanted)) {
    selectedModel.value = displaced.wanted;
    reasoningEffort.value = displaced.effort;
    displaced = undefined;
    return;
  }
  if (!items.length || resolved(current)) {
    if (current && current !== selectedModel.value) selectedModel.value = current;
    return;
  }
  // 旧版 `<modelId>@<UUID>` 在新列表中找不到主条目时保留原值并提示「模型已下线，请重选」，不擅自改写。
  if (current && parseLegacyUuidModelId(current)) {
    if (current !== selectedModel.value) selectedModel.value = current;
    return;
  }
  const fallbackChoice = props.fallback ? resolved(props.fallback.modelId) : undefined;
  const fallback = props.fallback && fallbackChoice ? { ...props.fallback, modelId: fallbackChoice.modelId } : undefined;
  const next = fallback?.modelId ?? items[0]!.modelId;
  const nextChoice = modelChoices.value.find(item => item.modelId === next);
  const nextLevels = nextChoice ? modelThinkingLevels(nextChoice.reasoningLevels) : [];
  const nextEffort = fallback?.thinkingLevel && nextLevels.includes(fallback.thinkingLevel as ThinkingLevel)
    ? fallback.thinkingLevel
    : "";
  const wanted = current || props.fallback?.modelId;
  displaced = wanted ? { wanted, effort: current ? reasoningEffort.value : props.fallback?.thinkingLevel ?? "", shown: next } : undefined;
  selectedModel.value = next;
  reasoningEffort.value = nextEffort;
  contextLimit.value = undefined;
  outputLimit.value = undefined;
}

function updateOverflowElement(textEl: HTMLElement | null | undefined) {
  if (!textEl) return;
  const viewportEl = textEl.parentElement;
  if (!viewportEl) return;
  const overflow = Math.ceil(textEl.scrollWidth - viewportEl.clientWidth);
  if (overflow > 2) {
    textEl.style.setProperty("--scrollDistance", `-${overflow}px`);
    textEl.style.setProperty("--scrollDuration", `${Math.max(3.5, Math.min(10, overflow / 16)).toFixed(2)}s`);
    textEl.classList.add("isOverflowing");
  } else {
    textEl.classList.remove("isOverflowing");
    textEl.style.removeProperty("--scrollDistance");
    textEl.style.removeProperty("--scrollDuration");
  }
}

function refreshOverflowAnimations() {
  cancelAnimationFrame(overflowFrame);
  overflowFrame = requestAnimationFrame(() => {
    updateOverflowElement(selectedTextRef.value);
    for (const element of document.querySelectorAll<HTMLElement>(".codaModelSelectPopper .modelScrollText")) {
      updateOverflowElement(element);
    }
  });
}

function cancelHideDetail() {
  if (hideTimer !== undefined) {
    clearTimeout(hideTimer);
    hideTimer = undefined;
  }
}

function keepDetailOpen() {
  cancelHideDetail();
  detailVisible.value = true;
}

function showDetail(model: ResolvedAiModel, event: MouseEvent) {
  cancelHideDetail();
  const target = event.currentTarget as HTMLElement | null;
  updateOverflowElement(target?.querySelector<HTMLElement>(".modelScrollText"));
  activeRowEl.value = target?.closest<HTMLElement>(".selectOption") ?? target ?? undefined;
  hoveredModel.value = model;
  detailVisible.value = true;
}

function releaseMobileSheetLayer() {
  releaseMobileEsc?.();
  releaseMobileEsc = undefined;
  releaseMobileOverlay?.();
  releaseMobileOverlay = undefined;
}

function openMobileSheet() {
  if (props.disabled) return;
  if (mobileSheetOpen.value) {
    closeMobileSheet();
    return;
  }
  if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  ensureAiModelsLoaded();
  hoveredModel.value = selectedModelChoice.value ?? modelChoices.value[0];
  releaseMobileSheetLayer();
  const acquired = acquireOverlayZIndex();
  mobileSheetZIndex.value = acquired.zIndex;
  releaseMobileOverlay = acquired.release;
  releaseMobileEsc = registerEscDismiss(closeMobileSheet);
  mobileSheetOpen.value = true;
  void nextTick(() => {
    document.querySelector<HTMLElement>(".mobileModelListPane .mobileModelItem.isSelected")?.scrollIntoView({ block: "nearest" });
  });
}

function closeMobileSheet() {
  flushPendingPick();
  mobileSheetOpen.value = false;
  mobileSearchQuery.value = "";
  releaseMobileSheetLayer();
}

function pickMobileModel(model: ResolvedAiModel) {
  hoveredModel.value = model;
  pickModel(model.modelId);
}

function handleFilter(query: string) {
  searchQuery.value = query;
  if (hoveredModel.value && query.trim() && !rankedModels.value.some(entry => entry.model.modelId === hoveredModel.value?.modelId)) {
    cancelHideDetail();
    detailVisible.value = false;
    hoveredModel.value = undefined;
    activeRowEl.value = undefined;
  }
  void nextTick(() => {
    if (activeRowEl.value && !activeRowEl.value.isConnected) {
      cancelHideDetail();
      detailVisible.value = false;
      activeRowEl.value = undefined;
    }
    selectRef.value?.updatePosition();
    refreshOverflowAnimations();
  });
}

function handleSelectKeydown(event: KeyboardEvent) {
  if (modelOpen.value && event.key === "Escape" && searchQuery.value) {
    handleFilter("");
    return;
  }
  if (!modelOpen.value || event.key !== "Tab" || event.shiftKey || event.isComposing) return;
  const completion = suggestModelCompletion(searchQuery.value, topRankedModel.value?.model);
  if (!completion) return;
  const target = event.target;
  if (!(target instanceof HTMLInputElement)) return;
  event.preventDefault();
  event.stopPropagation();
  target.value = `${searchQuery.value}${completion}`;
  target.dispatchEvent(new Event("input", { bubbles: true }));
}

function isInsideDetail(target: Node) {
  if (detailPanelRef.value?.contains(target)) return true;
  const element = target instanceof Element ? target : target.parentElement;
  return Boolean(element?.closest(`.codaModelDetailPopover.${popperId}`));
}

function scheduleHideDetail() {
  cancelHideDetail();
  if (detailPinned) return;
  hideTimer = setTimeout(() => {
    detailVisible.value = false;
  }, 140);
}

function handleModelChange(value: SelectValue) {
  const nextId = readNodeModelId(String(value));
  if (!nextId || nextId === readNodeModelId(selectedModel.value)) return;
  searchQuery.value = "";
  const sameEffective = effectiveSelectedId.value === nextId;
  pickModel(nextId, sameEffective ? {} : { thinkingLevel: "", contextWindow: undefined, maxOutputTokens: undefined });
  void nextTick(refreshOverflowAnimations);
}

// 选完后焦点会留在选择框；compact 下放开焦点，鼠标离开后才能收回图标。
async function releaseCompactFocus() {
  await nextTick();
  if (!props.compact || modelOpen.value) return;
  const focused = document.activeElement;
  if (focused instanceof HTMLElement && rootRef.value?.contains(focused)) focused.blur();
}

let initialDetailFrame = 0;

function showSelectedDetailOnOpen() {
  cancelAnimationFrame(initialDetailFrame);
  initialDetailFrame = requestAnimationFrame(() => {
    if (!modelOpen.value || hoveredModel.value || !selectedModelChoice.value) return;
    const selectedRow = document.querySelector<HTMLElement>(`.codaModelSelectPopper.${popperId} .selectOption.isSelected`);
    if (!selectedRow) return;
    activeRowEl.value = selectedRow;
    hoveredModel.value = selectedModelChoice.value;
    detailVisible.value = true;
  });
}

function handleVisibleChange(visible: boolean) {
  modelOpen.value = visible;
  if (!visible) {
    cancelAnimationFrame(initialDetailFrame);
    clearDetailPin();
    searchQuery.value = "";
    void releaseCompactFocus();
    cancelHideDetail();
    detailVisible.value = false;
    if (!mobileSheetOpen.value) hoveredModel.value = undefined;
    activeRowEl.value = undefined;
  } else {
    ensureAiModelsLoaded();
    void nextTick(() => {
      refreshOverflowAnimations();
      showSelectedDetailOnOpen();
    });
  }
}

watch([modelChoices, selectedModel], ([items]) => {
  normalizeSelectedModel(items);
  if (mobileSheetOpen.value) hoveredModel.value = selectedModelChoice.value ?? items[0];
  void nextTick(refreshOverflowAnimations);
}, { immediate: true });
// 换了模型或模型档位变化后，当前档位不在可选范围内就回到默认；上限超出模型上限时同样回到未设置。
watch([reasoningLevels, reasoningEffort], ([levels, effort]) => {
  if (levels.length && effort && !levels.includes(effort as ThinkingLevel)) reasoningEffort.value = "";
}, { immediate: true, flush: "post" });
watch([selectedModelChoice, contextLimit, outputLimit], ([model, context, output]) => {
  if (!model) return;
  if (context && model.contextWindow && context >= model.contextWindow) contextLimit.value = undefined;
  if (output && model.maxOutputTokens && output >= model.maxOutputTokens) outputLimit.value = undefined;
}, { immediate: true, flush: "post" });
watch(() => !props.active || props.disabled, close => {
  if (close) {
    closeMobileSheet();
    handleVisibleChange(false);
    selectRef.value?.blur();
  }
});

onMounted(() => {
  refreshOverflowAnimations();
  if (typeof ResizeObserver !== "undefined" && selectRef.value?.$el instanceof HTMLElement) {
    resizeObserver = new ResizeObserver(refreshOverflowAnimations);
    resizeObserver.observe(selectRef.value.$el);
  }
});

watch(detailVisible, visible => {
  if (!visible) flushPendingPick();
});

onBeforeUnmount(() => {
  releaseMobileSheetLayer();
  flushPendingPick();
  cancelHideDetail();
  cancelAnimationFrame(initialDetailFrame);
  clearDetailPin();
  cancelAnimationFrame(overflowFrame);
  resizeObserver?.disconnect();
});
</script>

<style lang="scss">
@keyframes modelNameAutoScroll {
  0%,
  18% {
    transform: translateX(0);
  }
  50%,
  68% {
    transform: translateX(var(--scrollDistance, 0px));
  }
  100% {
    transform: translateX(0);
  }
}

.modelPopover {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  width: 236px;
  min-width: 0;
  max-width: 100%;

  .modelSelectHost {
    flex: 1;
    width: 100%;
    min-width: 0;
    display: flex;
  }

  .modelSelectInput {
    flex: 1;
    width: 100%;
    min-width: 0;

    .selectTrigger {
      min-height: 28px;
      padding: 0 8px;
      gap: 6px;
      background: transparent;
      box-shadow: none;
      border-radius: var(--uiRadiusFull);

      &:hover:not(.isDisabled):not(.isOpen):not(.isFocused) {
        background: var(--uiFillSubtle);
      }

      &.isOpen:not(.isDisabled),
      &.isFocused:not(.isDisabled),
      &:focus-within:not(.isDisabled) {
        background: var(--uiBgElevated);
        box-shadow: none;
      }
    }

    .selectPrefix {
      flex-shrink: 0;
      color: var(--uiTextSecondary);
    }

    .selectValueArea {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      isolation: isolate;
    }

    .selectInput {
      width: 100%;
      min-width: 0;
      color: var(--uiTextPrimary);
    }

    .selectDisplay {
      overflow: hidden;
      text-overflow: clip;
      white-space: nowrap;

      .modelSelectLabel {
        display: block;
        width: 100%;
        min-width: 0;
        overflow: hidden;
        text-overflow: clip;
        white-space: nowrap;

        .modelLabelMain {
          display: flex;
          align-items: center;
          gap: var(--uiSpace4);
          width: 100%;
          min-width: 0;
        }

        .modelLabelViewport {
          flex: 1;
          min-width: 0;
          overflow: hidden;
        }

        .modelScrollText {
          display: inline-block;
          white-space: nowrap;

          &.isOverflowing {
            animation: modelNameAutoScroll var(--scrollDuration, 5s) ease-in-out infinite;
          }
        }

        .modelEffortBadge {
          flex-shrink: 0;
          padding: 0 5px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          line-height: 16px;
          font-weight: 500;
          white-space: nowrap;

          &.isExplicit {
            background: var(--uiBrandTint);
            color: var(--uiBrandText);
          }
        }
      }
    }
  }
}

// 整条始终按展开宽度排版并盖在输入区上，不挤动正在输入的文字；只用 clip-path 露出图标或整条，裁掉的部分也不响应指针。
.modelPopover.compact {
  position: absolute;
  bottom: 0;
  left: 0;
  width: min(244px, calc(100vw - 64px));
  max-width: none;
  height: 32px;
  border-radius: var(--uiRadiusFull);
  clip-path: inset(0 calc(100% - 32px) 0 0 round var(--uiRadiusFull));
  transition: clip-path var(--uiDurationBase) var(--uiEaseStandard), background-color var(--uiDurationBase) var(--uiEaseStandard);

  &:hover,
  &:focus-within,
  &.expanded {
    background: var(--uiBgElevated);
    box-shadow: none;
    clip-path: inset(0 0 0 0 round var(--uiRadiusFull));
  }

  .modelSelectInput .selectValueArea {
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
  }

  &:not(:hover):not(:focus-within):not(.expanded) .modelSelectInput .selectValueArea {
    opacity: 0;
    pointer-events: none;
  }

  .modelSelectInput .selectTrigger {
    gap: 8px;
    min-height: 32px;
    padding: 0 8px;
    background: transparent;
    box-shadow: none;

    &:hover:not(.isDisabled):not(.isOpen):not(.isFocused),
    &.isOpen:not(.isDisabled),
    &.isFocused:not(.isDisabled),
    &:focus-within:not(.isDisabled) {
      background: transparent;
      box-shadow: none;
    }
  }

  @media (prefers-reduced-motion: reduce) { transition: none; }
  @media (max-width: 640px) {
    height: 40px;
    clip-path: inset(0 calc(100% - 40px) 0 0 round var(--uiRadiusFull));
    .modelSelectInput .selectTrigger { min-height: 40px; padding-inline: 12px; }
  }
}

.formField .modelPopover {
  width: 100%;

  .modelSelectInput .selectTrigger {
    min-height: 32px;
    padding: 4px 12px;
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillDefault);
    box-shadow: none;

    &:hover:not(.isDisabled):not(.isOpen):not(.isFocused) {
      background: var(--uiFillStrong);
    }

    &.isOpen:not(.isDisabled),
    &.isFocused:not(.isDisabled),
    &:focus-within:not(.isDisabled) {
      background: var(--uiBgElevated);
      box-shadow: none;
    }
  }
}

.codaModelSelectPopper {
  .selectList {
    max-width: 100%;
  }

  .selectGroupTitle {
    display: block;
    height: 28px;
    padding-inline: var(--uiMenuItemPaddingX);
    font-size: var(--uiFontCaption);
    line-height: 28px;
    font-weight: 500;
    color: var(--uiTextTertiary);
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .selectOption {
    overflow: hidden;
    text-overflow: clip;

    .selectOptionContent {
      text-overflow: clip;
    }

    .modelOptionRow {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      width: 100%;
      min-width: 0;
      height: 100%;

      > svg,
      > .modelIcon {
        flex-shrink: 0;
      }

      .modelGroupRatio {
        flex-shrink: 0;
        display: inline-flex;
        align-items: baseline;
        gap: var(--uiSpace4);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-variant-numeric: tabular-nums;

        .isDiscounted {
          color: var(--uiSuccessText);
          font-weight: 500;
        }
      }

      .modelGroupHint {
        flex-shrink: 0;
        max-width: 76px;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }

      .modelOptionName {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        white-space: nowrap;
        text-overflow: clip;

        .modelScrollText {
          display: inline-block;
          white-space: nowrap;

          &.isOverflowing {
            animation: modelNameAutoScroll var(--scrollDuration, 5s) ease-in-out infinite;
          }
        }
      }
    }
  }
}

.modelMatchMark {
  color: var(--uiBrandText);
  font-weight: 600;
}

// 详情挂在 body 上跟随模型行定位，避免被带 backdrop-filter 与 overflow-y 的选择弹层裁切。
.codaModelDetailPopover {
  .modelDetailContent {
    max-height: calc(100dvh - 28px);
    padding: var(--uiSpace12) var(--uiSpace16);
    box-sizing: border-box;
    overflow-x: hidden;
    overflow-y: auto;
  }
}

.modelPopover.isMobilePopover {
  &:not(.circle):not(.compact) {
    display: flex;
    width: 100%;
  }

  &.circle,
  &.compact {
    position: relative;
    bottom: auto;
    left: auto;
    width: 44px;
    height: 44px;
    clip-path: none;
  }

  .mobileModelCircleBtn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    box-shadow: var(--uiShadowFloat);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);

    &.isActive { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }
    &:active:not(:disabled) { background: var(--uiFillDefault); transform: scale(0.92); transition-duration: var(--uiDurationInstant); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }

  .mobileModelFieldBtn {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    width: 100%;
    min-height: 40px;
    padding: var(--uiSpace6) var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontBody);
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

    .mobileModelFieldName {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      text-align: start;
    }

    .mobileModelEffortTag {
      flex-shrink: 0;
      padding: 0 var(--uiSpace6);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-weight: 500;

      &.isExplicit {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }
    }

    &:focus-visible { outline: none; background: var(--uiInputFocusBg); box-shadow: none; }
    &:active:not(:disabled) { background: var(--uiFillStrong); }
    &:disabled { opacity: 0.4; cursor: not-allowed; }
  }
}

.mobileModelSplitOverlay {
  position: fixed;
  top: var(--appTop);
  inset-inline: 0;
  height: var(--appHeight);
  z-index: var(--uiZPopover);
  display: flex;
  align-items: flex-end;
  justify-content: stretch;
  background: var(--uiScrim);
}

.mobileModelSplitPanel {
  position: relative;
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
  width: 100%;
  // 弹层占到接近状态栏下方，右侧思考强度、上下文滑块与价格不用再滚很久才看到。
  height: min(640px, calc(var(--appHeight) - max(64px, env(safe-area-inset-top) + 40px)));
  padding: 24px 0 env(safe-area-inset-bottom);
  border-radius: var(--uiRadiusLg) var(--uiRadiusLg) 0 0;
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowModal);
  overflow: hidden;

  &.isEmpty {
    grid-template-columns: minmax(0, 1fr);
    height: auto;
    min-height: 176px;
  }

  &::before {
    content: "";
    position: absolute;
    top: 8px;
    left: 50%;
    width: 36px;
    height: 4px;
    transform: translateX(-50%);
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillStrong);
    pointer-events: none;
  }

  .mobileModelListPane {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace2);
    height: 100%;
    min-height: 0;
    overflow-y: auto;
    padding: var(--uiSpace6);
    overscroll-behavior: contain;

    .mobileModelSearchBar {
      position: sticky;
      top: 0;
      z-index: 2;
      display: flex;
      align-items: center;
      gap: var(--uiSpace6);
      min-height: 36px;
      margin-bottom: var(--uiSpace4);
      padding: 0 var(--uiSpace12);
      border-radius: var(--uiRadiusControl);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);

      &:focus-within {
        background: var(--uiBgSurface);
        box-shadow: none;
      }

      > svg {
        flex-shrink: 0;
      }

      .mobileModelSearchInput {
        flex: 1;
        min-width: 0;
        height: 32px;
        padding: 0;
        border: 0;
        outline: none;
        background: transparent;
        color: var(--uiTextPrimary);
        font: inherit;
        font-size: max(16px, var(--uiFontBodySm));
        caret-color: var(--uiBrand);

        &::placeholder {
          color: var(--uiTextTertiary);
        }

        &::-webkit-search-cancel-button {
          display: none;
        }
      }

      .mobileModelClearBtn {
        flex-shrink: 0;
        display: inline-flex;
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

        &:hover,
        &:focus-visible {
          outline: none;
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
        }
      }
    }

    .mobileModelGroup {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);

      & + .mobileModelGroup {
        margin-top: var(--uiSpace6);
        padding-top: var(--uiSpace8);
        border-top: 1px solid var(--uiBorderSubtle);
      }

      .mobileModelGroupTitle {
        padding: var(--uiSpace4) var(--uiMenuItemPaddingX);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-weight: 500;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .mobileModelItem {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      width: 100%;
      min-height: 40px;
      padding: var(--uiSpace6) var(--uiMenuItemPaddingX);
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: transparent;
      color: var(--uiTextPrimary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      text-align: start;
      cursor: pointer;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationInstant) var(--uiEaseStandard);

      > svg, > .modelIcon { flex-shrink: 0; }

      .mobileModelItemName {
        flex: 1;
        min-width: 0;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .modelGroupHint {
        flex-shrink: 0;
        max-width: 68px;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
      }

      .mobileModelRatio {
        flex-shrink: 0;
        display: inline-flex;
        align-items: baseline;
        gap: var(--uiSpace4);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-variant-numeric: tabular-nums;

        .isDiscounted {
          color: var(--uiSuccessText);
          font-weight: 500;
        }
      }

      &.isSelected {
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
        font-weight: 600;
      }

      &:focus-visible { outline: none; background: var(--uiFillSubtle); }
      &:active { background: var(--uiFillDefault); transform: scale(0.98); }
    }
  }

  // 右栏较窄：标签与数值放不下时换行，滑块两端留出拇指半径，内容完整显示不被右边裁切。
  .mobileModelSidePane {
    height: 100%;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    padding: var(--uiSpace12) var(--uiSpace16) var(--uiSpace24) var(--uiSpace12);
    border-left: 1px solid var(--uiBorderSubtle);
    overscroll-behavior: contain;

    .modelDetailCard .modelDetailSection .modelDetailRow {
      flex-wrap: wrap;
      gap: 0 var(--uiSpace8);
      .detailLabel { flex-shrink: 1; min-width: 0; }
      .detailValue { margin-left: auto; }
    }
    .modelDetailCard .limitSlider .rangeSlider { padding-inline: 10px; }
  }

  .mobileModelEmpty {
    display: flex;
    align-items: center;
    justify-content: center;
    height: 100%;
    padding: var(--uiSpace16);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontBodySm);
    text-align: center;
  }
}

.mobileModelSheetFade-enter-active {
  transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
  .mobileModelSplitPanel { transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo); }
}

.mobileModelSheetFade-leave-active {
  transition: opacity var(--uiDurationSlow) var(--uiEaseOutExpo);
  .mobileModelSplitPanel { transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo); }
}

.mobileModelSheetFade-enter-from {
  opacity: 0;
  .mobileModelSplitPanel { transform: translate3d(0, 100%, 0); }
}

.mobileModelSheetFade-leave-to {
  opacity: 0;
  .mobileModelSplitPanel { transform: translate3d(0, 100%, 0); }
}

@media (prefers-reduced-motion: reduce) {
  .modelPopover .modelScrollText.isOverflowing,
  .codaModelSelectPopper .modelScrollText.isOverflowing { animation: none !important; }
}
</style>

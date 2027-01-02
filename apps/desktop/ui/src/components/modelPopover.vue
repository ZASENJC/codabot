<template>
  <div ref="rootRef" class="modelPopover" :class="{ compact, expanded: modelOpen }">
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
        :placeholder="modelOpen ? '搜索模型…' : '选择模型'"
        :ariaLabel="!modelOpen && selectedModelChoice?.sourceId ? '选择模型，' + selectedText : '选择模型'"
        :noDataText="isSearching ? '没有匹配的模型' : '当前站点没有可用模型'"
        noMatchText="没有匹配的模型"
        placement="top-start"
        :popperClass="`codaModelSelectPopper ${popperId}`"
        :isInsidePopper="isInsideDetail"
        @update:modelValue="handleModelChange"
        @visibleChange="handleVisibleChange">
        <template v-if="sites.length || (compactDetails && selectedModelChoice)" #toolbar>
          <modelSourceFilter v-if="sites.length" v-model:site="site" v-model:account="account" :sites="sites" :accounts="accounts" />
          <actionButton v-if="selectedModelChoice && compactDetails" class="openCurrentDetail" size="medium"
            aria-haspopup="dialog" :aria-label="'当前模型详情，' + selectedText" @click="showCurrentDetail">
            <icon-adjustments-horizontal :size="16" aria-hidden="true" />
            当前模型详情
            <span>{{ selectedModelChoice.sourceModelLabel || selectedModelChoice.label }}</span>
          </actionButton>
        </template>
        <template #prefix>
          <modelIcon v-if="isSearching && topRankedModel" :model="topRankedModel.model.upstreamModelId || topRankedModel.model.id" :size="compact ? 16 : 15" />
          <icon-search v-else-if="modelOpen" :size="compact ? 16 : 15" aria-hidden="true" />
          <modelIcon v-else-if="displayModelId" :model="displayModelId" :size="compact ? 16 : 15" />
          <icon-alert-triangle v-else-if="isOfflineModel" class="offlineModelIcon" :size="compact ? 16 : 15" aria-hidden="true" />
          <icon-sparkles v-else-if="compact" :size="16" aria-hidden="true" />
        </template>
        <template #label>
          <span class="modelSelectLabel">
            <span v-if="modelOpen">{{ "搜索模型…" }}</span>
            <span v-else class="modelLabelMain" :title="selectedModelChoice?.sourceId ? selectedText : undefined">
              <span class="modelLabelViewport"><span ref="selectedTextRef" class="modelScrollText">{{ caption.text }}</span></span>
              <code v-if="caption.code" dir="ltr">{{ caption.code }}</code>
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
            <modelRow
              :model="entry.model"
              :query="searchQuery"
              :hint="hintOf(entry.model, showGroupHint ? entry.groupLabel : '')"
              @mouseenter="showDetail(entry.model, $event)"
              @mouseleave="scheduleHideDetail" />
          </selectOption>
        </template>
        <template v-else>
          <selectGroup v-for="provider in modelGroups" :key="provider.id" :label="groupCaption(provider.label, provider.models[0])">
            <selectOption
              v-for="model in provider.models"
              :key="model.id"
              :label="model.label"
              :value="model.id">
              <modelRow
                :model="model"
                :hint="hintOf(model)"
                @mouseenter="showDetail(model, $event)"
                @mouseleave="scheduleHideDetail" />
            </selectOption>
          </selectGroup>
        </template>
      </selectBox>
    </div>
    <!-- 侧边详情卡保留按模型预览与调节思考强度；对话栏右侧另有共享思考滑块，可传 hideEffortBadge 避免重复展示标签。 -->
    <!-- 侧边详情直接挂载到 body（避免被带 backdrop-filter 与 overflow-y 的 selectPopper 形成 fixed 包含块并裁切），通过 isInsidePopper 通知 selectBox 保持下拉展开。 -->
    <modalDialog v-model="detailDialog" title="当前模型详情" dialogClass="workDialog" destroyOnClose>
      <modelDetails v-if="detailDialog && hoveredDetail" :detail="hoveredDetail" :limits="limits"
        @reasoning="pickReasoning" @limit="pickLimit" />
    </modalDialog>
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
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, useId, watch } from "vue";
import { IconAdjustmentsHorizontal, IconAlertTriangle, IconSearch, IconSparkles } from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import { modelThinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import { buildModelPricingRows, readNodeModelId } from "@coda/nodes-scaffold/nodeAi";
import { autoModels, groupCaption, groupModels, isLinkedModel, modelGroupTitle, offlineModelHint } from "@coda/contracts/modelCatalog";
import { aiModelGroups, ensureAiModelsLoaded, isChoiceOffline, modelChoices, modelNamer, modelSourceAway, resolveModelChoice, type ResolvedAiModel } from "@/stores/settings";
import { filterAndRankModels, suggestModelCompletion } from "@/lib/modelSearch";
import { reasoningLabels, resolveThinkingBadge, supportsThinkingAdjustment } from "@/lib/thinkingLevel";
import actionButton from "@coda/ui/actionButton";
import modalDialog from "@coda/ui/modalDialog";
import popoverPanel from "@coda/ui/popoverPanel";
import selectBox, { type SelectValue } from "@coda/ui/selectBox";
import selectGroup from "@coda/ui/selectGroup";
import selectOption from "@coda/ui/selectOption";
import modelDetails from "./modelDetails.vue";
import modelRow from "./modelRow.vue";
import modelSourceFilter from "./modelSourceFilter.vue";
import { selectedCaption, useModelSources } from "@/lib/modelSources";

const selectedModel = defineModel<string>({ default: "" });
const reasoningEffort = defineModel<string>("reasoningEffort", { default: "" });
// 本会话自选的上下文窗口与最大输出，未设置（undefined）即按模型上限；只有传 limits 的调用方在侧边详情里显示这两个滑动条。
const contextLimit = defineModel<number | undefined>("contextLimit");
const outputLimit = defineModel<number | undefined>("outputLimit");
// 主人亲手修改模型、思考强度或上限时发送完整快照；打开会话时的回填不算。
type ModelPick = { modelId: string; thinkingLevel: string; contextWindow?: number; maxOutputTokens?: number };
const emit = defineEmits<{ picked: [pick: ModelPick] }>();
// compact：平时只露出模型图标，指向或聚焦时向右展开显示当前模型，点击打开选择弹层。
// fallback：还没选过时默认用的模型与思考强度，不算主人亲手选。keep：设置表单用，来源暂时不在也保留原来的选择。
const props = withDefaults(defineProps<{ active?: boolean; disabled?: boolean; compact?: boolean; limits?: boolean; hideEffortBadge?: boolean; keep?: boolean; fallback?: { modelId: string; thinkingLevel: string } }>(), { active: true, disabled: false, compact: false, limits: false, hideEffortBadge: false, keep: false, fallback: undefined });
// 侧边详情与下拉弹层用唯一类名配对，便于 isInsidePopper 判断弹层内交互。
const popperId = `codaModelPopper${useId().replace(/[^\w-]/g, "")}`;
const tokenStep = 1024;
const rootRef = ref<HTMLElement>();
const modelOpen = ref(false);
const selectRef = ref<InstanceType<typeof selectBox>>();
const selectedTextRef = ref<HTMLElement>();
const detailPanelRef = ref<HTMLElement>();
const reasoningHint = "思考越深，回答前想得越久，速度更慢、用量更多；默认按模型自身设置。";
const { site, account, sites, accounts, filtered } = useModelSources(modelChoices, modelOpen);
const modelGroups = computed(() => !site.value ? aiModelGroups.value :
  groupModels(filtered.value.map(model => ({ ...model, id: model.modelId }))));
const searchQuery = ref("");
const isSearching = computed(() => Boolean(searchQuery.value.trim()));
const rankedModels = computed(() => filterAndRankModels(modelGroups.value, searchQuery.value));
const topRankedModel = computed(() => rankedModels.value[0]);
const showGroupHint = computed(() => modelGroups.value.length > 1);
const selectedModelChoice = computed(() => resolveModelChoice(readNodeModelId(selectedModel.value), modelChoices.value));
const effectiveSelectedId = computed(() => selectedModelChoice.value?.modelId || readNodeModelId(selectedModel.value));
const isOfflineModel = computed(() => isChoiceOffline(readNodeModelId(selectedModel.value)));
const selectedText = computed(() => {
  if (isOfflineModel.value) return offlineModelHint;
  const current = readNodeModelId(selectedModel.value);
  return current ? modelNamer.value(current).text : "选择模型";
});
const caption = computed(() => selectedCaption(selectedText.value, selectedModelChoice.value));
// 行尾的灰字：搜索结果写所在分组，同组重名的写模型 ID。
const hintOf = (model: ResolvedAiModel, group = "") => [groupCaption(group, model), modelNamer.value(model.modelId).id].filter(Boolean).join(" · ");
const displayModelId = computed(() => selectedModelChoice.value?.upstreamModelId || selectedModelChoice.value?.modelId ||
  (isOfflineModel.value ? "" : readNodeModelId(selectedModel.value)));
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
const compactDetails = ref(false);
const detailDialog = ref(false);
const detailModel = computed(() => detailDialog.value ? selectedModelChoice.value : hoveredModel.value);
const detailVisible = ref(false);
const activeRowEl = shallowRef<HTMLElement>();
let detailPinned = false;
let hideTimer: ReturnType<typeof setTimeout> | undefined;
let overflowFrame = 0;
let resizeObserver: ResizeObserver | undefined;

const hoveredDetail = computed(() => {
  const model = detailModel.value;
  if (!model) return undefined;
  const badges: string[] = [];
  if (model.streaming !== false) badges.push("流式输出");
  if (model.toolCalls) badges.push("工具调用");
  if (model.reasoningLevels?.some(level => level !== "off")) badges.push("深度思考");

  // 上下文与最大输出由下方的上限行显示，倍率在列表行里，不再单独列一遍。
  const specs = [
    ...(model.sourceLabel ? [{ label: "站点", value: model.sourceLabel }] : []),
    ...(model.sourceAccount ? [{ label: "账号", value: model.sourceAccount }] : []),
    { label: model.customProviderId ? "供应商" : "分组", value: groupCaption(modelGroupTitle(model), model) },
  ];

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

  return {
    label: model.sourceModelLabel || model.label,
    subtitle: [protocol, model.vendor].filter(Boolean).join(" · "),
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
    // 只调档位或上限时保留原来的编号：换算后的编号不带分组，存回去就丢了主人选的分组。
    modelId: current ? readNodeModelId(selectedModel.value) : modelId,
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
  const model = detailModel.value;
  if (model) pickModel(model.modelId, { thinkingLevel: value });
}

// 拖到上限即恢复为未设置，以后模型上限变化时跟着变。
function pickLimit(key: "context" | "output", value: number | number[], commit: boolean) {
  const model = detailModel.value;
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

// 来源这会儿不在而让位的模型：它回到列表时换回，主人亲手选过就作废。
let displaced: { wanted: string; effort: string; shown: string } | undefined;

// 旧值 ["providerId","modelId"] 规范为模型 ID。选过的模型不在列表里也不替主人换：下线了由主人重选，列表暂时不全就等它回来。
// 还没选过，或模型的来源这会儿不在（见 `modelSourceAway`）时用 fallback，它也用不了才取第一个模型。
// 绑定 v-model 时，defineModel 的写入只通知父组件，同一轮里读回的仍是旧值，所以先算出结果，只写一次。
function normalizeSelectedModel(items: readonly ResolvedAiModel[]) {
  const current = readNodeModelId(selectedModel.value);
  const away = (modelId: string) => modelSourceAway(modelId) && !resolveModelChoice(modelId, items);
  if (displaced?.shown === current && resolveModelChoice(displaced.wanted, items)) {
    selectedModel.value = displaced.wanted;
    reasoningEffort.value = displaced.effort;
    displaced = undefined;
    return;
  }
  const yields = !props.keep && away(current);
  if (!items.length || (current && !yields)) {
    if (current && current !== selectedModel.value) selectedModel.value = current;
    return;
  }
  // 关联账号的模型由那个账号付费：让位时不拿来顶替，也不自动选中。
  const usual = props.fallback && !away(props.fallback.modelId) && !(yields && isLinkedModel(props.fallback.modelId)) ? props.fallback : undefined;
  const next = usual?.modelId ?? autoModels(items)[0]?.modelId;
  if (!next) return;
  displaced = yields ? { wanted: current, effort: reasoningEffort.value, shown: next } : undefined;
  selectedModel.value = next;
  reasoningEffort.value = usual?.thinkingLevel ?? "";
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

// 收起列表后仍用原有详情组件和已选模型编号。按钮可以用 Tab 和触屏直接访问。
function showCurrentDetail() {
  if (!selectedModelChoice.value) return;
  selectRef.value?.close();
  selectRef.value?.focus();
  detailDialog.value = true;
}

function measureDetailSpace() {
  if (!modelOpen.value) return;
  const menu = document.querySelector<HTMLElement>(`.codaModelSelectPopper.${popperId}`)?.getBoundingClientRect();
  if (!menu) return;
  compactDetails.value = Math.max(menu.left, window.innerWidth - menu.right) < 256 + 14 + 12
    || window.matchMedia("(hover: none), (pointer: coarse)").matches;
  if (compactDetails.value) detailVisible.value = false;
}

function showSelectedDetailOnOpen() {
  cancelAnimationFrame(initialDetailFrame);
  initialDetailFrame = requestAnimationFrame(() => {
    measureDetailSpace();
    if (!modelOpen.value || compactDetails.value || hoveredModel.value || !selectedModelChoice.value) return;
    const selectedRow = document.querySelector<HTMLElement>(`.codaModelSelectPopper.${popperId} .selectOption.isSelected`);
    if (!selectedRow) return;
    activeRowEl.value = selectedRow;
    hoveredModel.value = selectedModelChoice.value;
    detailVisible.value = true;
  });
}

function handleVisibleChange(visible: boolean) {
  modelOpen.value = visible;
  if (visible) window.addEventListener("resize", measureDetailSpace);
  else window.removeEventListener("resize", measureDetailSpace);
  if (!visible) {
    cancelAnimationFrame(initialDetailFrame);
    clearDetailPin();
    searchQuery.value = "";
    void releaseCompactFocus();
    cancelHideDetail();
    detailVisible.value = false;
    hoveredModel.value = undefined;
    activeRowEl.value = undefined;
  } else {
    ensureAiModelsLoaded();
    void nextTick(() => {
      refreshOverflowAnimations();
      showSelectedDetailOnOpen();
    });
  }
}

watch([site, account], () => {
  clearDetailPin();
  cancelHideDetail();
  detailVisible.value = false;
  hoveredModel.value = undefined;
  activeRowEl.value = undefined;
  void nextTick(() => selectRef.value?.updatePosition());
});

watch([modelChoices, selectedModel], ([items]) => {
  normalizeSelectedModel(items);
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
    detailDialog.value = false;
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

watch(() => selectedModelChoice.value?.modelId, () => { detailDialog.value = false; });
watch(detailDialog, visible => {
  if (!visible) flushPendingPick();
});

watch(detailVisible, visible => {
  if (!visible) flushPendingPick();
});

onBeforeUnmount(() => {
  window.removeEventListener("resize", measureDetailSpace);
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

  .offlineModelIcon { color: var(--uiWarningText); }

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

        .modelLabelMain code {
          flex: none;
          max-width: 42%;
          overflow: hidden;
          text-overflow: ellipsis;
          font: var(--uiFontLabel)/var(--uiLineLabel) var(--uiFontMono);
          color: var(--uiTextSecondary);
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
  &:has(.modelSourceFilter, .openCurrentDetail) {
    min-width: min(320px, calc(100vw - 24px)) !important;
    max-width: min(320px, calc(100vw - 24px)) !important;
  }

  .openCurrentDetail {
    width: 100%;
    justify-content: flex-start;
    gap: var(--uiSpace8);
    padding-inline: var(--uiMenuItemPaddingX);
    span {
      margin-inline-start: auto;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: var(--uiFontLabel);
      color: var(--uiTextSecondary);
    }
    @media (max-width: 640px), (pointer: coarse) { min-height: var(--uiControlLg); }
  }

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

    // 名称放不下时来回滚动；其他地方的模型行照常截断。
    .modelScrollText {
      display: inline-block;
      white-space: nowrap;

      &.isOverflowing {
        animation: modelNameAutoScroll var(--scrollDuration, 5s) ease-in-out infinite;
      }
    }
  }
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

@media (prefers-reduced-motion: reduce) {
  .modelPopover .modelScrollText.isOverflowing,
  .codaModelSelectPopper .modelScrollText.isOverflowing { animation: none !important; }
}
</style>

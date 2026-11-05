<template>
  <div ref="rootRef" class="modelPopover" :class="{ compact, hasReasoning: reasoningLevels.length > 0, expanded: modelOpen || reasoningOpen }">
    <el-select
      ref="selectRef"
      v-model="selectedModel"
      class="modelSelectInput"
      fitInputWidth
      :disabled="disabled"
      placeholder="选择模型"
      aria-label="选择模型"
      noDataText="当前站点没有可用模型"
      placement="top-start"
      :popperOptions="selectPopperOptions"
      popperClass="codaModelSelectPopper"
      @change="handleModelChange"
      @visibleChange="handleVisibleChange">
      <template #prefix>
        <modelIcon v-if="selectedModelChoice" :model="selectedModelChoice.modelId" :size="compact ? 16 : 15" />
        <icon-sparkles v-else-if="compact" :size="16" aria-hidden="true" />
      </template>
      <template #label="{ label }">
        <span class="modelSelectLabel">
          <span ref="selectedTextRef" class="modelScrollText">{{ label }}</span>
        </span>
      </template>
      <el-option-group v-for="provider in modelGroups" :key="provider.id" :label="provider.label">
        <el-option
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
          </div>
        </el-option>
      </el-option-group>
    </el-select>
    <el-select
      v-if="reasoningLevels.length"
      v-model="reasoningEffort"
      class="reasoningSelect"
      fitInputWidth
      :disabled="disabled"
      placeholder="默认"
      aria-label="思考强度"
      placement="top-start"
      @visibleChange="handleReasoningVisibleChange">
      <el-option v-for="option in reasoningOptions" :key="option.value" :label="option.label" :value="option.value" />
    </el-select>
    <teleport to="body">
      <div
        v-if="detailVisible && hoveredDetail"
        ref="detailPanelRef"
        class="codaModelDetailPopover"
        :style="detailPositionStyle"
        @mouseenter="cancelHideDetail"
        @mouseleave="scheduleHideDetail">
        <div class="modelDetailCard">
          <div class="modelDetailHeader">
            <strong class="modelDetailTitle">{{ hoveredDetail.label }}</strong>
            <span class="modelTypeBadge">{{ hoveredDetail.typeLabel }}</span>
          </div>
          <div v-if="hoveredDetail.badges.length" class="modelBadgeList">
            <span v-for="badge in hoveredDetail.badges" :key="badge" class="modelCapabilityBadge">{{ badge }}</span>
          </div>
          <div v-if="hoveredDetail.specs.length" class="modelDetailSection">
            <div v-for="spec in hoveredDetail.specs" :key="spec.label" class="modelDetailRow">
              <span class="detailLabel">{{ spec.label }}</span>
              <span class="detailValue">{{ spec.value }}</span>
            </div>
          </div>
          <div v-if="hoveredDetail.pricingRows.length" class="modelDetailSection pricingSection">
            <div class="sectionTitle">价格与倍率</div>
            <div v-for="row in hoveredDetail.pricingRows" :key="row.label" class="modelDetailRow">
              <span class="detailLabel">{{ row.label }}</span>
              <span class="detailValue pricingValue">{{ row.value }}</span>
            </div>
          </div>
        </div>
      </div>
    </teleport>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { ElSelect } from "element-plus";
import { IconSparkles } from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { buildModelPricingRows, readNodeModelId } from "@coda/nodes-scaffold/nodeAi";
import { aiModelGroups, modelChoices, type ResolvedAiModel } from "@/stores/settings";

const selectedModel = defineModel<string>({ default: "" });
const reasoningEffort = defineModel<string>("reasoningEffort", { default: "" });
// compact：平时只露出模型图标，指向或聚焦时向右展开显示当前模型，点击打开选择弹层。
const props = withDefaults(defineProps<{ active?: boolean; disabled?: boolean; compact?: boolean }>(), { active: true, disabled: false, compact: false });
const rootRef = ref<HTMLElement>();
const modelOpen = ref(false);
const reasoningOpen = ref(false);
const selectRef = ref<InstanceType<typeof ElSelect>>();
const selectedTextRef = ref<HTMLElement>();
const detailPanelRef = ref<HTMLElement>();
const selectPopperOptions = { strategy: "fixed" as const };
const reasoningLabels: Record<ThinkingLevel, string> = { off: "关闭", minimal: "最小", low: "低", medium: "中", high: "高", xhigh: "极高", max: "最高" };
const modelGroups = aiModelGroups;
const selectedModelChoice = computed(() => modelChoices.value.find(item => item.modelId === readNodeModelId(selectedModel.value)));
const reasoningLevels = computed(() => selectedModelChoice.value?.reasoningLevels ?? []);
const reasoningOptions = computed(() => [{ label: "默认", value: "" }, ...reasoningLevels.value.map(value => ({ label: reasoningLabels[value], value }))]);

const hoveredModel = ref<ResolvedAiModel>();
const detailVisible = ref(false);
const detailPosition = ref({ left: 0, top: 0 });
const detailPositionStyle = computed(() => ({
  left: `${detailPosition.value.left}px`,
  top: `${detailPosition.value.top}px`,
}));
let activeRowEl: HTMLElement | null = null;
let activePopperEl: HTMLElement | null = null;
let hideTimer: ReturnType<typeof setTimeout> | undefined;
let overflowFrame = 0;
let resizeObserver: ResizeObserver | undefined;

function formatTokenCount(value: number) {
  if (value >= 1048576 && value % 1048576 === 0) return `${value / 1048576}M`;
  if (value >= 1024 && value % 1024 === 0) return `${value / 1024}K`;
  if (value >= 1000 && value % 1000 === 0) return `${value / 1000}K`;
  return String(value);
}

const hoveredDetail = computed(() => {
  const model = hoveredModel.value;
  if (!model) return undefined;
  const badges = ["文本"];
  if (model.streaming !== false) badges.push("流式输出");
  if (model.toolCalls) badges.push("工具调用");
  if (model.reasoningLevels?.length) badges.push("深度思考");

  const specs: { label: string; value: string }[] = [];
  const category = model.category || model.vendor;
  if (category) specs.push({ label: "分类", value: category });
  const groupText = model.groups?.length ? model.groups.join("、") : model.group;
  if (groupText) specs.push({ label: "可用分组", value: groupText });
  if (model.contextWindow) specs.push({ label: "上下文", value: formatTokenCount(model.contextWindow) });
  if (model.maxOutputTokens) specs.push({ label: "最大输出", value: formatTokenCount(model.maxOutputTokens) });

  const pricingRows = buildModelPricingRows(model.pricing);

  return {
    label: model.label,
    typeLabel: "文本",
    badges,
    specs,
    pricingRows,
  };
});

// 旧值 ["providerId","modelId"] 规范为模型 ID；不在当前列表里才换成第一个模型。
// 绑定 v-model 时，defineModel 的写入只通知父组件，同一轮里读回的仍是旧值，所以先算出结果，只写一次。
function normalizeSelectedModel(items: readonly { modelId: string; value: string }[]) {
  const current = readNodeModelId(selectedModel.value);
  const next = items.length && !items.some(item => item.modelId === current) ? items[0]!.value : current;
  if (next && next !== selectedModel.value) selectedModel.value = next;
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

function updateDetailPosition() {
  if (!activeRowEl || !activePopperEl) return;
  const popperRect = activePopperEl.getBoundingClientRect();
  const rowRect = activeRowEl.getBoundingClientRect();
  const cardWidth = detailPanelRef.value?.offsetWidth || 248;
  const cardHeight = detailPanelRef.value?.offsetHeight || 220;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const gap = 10;
  const margin = 14;

  let left = popperRect.left - cardWidth - gap;
  if (left < margin && popperRect.right + gap + cardWidth <= vw - margin) {
    left = popperRect.right + gap;
  } else {
    left = Math.max(margin, left);
  }

  const rawTop = Math.max(popperRect.top, Math.min(rowRect.top, popperRect.bottom - rowRect.height));
  const maxTop = Math.max(margin, vh - cardHeight - margin);
  const top = Math.max(margin, Math.min(rawTop, maxTop));

  detailPosition.value = { left: Math.round(left), top: Math.round(top) };
}

function cancelHideDetail() {
  if (hideTimer !== undefined) {
    clearTimeout(hideTimer);
    hideTimer = undefined;
  }
}

function showDetail(model: ResolvedAiModel, event: MouseEvent) {
  cancelHideDetail();
  const target = event.currentTarget as HTMLElement | null;
  updateOverflowElement(target?.querySelector<HTMLElement>(".modelScrollText"));
  activeRowEl = (target?.closest(".el-select-dropdown__item") as HTMLElement | null) ?? target;
  activePopperEl = (target?.closest(".codaModelSelectPopper") as HTMLElement | null) ?? activeRowEl;
  hoveredModel.value = model;
  detailVisible.value = true;
  updateDetailPosition();
  void nextTick(updateDetailPosition);
}

function scheduleHideDetail() {
  cancelHideDetail();
  hideTimer = setTimeout(() => {
    detailVisible.value = false;
  }, 80);
}

function handleModelChange() {
  reasoningEffort.value = "";
  void nextTick(refreshOverflowAnimations);
}

// Element 选完后把焦点留在选择框；compact 下放开焦点，鼠标离开后才能收回图标。
async function releaseCompactFocus() {
  await nextTick();
  if (!props.compact || modelOpen.value || reasoningOpen.value) return;
  const focused = document.activeElement;
  if (focused instanceof HTMLElement && rootRef.value?.contains(focused)) focused.blur();
}

function handleReasoningVisibleChange(visible: boolean) {
  reasoningOpen.value = visible;
  if (!visible) void releaseCompactFocus();
}

function handleVisibleChange(visible: boolean) {
  modelOpen.value = visible;
  if (!visible) {
    void releaseCompactFocus();
    cancelHideDetail();
    detailVisible.value = false;
    hoveredModel.value = undefined;
    activeRowEl = null;
    activePopperEl = null;
  } else {
    void nextTick(refreshOverflowAnimations);
  }
}

watch([modelChoices, selectedModel], ([items]) => {
  normalizeSelectedModel(items);
  void nextTick(refreshOverflowAnimations);
}, { immediate: true });
watch([() => selectedModelChoice.value?.reasoningLevels, reasoningEffort], ([levels, effort]) => {
  if (levels && effort && !levels.includes(effort as ThinkingLevel)) reasoningEffort.value = "";
}, { immediate: true, flush: "post" });
watch(() => !props.active || props.disabled, close => {
  if (close) {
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

onBeforeUnmount(() => {
  cancelHideDetail();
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
  width: 210px;
  min-width: 0;
  max-width: 100%;

  .modelSelectInput {
    flex: 1;
    width: 100%;
    min-width: 0;

    .el-select__wrapper {
      min-height: 28px;
      padding: 0 8px;
      gap: 6px;
      background: transparent;
      box-shadow: none;
      border-radius: var(--uiRadiusSm);

      &:hover:not(.is-disabled) {
        background: var(--el-fill-color-light);
      }

      &.is-focused {
        background: var(--el-fill-color-light);
        box-shadow: 0 0 0 1px var(--el-color-primary-light-5) inset;
      }
    }

    .el-select__prefix {
      flex-shrink: 0;
    }

    .el-select__selection {
      flex: 1;
      min-width: 0;
      overflow: hidden;
    }

    .el-select__selected-item.el-select__placeholder {
      position: relative;
      top: auto;
      transform: none;
      display: block;
      width: 100%;
      min-width: 0;
      color: var(--el-text-color-regular);
      overflow: hidden;
      text-overflow: clip;
      white-space: nowrap;

      .modelSelectLabel {
        display: block;
        width: 100%;
        overflow: hidden;
        text-overflow: clip;
        white-space: nowrap;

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

  .reasoningSelect {
    width: 76px;
    flex-shrink: 0;
  }
}

// 整条始终按展开宽度排版并盖在输入区上，不挤动正在输入的文字；只用 clip-path 露出图标或整条，裁掉的部分也不响应指针。
.modelPopover.compact {
  position: absolute;
  bottom: 0;
  left: 0;
  width: min(220px, calc(100vw - 64px));
  max-width: none;
  height: 32px;
  border-radius: var(--uiRadiusFull);
  clip-path: inset(0 calc(100% - 32px) 0 0 round var(--uiRadiusFull));
  transition: clip-path var(--uiDurationBase) var(--uiEaseStandard), background-color var(--uiDurationBase) var(--uiEaseStandard);

  &.hasReasoning { width: min(300px, calc(100vw - 64px)); }

  &:hover,
  &:focus-within,
  &.expanded {
    background: var(--uiBgElevated);
    clip-path: inset(0 0 0 0 round var(--uiRadiusFull));
  }

  .modelSelectInput .el-select__wrapper,
  .reasoningSelect .el-select__wrapper {
    gap: 8px;
    min-height: 32px;
    padding: 0 8px;
    background: transparent;
    box-shadow: none;

    &:hover:not(.is-disabled),
    &.is-focused {
      background: transparent;
      box-shadow: none;
    }
  }

  @media (prefers-reduced-motion: reduce) { transition: none; }
}

.el-form-item .modelPopover {
  width: 100%;

  .modelSelectInput .el-select__wrapper {
    min-height: 32px;
    padding: 4px 12px;
    background: var(--el-fill-color-blank);
    box-shadow: 0 0 0 1px var(--el-border-color) inset;

    &:hover:not(.is-disabled) {
      box-shadow: 0 0 0 1px var(--el-border-color-hover) inset;
    }

    &.is-focused {
      box-shadow: 0 0 0 1px var(--el-color-primary) inset;
    }
  }
}

.codaModelSelectPopper {
  .el-select-dropdown {
    max-width: 100%;
  }

  .el-select-group__title {
    display: flex;
    align-items: center;
    height: 28px !important;
    padding-inline: var(--uiMenuItemPaddingX) !important;
    font-size: var(--uiFontCaption) !important;
    line-height: var(--uiLineCaption) !important;
    font-weight: 500;
    color: var(--uiTextTertiary) !important;
    overflow-x: auto;
    overflow-y: hidden;
    white-space: nowrap;
    text-overflow: clip;
    scrollbar-width: none;

    &::-webkit-scrollbar {
      display: none;
    }
  }

  .el-select-dropdown__item {
    padding-inline: var(--uiMenuItemPaddingX) !important;
    overflow: hidden;
    text-overflow: clip;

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

.codaModelDetailPopover {
  position: fixed;
  z-index: var(--uiZNotification, 2100);
  width: 248px;
  max-height: calc(100dvh - 28px);
  padding: 12px 14px;
  box-sizing: border-box;
  overflow-x: hidden;
  overflow-y: auto;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);
  pointer-events: auto;

  .modelDetailCard {
    display: flex;
    flex-direction: column;
    gap: 10px;
    font-size: 12px;
    line-height: 1.5;
    color: var(--el-text-color-regular);

    .modelDetailHeader {
      display: flex;
      align-items: flex-start;
      justify-content: space-between;
      gap: 8px;

      .modelDetailTitle {
        min-width: 0;
        color: var(--el-text-color-primary);
        font-size: 13px;
        font-weight: 600;
        overflow-wrap: anywhere;
      }

      .modelTypeBadge {
        flex-shrink: 0;
        padding: 1px 6px;
        border-radius: var(--el-border-radius-small);
        background: var(--el-color-primary-light-9);
        color: var(--el-color-primary);
        font-size: 11px;
        font-weight: 500;
      }
    }

    .modelBadgeList {
      display: flex;
      flex-wrap: wrap;
      gap: 4px;

      .modelCapabilityBadge {
        padding: 1px 6px;
        border-radius: var(--el-border-radius-small);
        background: var(--el-fill-color);
        color: var(--el-text-color-secondary);
        font-size: 11px;
      }
    }

    .modelDetailSection {
      display: flex;
      flex-direction: column;
      gap: 4px;
      padding-top: 8px;
      border-top: 1px solid var(--el-border-color-lighter);

      .sectionTitle {
        margin-bottom: 2px;
        color: var(--el-text-color-secondary);
        font-size: 11px;
        font-weight: 500;
      }

      .modelDetailRow {
        display: flex;
        align-items: baseline;
        justify-content: space-between;
        gap: 10px;

        .detailLabel {
          flex-shrink: 0;
          color: var(--el-text-color-secondary);
        }

        .detailValue {
          min-width: 0;
          color: var(--el-text-color-primary);
          text-align: right;
          overflow-wrap: anywhere;
          font-variant-numeric: tabular-nums;

          &.pricingValue {
            color: var(--el-color-primary);
            font-weight: 500;
          }
        }
      }
    }
  }
}
</style>

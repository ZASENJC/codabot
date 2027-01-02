<template>
  <modelPicker :models="models" v-slot="{ groups }">
  <el-select
    ref="selectRef"
    v-model="selectValue"
    class="modelSelect"
    :class="{ isOffline }"
    fitInputWidth
    :size="size"
    :loading="loading"
    :disabled="disabled"
    :placeholder="placeholder"
    :aria-label="ariaLabel"
    :noDataText="noDataText"
    :placement="placement"
    :popperOptions="selectPopperOptions"
    popperClass="codaModelSelectPopper"
    @change="handleModelChange"
    @visibleChange="handleVisibleChange">
    <template v-if="selectedModel || $slots.prefix" #prefix>
      <modelIcon v-if="selectedModel" :model="iconModel || selectedChoice?.upstreamModelId || selectedModel" :size="15" />
      <slot v-else name="prefix" />
    </template>
    <template #label>
      <span class="modelSelectLabel">
        <span ref="selectedTextRef" class="modelScrollText">{{ selectedText }}</span>
      </span>
    </template>
    <el-option-group v-for="group in groups" :key="group.id" :label="group.label">
      <el-option
        v-for="{ model, id, ratio } in group.rows"
        :key="model.modelId"
        :label="model.label"
        :value="model.modelId">
        <div
          class="modelOptionRow"
          @mouseenter="showDetail(model, $event)"
          @mouseleave="scheduleHideDetail">
          <modelIcon :model="iconModel || model.upstreamModelId || model.modelId" :size="16" />
          <span class="modelOptionText">
            <span class="modelOptionName">
              <span class="modelScrollText">{{ model.sourceModelLabel || model.label }}</span>
            </span>
            <span v-if="id" class="modelOptionId" :title="id">{{ id }}</span>
          </span>
          <span v-if="ratio" class="modelOptionRatio" :aria-label="ratio.aria">
            <s v-if="ratio.original" aria-hidden="true">{{ ratio.original }}</s>
            <span :class="{ isDiscounted: ratio.original }" aria-hidden="true">{{ ratio.current }}</span>
          </span>
        </div>
      </el-option>
    </el-option-group>
  </el-select>
  </modelPicker>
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
        <ul v-if="hoveredDetail.summary.length" class="modelSummaryList" aria-label="模型说明">
          <li v-for="line in hoveredDetail.summary" :key="line" class="modelSummaryItem">{{ line }}</li>
        </ul>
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
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { ElOption, ElOptionGroup, ElSelect } from "element-plus";
import { modelIcon } from "@coda/model-icons";
import modelPicker from "@coda/canvas/modelPicker";
import { createModelNamer, isModelOffline, offlineModelHint, resolveModelChoice } from "@coda/nodes-scaffold/nodeAi";
import { buildModelTooltipDetail, readNodeModelId, type SelectableModelItem } from "../groupNodeModels";

const props = withDefaults(defineProps<{
  models: readonly SelectableModelItem[];
  loading?: boolean;
  disabled?: boolean;
  placeholder?: string;
  ariaLabel?: string;
  noDataText?: string;
  placement?: "top" | "top-start" | "top-end" | "bottom" | "bottom-start" | "bottom-end";
  size?: "" | "default" | "small" | "large";
  // 统一使用指定品牌图标，未设置时按各模型 ID 匹配。
  iconModel?: string;
}>(), {
  loading: false,
  disabled: false,
  placeholder: "选择模型",
  ariaLabel: "选择模型",
  noDataText: "当前站点没有可用模型",
  placement: "top-start",
  size: undefined,
});
const emit = defineEmits<{ visibleChange: [visible: boolean]; change: [value: string] }>();
const selectedModel = defineModel<string>({ default: "" });
const selectRef = ref<InstanceType<typeof ElSelect>>();
const selectedTextRef = ref<HTMLElement>();
const detailPanelRef = ref<HTMLElement>();
const selectPopperOptions = { strategy: "fixed" as const };
const modelNamer = computed(() => createModelNamer(props.models));
const selectedChoice = computed(() => resolveModelChoice(readNodeModelId(selectedModel.value), props.models));
// 旧编号在列表里对到新条目时选中那一条，节点里存的编号等重新选择才改。
const selectValue = computed({
  get: () => selectedChoice.value?.modelId ?? selectedModel.value,
  set: value => { selectedModel.value = value; },
});
const isOffline = computed(() => !props.loading && props.models.length > 0 && isModelOffline(readNodeModelId(selectedModel.value), props.models));
const selectedText = computed(() => isOffline.value ? offlineModelHint : modelNamer.value(readNodeModelId(selectedModel.value)).text);
const hoveredModel = ref<SelectableModelItem>();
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

const hoveredDetail = computed(() => hoveredModel.value ? buildModelTooltipDetail(hoveredModel.value) : undefined);

function normalizeSelectedModel() {
  const normalized = readNodeModelId(selectedModel.value);
  if (normalized !== selectedModel.value) selectedModel.value = normalized;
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

function showDetail(item: SelectableModelItem, event: MouseEvent) {
  cancelHideDetail();
  const target = event.currentTarget as HTMLElement | null;
  updateOverflowElement(target?.querySelector<HTMLElement>(".modelScrollText"));
  activeRowEl = (target?.closest(".el-select-dropdown__item") as HTMLElement | null) ?? target;
  activePopperEl = (target?.closest(".codaModelSelectPopper") as HTMLElement | null) ?? activeRowEl;
  hoveredModel.value = item;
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

function handleModelChange(value: string) {
  emit("change", value);
  void nextTick(refreshOverflowAnimations);
}

function handleVisibleChange(visible: boolean) {
  if (!visible) {
    cancelHideDetail();
    detailVisible.value = false;
    hoveredModel.value = undefined;
    activeRowEl = null;
    activePopperEl = null;
  } else {
    void nextTick(refreshOverflowAnimations);
  }
  emit("visibleChange", visible);
}

watch(selectedModel, () => {
  normalizeSelectedModel();
  void nextTick(refreshOverflowAnimations);
}, { immediate: true });

watch(() => props.models, () => {
  normalizeSelectedModel();
  void nextTick(refreshOverflowAnimations);
}, { deep: true });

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

.modelSelect {
  min-width: 0;
  max-width: 100%;

  &.isOffline .modelSelectLabel { color: var(--uiWarningText); }

  .el-select__wrapper { width: 100%; max-width: 100%; min-width: 0; box-sizing: border-box; overflow: hidden; }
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
    padding-left: var(--uiMenuItemPaddingX) !important;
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

      .modelOptionText {
        display: flex;
        flex: 1;
        flex-direction: column;
        min-width: 0;
      }

      .modelOptionId {
        overflow: hidden;
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        font-weight: 400;
        line-height: var(--uiLineCaption);
        text-overflow: ellipsis;
        white-space: nowrap;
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

      .modelOptionRatio {
        display: inline-flex;
        flex-shrink: 0;
        gap: var(--uiSpace4);
        color: var(--uiTextTertiary);
        font-size: var(--uiFontCaption);
        font-weight: 400;
        font-variant-numeric: tabular-nums;

        .isDiscounted {
          color: var(--uiSuccessText);
          font-weight: 500;
        }
      }
    }
  }
}

.codaModelDetailPopover {
  position: fixed;
  z-index: var(--uiZNotification);
  width: 248px;
  max-height: calc(100dvh - 28px);
  padding: var(--uiSpace12) 14px;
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
    gap: var(--uiSpace10);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    color: var(--uiTextPrimary);

    .modelDetailHeader {
      display: flex;
      align-items: flex-start;
      justify-content: space-between;
      gap: var(--uiSpace8);

      .modelDetailTitle {
        min-width: 0;
        color: var(--uiTextPrimary);
        font-size: var(--uiFontBodySm);
        font-weight: 600;
        overflow-wrap: anywhere;
      }

      .modelTypeBadge {
        flex-shrink: 0;
        padding: 1px var(--uiSpace6);
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        font-weight: 500;
      }
    }

    .modelBadgeList {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace4);

      .modelCapabilityBadge {
        padding: 1px var(--uiSpace6);
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
      }
    }

    // 模型说明：参考素材上限等简短能力，一行一项。
    .modelSummaryList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace2);
      margin: 0;
      padding: 0;
      list-style: none;

      .modelSummaryItem {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: var(--uiLineCaption);
        font-variant-numeric: tabular-nums;
      }
    }

    .modelDetailSection {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding-top: var(--uiSpace8);
      border-top: 1px solid var(--uiBorderSubtle);

      .sectionTitle {
        margin-bottom: var(--uiSpace2);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
      }

      .modelDetailRow {
        display: flex;
        align-items: baseline;
        justify-content: space-between;
        gap: var(--uiSpace10);

        .detailLabel {
          flex-shrink: 0;
          color: var(--uiTextSecondary);
        }

        .detailValue {
          min-width: 0;
          color: var(--uiTextPrimary);
          text-align: right;
          overflow-wrap: anywhere;
          font-variant-numeric: tabular-nums;

          &.pricingValue {
            color: var(--uiBrandText);
            font-weight: 500;
          }
        }
      }
    }
  }
}
</style>

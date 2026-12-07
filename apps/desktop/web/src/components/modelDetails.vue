<template>
  <div class="modelDetailCard">
    <div class="modelDetailHeader">
      <div class="modelDetailTitleRow">
        <strong class="modelDetailTitle">{{ detail.label }}</strong>
        <span class="modelTypeBadge">文本</span>
      </div>
      <span v-if="detail.subtitle" class="modelDetailSubtitle">{{ detail.subtitle }}</span>
      <div v-if="detail.badges.length" class="modelBadgeList">
        <span v-for="badge in detail.badges" :key="badge" class="modelCapabilityBadge">{{ badge }}</span>
      </div>
    </div>
    <div class="modelDetailSection">
      <div class="sectionHeader">
        <span :id="reasoningId" class="sectionTitle">思考强度</span>
        <tooltipHint :content="detail.reasoningHint" placement="top" :enterable="false" :showAfter="200">
          <span class="reasoningHelp" tabindex="0" :aria-label="detail.reasoningHint"><icon-help-circle :size="13" aria-hidden="true" /></span>
        </tooltipHint>
      </div>
      <span v-if="!detail.reasoningOptions.length" class="reasoningNone">这个模型不支持调节思考强度</span>
      <div v-else class="reasoningLevels" role="radiogroup" :aria-labelledby="reasoningId">
        <button
          v-for="option in detail.reasoningOptions"
          :key="option.value"
          type="button"
          role="radio"
          class="reasoningLevel"
          :class="{ isActive: option.value === detail.effort }"
          :aria-checked="option.value === detail.effort"
          @click="emit('reasoning', option.value)">
          {{ option.label }}
        </button>
      </div>
    </div>
    <div v-if="detail.sliders.length" class="modelDetailSection">
      <!-- 有滑动条时上下文与最大输出只在这里显示一次：当前设置 / 模型上限。 -->
      <div v-for="slider in detail.sliders" :key="slider.key" class="limitSlider">
        <div class="modelDetailRow">
          <span class="detailLabel">{{ slider.label }}</span>
          <span class="detailValue">{{ slider.value === slider.max ? formatTokenCount(slider.max) : `${formatTokenCount(slider.value)} / ${formatTokenCount(slider.max)}` }}</span>
        </div>
        <rangeSlider
          v-if="limits"
          :modelValue="slider.value"
          :min="slider.min"
          :max="slider.max"
          :step="1024"
          size="small"
          tone="neutral"
          :aria-label="slider.label"
          @update:modelValue="emit('limit', slider.key, $event, false)"
          @change="emit('limit', slider.key, $event, true)" />
      </div>
      <div v-for="spec in detail.specs" :key="spec.label" class="modelDetailRow">
        <span class="detailLabel">{{ spec.label }}</span>
        <span class="detailValue">{{ spec.value }}</span>
      </div>
    </div>
    <div v-if="detail.pricingRows.length" class="modelDetailSection">
      <span class="sectionTitle">价格</span>
      <div v-for="row in detail.pricingRows" :key="row.label" class="modelDetailRow">
        <span class="detailLabel">{{ row.label }}</span>
        <span class="detailValue pricingValue">{{ row.value }}<span v-if="row.badge" class="priceBadge">{{ row.badge }}</span></span>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { useId } from "vue";
import { IconHelpCircle } from "@tabler/icons-vue";
import type { buildModelPricingRows } from "@coda/nodes-scaffold/nodeAi";
import rangeSlider from "@/components/ui/rangeSlider.vue";
import tooltipHint from "@/components/ui/tooltipHint.vue";

defineProps<{
  detail: {
    label: string; subtitle: string; badges: string[]; effort: string; reasoningHint: string;
    reasoningOptions: { label: string; value: string }[];
    sliders: { key: "context" | "output"; label: string; min: number; max: number; value: number }[];
    specs: { label: string; value: string }[];
    pricingRows: ReturnType<typeof buildModelPricingRows>;
  };
  limits?: boolean;
}>();
// limit 的 commit：拖动中为 false（只跟手改值），松手或键盘调节为 true（这时才保存）。
const emit = defineEmits<{ reasoning: [value: string]; limit: [key: "context" | "output", value: number, commit: boolean] }>();
const reasoningId = useId();
function formatTokenCount(value: number) {
  if (value >= 1048576 && value % 1048576 === 0) return `${value / 1048576}M`;
  if (value >= 1000000 && value % 1000000 === 0) return `${value / 1000000}M`;
  if (value >= 1024 && value % 1024 === 0) return `${value / 1024}K`;
  if (value >= 1000 && value % 1000 === 0) return `${value / 1000}K`;
  return String(value);
}
</script>

<style scoped lang="scss">
.modelDetailCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  color: var(--uiTextSecondary);

  .modelDetailHeader {
    display: flex;
    flex-direction: column;
    gap: 2px;

    .modelDetailTitleRow {
      display: flex;
      align-items: flex-start;
      justify-content: space-between;
      gap: var(--uiSpace8);
    }

    .modelDetailTitle {
      min-width: 0;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      font-weight: 600;
      overflow-wrap: anywhere;
    }

    .modelTypeBadge {
      flex-shrink: 0;
      padding: 0 6px;
      border-radius: var(--uiRadiusSm);
      background: var(--uiBrandTint);
      color: var(--uiBrandText);
      font-size: var(--uiFontCaption);
      line-height: 18px;
      font-weight: 500;
    }

    .modelDetailSubtitle {
      color: var(--uiTextTertiary);
      overflow-wrap: anywhere;
    }

    .modelBadgeList {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace4);
      margin-top: var(--uiSpace4);

      .modelCapabilityBadge {
        padding: 0 6px;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        line-height: 18px;
      }
    }
  }

  .modelDetailSection {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: var(--uiSpace8);
    border-top: 1px dashed var(--uiBorderDefault);

    .sectionHeader {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
    }

    .sectionTitle {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      font-weight: 500;
    }

    .modelDetailRow {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 10px;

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

        // 长上下文另计价的倍数，跟在对应价格后面。
        .priceBadge {
          display: inline-block;
          margin-left: var(--uiSpace4);
          padding: 0 5px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
          font-size: var(--uiFontCaption);
          line-height: var(--uiLineCaption);
          font-weight: 500;
          vertical-align: 1px;
          white-space: nowrap;
        }
      }
    }
  }

  .reasoningHelp {
    display: inline-flex;
    color: var(--uiTextTertiary);
    cursor: help;

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      border-radius: var(--uiRadiusFull);
    }
  }

  .reasoningNone { color: var(--uiTextSecondary); }

  // 档位是纯文字，选中的颜色加深并在下方点一个圆点。
  .reasoningLevels {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--uiSpace12);

    .reasoningLevel {
      position: relative;
      padding: 2px 0 6px;
      border: 0;
      background: none;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
      cursor: pointer;
      transition: color var(--uiDurationFast) var(--uiEaseStandard);

      &::after {
        content: "";
        position: absolute;
        bottom: 0;
        left: 50%;
        width: 4px;
        height: 4px;
        border-radius: var(--uiRadiusFull);
        background: currentcolor;
        opacity: 0;
        transform: translateX(-50%) scale(0.5);
        transition: opacity var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);
      }

      &:hover { color: var(--uiTextPrimary); }

      &.isActive {
        color: var(--uiTextPrimary);
        font-weight: 500;

        &::after { opacity: 1; transform: translateX(-50%) scale(1); }
      }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
        border-radius: var(--uiRadiusSm);
      }
    }
  }

  .limitSlider {
    display: flex;
    flex-direction: column;
  }

  @media (prefers-reduced-motion: reduce) {
    .reasoningLevel, .reasoningLevel::after { transition: none; }
  }
  @media (max-width: 640px), (pointer: coarse) {
    .reasoningLevels { gap: var(--uiSpace4); }
    .reasoningLevels .reasoningLevel { min-width: 44px; min-height: 44px; padding-inline: var(--uiSpace8); }
  }
}
</style>

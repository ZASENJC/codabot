<template>
  <el-popover v-model:visible="settingsVisible" trigger="click" placement="top-start" width="min(340px, calc(100vw - 24px))" :disabled="disabled || (!sizes.length && !ratios.length)" :showArrow="false" :popperStyle="{ padding: '14px' }">
    <template #reference>
      <el-button class="settingsButton" text size="small" :disabled="disabled || (!sizes.length && !ratios.length)" :aria-expanded="settingsVisible" aria-label="图片生成设置">
        <span v-if="ratios.length" class="ratioShape" :style="ratioStyle(ratio)" aria-hidden="true" />
        <span>{{ [...(ratio ? [ratio] : []), ...(size ? [size] : []), '1张'].join(' · ') }}</span>
        <component :is="settingsVisible ? IconChevronDown : IconChevronUp" :size="14" aria-hidden="true" />
      </el-button>
    </template>
    <div class="generationSettings nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop @wheel.stop>
      <div v-if="sizes.length" class="sectionLabel">分辨率</div>
      <el-radio-group v-if="sizes.length" v-model="size" class="sizeOptions" :disabled="disabled" aria-label="图片分辨率">
        <el-radio-button v-for="item in sizes" :key="item" :value="item">{{ item }}</el-radio-button>
      </el-radio-group>
      <div v-if="ratios.length" class="sectionLabel">比例</div>
      <div v-if="ratios.length" class="ratioOptions" role="group" aria-label="图片比例">
        <el-button
          v-for="item in ratios"
          :key="item"
          class="ratioButton"
          :disabled="disabled"
          :aria-label="`比例 ${item}`"
          :aria-pressed="ratio === item"
          @click="ratio = item">
          <span class="ratioContent">
            <span class="ratioShape" :style="ratioStyle(item)" aria-hidden="true" />
            <span>{{ item }}</span>
          </span>
        </el-button>
      </div>
    </div>
  </el-popover>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { ElButton, ElPopover, ElRadioGroup, ElRadioButton } from "element-plus";
import { IconChevronDown, IconChevronUp } from "@tabler/icons-vue";

defineProps<{ sizes: string[]; ratios: string[]; disabled?: boolean }>();
const settingsVisible = ref(false);
const size = defineModel<string>("size", { required: true });
const ratio = defineModel<string>("ratio", { required: true });

function ratioStyle(value: string) {
  const [width = 1, height = 1] = value.split(":").map(Number);
  return { width: `${16 * Math.min(width / height, 1)}px`, height: `${16 * Math.min(height / width, 1)}px` };
}
</script>

<style scoped lang="scss">
.ratioShape {
  display: inline-block;
  flex-shrink: 0;
  border: 1px solid currentColor;
  border-radius: 2px;
  box-sizing: border-box;
}

.settingsButton {
  flex-shrink: 0;
  :deep(> span) { gap: var(--uiSpace6); }
}

.generationSettings {
  text-align: left;
  .sectionLabel {
    margin-bottom: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
  }

  .sizeOptions {
    display: flex;
    gap: var(--uiSpace6);
    margin-bottom: var(--uiSpace16);
    .el-radio-button {
      flex: 1;
      --el-radio-button-checked-bg-color: var(--uiBrandTint);
      --el-radio-button-checked-text-color: var(--uiBrandText);
      --el-radio-button-checked-border-color: transparent;

      :deep(.el-radio-button__inner) {
        width: 100%;
        padding: 8px 12px;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        box-shadow: none;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      }

      &.is-active :deep(.el-radio-button__inner) {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }
    }
  }

  .ratioOptions {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: var(--uiSpace8);

    .ratioButton {
      height: 60px;
      margin: 0;
      padding: 8px 4px;
      border-radius: var(--uiRadiusMd);
      color: var(--uiTextSecondary) !important;
      background: var(--uiFillSubtle) !important;

      &:hover:not(:disabled) {
        color: var(--uiTextPrimary) !important;
        background: var(--uiFillDefault) !important;
      }

      &[aria-pressed="true"] {
        color: var(--uiTextPrimary) !important;
        background: var(--uiFillStrong) !important;
      }

      .ratioContent {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--uiSpace8);
        font-size: var(--uiFontLabel);
        font-variant-numeric: tabular-nums;
      }
    }
  }
}
</style>

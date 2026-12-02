<template>
  <el-popover v-model:visible="settingsVisible" trigger="click" placement="top-start" width="min(380px, calc(100vw - 24px))" :disabled="disabled" :showArrow="false" :popperStyle="{ padding: '16px' }">
    <template #reference>
      <el-button class="settingsButton" text size="small" :disabled="disabled" :aria-expanded="settingsVisible" aria-label="音频生成设置">
        <icon-adjustments-horizontal :size="15" aria-hidden="true" />
        <span>{{ (videoDuration ?? duration) ? `${videoDuration ?? duration}s · ` : "" }}{{ formatLabels[format] ?? format }}</span>
        <component :is="settingsVisible ? IconChevronDown : IconChevronUp" :size="14" aria-hidden="true" />
      </el-button>
    </template>
    <div class="generationSettings nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop @wheel.stop>
      <div class="settingsHeader">
        <icon-adjustments-horizontal :size="17" aria-hidden="true" />
        <span>音频参数</span>
      </div>
      <div class="settingsFields">
        <div class="settingField">
          <span class="fieldLabel">输出格式</span>
          <el-segmented v-model="format" :options="formats" :disabled="disabled" block aria-label="音频输出格式" />
        </div>
        <div class="settingField">
          <span class="fieldLabel">生成时长</span>
          <el-input-number v-model="duration" :min="1" :max="3600" :step="1" controlsPosition="right" placeholder="自动" :disabled="disabled" />
        </div>
        <span v-if="videoDuration">已读取连线视频 {{ videoDuration }} 秒</span>
      </div>
      <div class="settingsSummary">{{ (videoDuration ?? duration) ? `${videoDuration ?? duration}s · ` : "" }}{{ formatLabels[format] ?? format }}</div>
    </div>
  </el-popover>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { ElButton, ElInputNumber, ElPopover, ElSegmented } from "element-plus";
import { IconAdjustmentsHorizontal, IconChevronDown, IconChevronUp } from "@tabler/icons-vue";
import { formatOptions } from "../audioSettings";

defineProps<{ disabled?: boolean; videoDuration?: number }>();
const settingsVisible = ref(false);
const format = defineModel<string>("format", { required: true });
const duration = defineModel<number | undefined>("duration");
const formatLabels: Record<string, string> = { wav: "WAV", mp3: "MP3", pcm: "PCM", ogg_opus: "Ogg Opus" };
const formats = formatOptions.map(value => ({ label: value === "ogg_opus" ? "Opus" : formatLabels[value], value }));
</script>

<style scoped lang="scss">
.settingsButton {
  flex-shrink: 0;
  :deep(> span) { gap: var(--uiSpace6); }
}

.generationSettings {
  text-align: left;

  .settingsHeader {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    margin-bottom: var(--uiSpace16);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
  }

  .settingsFields {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);

    .settingField {
      display: flex;
      align-items: center;
      gap: var(--uiSpace12);

      .fieldLabel {
        flex: 0 0 60px;
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }

      .el-segmented {
        flex: 1;
        min-width: 0;
        --el-border-radius-base: var(--uiRadiusFull);
        --el-segmented-item-selected-bg-color: var(--uiBgElevated);
        --el-segmented-item-selected-color: var(--uiTextPrimary);

        :deep(.el-segmented__item) { min-width: 0; padding: 0 var(--uiSpace6); border-radius: var(--uiRadiusFull); }
        :deep(.el-segmented__item-label) { font-size: var(--uiFontLabel); }
      }
    }
  }

  .settingsSummary {
    margin-top: var(--uiSpace16);
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
}
</style>

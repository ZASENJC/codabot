<template>
  <div v-if="columnKey === 'usageTime'" class="cellStack">
    <span class="monoCompact">{{ formatDateTime(row.createdAt) }}</span>
    <span :class="['stateSubText', `tone${capitalize(stateMeta.tone)}`]">{{ stateMeta.label }}</span>
  </div>

  <div v-else-if="columnKey === 'usageChannel'" class="cellStack" :title="channelMeta.full">
    <span class="channelPrimary">{{ channelMeta.primary }}</span>
    <span v-if="channelMeta.secondary" class="subTruncate">{{ channelMeta.secondary }}</span>
  </div>

  <span v-else-if="columnKey === 'usageUser'" class="userName" :title="userMeta.name">{{ userMeta.name }}</span>

  <div v-else-if="columnKey === 'usageGroup'" class="cellStack">
    <span class="groupPill" :title="groupMeta.badge">
      <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <circle cx="5.5" cy="10.5" r="3" stroke="currentColor" stroke-width="1.5" />
        <path d="M7.8 8.2L13.5 2.5M11 5L13 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
      <span class="pillTruncate">{{ groupMeta.badge }}</span>
    </span>
    <div v-if="groupMeta.subGroup || groupMeta.ratioText" class="groupSubRow">
      <span v-if="groupMeta.subGroup" class="groupSubName" :title="groupMeta.subGroup">{{ groupMeta.subGroup }}</span>
      <span v-if="groupMeta.ratioText" class="monoMuted">{{ groupMeta.ratioText }}</span>
    </div>
  </div>

  <div v-else-if="columnKey === 'usageModel'" class="modelCell">
    <span class="modelPill" :title="row.modelId">
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <path d="M8 2L13 4.8V11.2L8 14L3 11.2V4.8L8 2Z" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
        <path d="M3 4.8L8 7.6L13 4.8M8 7.6V14" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" />
      </svg>
      <span class="modelName monoPrimary">{{ row.modelId }}</span>
    </span>
  </div>

  <div v-else-if="columnKey === 'usageStream'" class="cellStack">
    <span :class="['streamLabel', streamMeta.isStream ? 'isStream' : 'isSync']">{{ streamMeta.label }}</span>
    <span v-if="streamMeta.tps" class="monoMuted">{{ streamMeta.tps }}</span>
  </div>

  <div v-else-if="columnKey === 'usageTokens'" class="cellStack">
    <template v-if="isNonTokenMedia">
      <span class="monoMuted">{{ mediaTypeLabels[row.mediaType] ?? row.mediaType }} · 按次</span>
    </template>
    <template v-else>
      <div class="tokenLine monoPrimary">
        <svg class="tokenArrow" width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 3V13M4.5 9.5L8 13L11.5 9.5" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <span>{{ formatInt(row.inputTokens) }}</span>
      </div>
      <div class="tokenLine monoPrimary">
        <svg class="tokenArrow" width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M8 13V3M4.5 6.5L8 3L11.5 6.5" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <span>{{ formatInt(row.outputTokens) }}</span>
        <span
          v-if="cacheBadge"
          class="cacheRateChip"
          :title="`缓存读取 ${formatInt(row.cachedTokens)} Token`"
        >
          {{ cacheBadge }}
        </span>
      </div>
    </template>
  </div>

  <div v-else-if="columnKey === 'usageCost'" class="cellStack">
    <span class="costPill monoPrimary">{{ row.tenant === "coda" ? `积分 ${row.pointsCharged}` : "站点直扣" }}</span>
    <span v-if="row.platformSubsidyPoints && row.platformSubsidyPoints !== '0'" class="monoMuted">
      补贴 {{ row.platformSubsidyPoints }}
    </span>
  </div>

  <div v-else-if="columnKey === 'usageLatency'" class="latencyCell">
    <template v-if="row.durationMs || row.firstTokenMs">
      <span :class="['latencyBar', `bar${capitalize(latencyTone)}`]" aria-hidden="true"></span>
      <div class="cellStack">
        <div v-if="row.firstTokenMs" class="latencyRow">
          <span class="latencyLabel">首字</span>
          <span :class="['monoPrimary', `latencyText${capitalize(latencyTone)}`]">{{ formatSeconds(row.firstTokenMs) }}</span>
        </div>
        <div class="latencyRow">
          <span class="latencyLabel">耗时</span>
          <span :class="['monoPrimary', `latencyText${capitalize(latencyTone)}`]">{{ formatSeconds(row.durationMs) }}</span>
        </div>
      </div>
    </template>
    <span v-else class="monoMuted">-</span>
  </div>

  <div v-else-if="columnKey === 'usageSummary'" class="summaryCell">
    <div class="summaryTextGroup" :title="pricingSummary.main">
      <span class="summaryMain">{{ pricingSummary.main }}</span>
      <span v-if="pricingSummary.extra" class="summaryExtra monoMuted">{{ pricingSummary.extra }}</span>
    </div>
    <button
      v-if="row.resolvable"
      type="button"
      class="resolveInlineBtn"
      @click.stop="emit('resolve')"
    >
      处置
    </button>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { SsoAdminUsageItem } from "./adminApi";
import {
  formatCacheRateBadge,
  formatDateTime,
  formatInlinePricingSummary,
  formatInt,
  formatSeconds,
  formatUsageChannel,
  formatUsageGroup,
  formatUsageStream,
  formatUsageUser,
  latencyToneOf,
  mediaTypeLabels,
  usageStateMeta,
} from "./usageFormat";

const props = defineProps<{
  row: SsoAdminUsageItem;
  columnKey: string;
}>();

const emit = defineEmits<{
  resolve: [];
}>();

const stateMeta = computed(() => usageStateMeta(props.row));
const channelMeta = computed(() => formatUsageChannel(props.row));
const userMeta = computed(() => formatUsageUser(props.row));
const groupMeta = computed(() => formatUsageGroup(props.row));
const streamMeta = computed(() => formatUsageStream(props.row));
const cacheBadge = computed(() => formatCacheRateBadge(props.row));
const latencyTone = computed(() => latencyToneOf(props.row.durationMs));
const pricingSummary = computed(() => formatInlinePricingSummary(props.row));

const isNonTokenMedia = computed(() =>
  props.row.mediaType !== "text" && props.row.inputTokens === 0 && props.row.outputTokens === 0,
);

function capitalize(text: string): string {
  return text ? text[0]!.toUpperCase() + text.slice(1) : "";
}
</script>

<style lang="scss" scoped>
.cellStack {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace2);
  min-width: 0;
}

.monoPrimary {
  font-family: var(--uiFontMono);
  font-variant-numeric: tabular-nums;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.monoCompact {
  font-family: var(--uiFontMono);
  font-variant-numeric: tabular-nums;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.monoMuted {
  font-family: var(--uiFontMono);
  font-variant-numeric: tabular-nums;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

.stateSubText {
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-weight: 500;

  &.toneSuccess { color: var(--uiSuccessText); }
  &.toneInfo { color: var(--uiInfoText); }
  &.toneWarning { color: var(--uiWarningText); }
  &.toneDanger { color: var(--uiDangerText); }
  &.toneNeutral { color: var(--uiTextTertiary); }
}

.channelPrimary {
  max-width: 108px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-weight: 600;
}

.subTruncate {
  max-width: 108px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
}

.userName {
  display: inline-block;
  max-width: 108px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  vertical-align: middle;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-weight: 500;
}

.groupPill {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  max-width: 116px;
  padding: var(--uiSpace2) var(--uiSpace6);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  font-weight: 600;

  svg {
    flex-shrink: 0;
    color: var(--uiTextSecondary);
  }

  .pillTruncate {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
}

.groupSubRow {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  max-width: 116px;

  .groupSubName {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--uiInfoText);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }
}

.modelCell {
  display: inline-flex;
  align-items: center;

  .modelPill {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    max-width: 148px;
    padding: var(--uiSpace2) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);

    svg {
      flex-shrink: 0;
      color: var(--uiInfoIcon);
    }

    .modelName {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 500;
    }
  }
}

.streamLabel {
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  font-weight: 500;

  &.isStream { color: var(--uiInfoText); }
  &.isSync { color: var(--uiTextSecondary); }
}

.tokenLine {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace4);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  .tokenArrow {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }
}

.cacheRateChip {
  margin-left: var(--uiSpace2);
  padding: 0 var(--uiSpace6);
  border-radius: var(--uiRadiusSm);
  background: var(--uiInfoTint);
  color: var(--uiInfoText);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  font-weight: 600;
}

.costPill {
  display: inline-flex;
  align-items: center;
  padding: var(--uiSpace2) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillDefault);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-weight: 600;
}

.latencyCell {
  display: inline-flex;
  align-items: stretch;
  gap: var(--uiSpace8);

  .latencyBar {
    width: 3px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBorderDefault);

    &.barFast { background: var(--uiSuccessIcon); }
    &.barWarn { background: var(--uiWarningIcon); }
    &.barSlow { background: var(--uiDangerIcon); }
  }

  .latencyRow {
    display: inline-flex;
    align-items: baseline;
    gap: var(--uiSpace4);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    .latencyLabel {
      color: var(--uiTextSecondary);
    }

    .monoPrimary {
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }

    .latencyTextFast { color: var(--uiSuccessText); }
    .latencyTextWarn { color: var(--uiWarningText); }
    .latencyTextSlow { color: var(--uiDangerText); }
  }
}

.summaryCell {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);

  .summaryTextGroup {
    display: inline-flex;
    align-items: baseline;
    gap: var(--uiSpace4);
    min-width: 0;

    .summaryMain {
      max-width: 148px;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      color: var(--uiTextPrimary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
      font-weight: 600;
    }

    .summaryExtra {
      flex-shrink: 0;
    }
  }

  .resolveInlineBtn {
    min-height: 26px;
    padding: var(--uiSpace2) var(--uiSpace8);
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-weight: 600;

    &:hover:not(:disabled) {
      background: var(--uiFillStrong);
      color: var(--uiTextPrimary);
    }
  }
}
</style>

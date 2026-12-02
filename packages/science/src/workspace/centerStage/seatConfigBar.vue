<template>
  <div class="seatConfigBar">
    <div class="presetRow">
      <span class="barLabel">研讨预设</span>
      <div class="presetButtons">
        <button
          v-for="preset in roundtablePresets"
          :key="preset.id"
          type="button"
          class="presetBtn"
          :title="preset.description"
          :disabled="disabled"
          @click="applyPreset(preset)">
          {{ preset.label }}
        </button>
      </div>

      <div class="barRightControls">
        <label class="reviewSwitchLabel">
          <input v-model="enablePeerReview" type="checkbox" class="nativeToggle" :disabled="disabled" />
          <span class="toggleTrack" aria-hidden="true"><span class="toggleThumb" /></span>
          <span>匿名互评表决</span>
        </label>
        <button
          type="button"
          class="toggleExpandBtn"
          :aria-expanded="expanded"
          @click="expanded = !expanded">
          <span>{{ expanded ? "收起席位" : `展开配置 (${seats.length} 席 + 主持)` }}</span>
          <icon-chevron-down class="chevronIcon" :class="{ open: expanded }" :size="14" aria-hidden="true" />
        </button>
      </div>
    </div>

    <!-- 重复模型防同质化告警 -->
    <div v-if="hasDuplicateModels" class="homogeneityWarning" role="alert">
      <icon-alert-triangle :size="14" class="warnIcon" aria-hidden="true" />
      <span>检测到重复模型：圆桌建议为 2–4 个研讨席位配置不同模型（避免同系同质化附和）</span>
    </div>

    <!-- 紧凑摘要条（收起态仍透明展示模型与思考档位） -->
    <div v-if="!expanded" class="compactSummaryRow">
      <span v-for="(seat, idx) in seats" :key="seat.seatId" class="summaryChip">
        <span class="seatDot" :style="{ background: `var(--uiNode${roundtableSeatColorIndex(idx)}Mid)` }" />
        <span class="chipRole">@{{ seat.roleName || `席位${idx + 1}` }}</span>
        <modelIcon v-if="seat.modelId" :model="seat.modelId" :size="13" />
        <span class="chipModel">{{ modelDisplayLabel(seat.modelId) }}</span>
        <span class="chipThinking">思考:{{ thinkingLevelLabels[seat.thinkingLevel] }}</span>
      </span>
      <span class="summaryChip moderator">
        <icon-gavel :size="12" aria-hidden="true" />
        <span class="chipRole">主持</span>
        <modelIcon v-if="moderator.modelId" :model="moderator.modelId" :size="13" />
        <span class="chipModel">{{ modelDisplayLabel(moderator.modelId) }}</span>
        <span class="chipThinking">思考:{{ thinkingLevelLabels[moderator.thinkingLevel] }}</span>
      </span>
    </div>

    <!-- 展开详细配置 -->
    <div v-else class="expandedSeatGrid">
      <div v-for="(seat, idx) in seats" :key="seat.seatId" class="seatCard">
        <div class="seatCardHead">
          <span
            class="seatColorTag"
            :style="{
              background: `var(--uiNode${roundtableSeatColorIndex(idx)}Tint)`,
              color: `var(--uiNode${roundtableSeatColorIndex(idx)}Text)`,
            }">
            席位 {{ idx + 1 }}
          </span>
          <input
            v-model="seat.roleName"
            type="text"
            class="roleNameInput"
            maxlength="24"
            placeholder="席位角色名"
            :disabled="disabled"
            aria-label="席位角色名称" />
          <button
            v-if="seats.length > 2"
            type="button"
            class="removeSeatBtn"
            :disabled="disabled"
            :aria-label="`移除席位 ${seat.roleName}`"
            @click="removeSeat(idx)">
            <icon-x :size="13" aria-hidden="true" />
          </button>
        </div>

        <div class="seatSelectors">
          <selectBox
            :modelValue="seat.modelId"
            size="small"
            filterable
            class="modelPick"
            placeholder="选择异构模型"
            ariaLabel="选择席位模型"
            :disabled="disabled"
            @change="updateSeatModel(idx, String($event))">
            <template #prefix>
              <modelIcon v-if="seat.modelId" :model="seat.modelId" :size="14" />
            </template>
            <selectOption
              v-for="m in availableModels"
              :key="m.id"
              :label="m.label"
              :value="m.id" />
          </selectBox>

          <selectBox
            :modelValue="seat.thinkingLevel"
            size="small"
            class="thinkingPick"
            ariaLabel="选择席位思考强度"
            :disabled="disabled"
            @change="seat.thinkingLevel = String($event) as ThinkingLevel">
            <selectOption
              v-for="lvl in thinkingOptionsFor(seat.modelId)"
              :key="lvl"
              :label="`思考:${thinkingLevelLabels[lvl]}`"
              :value="lvl" />
          </selectBox>
        </div>
      </div>

      <!-- 添加席位按钮 (上限 4 席) -->
      <button
        v-if="seats.length < 4"
        type="button"
        class="addSeatCard"
        :disabled="disabled"
        @click="addSeat">
        <icon-plus :size="16" aria-hidden="true" />
        <span>添加研讨席位 ({{ seats.length }}/4)</span>
      </button>

      <!-- 主持收束席位 -->
      <div class="seatCard moderatorCard">
        <div class="seatCardHead">
          <span class="moderatorBadge">
            <icon-gavel :size="12" aria-hidden="true" />
            <span>主持收束席位</span>
          </span>
          <span class="moderatorNote">负责综合盲答与表决</span>
        </div>
        <div class="seatSelectors">
          <selectBox
            :modelValue="moderator.modelId"
            size="small"
            filterable
            class="modelPick"
            placeholder="选择主持模型"
            ariaLabel="选择主持模型"
            :disabled="disabled"
            @change="updateModeratorModel(String($event))">
            <template #prefix>
              <modelIcon v-if="moderator.modelId" :model="moderator.modelId" :size="14" />
            </template>
            <selectOption
              v-for="m in availableModels"
              :key="m.id"
              :label="m.label"
              :value="m.id" />
          </selectBox>
          <selectBox
            :modelValue="moderator.thinkingLevel"
            size="small"
            class="thinkingPick"
            ariaLabel="选择主持思考强度"
            :disabled="disabled"
            @change="moderator.thinkingLevel = String($event) as ThinkingLevel">
            <selectOption
              v-for="lvl in thinkingOptionsFor(moderator.modelId)"
              :key="lvl"
              :label="`思考:${thinkingLevelLabels[lvl]}`"
              :value="lvl" />
          </selectBox>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { IconAlertTriangle, IconChevronDown, IconGavel, IconPlus, IconX } from "@tabler/icons-vue";
import { modelIcon } from "@coda/model-icons";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import type { RoundtableModeratorConfig, RoundtableSeatConfig } from "../../api";
import { useScienceHost } from "../../host";
import {
  pickDistinctModelsForPreset,
  resolveActiveThinkingLevel,
  resolveModelThinkingLevels,
  roundtablePresets,
  roundtableSeatColorIndex,
  thinkingLevelLabels,
  type RoundtablePreset,
} from "../../presets";

const {
  availableModels,
  defaultModelId,
  defaultThinkingLevel,
  toast,
  components: { selectBox, selectOption },
} = useScienceHost();

defineProps<{ disabled?: boolean }>();

const seats = defineModel<RoundtableSeatConfig[]>("seats", { required: true });
const moderator = defineModel<RoundtableModeratorConfig>("moderator", { required: true });
const enablePeerReview = defineModel<boolean>("enablePeerReview", { default: true });

const expanded = ref(false);

const hasDuplicateModels = computed(() => {
  const chosen = seats.value.map(s => s.modelId).filter(Boolean);
  return chosen.length > 1 && new Set(chosen).size < chosen.length;
});

function findModel(modelId: string) {
  return availableModels.value.find(item => item.id === modelId);
}

function modelDisplayLabel(modelId: string): string {
  return findModel(modelId)?.label || modelId || "未选择模型";
}

function thinkingOptionsFor(modelId: string) {
  return resolveModelThinkingLevels(findModel(modelId));
}

function updateSeatModel(index: number, modelId: string) {
  const target = seats.value[index];
  if (!target) return;
  target.modelId = modelId;
  target.thinkingLevel = resolveActiveThinkingLevel(findModel(modelId), target.thinkingLevel, defaultThinkingLevel.value);
}

function updateModeratorModel(modelId: string) {
  moderator.value.modelId = modelId;
  moderator.value.thinkingLevel = resolveActiveThinkingLevel(
    findModel(modelId),
    moderator.value.thinkingLevel,
    defaultThinkingLevel.value,
  );
}

function applyPreset(preset: RoundtablePreset) {
  const result = pickDistinctModelsForPreset(preset, availableModels.value, defaultModelId.value, defaultThinkingLevel.value);
  seats.value = result.seats;
  moderator.value = result.moderator;
  enablePeerReview.value = result.enablePeerReview;
  if (result.hasDuplicateModels) {
    toast.warning(`已套用「${preset.label}」，但当前可用模型少于席位数，请补充或切换不同模型以防同质化`);
  } else {
    toast.success(`已套用「${preset.label}」`);
  }
}

function addSeat() {
  if (seats.value.length >= 4) return;
  const used = new Set(seats.value.map(s => s.modelId));
  const nextModel = availableModels.value.find(m => !used.has(m.id)) ?? availableModels.value[0];
  seats.value = [
    ...seats.value,
    {
      seatId: `seat-${Date.now().toString(36)}`,
      roleName: `补充视角${seats.value.length + 1}`,
      modelId: nextModel?.id ?? defaultModelId.value ?? "",
      thinkingLevel: resolveActiveThinkingLevel(nextModel, "medium", defaultThinkingLevel.value),
    },
  ];
}

function removeSeat(index: number) {
  if (seats.value.length <= 2) return;
  seats.value = seats.value.filter((_, idx) => idx !== index);
}
</script>

<style scoped lang="scss">
.seatConfigBar {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .presetRow {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace6);

    .barLabel {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
    }

    .presetButtons {
      display: flex;
      flex-wrap: wrap;
      gap: var(--uiSpace4);

      .presetBtn {
        height: 24px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        cursor: pointer;

        &:hover:not(:disabled) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
        &:disabled { opacity: 0.4; cursor: not-allowed; }
      }
    }

    .barRightControls {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      margin-left: auto;

      .reviewSwitchLabel {
        position: relative;
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        cursor: pointer;
        user-select: none;

        .nativeToggle {
          position: absolute;
          opacity: 0;
          width: 1px;
          height: 1px;

          &:focus-visible + .toggleTrack {
            background: var(--uiBrandTintStrong);
          }

          &:checked + .toggleTrack {
            background: var(--uiBrand);
            box-shadow: none;
            .toggleThumb { transform: translateX(11px); background: var(--uiTextOnBrand); }
          }
        }

        .toggleTrack {
          display: inline-flex;
          align-items: center;
          width: 28px;
          height: 16px;
          padding: 2px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillStrong);
          box-shadow: inset 0 0 0 1px var(--uiBorderControl);
          transition: background-color var(--uiDurationInstant) var(--uiEaseStandard);

          .toggleThumb {
            width: 12px;
            height: 12px;
            border-radius: var(--uiRadiusFull);
            background: var(--uiBorderControl);
            transition: transform var(--uiDurationSpringSnappy) var(--uiSpringSnappy);
          }
        }
      }

      .toggleExpandBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 24px;
        padding: 0 var(--uiSpace8);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBgElevated);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        cursor: pointer;

        &:hover { background: var(--uiFillDefault); }
        &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }

        .chevronIcon {
          transition: transform var(--uiDurationFast) var(--uiEaseStandard);
          &.open { transform: rotate(180deg); }
        }
      }
    }
  }

  .homogeneityWarning {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace4) var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font-size: var(--uiFontCaption);

    .warnIcon { flex-shrink: 0; color: var(--uiWarningIcon); }
  }

  .compactSummaryRow {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace6);

    .summaryChip {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      padding: var(--uiSpace2) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiBgNode);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);

      &.moderator {
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
      }

      .seatDot {
        width: 7px;
        height: 7px;
        border-radius: var(--uiRadiusFull);
      }

      .chipRole { font-weight: 600; }
      .chipModel { color: var(--uiTextSecondary); max-width: 110px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
      .chipThinking { color: var(--uiTextTertiary); }
    }
  }

  .expandedSeatGrid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
    gap: var(--uiSpace12);
    margin-top: var(--uiSpace4);

    .seatCard {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgNode);
      box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);

      &.moderatorCard {
        background: var(--uiBgElevated);
        box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
      }

      .seatCardHead {
        display: flex;
        align-items: center;
        gap: var(--uiSpace6);

        .seatColorTag,
        .moderatorBadge {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;
          padding: 0 var(--uiSpace8);
          height: 20px;
          border-radius: var(--uiRadiusFull);
          font-size: var(--uiFontCaption);
          font-weight: 600;
          font-variant-numeric: tabular-nums;
        }

        .moderatorBadge {
          background: var(--uiBrandTint);
          color: var(--uiBrandText);
        }

        .moderatorNote {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontCaption);
        }

        .roleNameInput {
          flex: 1;
          min-width: 0;
          height: 24px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          font-size: var(--uiFontCaption);
          font-weight: 600;
          caret-color: var(--uiBrand);
          transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillStrong); }
          &:focus {
            outline: none;
            background: var(--uiBgElevated);
            box-shadow: var(--uiSurfaceRim), var(--uiShadowNode);
          }
        }

        .removeSeatBtn {
          display: inline-grid;
          place-items: center;
          width: 20px;
          height: 20px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;

          &:hover:not(:disabled) { background: var(--uiDangerTint); color: var(--uiDangerText); }
          &:focus-visible { outline: none; background: var(--uiDangerTintHover); color: var(--uiDangerText); }
        }
      }

      .seatSelectors {
        display: grid;
        grid-template-columns: 1fr 96px;
        gap: var(--uiSpace6);
      }
    }

    .addSeatCard {
      display: flex;
      align-items: center;
      justify-content: center;
      gap: var(--uiSpace6);
      min-height: 70px;
      border: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
      font-weight: 500;
      cursor: pointer;

      &:hover:not(:disabled) { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiBrandTintStrong); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }
  }
}
</style>

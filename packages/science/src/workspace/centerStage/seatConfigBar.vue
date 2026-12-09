<template>
  <div class="seatConfigBar" role="region" aria-label="圆桌席位配置">
    <header class="configHeader">
      <div class="presetScroll" role="list" aria-label="圆桌预设">
        <div
          v-for="preset in visibleBuiltInPresets"
          :key="preset.id"
          class="presetPill"
          :class="{ active: activePresetId === preset.id }"
          role="listitem">
          <button
            type="button"
            class="presetApply"
            :disabled="disabled"
            :title="preset.description"
            @click="applyBuiltInPreset(preset)">
            {{ preset.label }}
          </button>
          <button
            type="button"
            class="presetRemove"
            :disabled="disabled || savingPreset"
            :aria-label="`删除内置预设 ${preset.label}`"
            title="删除此预设"
            @click.stop="removeBuiltInPreset(preset)">
            <icon-x :size="11" aria-hidden="true" />
          </button>
        </div>

        <div
          v-for="preset in customPresets"
          :key="preset.id"
          class="presetPill"
          :class="{ active: activePresetId === preset.id }"
          role="listitem">
          <button
            type="button"
            class="presetApply"
            :disabled="disabled"
            :title="`套用自定义预设「${preset.label}」`"
            @click="applyCustomPreset(preset)">
            {{ preset.label }}
          </button>
          <button
            type="button"
            class="presetRemove"
            :disabled="disabled || savingPreset"
            :aria-label="`删除预设 ${preset.label}`"
            title="删除此预设"
            @click.stop="removeCustomPreset(preset)">
            <icon-x :size="11" aria-hidden="true" />
          </button>
        </div>
      </div>

      <div class="headerActions">
        <button
          v-if="hasHiddenBuiltInPresets"
          type="button"
          class="headerActionBtn"
          :disabled="disabled || savingPreset"
          title="恢复全部默认内置圆桌预设"
          @click="restoreBuiltInPresets">
          <icon-rotate-clockwise :size="13" aria-hidden="true" />
          <span>恢复默认</span>
        </button>
        <button
          type="button"
          class="headerActionBtn"
          :class="{ active: saveOpen }"
          :disabled="disabled || savingPreset"
          title="将当前席位、角色、模型与互评设置保存为自定义预设"
          @click="toggleSaveBar">
          <icon-bookmark-plus :size="13" aria-hidden="true" />
          <span>保存预设</span>
        </button>
        <button
          type="button"
          class="headerActionBtn"
          aria-label="收起圆桌配置"
          title="收起配置"
          @click="emit('collapse')">
          <icon-chevron-up :size="14" aria-hidden="true" />
          <span>收起</span>
        </button>
      </div>
    </header>

    <transition name="sciPanelDown">
      <form v-if="saveOpen" class="savePresetBar" @submit.prevent="confirmSavePreset">
        <input
          ref="saveNameInputRef"
          v-model="saveNameDraft"
          type="text"
          class="saveNameInput"
          maxlength="24"
          :disabled="savingPreset"
          placeholder="输入预设名称（同名将覆盖已有自定义预设）"
          aria-label="预设名称"
          @keydown.esc.prevent="!savingPreset && (saveOpen = false)" />
        <button type="submit" class="saveConfirmBtn" :disabled="savingPreset || !saveNameDraft.trim()">{{ savingPreset ? "保存中…" : "保存" }}</button>
        <button type="button" class="saveCancelBtn" :disabled="savingPreset" @click="saveOpen = false">取消</button>
      </form>
    </transition>

    <transition name="sciPanelDown">
      <div v-if="hasDuplicateModels" class="homogeneityWarning" role="alert">
        <icon-alert-triangle :size="13" class="warnIcon" aria-hidden="true" />
        <span>存在重复模型，建议各席位选择不同模型以防同质化</span>
      </div>
    </transition>

    <div class="seatTable">
      <div class="seatTableHeader" aria-hidden="true">
        <span />
        <span>角色</span>
        <span>模型</span>
        <span>思考</span>
        <span />
      </div>

      <transition-group name="sciListItem" tag="div" class="seatRowsList">
        <div v-for="(seat, idx) in seats" :key="seat.seatId" class="seatRow">
          <span
            class="seatDot"
            :style="{ background: `var(--uiNode${roundtableSeatColorIndex(idx)}Mid)` }"
            aria-hidden="true" />
          <input
            v-model="seat.roleName"
            type="text"
            class="roleNameInput"
            maxlength="24"
            placeholder="席位角色"
            :disabled="disabled"
            aria-label="席位角色名称" />
          <div class="cellPick cellModel">
            <modelSelect
              :modelValue="seat.modelId"
              class="modelPick"
              placeholder="选择模型"
              ariaLabel="选择席位模型"
              :disabled="disabled"
              @change="updateSeatModel(idx, $event)" />
          </div>
          <div class="cellPick cellThinking">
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
                :label="thinkingLevelLabels[lvl]"
                :value="lvl" />
            </selectBox>
          </div>
          <div class="cellRemove">
            <button
              v-if="seats.length > 2"
              type="button"
              class="removeSeatBtn"
              :disabled="disabled"
              :aria-label="`移除席位 ${seat.roleName || idx + 1}`"
              title="移除此席位"
              @click="removeSeat(idx)">
              <icon-x :size="13" aria-hidden="true" />
            </button>
          </div>
        </div>
      </transition-group>

      <div class="seatRow moderatorRow">
        <icon-gavel :size="14" class="moderatorIcon" aria-hidden="true" />
        <span class="moderatorRoleLabel">主持收束</span>
        <div class="cellPick cellModel">
          <modelSelect
            :modelValue="moderator.modelId"
            class="modelPick"
            placeholder="选择主持模型"
            ariaLabel="选择主持模型"
            :disabled="disabled"
            @change="updateModeratorModel($event)" />
        </div>
        <div class="cellPick cellThinking">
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
              :label="thinkingLevelLabels[lvl]"
              :value="lvl" />
          </selectBox>
        </div>
        <div class="cellRemove" />
      </div>
    </div>

    <footer class="configFooter">
      <button
        v-if="seats.length < 4"
        type="button"
        class="addSeatBtn"
        :disabled="disabled"
        @click="addSeat">
        <icon-plus :size="13" aria-hidden="true" />
        <span>添加席位 ({{ seats.length }}/4)</span>
      </button>
      <span v-else class="seatCapHint tabularNums">已满 4 个研讨席位</span>

      <label class="reviewSwitchLabel">
        <input v-model="enablePeerReview" type="checkbox" class="nativeToggle" :disabled="disabled" />
        <span class="toggleTrack" aria-hidden="true"><span class="toggleThumb" /></span>
        <span>匿名互评表决</span>
      </label>
    </footer>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { IconAlertTriangle, IconBookmarkPlus, IconChevronUp, IconGavel, IconPlus, IconRotateClockwise, IconX } from "@tabler/icons-vue";
import type { ThinkingLevel } from "@coda/contracts/modelReasoning";
import { scienceErrorMessage, type RoundtableModeratorConfig, type RoundtableSeatConfig } from "../../api";
import { useScienceHost } from "../../host";
import modelSelect from "../modelSelect.vue";
import {
  deleteCustomRoundtablePreset,
  hideBuiltInRoundtablePreset,
  loadCustomRoundtablePresets,
  loadHiddenBuiltInRoundtablePresets,
  maxCustomRoundtablePresets,
  pickDistinctModelsForPreset,
  resolveActiveThinkingLevel,
  resolveCustomRoundtablePreset,
  resolveModelThinkingLevels,
  restoreBuiltInRoundtablePresets,
  roundtableSeatColorIndex,
  saveCustomRoundtablePreset,
  thinkingLevelLabels,
  visibleBuiltInRoundtablePresets,
  type CustomRoundtablePreset,
  type RoundtablePreset,
} from "../../presets";

const {
  settings,
  availableModels,
  defaultModelId,
  defaultThinkingLevel,
  toast,
  confirmDialog,
  components: { selectBox, selectOption },
} = useScienceHost();

defineProps<{ disabled?: boolean }>();

const emit = defineEmits<{ collapse: [] }>();

const customRoundtableLabel = "自定义圆桌";

const seats = defineModel<RoundtableSeatConfig[]>("seats", { required: true });
const moderator = defineModel<RoundtableModeratorConfig>("moderator", { required: true });
const enablePeerReview = defineModel<boolean>("enablePeerReview", { default: true });
const presetLabel = defineModel<string>("presetLabel", { default: "" });

const customPresets = ref<CustomRoundtablePreset[]>(loadCustomRoundtablePresets());
const hiddenBuiltInPresetIds = ref<string[]>(loadHiddenBuiltInRoundtablePresets());
const visibleBuiltInPresets = computed(() => visibleBuiltInRoundtablePresets(hiddenBuiltInPresetIds.value));
const hasHiddenBuiltInPresets = computed(() => hiddenBuiltInPresetIds.value.length > 0);
const saveOpen = ref(false);
const savingPreset = ref(false);
const saveNameDraft = ref("");
const saveNameInputRef = ref<HTMLInputElement>();
const lastCustomPresetName = ref("");

function configSignature(
  seatList: readonly RoundtableSeatConfig[],
  mod: RoundtableModeratorConfig,
  peerReview: boolean,
): string {
  return JSON.stringify({
    seats: seatList.map(s => [s.roleName.trim(), s.modelId, s.thinkingLevel]),
    moderator: [mod.modelId, mod.thinkingLevel],
    enablePeerReview: peerReview,
  });
}

function resolveInitialAppliedPreset(): { id: string; label: string } {
  const currentLabel = presetLabel.value.trim();
  if (currentLabel === customRoundtableLabel) {
    return { id: "", label: customRoundtableLabel };
  }
  if (currentLabel) {
    const matchedBuiltIn = visibleBuiltInPresets.value.find(item => item.label === currentLabel);
    if (matchedBuiltIn) {
      return { id: matchedBuiltIn.id, label: matchedBuiltIn.label };
    }
    const matchedCustom = customPresets.value.find(item => item.label === currentLabel);
    if (matchedCustom) {
      return { id: matchedCustom.id, label: matchedCustom.label };
    }
  }
  const firstBuiltIn = visibleBuiltInPresets.value[0];
  if (firstBuiltIn) {
    return { id: firstBuiltIn.id, label: firstBuiltIn.label };
  }
  return { id: "", label: customRoundtableLabel };
}

const initialApplied = resolveInitialAppliedPreset();
const appliedPresetId = ref(initialApplied.id);
const appliedPresetLabel = ref(initialApplied.label);
const appliedSignature = ref(
  initialApplied.id ? configSignature(seats.value, moderator.value, enablePeerReview.value) : "",
);

const currentSignature = computed(() => configSignature(seats.value, moderator.value, enablePeerReview.value));
const activePresetId = computed(() =>
  appliedPresetId.value && currentSignature.value === appliedSignature.value ? appliedPresetId.value : "",
);

function clearAppliedPreset() {
  appliedPresetId.value = "";
  appliedPresetLabel.value = "";
  appliedSignature.value = "";
  presetLabel.value = customRoundtableLabel;
}

watch(
  () => (settings.value.science as Record<string, unknown> | undefined)?.roundtablePresets,
  () => {
    customPresets.value = loadCustomRoundtablePresets();
    if (
      appliedPresetId.value &&
      !visibleBuiltInPresets.value.some(item => item.id === appliedPresetId.value) &&
      !customPresets.value.some(item => item.id === appliedPresetId.value)
    ) {
      clearAppliedPreset();
    }
  },
  { deep: true },
);

watch(
  () => (settings.value.science as Record<string, unknown> | undefined)?.hiddenBuiltInRoundtablePresets,
  () => {
    hiddenBuiltInPresetIds.value = loadHiddenBuiltInRoundtablePresets();
    if (appliedPresetId.value && hiddenBuiltInPresetIds.value.includes(appliedPresetId.value)) {
      clearAppliedPreset();
    }
  },
  { deep: true },
);

watch(
  activePresetId,
  id => {
    presetLabel.value = id ? appliedPresetLabel.value : customRoundtableLabel;
  },
  { immediate: true },
);

const hasDuplicateModels = computed(() => {
  const chosen = seats.value.map(s => s.modelId).filter(Boolean);
  return chosen.length > 1 && new Set(chosen).size < chosen.length;
});

function findModel(modelId: string) {
  return availableModels.value.find(item => item.id === modelId);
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

function markApplied(id: string, label: string, nextSeats: RoundtableSeatConfig[], nextMod: RoundtableModeratorConfig, nextPeer: boolean) {
  appliedPresetId.value = id;
  appliedPresetLabel.value = label;
  appliedSignature.value = configSignature(nextSeats, nextMod, nextPeer);
  presetLabel.value = label;
}

function applyBuiltInPreset(preset: RoundtablePreset) {
  const result = pickDistinctModelsForPreset(preset, availableModels.value, defaultModelId.value, defaultThinkingLevel.value);
  seats.value = result.seats;
  moderator.value = result.moderator;
  enablePeerReview.value = result.enablePeerReview;
  markApplied(preset.id, preset.label, result.seats, result.moderator, result.enablePeerReview);
  if (result.hasDuplicateModels) {
    toast.warning(`已套用「${preset.label}」，可用模型少于席位数，请手动调整防同质化`);
  }
}

function applyCustomPreset(preset: CustomRoundtablePreset) {
  const result = resolveCustomRoundtablePreset(preset, availableModels.value, defaultModelId.value, defaultThinkingLevel.value);
  seats.value = result.seats;
  moderator.value = result.moderator;
  enablePeerReview.value = result.enablePeerReview;
  lastCustomPresetName.value = preset.label;
  markApplied(preset.id, preset.label, result.seats, result.moderator, result.enablePeerReview);
  if (result.hasFallbackModels) {
    toast.warning(`已套用「${preset.label}」，部分原模型已不可用并自动回退`);
  } else if (result.hasDuplicateModels) {
    toast.warning(`已套用「${preset.label}」（含重复模型）`);
  }
}

async function toggleSaveBar() {
  if (saveOpen.value) {
    saveOpen.value = false;
    return;
  }
  const activeCustom = customPresets.value.find(item => item.id === activePresetId.value);
  saveNameDraft.value = activeCustom?.label || lastCustomPresetName.value || "";
  saveOpen.value = true;
  await nextTick();
  saveNameInputRef.value?.focus();
  saveNameInputRef.value?.select();
}

async function confirmSavePreset() {
  if (savingPreset.value) return;
  const name = saveNameDraft.value.trim();
  if (!name) return;
  if (visibleBuiltInPresets.value.some(p => p.label.toLowerCase() === name.toLowerCase())) {
    toast.warning("该名称与内置预设冲突，请换一个自定义名称");
    return;
  }

  const snapshotSeats = seats.value.map(s => ({ ...s }));
  const nextSeats = snapshotSeats.map((s, idx) => ({
    roleName: s.roleName.trim() || `席位${idx + 1}`,
    modelId: s.modelId,
    thinkingLevel: s.thinkingLevel,
  }));
  const nextMod = {
    modelId: moderator.value.modelId,
    thinkingLevel: moderator.value.thinkingLevel,
  };
  const nextPeerReview = enablePeerReview.value;

  const existing = customPresets.value.find(p => p.label.toLowerCase() === name.toLowerCase());
  if (!existing && customPresets.value.length >= maxCustomRoundtablePresets) {
    toast.warning(`最多可保存 ${maxCustomRoundtablePresets} 个自定义预设，请先删除不常用的预设`);
    return;
  }

  const savedPreset: CustomRoundtablePreset = existing
    ? {
      ...existing,
      label: name,
      enablePeerReview: nextPeerReview,
      seats: nextSeats,
      moderator: nextMod,
      updatedAt: Date.now(),
    }
    : {
      id: `custom-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`,
      label: name,
      enablePeerReview: nextPeerReview,
      seats: nextSeats,
      moderator: nextMod,
      updatedAt: Date.now(),
    };

  savingPreset.value = true;
  try {
    const savedList = await saveCustomRoundtablePreset(savedPreset);
    customPresets.value = savedList;
    const persisted = savedList.find(item => item.label.toLowerCase() === name.toLowerCase()) ?? savedPreset;
    lastCustomPresetName.value = persisted.label;
    markApplied(persisted.id, persisted.label, snapshotSeats, nextMod, nextPeerReview);
    saveOpen.value = false;
    toast.success(existing ? `已更新预设「${persisted.label}」` : `已保存预设「${persisted.label}」`);
  } catch (error) {
    customPresets.value = loadCustomRoundtablePresets();
    toast.error(scienceErrorMessage(error, "保存自定义圆桌预设失败，请稍后重试"));
  } finally {
    savingPreset.value = false;
  }
}

async function removeBuiltInPreset(preset: RoundtablePreset) {
  if (savingPreset.value) return;
  const confirmed = await confirmDialog
    .confirm(`确认删除内置圆桌预设「${preset.label}」？删除后将从预设栏隐藏，可随时点击「恢复默认」找回。`, "删除预设", {
      confirmButtonText: "删除",
      cancelButtonText: "取消",
      type: "warning",
    })
    .then(() => true)
    .catch(() => false);
  if (!confirmed || savingPreset.value) return;

  savingPreset.value = true;
  try {
    hiddenBuiltInPresetIds.value = await hideBuiltInRoundtablePreset(preset.id);
    if (appliedPresetId.value === preset.id) {
      clearAppliedPreset();
    }
    toast.success(`已删除预设「${preset.label}」，可随时点击「恢复默认」找回`);
  } catch (error) {
    hiddenBuiltInPresetIds.value = loadHiddenBuiltInRoundtablePresets();
    toast.error(scienceErrorMessage(error, "删除内置圆桌预设失败，请稍后重试"));
  } finally {
    savingPreset.value = false;
  }
}

async function restoreBuiltInPresets() {
  if (savingPreset.value) return;
  savingPreset.value = true;
  try {
    hiddenBuiltInPresetIds.value = await restoreBuiltInRoundtablePresets();
    toast.success("已恢复全部默认圆桌预设");
  } catch (error) {
    hiddenBuiltInPresetIds.value = loadHiddenBuiltInRoundtablePresets();
    toast.error(scienceErrorMessage(error, "恢复默认圆桌预设失败，请稍后重试"));
  } finally {
    savingPreset.value = false;
  }
}

async function removeCustomPreset(preset: CustomRoundtablePreset) {
  if (savingPreset.value) return;
  const confirmed = await confirmDialog
    .confirm(`确认删除自定义圆桌预设「${preset.label}」？`, "删除预设", {
      confirmButtonText: "删除",
      cancelButtonText: "取消",
      type: "warning",
    })
    .then(() => true)
    .catch(() => false);
  if (!confirmed || savingPreset.value) return;

  savingPreset.value = true;
  try {
    const nextList = await deleteCustomRoundtablePreset(preset.id);
    customPresets.value = nextList;
    if (appliedPresetId.value === preset.id) {
      clearAppliedPreset();
    }
    toast.success(`已删除预设「${preset.label}」`);
  } catch (error) {
    customPresets.value = loadCustomRoundtablePresets();
    toast.error(scienceErrorMessage(error, "删除自定义圆桌预设失败，请稍后重试"));
  } finally {
    savingPreset.value = false;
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
  container-type: inline-size;
  container-name: seatConfig;
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace10) var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  box-shadow: none;

  .configHeader {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    min-width: 0;

    .presetScroll {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      flex: 1 1 auto;
      min-width: 0;
      overflow-x: auto;
      scrollbar-width: none;

      &::-webkit-scrollbar { display: none; }

      .presetPill {
        flex-shrink: 0;
        display: inline-flex;
        align-items: center;
        height: 24px;
        padding: 0 var(--uiSpace4) 0 var(--uiSpace10);
        gap: var(--uiSpace2);
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontCaption);
        font-weight: 500;
        user-select: none;
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

        &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
        &.active {
          background: var(--uiFillStrong);
          color: var(--uiTextPrimary);
          font-weight: 600;
        }

        .presetApply {
          padding: 0;
          border: 0;
          background: transparent;
          color: inherit;
          font: inherit;
          cursor: pointer;
          white-space: nowrap;

          &:focus-visible { outline: none; text-decoration: underline; }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
        }

        .presetRemove {
          display: inline-grid;
          place-items: center;
          width: 16px;
          height: 16px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;
          opacity: 0.7;
          transition: opacity var(--uiDurationFast) var(--uiEaseStandard), background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover:not(:disabled) {
            opacity: 1;
            background: var(--uiDangerTint);
            color: var(--uiDangerText);
          }
          &:focus-visible {
            opacity: 1;
            outline: none;
            background: var(--uiDangerTintHover);
            color: var(--uiDangerText);
          }
          &:disabled { opacity: 0.35; cursor: not-allowed; }
        }
      }
    }

    .headerActions {
      display: flex;
      align-items: center;
      gap: var(--uiSpace4);
      flex-shrink: 0;

      .headerActionBtn {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        height: 24px;
        padding: 0 var(--uiSpace8);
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
        &:active:not(:disabled) { transform: scale(0.96); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &:disabled { opacity: 0.4; cursor: not-allowed; }
        &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      }
    }
  }

  .savePresetBar {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    padding: var(--uiSpace6);
    border-radius: var(--uiRadiusControl);
    background: var(--uiFillSubtle);

    .saveNameInput {
      flex: 1 1 auto;
      min-width: 0;
      height: 28px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
      font-family: inherit;
      font-size: var(--uiFontCaption);
      caret-color: var(--uiBrand);

      &::placeholder { color: var(--uiTextTertiary); }
      &:focus {
        outline: none;
        background: var(--uiInputFocusBg);
        box-shadow: none;
      }
    }

    .saveConfirmBtn,
    .saveCancelBtn {
      flex-shrink: 0;
      height: 26px;
      padding: 0 var(--uiSpace10);
      border: 0;
      border-radius: var(--uiRadiusFull);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;
    }

    .saveConfirmBtn {
      background: var(--uiInkFill);
      color: var(--uiTextOnInk);
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), transform var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) { background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk)); }
      &:active:not(:disabled) { transform: scale(0.96); }
      &:focus-visible { outline: none; background: var(--uiInkFillPressed); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }

    .saveCancelBtn {
      background: transparent;
      color: var(--uiTextSecondary);

      &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { outline: none; background: var(--uiFillStrong); }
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

  .seatTable {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    .seatRowsList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace6);
    }

    .seatTableHeader,
    .seatRow {
      display: grid;
      grid-template-columns: 18px minmax(88px, 116px) minmax(0, 1fr) 84px 24px;
      align-items: center;
      gap: var(--uiSpace6);
    }

    .seatTableHeader {
      padding: 0 2px;
      color: var(--uiTextTertiary);
      font-size: 11px;
      line-height: 16px;
      font-weight: 500;
      user-select: none;
    }

    .seatRow {
      min-width: 0;

      .seatDot {
        justify-self: center;
        width: 8px;
        height: 8px;
        border-radius: var(--uiRadiusFull);
      }

      .moderatorIcon {
        justify-self: center;
        color: var(--uiBrandText);
      }

      .roleNameInput {
        width: 100%;
        min-width: 0;
        height: 28px;
        padding: 0 var(--uiSpace8);
        box-sizing: border-box;
        border: 0;
        border-radius: var(--uiRadiusSm);
        background: var(--uiFillSubtle);
        color: var(--uiTextPrimary);
        font-family: inherit;
        font-size: var(--uiFontCaption);
        font-weight: 500;
        caret-color: var(--uiBrand);
        transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

        &:hover:not(:disabled) { background: var(--uiFillDefault); }
        &:focus {
          outline: none;
          background: var(--uiInputFocusBg);
          box-shadow: none;
        }
        &:disabled { opacity: 0.5; cursor: not-allowed; }
      }

      .moderatorRoleLabel {
        display: inline-flex;
        align-items: center;
        height: 28px;
        padding: 0 var(--uiSpace8);
        border-radius: var(--uiRadiusSm);
        background: var(--uiBrandTint);
        color: var(--uiBrandText);
        font-size: var(--uiFontCaption);
        font-weight: 600;
        white-space: nowrap;
        user-select: none;
      }

      .cellPick {
        min-width: 0;

        :deep(.selectTrigger),
        :deep(.modelPick),
        :deep(.thinkingPick) {
          width: 100%;
        }
      }

      .cellRemove {
        display: flex;
        justify-content: center;
        width: 24px;

        .removeSeatBtn {
          display: inline-grid;
          place-items: center;
          width: 22px;
          height: 22px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextTertiary);
          cursor: pointer;

          &:hover:not(:disabled) { background: var(--uiDangerTint); color: var(--uiDangerText); }
          &:focus-visible { outline: none; background: var(--uiDangerTintHover); color: var(--uiDangerText); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
        }
      }
    }
  }

  .configFooter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--uiSpace8);
    padding-top: var(--uiSpace2);

    .addSeatBtn {
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace4);
      height: 24px;
      padding: 0 var(--uiSpace8);
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillSubtle);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontCaption);
      font-weight: 500;
      cursor: pointer;
      user-select: none;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationFast) var(--uiEaseStandard);

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active:not(:disabled) { transform: scale(0.96); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }
    }

    .seatCapHint {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      user-select: none;
    }

    .reviewSwitchLabel {
      position: relative;
      display: inline-flex;
      align-items: center;
      gap: var(--uiSpace6);
      margin-left: auto;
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
          background: var(--uiFocusPlate);
        }

        &:checked + .toggleTrack {
          background: var(--uiAccent);
          box-shadow: none;
          .toggleThumb { transform: translateX(11px); background: var(--uiOnAccent); }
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
  }

  @container seatConfig (max-width: 480px) {
    .seatTable {
      .seatTableHeader {
        display: none;
      }

      .seatRow {
        grid-template-columns: 18px minmax(0, 1fr) 82px 24px;
        grid-template-rows: auto auto;
        gap: var(--uiSpace4) var(--uiSpace6);
        padding: var(--uiSpace6);
        border-radius: var(--uiRadiusControl);
        background: var(--uiFillSubtle);

        .seatDot,
        .moderatorIcon {
          grid-column: 1;
          grid-row: 1;
        }

        .roleNameInput,
        .moderatorRoleLabel {
          grid-column: 2 / 4;
          grid-row: 1;
        }

        .cellRemove {
          grid-column: 4;
          grid-row: 1;
        }

        .cellModel {
          grid-column: 1 / 3;
          grid-row: 2;
        }

        .cellThinking {
          grid-column: 3 / 5;
          grid-row: 2;
        }
      }
    }
  }
}

@media (prefers-reduced-motion: reduce) {
  .seatConfigBar .configHeader .presetScroll .presetPill,
  .seatConfigBar .configHeader .presetScroll .presetPill .presetRemove,
  .seatConfigBar .configHeader .headerActions .headerActionBtn,
  .seatConfigBar .savePresetBar .saveConfirmBtn,
  .seatConfigBar .configFooter .addSeatBtn,
  .seatConfigBar .configFooter .reviewSwitchLabel .toggleTrack .toggleThumb {
    transition: none;
  }
}
</style>

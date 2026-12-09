<template>
  <selectBox
    :modelValue="modelValue"
    :size="size"
    filterable
    defaultFirstOption
    :filterMethod="handleFilter"
    :placeholder="placeholder"
    :ariaLabel="ariaLabel"
    :disabled="disabled"
    :placement="placement"
    :noDataText="searchQuery.trim() ? '没有匹配的模型' : '当前站点没有可用模型'"
    noMatchText="没有匹配的模型"
    popperClass="scienceModelSelectPopper"
    @update:modelValue="handleUpdate"
    @change="handleChange"
    @visibleChange="handleVisibleChange">
    <template v-if="modelValue" #prefix>
      <modelIcon :model="modelValue" :size="14" />
    </template>
    <selectOption
      v-if="showEmptyOption"
      value=""
      :label="emptyOptionLabel" />
    <selectGroup
      v-for="group in filteredGroups"
      :key="group.id"
      :label="group.label">
      <selectOption
        v-for="model in group.models"
        :key="model.id"
        :label="formatOptionLabel(model)"
        :value="model.id">
        <div class="scienceModelOptionRow">
          <modelIcon :model="model.id" :size="15" />
          <span class="scienceModelOptionName">{{ formatOptionName(model) }}</span>
          <span v-if="labeler.groupOf(model)" class="scienceModelGroup" :title="labeler.groupOf(model)">{{ labeler.groupOf(model) }}</span>
          <span
            v-if="ratioLabels.get(model.id)"
            class="scienceModelRatio"
            :aria-label="ratioLabels.get(model.id)!.aria">
            <s v-if="ratioLabels.get(model.id)!.original" aria-hidden="true">{{ ratioLabels.get(model.id)!.original }}</s>
            <span :class="{ isDiscounted: ratioLabels.get(model.id)!.original }" aria-hidden="true">{{ ratioLabels.get(model.id)!.current }}</span>
          </span>
        </div>
      </selectOption>
    </selectGroup>
  </selectBox>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { modelIcon } from "@coda/model-icons";
import { createModelLabeler } from "../format";
import { useScienceHost, type ScienceModelOption } from "../host";

const {
  availableModels,
  ensureModelsLoaded,
  components: { selectBox, selectGroup, selectOption },
} = useScienceHost();

const modelValue = defineModel<string>({ default: "" });
const props = withDefaults(
  defineProps<{
    size?: "small" | "medium" | "large" | "default";
    placeholder?: string;
    ariaLabel?: string;
    disabled?: boolean;
    visionFirst?: boolean;
    showVisionTag?: boolean;
    emptyOptionLabel?: string;
    placement?: "top-start" | "top-end" | "bottom-start" | "bottom-end";
  }>(),
  {
    size: "small",
    placeholder: "选择模型",
    ariaLabel: "选择模型",
    disabled: false,
    visionFirst: false,
    showVisionTag: false,
    emptyOptionLabel: undefined,
    placement: "bottom-start",
  },
);
const emit = defineEmits<{ change: [value: string] }>();

const searchQuery = ref("");

// 与宿主 aiModelGroups（Harness / Bot 模型选择器）保持完全一致的账号模型分组与排序规则。
const groupedModels = computed(() => {
  const buckets = new Map<
    string,
    { id: string; label: string; order: number; firstIndex: number; models: ScienceModelOption[] }
  >();
  availableModels.value.forEach((model, index) => {
    const label =
      model.category?.trim()
      || model.providerLabel?.trim()
      || model.group?.trim()
      || model.vendor?.trim()
      || "站点模型";
    const order =
      typeof model.categoryOrder === "number" && Number.isFinite(model.categoryOrder)
        ? model.categoryOrder
        : Infinity;
    let bucket = buckets.get(label);
    if (!bucket) {
      bucket = { id: label, label, order, firstIndex: index, models: [] };
      buckets.set(label, bucket);
    } else if (order < bucket.order) {
      bucket.order = order;
    }
    bucket.models.push(model);
  });
  return [...buckets.values()]
    .sort((left, right) => left.order - right.order || left.firstIndex - right.firstIndex)
    .map(({ id, label, models }) => ({
      id,
      label,
      models: props.visionFirst
        ? [...models].sort((a, b) => Number(Boolean(b.supportsVision)) - Number(Boolean(a.supportsVision)))
        : models,
    }));
});

const filteredGroups = computed(() => {
  const query = searchQuery.value.trim().toLowerCase();
  if (!query) return groupedModels.value;
  const tokens = query.split(/\s+/).filter(Boolean);
  return groupedModels.value
    .map(group => ({
      ...group,
      models: group.models.filter(model => {
        const haystack = [
          model.label,
          model.id,
          group.label,
          model.providerLabel ?? "",
          model.category ?? "",
          model.vendor ?? "",
          model.group ?? "",
          ...(model.groups ?? []),
          props.showVisionTag && model.supportsVision ? "视觉 vision" : "",
        ].join(" ").toLowerCase();
        return tokens.every(token => haystack.includes(token));
      }),
    }))
    .filter(group => group.models.length > 0);
});

const showEmptyOption = computed(() => {
  if (!props.emptyOptionLabel) return false;
  const query = searchQuery.value.trim().toLowerCase();
  return !query || props.emptyOptionLabel.toLowerCase().includes(query);
});

const discountRatioFormat = new Intl.NumberFormat("en-US", { maximumSignificantDigits: 6, useGrouping: false });
function groupRatioLabel(model: ScienceModelOption) {
  const ratio = model.groupRatio;
  if (typeof ratio !== "number" || !Number.isFinite(ratio) || ratio <= 0) return undefined;
  const rawOriginal = model.originalGroupRatio;
  const originalRatio =
    typeof rawOriginal === "number" && Number.isFinite(rawOriginal) && rawOriginal > ratio ? rawOriginal : undefined;
  const format = (value: number) =>
    `${originalRatio === undefined ? Number(value.toFixed(2)) : discountRatioFormat.format(value)}x`;
  const current = format(ratio);
  const original = originalRatio === undefined ? "" : format(originalRatio);
  return { current, original, aria: original ? `分组倍率 ${current}，原倍率 ${original}` : `分组倍率 ${current}` };
}

const ratioLabels = computed(() => new Map(availableModels.value.flatMap(model => {
  const label = groupRatioLabel(model);
  return label ? [[model.id, label] as const] : [];
})));

// 同一模型在不同分组各列一条时名称相同，选项行另起分组标签，选中后的输入框文字带上分组。
const labeler = computed(() => createModelLabeler(availableModels.value));

function withVisionTag(model: ScienceModelOption, label: string) {
  return props.showVisionTag && model.supportsVision ? `${label}（视觉）` : label;
}

function formatOptionName(model: ScienceModelOption) {
  return withVisionTag(model, model.label);
}

function formatOptionLabel(model: ScienceModelOption) {
  const group = labeler.value.groupOf(model);
  return group ? `${formatOptionName(model)} · ${group}` : formatOptionName(model);
}

function handleFilter(query: string) {
  searchQuery.value = query;
}

function handleUpdate(value: unknown) {
  modelValue.value = String(value ?? "");
}

function handleChange(value: unknown) {
  emit("change", String(value ?? ""));
}

function handleVisibleChange(visible: boolean) {
  if (visible) {
    ensureModelsLoaded?.();
  } else {
    searchQuery.value = "";
  }
}
</script>

<style scoped lang="scss">
.scienceModelOptionRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  width: 100%;
  min-width: 0;

  > :deep(svg),
  > :deep(.modelIcon) {
    flex-shrink: 0;
  }

  .scienceModelOptionName {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .scienceModelGroup {
    flex-shrink: 0;
    max-width: 96px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .scienceModelRatio {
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
}
</style>

<style lang="scss">
.scienceModelSelectPopper {
  max-width: min(360px, calc(100vw - 24px));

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
}
</style>

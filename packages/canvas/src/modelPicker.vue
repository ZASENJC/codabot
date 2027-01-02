<template>
  <slot :groups="groups">
    <label class="modelPicker" :class="{ linked: current?.model?.sourceId }" :title="current?.text">
      <icon-sparkles :size="17" />
      <span>{{ current?.text ?? hint }}</span>
      <icon-chevron-down :size="14" />
      <select :aria-label="ariaLabel" :value="modelValue ?? ''" :disabled="disabled || !models.length"
        @change="emit('change', ($event.target as HTMLSelectElement).value)">
        <option disabled value="">{{ hint }}</option>
        <optgroup v-for="group in groups" :key="group.id" :label="group.label">
          <option v-for="{ model, id, ratio } in group.rows" :key="model.modelId" :value="model.modelId">
            {{ [model.sourceModelLabel || model.label, id, ratio?.current].filter(Boolean).join(' · ') }}
          </option>
        </optgroup>
      </select>
    </label>
  </slot>
</template>

<script setup lang="ts" generic="T extends CatalogEntry & { modelId: string; pricing?: { groupRatio?: number; originalGroupRatio?: number } }">
import { computed } from "vue";
import { IconChevronDown, IconSparkles } from "@tabler/icons-vue";
import { createModelNamer, groupModels, modelRatio, type CatalogEntry } from "@coda/contracts/modelCatalog";

const props = defineProps<{
  models: readonly T[];
  modelValue?: string;
  hint?: string;
  ariaLabel?: string;
  disabled?: boolean;
}>();
const emit = defineEmits<{ change: [value: string] }>();
const namer = computed(() => createModelNamer(props.models));
const current = computed(() => props.modelValue ? namer.value(props.modelValue) : undefined);
const groups = computed(() => groupModels(props.models).map(({ id, label, models }) => ({
  id,
  label,
  rows: models.map(model => ({ model, id: namer.value(model.modelId).id, ratio: modelRatio(model.pricing) })),
})));
</script>

<style scoped lang="scss">
.modelPicker {
  position: relative;
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  width: 190px;
  min-width: 0;
  max-width: 100%;
  min-height: 30px;
  font-size: var(--uiFontBodySm);
  color: var(--uiTextPrimary);
  border-radius: var(--uiRadiusControl);
  // 关联账号的名称后面写着站点与账号，放宽一些好认出由谁付费。
  &.linked { width: auto; max-width: min(360px, 100%); }
  &:focus-within { background: var(--uiFocusPlate); }
  span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; }
  select { position: absolute; inset: 0; width: 100%; opacity: 0; cursor: pointer; }
}
</style>

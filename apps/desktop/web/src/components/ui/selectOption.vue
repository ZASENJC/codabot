<template>
  <div
    v-show="isVisible"
    :id="optionId"
    ref="optionRef"
    class="selectOption"
    :class="{
      isSelected,
      isHighlighted,
      isDisabled: effectiveDisabled,
    }"
    role="option"
    :aria-selected="isSelected"
    :aria-disabled="effectiveDisabled || undefined"
    @mousedown.prevent
    @mouseenter="onPointerEnter"
    @pointermove="onPointerMove"
    @click="onClick">
    <span ref="contentRef" class="selectOptionContent">
      <slot>{{ resolvedLabel }}</slot>
    </span>
    <icon-check v-if="isSelected" class="selectOptionCheck" :size="16" aria-hidden="true" />
  </div>
</template>

<script lang="ts">
let optionIdSeq = 0;
</script>

<script setup lang="ts">
import { computed, inject, onBeforeUnmount, onMounted, onUpdated, ref, watch } from "vue";
import { IconCheck } from "@tabler/icons-vue";
import { selectContextKey, type SelectValue } from "./selectBox.vue";
import { selectGroupContextKey } from "./selectGroup.vue";

const props = withDefaults(
  defineProps<{
    value: SelectValue;
    label?: string;
    disabled?: boolean;
  }>(),
  {
    label: undefined,
    disabled: false,
  },
);

const selectContext = inject(selectContextKey, null);
const groupContext = inject(selectGroupContextKey, null);

const optionId = `selectOption${++optionIdSeq}`;
const optionRef = ref<HTMLElement | null>(null);
const contentRef = ref<HTMLElement | null>(null);
const slotLabel = ref("");

const resolvedLabel = computed(() => props.label ?? (slotLabel.value || String(props.value)));
const effectiveDisabled = computed(() => Boolean(props.disabled || groupContext?.disabled.value));

const isVisible = computed(() => {
  if (!selectContext || !selectContext.filterable.value || selectContext.hasExternalFilter.value) {
    return true;
  }
  const keyword = selectContext.query.value.trim().toLowerCase();
  if (!keyword) return true;
  return (
    resolvedLabel.value.toLowerCase().includes(keyword) ||
    String(props.value).toLowerCase().includes(keyword)
  );
});

const isSelected = computed(() =>
  selectContext ? Object.is(selectContext.modelValue.value, props.value) : false,
);

const isHighlighted = computed(() => selectContext?.highlightedId.value === optionId);

function syncSlotLabel() {
  if (props.label !== undefined) return;
  const text = contentRef.value?.textContent?.trim() ?? "";
  if (text && text !== slotLabel.value) {
    slotLabel.value = text;
  }
}

function onPointerEnter(event: MouseEvent) {
  if (effectiveDisabled.value) {
    selectContext?.highlightFromPointer(null, event);
    return;
  }
  selectContext?.highlightFromPointer(optionId, event);
}

function onPointerMove(event: PointerEvent) {
  if (effectiveDisabled.value) {
    selectContext?.highlightFromPointer(null, event);
    return;
  }
  selectContext?.highlightFromPointer(optionId, event);
}

function onClick() {
  if (effectiveDisabled.value) return;
  selectContext?.selectOption(props.value, effectiveDisabled.value);
}

selectContext?.registerOption({
  id: optionId,
  value: props.value,
  label: resolvedLabel.value,
  disabled: effectiveDisabled.value,
  visible: isVisible.value,
  el: null,
});
groupContext?.registerChild(optionId, isVisible.value);

watch(
  [() => props.value, resolvedLabel, effectiveDisabled, isVisible],
  ([value, label, disabled, visible]) => {
    selectContext?.updateOption(optionId, { value, label, disabled, visible });
    groupContext?.updateChildVisibility(optionId, visible);
  },
);

onMounted(() => {
  syncSlotLabel();
  selectContext?.updateOption(optionId, {
    el: optionRef.value,
    label: resolvedLabel.value,
  });
});

onUpdated(syncSlotLabel);

onBeforeUnmount(() => {
  selectContext?.unregisterOption(optionId);
  groupContext?.unregisterChild(optionId);
});
</script>

<style scoped lang="scss">
.selectOption {
  position: relative;
  display: flex;
  align-items: center;
  gap: var(--uiSpace10);
  width: 100%;
  min-height: var(--uiControlMd);
  box-sizing: border-box;
  margin: 0;
  padding: var(--uiSpace6) var(--uiMenuItemPaddingX);
  // §6 同心：下拉容器 24 − 内边距 6 = 18，行高 36 正好是胶囊。
  border-radius: 18px;
  background: transparent;
  box-shadow: none;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontControl);
  line-height: var(--uiLineControl);
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  touch-action: manipulation;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    color var(--uiDurationFast) var(--uiEaseStandard);

  &.isHighlighted:not(.isDisabled) {
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
  }

  &.isSelected {
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font-weight: 600;

    &.isHighlighted:not(.isDisabled) {
      background: var(--uiFillDefault);
    }
  }

  &.isDisabled {
    color: var(--uiTextDisabled);
    cursor: not-allowed;

    .selectOptionCheck {
      color: var(--uiTextDisabled);
    }
  }

  @media (max-width: 640px), (pointer: coarse) {
    min-height: 44px;
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
}

[data-density="dense"] .selectOption {
  min-height: var(--uiControlSm);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.selectOptionContent {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.selectOptionCheck {
  flex: none;
  color: var(--uiAccent);
}
</style>

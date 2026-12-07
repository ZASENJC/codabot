<template>
  <div
    class="numberInput"
    :class="[positionClass, sizeClass, { disabled }, attrs.class]"
    :style="rootStyle">
    <button
      v-if="controlsPosition === 'both'"
      type="button"
      class="stepButton decrease"
      tabindex="-1"
      aria-label="减少"
      :disabled="minDisabled"
      @mousedown.prevent
      @click="stepBy(-1)">
      <icon-minus :size="14" aria-hidden="true" />
    </button>

    <input
      v-bind="inputAttrs"
      ref="inputEl"
      type="text"
      class="inputField"
      dir="ltr"
      role="spinbutton"
      :value="draftText"
      :placeholder="placeholder"
      :inputmode="resolvedInputMode"
      :aria-valuenow="modelValue"
      :aria-valuemin="Number.isFinite(min) ? min : undefined"
      :aria-valuemax="Number.isFinite(max) ? max : undefined"
      :disabled="disabled"
      autocomplete="off"
      spellcheck="false"
      @focus="onFocus"
      @blur="onBlur"
      @input="onInput"
      @keydown="onKeydown" />

    <button
      v-if="controlsPosition === 'both'"
      type="button"
      class="stepButton increase"
      tabindex="-1"
      aria-label="增加"
      :disabled="maxDisabled"
      @mousedown.prevent
      @click="stepBy(1)">
      <icon-plus :size="14" aria-hidden="true" />
    </button>

    <div v-else class="rightControls">
      <button
        type="button"
        class="stepButton increase"
        tabindex="-1"
        aria-label="增加"
        :disabled="maxDisabled"
        @mousedown.prevent
        @click="stepBy(1)">
        <icon-chevron-up :size="12" aria-hidden="true" />
      </button>
      <button
        type="button"
        class="stepButton decrease"
        tabindex="-1"
        aria-label="减少"
        :disabled="minDisabled"
        @mousedown.prevent
        @click="stepBy(-1)">
        <icon-chevron-down :size="12" aria-hidden="true" />
      </button>
    </div>
  </div>
</template>

<script setup lang="ts" generic="T extends number | undefined = number">
import { computed, ref, useAttrs, watch, type StyleValue } from "vue";
import { IconChevronDown, IconChevronUp, IconMinus, IconPlus } from "@tabler/icons-vue";

defineOptions({ inheritAttrs: false });

const props = withDefaults(defineProps<{
  modelValue?: T;
  min?: number;
  max?: number;
  step?: number;
  precision?: number;
  size?: "small" | "medium";
  disabled?: boolean;
  controlsPosition?: "both" | "right";
  placeholder?: string;
  allowEmpty?: boolean;
}>(), {
  min: -Infinity,
  max: Infinity,
  step: 1,
  size: "medium",
  disabled: false,
  controlsPosition: "both",
  allowEmpty: false,
});

const emit = defineEmits<{
  "update:modelValue": [value: T];
  change: [value: T];
}>();

const attrs = useAttrs();
const inputEl = ref<HTMLInputElement>();
const focused = ref(false);

const rootStyle = computed(() => attrs.style as StyleValue);
const inputAttrs = computed(() => {
  const { class: _class, style: _style, ...rest } = attrs;
  return rest;
});

const positionClass = computed(() => (props.controlsPosition === "right" ? "controlsRight" : "controlsBoth"));
const sizeClass = computed(() => (props.size === "small" ? "sizeSmall" : undefined));
const resolvedPrecision = computed(() => (
  props.precision !== undefined && Number.isInteger(props.precision) && props.precision >= 0
    ? props.precision
    : undefined
));
const resolvedInputMode = computed<"numeric" | "decimal" | undefined>(() => {
  if (props.min < 0) return undefined;
  return resolvedPrecision.value === 0 ? "numeric" : "decimal";
});

function decimalPlaces(value: number) {
  if (!Number.isFinite(value)) return 0;
  const text = value.toString().toLowerCase();
  const [mantissa, expPart] = text.split("e");
  const fracLength = mantissa?.split(".")[1]?.length ?? 0;
  const exp = expPart ? Number(expPart) : 0;
  return Math.max(0, fracLength - exp);
}

function roundToPrecision(value: number, digits: number) {
  const rounded = Number(value.toFixed(Math.min(digits, 12)));
  return Object.is(rounded, -0) ? 0 : rounded;
}

function clampValue(value: number) {
  const min = Number.isFinite(props.min) ? props.min : -Infinity;
  const max = Number.isFinite(props.max) ? props.max : Infinity;
  const clamped = Math.min(Math.max(value, min), max);
  return Object.is(clamped, -0) ? 0 : clamped;
}

function normalizeValue(value: number) {
  const precision = resolvedPrecision.value;
  const rounded = precision !== undefined ? roundToPrecision(value, precision) : value;
  const clamped = clampValue(rounded);
  return precision !== undefined ? roundToPrecision(clamped, precision) : clamped;
}

function formatValue(value: number | undefined) {
  if (value === undefined || !Number.isFinite(value)) return "";
  const precision = resolvedPrecision.value;
  return precision !== undefined ? value.toFixed(precision) : String(value);
}

const draftText = ref(formatValue(props.modelValue));
let internalValue: number | undefined = props.modelValue;
let lastCommittedValue: number | undefined = props.modelValue;

watch(() => props.modelValue, next => {
  if (next === internalValue && focused.value) return;
  internalValue = next;
  lastCommittedValue = next;
  draftText.value = formatValue(next);
});

watch(resolvedPrecision, () => {
  if (!focused.value) draftText.value = formatValue(props.modelValue);
});

const currentNumeric = computed(() => {
  const trimmed = draftText.value.trim();
  if (trimmed) {
    const parsed = Number(trimmed);
    if (Number.isFinite(parsed)) return parsed;
  }
  return props.modelValue;
});

const minDisabled = computed(() => props.disabled || (currentNumeric.value !== undefined && currentNumeric.value <= props.min));
const maxDisabled = computed(() => props.disabled || (currentNumeric.value !== undefined && currentNumeric.value >= props.max));

function emitValue(value: number | undefined, withChange: boolean) {
  internalValue = value;
  if (value !== props.modelValue) emit("update:modelValue", value as T);
  if (withChange) {
    lastCommittedValue = value;
    emit("change", value as T);
  }
}

function onFocus() {
  focused.value = true;
}

function onInput(event: Event) {
  const raw = (event.target as HTMLInputElement).value;
  draftText.value = raw;
  const trimmed = raw.trim();
  if (!trimmed) {
    if (props.allowEmpty && props.modelValue !== undefined) {
      emitValue(undefined, false);
    }
    return;
  }
  if (!/^[+-]?(?:\d+\.?\d*|\.\d+)$/.test(trimmed) || trimmed.endsWith(".")) return;
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) return;
  const next = normalizeValue(parsed);
  if (next === parsed && next !== props.modelValue) {
    emitValue(next, false);
  }
}

function commitDraft() {
  const trimmed = draftText.value.trim();
  if (!trimmed) {
    if (props.allowEmpty) {
      draftText.value = "";
      if (props.modelValue !== undefined || lastCommittedValue !== undefined) {
        emitValue(undefined, lastCommittedValue !== undefined);
      }
    } else {
      draftText.value = formatValue(props.modelValue);
    }
    return;
  }
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) {
    draftText.value = formatValue(props.modelValue);
    return;
  }
  const next = normalizeValue(parsed);
  draftText.value = formatValue(next);
  if (next !== props.modelValue || next !== lastCommittedValue) {
    emitValue(next, next !== lastCommittedValue);
  }
}

function onBlur() {
  focused.value = false;
  commitDraft();
}

function stepBy(direction: 1 | -1) {
  if (props.disabled) return;
  const base = currentNumeric.value;
  let next: number;
  if (base === undefined || !Number.isFinite(base)) {
    next = normalizeValue(clampValue(0));
  } else {
    const step = Number.isFinite(props.step) && props.step > 0 ? props.step : 1;
    const digits = resolvedPrecision.value ?? Math.max(decimalPlaces(base), decimalPlaces(step));
    next = normalizeValue(roundToPrecision(base + direction * step, digits));
  }
  draftText.value = formatValue(next);
  if (next !== props.modelValue || next !== lastCommittedValue) {
    emitValue(next, next !== lastCommittedValue);
  }
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === "ArrowUp") {
    event.preventDefault();
    stepBy(1);
  } else if (event.key === "ArrowDown") {
    event.preventDefault();
    stepBy(-1);
  } else if (event.key === "Enter") {
    commitDraft();
  }
}

defineExpose({ focus: () => inputEl.value?.focus() });
</script>

<style scoped lang="scss">
// 设计规范 §11.4（D64）：与单行输入框同高同圆角，聚焦只换底板，无阴影。
.numberInput {
  display: inline-flex;
  align-items: center;
  box-sizing: border-box;
  width: 140px;
  height: var(--uiControlMd);
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  overflow: hidden;
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &.sizeSmall {
    height: var(--uiControlDense);
    border-radius: var(--uiRadiusSm);

    .inputField {
      font-size: var(--uiFontBodySm);
      line-height: var(--uiLineBodySm);
    }

    .stepButton {
      width: 24px;
    }

    .rightControls {
      width: 24px;

      .stepButton {
        width: 100%;
      }
    }
  }

  &:hover:not(.disabled):not(:focus-within) {
    background: var(--uiFillStrong);
  }

  &:focus-within:not(.disabled) {
    background: var(--uiInputFocusBg);
  }

  &.disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .inputField {
    flex: 1 1 auto;
    min-width: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    padding: 0 var(--uiSpace4);
    border: 0;
    outline: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    font-size: var(--uiFontControl);
    line-height: var(--uiLineControl);
    font-variant-numeric: tabular-nums;
    text-align: center;
    caret-color: var(--uiBrand);

    &::placeholder {
      color: var(--uiTextTertiary);
    }

    &:disabled {
      cursor: not-allowed;
    }
  }

  &.controlsRight {
    .inputField {
      padding: 0 var(--uiSpace4) 0 14px;
      text-align: left;
    }
  }

  .stepButton {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 32px;
    height: 100%;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--uiTextSecondary);
    cursor: pointer;
    -webkit-user-select: none;
    user-select: none;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) {
      background: var(--uiFillSubtle);
      color: var(--uiTextPrimary);
    }

    &:active:not(:disabled) {
      background: var(--uiFillStrong);
    }

    &:disabled {
      color: var(--uiTextDisabled);
      cursor: not-allowed;
    }
  }

  .rightControls {
    display: flex;
    flex-direction: column;
    flex: none;
    width: 28px;
    height: 100%;

    .stepButton {
      flex: 1;
      width: 100%;
      height: auto;
    }
  }

  @media (max-width: 640px), (pointer: coarse) {
    height: var(--uiControlLg);

    &.sizeSmall {
      height: var(--uiControlLg);
      border-radius: var(--uiRadiusControl);
    }

    .inputField,
    &.sizeSmall .inputField {
      font-size: max(16px, var(--uiFontBody));
      line-height: var(--uiLineBody);
    }

    .stepButton,
    &.sizeSmall .stepButton {
      width: 36px;
    }

    .rightControls,
    &.sizeSmall .rightControls {
      width: 32px;

      .stepButton {
        width: 100%;
      }
    }
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;

    .stepButton {
      transition: none;
    }
  }
}

[data-density="dense"] .numberInput:not(.sizeSmall) {
  height: var(--uiControlSm);
  border-radius: var(--uiRadiusSm);

  .inputField {
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  .stepButton {
    width: 24px;
  }

  .rightControls {
    width: 24px;

    .stepButton {
      width: 100%;
    }
  }
}
</style>

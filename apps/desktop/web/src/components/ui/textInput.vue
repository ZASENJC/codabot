<template>
  <div
    class="textInput"
    :class="[
      sizeClass,
      {
        isTextarea,
        disabled,
        readonly,
        hasPrefix: !isTextarea && Boolean($slots.prefix),
      },
      attrs.class,
    ]"
    :style="rootStyle">
    <span v-if="!isTextarea && $slots.prefix" class="prefixSlot" aria-hidden="true">
      <slot name="prefix" />
    </span>

    <textarea
      v-if="isTextarea"
      v-bind="controlAttrs"
      ref="inputRef"
      class="inputControl textareaControl"
      :value="displayValue"
      :rows="rows"
      :maxlength="resolvedMaxlength"
      :placeholder="placeholder"
      :readonly="readonly"
      :disabled="disabled"
      :style="{ resize: resolvedResize }"
      @input="onInput"
      @change="onChange"
      @focus="onFocus"
      @blur="onBlur"
      @keydown="onKeydown"
      @keyup="onKeyup" />

    <input
      v-else
      v-bind="controlAttrs"
      ref="inputRef"
      class="inputControl"
      :type="nativeInputType"
      :value="displayValue"
      :maxlength="resolvedMaxlength"
      :placeholder="placeholder"
      :readonly="readonly"
      :disabled="disabled"
      @input="onInput"
      @change="onChange"
      @focus="onFocus"
      @blur="onBlur"
      @keydown="onKeydown"
      @keyup="onKeyup" />

    <div v-if="!isTextarea && (canClear || canTogglePassword || showLimit)" class="suffixGroup">
      <button
        v-if="canClear"
        type="button"
        class="actionIconButton"
        aria-label="清空"
        @mousedown.prevent
        @click="onClear">
        <svg viewBox="0 0 16 16" width="14" height="14" fill="none" aria-hidden="true">
          <path d="M4.5 4.5L11.5 11.5M11.5 4.5L4.5 11.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
        </svg>
      </button>

      <button
        v-if="canTogglePassword"
        type="button"
        class="actionIconButton"
        :aria-pressed="passwordVisible"
        :aria-label="passwordVisible ? '隐藏密码' : '显示密码'"
        :disabled="disabled"
        @mousedown.prevent
        @click="togglePassword">
        <svg v-if="passwordVisible" viewBox="0 0 24 24" width="15" height="15" fill="none" aria-hidden="true">
          <path d="M3 12C5.2 7.8 8.4 6 12 6C15.6 6 18.8 7.8 21 12C18.8 16.2 15.6 18 12 18C8.4 18 5.2 16.2 3 12Z" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round" />
          <circle cx="12" cy="12" r="2.75" stroke="currentColor" stroke-width="1.75" />
        </svg>
        <svg v-else viewBox="0 0 24 24" width="15" height="15" fill="none" aria-hidden="true">
          <path d="M4 4L20 20" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" />
          <path d="M10.58 10.58A2.5 2.5 0 0 0 13.42 13.42" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" />
          <path d="M9.88 6.24A9.8 9.8 0 0 1 12 6C15.6 6 18.8 7.8 21 12A13.6 13.6 0 0 1 17.94 15.86M6.34 8.34A13.5 13.5 0 0 0 3 12C5.2 16.2 8.4 18 12 18C13.3 18 14.54 17.76 15.68 17.32" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </button>

      <span v-if="showLimit" class="wordLimit">{{ displayValue.length }} / {{ resolvedMaxlength }}</span>
    </div>

    <span v-if="isTextarea && showLimit" class="wordLimit textareaLimit">{{ displayValue.length }} / {{ resolvedMaxlength }}</span>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useAttrs, watch, type StyleValue } from "vue";

defineOptions({ inheritAttrs: false });

type TextInputType = "text" | "textarea" | "password" | "search" | "email" | "url";
type TextInputSize = "small" | "medium" | "large";
type TextInputResize = "none" | "vertical" | "horizontal" | "both";
type AutosizeOption = boolean | { minRows?: number; maxRows?: number };

const props = withDefaults(defineProps<{
  modelValue?: string | number | null;
  type?: TextInputType;
  size?: TextInputSize;
  clearable?: boolean;
  showPassword?: boolean;
  rows?: number;
  autosize?: AutosizeOption;
  resize?: TextInputResize;
  maxlength?: number | string;
  showWordLimit?: boolean;
  readonly?: boolean;
  disabled?: boolean;
  autofocus?: boolean;
  placeholder?: string;
}>(), {
  modelValue: "",
  type: "text",
  size: "medium",
  clearable: false,
  showPassword: false,
  rows: 2,
  autosize: false,
  showWordLimit: false,
  readonly: false,
  disabled: false,
  autofocus: false,
});

const emit = defineEmits<{
  "update:modelValue": [value: string];
  input: [value: string];
  change: [value: string];
  clear: [];
  blur: [event: FocusEvent];
  focus: [event: FocusEvent];
  keydown: [event: KeyboardEvent];
  keyup: [event: KeyboardEvent];
}>();

const attrs = useAttrs();
const inputRef = ref<HTMLInputElement | HTMLTextAreaElement>();
const passwordVisible = ref(false);
let resizeObserver: ResizeObserver | undefined;
let lastObservedWidth = 0;

const rootStyle = computed(() => attrs.style as StyleValue);
const controlAttrs = computed(() => {
  const { class: _class, style: _style, ...rest } = attrs;
  return rest;
});

const isTextarea = computed(() => props.type === "textarea");
const hasAutosize = computed(() => Boolean(props.autosize));
const sizeClass = computed(() => (
  props.size === "small" ? "sizeSmall" : props.size === "large" ? "sizeLarge" : undefined
));

const displayValue = computed(() => (
  props.modelValue === null || props.modelValue === undefined ? "" : String(props.modelValue)
));

const resolvedMaxlength = computed(() => {
  if (props.maxlength === undefined || props.maxlength === "") return undefined;
  const parsed = Number(props.maxlength);
  return Number.isFinite(parsed) && parsed >= 0 ? parsed : undefined;
});

const resolvedResize = computed<TextInputResize>(() => (
  props.resize ?? (hasAutosize.value ? "none" : "vertical")
));

const nativeInputType = computed(() => (
  props.type === "password" && passwordVisible.value ? "text" : props.type
));

const canClear = computed(() => (
  !isTextarea.value && props.clearable && !props.disabled && !props.readonly && displayValue.value.length > 0
));

const canTogglePassword = computed(() => (
  !isTextarea.value && props.type === "password" && props.showPassword
));

const showLimit = computed(() => (
  props.showWordLimit && resolvedMaxlength.value !== undefined
));

function updateTextareaHeight() {
  const element = inputRef.value;
  if (!isTextarea.value || !(element instanceof HTMLTextAreaElement)) return;
  if (!hasAutosize.value) {
    element.style.height = "";
    element.style.overflowY = "";
    return;
  }

  const config = typeof props.autosize === "object" ? props.autosize : {};
  const minRows = config.minRows ?? props.rows;
  const maxRows = config.maxRows;
  const computedStyle = getComputedStyle(element);
  const lineHeight = parseFloat(computedStyle.lineHeight) || 20;
  const paddingY = (parseFloat(computedStyle.paddingTop) || 0) + (parseFloat(computedStyle.paddingBottom) || 0);
  const borderY = (parseFloat(computedStyle.borderTopWidth) || 0) + (parseFloat(computedStyle.borderBottomWidth) || 0);
  const boxExtra = computedStyle.boxSizing === "border-box" ? paddingY + borderY : 0;

  element.style.height = "auto";
  const contentHeight = element.scrollHeight > 0 ? element.scrollHeight + borderY : 0;
  const minHeight = minRows && minRows > 0 ? minRows * lineHeight + boxExtra : 0;
  const maxHeight = maxRows && maxRows > 0 ? maxRows * lineHeight + boxExtra : Infinity;

  const targetHeight = Math.max(contentHeight, minHeight);
  if (targetHeight > maxHeight) {
    element.style.height = `${maxHeight}px`;
    element.style.overflowY = "auto";
  } else {
    element.style.height = `${targetHeight}px`;
    element.style.overflowY = "hidden";
  }
}

function syncResizeObserver() {
  resizeObserver?.disconnect();
  resizeObserver = undefined;
  lastObservedWidth = 0;
  const element = inputRef.value;
  if (!isTextarea.value || !hasAutosize.value || !(element instanceof HTMLTextAreaElement)) return;
  if (typeof ResizeObserver === "undefined") return;
  lastObservedWidth = element.clientWidth;
  resizeObserver = new ResizeObserver(entries => {
    const width = entries[0]?.contentRect.width ?? element.clientWidth;
    if (width === lastObservedWidth) return;
    lastObservedWidth = width;
    updateTextareaHeight();
  });
  resizeObserver.observe(element);
}

function onInput(event: Event) {
  const value = (event.target as HTMLInputElement | HTMLTextAreaElement).value;
  emit("update:modelValue", value);
  emit("input", value);
  if (isTextarea.value && hasAutosize.value) {
    updateTextareaHeight();
  }
}

function onChange(event: Event) {
  const value = (event.target as HTMLInputElement | HTMLTextAreaElement).value;
  emit("change", value);
}

function onFocus(event: FocusEvent) {
  emit("focus", event);
}

function onBlur(event: FocusEvent) {
  emit("blur", event);
}

function onKeydown(event: KeyboardEvent) {
  emit("keydown", event);
}

function onKeyup(event: KeyboardEvent) {
  emit("keyup", event);
}

function onClear() {
  if (props.disabled || props.readonly) return;
  emit("update:modelValue", "");
  emit("input", "");
  emit("change", "");
  emit("clear");
  inputRef.value?.focus();
}

function togglePassword() {
  if (props.disabled) return;
  passwordVisible.value = !passwordVisible.value;
}

function focus() {
  inputRef.value?.focus();
}

function blur() {
  inputRef.value?.blur();
}

function select() {
  inputRef.value?.select();
}

watch(
  [displayValue, () => props.autosize, () => props.rows, isTextarea],
  () => {
    updateTextareaHeight();
  },
  { flush: "post" },
);

watch(
  [() => props.autosize, isTextarea],
  () => {
    syncResizeObserver();
  },
  { flush: "post" },
);

onMounted(async () => {
  await nextTick();
  updateTextareaHeight();
  syncResizeObserver();
  if (props.autofocus) {
    inputRef.value?.focus();
  }
});

onBeforeUnmount(() => {
  resizeObserver?.disconnect();
  resizeObserver = undefined;
});

defineExpose({ focus, blur, select, input: inputRef });
</script>

<style scoped lang="scss">
.textInput {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  box-sizing: border-box;
  width: 100%;
  min-width: 0;
  height: 32px;
  padding: 0 var(--uiSpace12);
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard), box-shadow var(--uiDurationBase) var(--uiEaseStandard);

  &.sizeSmall {
    height: 28px;

    .inputControl {
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }
  }

  &.sizeLarge {
    height: 40px;

    .inputControl {
      font-size: var(--uiFontBody);
      line-height: var(--uiLineBody);
    }
  }

  &.isTextarea {
    flex-direction: column;
    align-items: stretch;
    gap: var(--uiSpace4);
    height: auto;
    min-height: 64px;
    padding: var(--uiSpace8) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
  }

  &:hover:not(.disabled):not(:focus-within) {
    background: var(--uiFillStrong);
  }

  &:focus-within:not(.disabled) {
    background: var(--uiBgElevated);
    box-shadow: var(--uiShadowNode);
  }

  &.disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .prefixSlot {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    color: var(--uiTextTertiary);
  }

  .inputControl {
    flex: 1 1 auto;
    min-width: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    padding: 0;
    border: 0;
    outline: none;
    background: transparent;
    color: var(--uiTextPrimary);
    font-family: inherit;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    caret-color: var(--uiBrand);

    &::placeholder {
      color: var(--uiTextTertiary);
    }

    &:disabled {
      cursor: not-allowed;
    }

    &::-webkit-search-cancel-button {
      -webkit-appearance: none;
      appearance: none;
    }
  }

  .textareaControl {
    height: auto;
    min-height: 48px;
  }

  .suffixGroup {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace4);
    flex: none;
  }

  .actionIconButton {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 20px;
    height: 20px;
    margin: 0;
    padding: 0;
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: transparent;
    color: var(--uiTextTertiary);
    cursor: pointer;
    touch-action: manipulation;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiBrandTintStrong);
      color: var(--uiTextPrimary);
    }

    &:disabled {
      cursor: not-allowed;
    }
  }

  .wordLimit {
    flex: none;
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
    font-variant-numeric: tabular-nums;
    user-select: none;
  }

  .textareaLimit {
    align-self: flex-end;
  }

  @media (max-width: 640px), (pointer: coarse) {
    &:not(.isTextarea) {
      height: 40px;
    }

    .inputControl {
      font-size: max(16px, var(--uiFontBody));
      line-height: var(--uiLineBody);
    }

    &.sizeSmall .inputControl,
    &.sizeLarge .inputControl {
      font-size: max(16px, var(--uiFontBody));
      line-height: var(--uiLineBody);
    }

    .actionIconButton {
      &::before {
        position: absolute;
        top: 50%;
        left: 50%;
        width: max(100%, 44px);
        height: max(100%, 44px);
        transform: translate(-50%, -50%);
        content: "";
      }
    }
  }

  @media (prefers-reduced-motion: reduce) {
    transition: none;

    .actionIconButton {
      transition: none;
    }
  }
}
</style>

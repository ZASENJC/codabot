<template>
  <div ref="rootRef" class="selectBox">
    <div
      ref="triggerRef"
      class="selectTrigger"
      :class="{
        isOpen: isOpen,
        isFocused: focused,
        isDisabled: disabled,
        isFilterable: filterable,
        sizeSmall: size === 'small',
        sizeLarge: size === 'large',
      }"
      @click="onTriggerClick">
      <span v-if="$slots.prefix" class="selectPrefix">
        <slot name="prefix" />
      </span>
      <div class="selectValueArea">
        <input
          v-if="filterable"
          :id="id"
          ref="controlRef"
          type="text"
          class="selectInput"
          :value="query"
          :disabled="disabled"
          role="combobox"
          aria-autocomplete="list"
          aria-haspopup="listbox"
          :aria-expanded="isOpen"
          :aria-controls="isOpen ? listboxId : undefined"
          :aria-activedescendant="isOpen && highlightedId ? highlightedId : undefined"
          :aria-label="ariaLabel || undefined"
          autocomplete="off"
          spellcheck="false"
          @input="onInput"
          @focus="onFocus"
          @blur="onBlur"
          @keydown="onKeydown" />
        <button
          v-else
          :id="id"
          ref="controlRef"
          type="button"
          class="selectButton"
          :disabled="disabled"
          role="combobox"
          aria-haspopup="listbox"
          :aria-expanded="isOpen"
          :aria-controls="isOpen ? listboxId : undefined"
          :aria-activedescendant="isOpen && highlightedId ? highlightedId : undefined"
          :aria-label="ariaLabel || undefined"
          @focus="onFocus"
          @blur="onBlur"
          @keydown="onKeydown">
          <span class="selectDisplay" :class="{ isPlaceholder: !hasSelection }">
            <slot v-if="hasSelection" name="label" :label="selectedLabel" :value="modelValue">
              <span class="selectDisplayText">{{ selectedLabel }}</span>
            </slot>
            <span v-else class="selectDisplayText">{{ placeholder }}</span>
          </span>
        </button>
        <span
          v-if="filterable && !query"
          class="selectDisplay selectDisplayOverlay"
          :class="{ isPlaceholder: !hasSelection || isOpen }">
          <slot v-if="hasSelection" name="label" :label="selectedLabel" :value="modelValue">
            <span class="selectDisplayText">{{ selectedLabel }}</span>
          </slot>
          <span v-else class="selectDisplayText">{{ placeholder }}</span>
        </span>
      </div>
      <span ref="suffixRef" class="selectSuffix" aria-hidden="true">
        <icon-loader-2 v-if="loading" class="selectSpinner" :size="14" />
        <icon-chevron-down v-else class="selectCaret" :class="{ isOpen: isOpen }" :size="14" />
      </span>
    </div>
    <Teleport to="body" :disabled="!teleported">
      <Transition name="selectPopperFade">
        <div
          v-show="isOpen"
          :id="listboxId"
          ref="popperRef"
          class="selectPopper"
          :class="popperClass"
          role="listbox"
          :aria-label="ariaLabel || undefined"
          :style="floatingStyle"
          @mouseleave="onPopperMouseLeave">
          <div class="selectList">
            <slot />
          </div>
          <div v-if="emptyText" class="selectEmpty" role="status" aria-live="polite">
            {{ emptyText }}
          </div>
        </div>
      </Transition>
    </Teleport>
  </div>
</template>

<script lang="ts">
import type { InjectionKey, Ref } from "vue";

export type SelectValue = string | number | boolean;

export type SelectOptionRecord = {
  id: string;
  value: SelectValue;
  label: string;
  disabled: boolean;
  visible: boolean;
  el: HTMLElement | null;
};

export type SelectContext = {
  modelValue: Ref<SelectValue | null | undefined>;
  query: Ref<string>;
  filterable: Ref<boolean>;
  hasExternalFilter: Ref<boolean>;
  highlightedId: Ref<string | null>;
  isOpen: Ref<boolean>;
  registerOption: (record: SelectOptionRecord) => void;
  updateOption: (id: string, patch: Partial<Omit<SelectOptionRecord, "id">>) => void;
  unregisterOption: (id: string) => void;
  selectOption: (value: SelectValue, disabled: boolean) => void;
  highlightOption: (id: string | null) => void;
  highlightFromPointer: (id: string | null, event?: MouseEvent | PointerEvent) => void;
};

export const selectContextKey: InjectionKey<SelectContext> = Symbol("selectBox");

let selectIdSeq = 0;
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, provide, ref, toRef, watch, type CSSProperties } from "vue";
import { IconChevronDown, IconLoader2 } from "@tabler/icons-vue";
import {
  acquireOverlayZIndex,
  computeFloatingPosition,
  observeFloating,
  registerEscDismiss,
  type FloatingPlacement,
} from "@/lib/floating";

const props = withDefaults(
  defineProps<{
    modelValue?: SelectValue | null;
    id?: string;
    placeholder?: string;
    size?: "small" | "medium" | "large" | "default";
    disabled?: boolean;
    loading?: boolean;
    filterable?: boolean;
    filterMethod?: (query: string) => void;
    defaultFirstOption?: boolean;
    noDataText?: string;
    noMatchText?: string;
    teleported?: boolean;
    placement?: FloatingPlacement;
    fallbackPlacements?: FloatingPlacement[];
    fitInputWidth?: boolean;
    popperClass?: string;
    ariaLabel?: string;
    isInsidePopper?: (target: Node) => boolean;
  }>(),
  {
    modelValue: undefined,
    id: undefined,
    placeholder: "",
    size: "default",
    disabled: false,
    loading: false,
    filterable: false,
    filterMethod: undefined,
    defaultFirstOption: false,
    noDataText: "无数据",
    noMatchText: "无匹配结果",
    teleported: true,
    placement: "bottom-start",
    fallbackPlacements: undefined,
    fitInputWidth: false,
    popperClass: undefined,
    ariaLabel: undefined,
    isInsidePopper: undefined,
  },
);

const emit = defineEmits<{
  "update:modelValue": [value: SelectValue];
  change: [value: SelectValue];
  visibleChange: [visible: boolean];
}>();

const listboxId = `selectListbox${++selectIdSeq}`;
const rootRef = ref<HTMLElement | null>(null);
const triggerRef = ref<HTMLElement | null>(null);
const suffixRef = ref<HTMLElement | null>(null);
const controlRef = ref<HTMLInputElement | HTMLButtonElement | null>(null);
const popperRef = ref<HTMLElement | null>(null);

const isOpen = ref(false);
const focused = ref(false);
const query = ref("");
const highlightedId = ref<string | null>(null);
const options = ref<SelectOptionRecord[]>([]);
const triggerWidth = ref(0);
const position = ref({ top: 0, left: 0, transformOrigin: "top left" });
const zIndex = ref(2050);

let stopObserving: (() => void) | undefined;
let unregisterEsc: (() => void) | undefined;
let releaseZIndex: (() => void) | undefined;
let outsideBound = false;
let unmounted = false;
let openToken = 0;
let highlightSource: "pointer" | "keyboard" | null = null;
let lastKeyboardAt = 0;
let lastPointerX = -1;
let lastPointerY = -1;

const hasExternalFilter = computed(() => typeof props.filterMethod === "function");

const selectedOption = computed(() =>
  options.value.find(option => Object.is(option.value, props.modelValue)),
);

const hasSelection = computed(
  () =>
    selectedOption.value !== undefined ||
    (props.modelValue !== undefined && props.modelValue !== null && props.modelValue !== ""),
);

const selectedLabel = computed(() => {
  if (selectedOption.value) return selectedOption.value.label;
  if (props.modelValue !== undefined && props.modelValue !== null) return String(props.modelValue);
  return "";
});

const visibleOptionCount = computed(() => options.value.filter(option => option.visible).length);

const emptyText = computed(() => {
  if (props.loading || visibleOptionCount.value > 0) return "";
  return props.filterable && query.value.trim() ? props.noMatchText : props.noDataText;
});

const floatingStyle = computed<CSSProperties>(() => ({
  top: `${position.value.top}px`,
  left: `${position.value.left}px`,
  transformOrigin: position.value.transformOrigin,
  zIndex: zIndex.value,
  ...(props.fitInputWidth
    ? { width: triggerWidth.value ? `${triggerWidth.value}px` : undefined }
    : {
        minWidth: triggerWidth.value ? `${triggerWidth.value}px` : undefined,
        maxWidth: "calc(100vw - 24px)",
      }),
}));

function getOrderedEnabledOptions(): SelectOptionRecord[] {
  const enabled = options.value.filter(option => option.visible && !option.disabled);
  if (!popperRef.value || enabled.length <= 1) return enabled;
  const byEl = new Map<HTMLElement, SelectOptionRecord>();
  for (const option of enabled) {
    if (option.el) byEl.set(option.el, option);
  }
  const ordered: SelectOptionRecord[] = [];
  for (const el of popperRef.value.querySelectorAll<HTMLElement>('[role="option"]')) {
    const record = byEl.get(el);
    if (record) ordered.push(record);
  }
  return ordered.length === enabled.length ? ordered : enabled;
}

function scrollOptionIntoView(option: SelectOptionRecord | undefined) {
  option?.el?.scrollIntoView({ block: "nearest" });
}

function syncHighlightOnOpen() {
  const enabled = getOrderedEnabledOptions();
  if (!enabled.length) {
    highlightedId.value = null;
    highlightSource = null;
    return;
  }
  const selected = enabled.find(option => Object.is(option.value, props.modelValue));
  if (selected && (!props.defaultFirstOption || !query.value.trim())) {
    highlightedId.value = selected.id;
    highlightSource = "keyboard";
    scrollOptionIntoView(selected);
    return;
  }
  if (props.defaultFirstOption) {
    highlightedId.value = enabled[0]!.id;
    highlightSource = "keyboard";
    scrollOptionIntoView(enabled[0]);
    return;
  }
  highlightedId.value = null;
  highlightSource = null;
}

function syncHighlightAfterFilter() {
  if (!isOpen.value) return;
  const enabled = getOrderedEnabledOptions();
  if (!enabled.length) {
    highlightedId.value = null;
    highlightSource = null;
    return;
  }
  if (props.defaultFirstOption && query.value.trim()) {
    highlightedId.value = enabled[0]!.id;
    highlightSource = "keyboard";
    scrollOptionIntoView(enabled[0]);
    return;
  }
  if (highlightedId.value && enabled.some(option => option.id === highlightedId.value)) {
    return;
  }
  highlightedId.value = props.defaultFirstOption ? enabled[0]!.id : null;
  highlightSource = highlightedId.value ? "keyboard" : null;
}

function getAnchor(): HTMLElement | null {
  const anchor = triggerRef.value;
  if (!anchor || !anchor.isConnected) return null;
  return anchor;
}

function cleanupOverlay() {
  stopObserving?.();
  stopObserving = undefined;
  unregisterEsc?.();
  unregisterEsc = undefined;
  releaseZIndex?.();
  releaseZIndex = undefined;
  if (outsideBound && typeof document !== "undefined") {
    document.removeEventListener("pointerdown", handleOutsidePointerDown, true);
    document.removeEventListener("contextmenu", handleOutsideContextMenu, true);
    outsideBound = false;
  }
}

function updatePosition() {
  if (unmounted || !isOpen.value) return;
  const anchor = getAnchor();
  if (!anchor) {
    closeInternal(false);
    return;
  }
  const popper = popperRef.value;
  if (!popper) return;
  const rect = anchor.getBoundingClientRect();
  const nextWidth = Math.round(rect.width);
  triggerWidth.value = nextWidth;
  if (props.fitInputWidth) {
    popper.style.width = `${nextWidth}px`;
    popper.style.minWidth = "";
  } else {
    popper.style.width = "";
    popper.style.minWidth = `${nextWidth}px`;
  }
  const next = computeFloatingPosition(anchor, popper, {
    placement: props.placement,
    fallbackPlacements: props.fallbackPlacements,
    offset: 6,
  });
  position.value = {
    top: next.top,
    left: next.left,
    transformOrigin: next.transformOrigin,
  };
}

function bindObserver() {
  if (unmounted || !isOpen.value) return;
  stopObserving?.();
  stopObserving = undefined;
  const anchor = getAnchor();
  if (!anchor) {
    closeInternal(false);
    return;
  }
  if (!popperRef.value) return;
  updatePosition();
  stopObserving = observeFloating(anchor, popperRef.value, updatePosition);
}

function handleOutsidePointerDown(event: PointerEvent) {
  const target = event.target as Node | null;
  if (!target) return;
  if (popperRef.value?.contains(target)) return;
  if (props.isInsidePopper?.(target)) return;
  if (rootRef.value?.contains(target)) return;
  closeInternal(false);
}

function handleOutsideContextMenu(event: MouseEvent) {
  const target = event.target as Node | null;
  if (!target) return;
  if (popperRef.value?.contains(target)) return;
  if (props.isInsidePopper?.(target)) return;
  if (rootRef.value?.contains(target)) return;
  closeInternal(false);
}

async function open() {
  if (unmounted || props.disabled || !getAnchor()) return;
  const token = ++openToken;
  if (!isOpen.value) {
    isOpen.value = true;
    const layer = acquireOverlayZIndex();
    zIndex.value = layer.zIndex;
    releaseZIndex = layer.release;
    unregisterEsc = registerEscDismiss(() => {
      closeInternal(true);
    });
    if (typeof document !== "undefined" && !outsideBound) {
      document.addEventListener("pointerdown", handleOutsidePointerDown, true);
      document.addEventListener("contextmenu", handleOutsideContextMenu, true);
      outsideBound = true;
    }
    emit("visibleChange", true);
  }
  await nextTick();
  if (unmounted || token !== openToken || !isOpen.value) return;
  bindObserver();
  syncHighlightOnOpen();
}

function closeInternal(restoreFocus: boolean) {
  if (!isOpen.value) return;
  openToken += 1;
  isOpen.value = false;
  highlightedId.value = null;
  highlightSource = null;
  lastPointerX = -1;
  lastPointerY = -1;
  cleanupOverlay();
  if (props.filterable) {
    query.value = "";
    props.filterMethod?.("");
  }
  emit("visibleChange", false);
  if (restoreFocus) controlRef.value?.focus();
}

function close() {
  closeInternal(false);
}

function focus() {
  if (props.disabled) return;
  controlRef.value?.focus();
}

function blur() {
  closeInternal(false);
  controlRef.value?.blur();
}

function onTriggerClick(event: MouseEvent) {
  if (props.disabled) return;
  const target = event.target as Node | null;
  if (props.filterable) {
    const clickedSuffix = Boolean(target && suffixRef.value?.contains(target));
    if (isOpen.value && clickedSuffix) {
      closeInternal(true);
      return;
    }
    controlRef.value?.focus();
    if (!isOpen.value) void open();
    return;
  }
  if (isOpen.value) closeInternal(true);
  else {
    controlRef.value?.focus();
    void open();
  }
}

function onInput(event: Event) {
  if (props.disabled) return;
  const next = (event.target as HTMLInputElement).value;
  query.value = next;
  props.filterMethod?.(next);
  if (!isOpen.value) {
    void open();
  } else {
    void nextTick(() => {
      syncHighlightAfterFilter();
      updatePosition();
    });
  }
}

function onFocus() {
  focused.value = true;
}

function onBlur() {
  focused.value = false;
}

function moveHighlight(direction: "next" | "prev" | "first" | "last") {
  const enabled = getOrderedEnabledOptions();
  if (!enabled.length) {
    highlightedId.value = null;
    highlightSource = null;
    return;
  }
  let nextIndex = 0;
  if (direction === "last") {
    nextIndex = enabled.length - 1;
  } else if (direction === "next" || direction === "prev") {
    const currentIndex = enabled.findIndex(option => option.id === highlightedId.value);
    if (direction === "next") {
      nextIndex = currentIndex === -1 ? 0 : (currentIndex + 1) % enabled.length;
    } else {
      nextIndex = currentIndex <= 0 ? enabled.length - 1 : currentIndex - 1;
    }
  }
  const target = enabled[nextIndex];
  if (!target) return;
  lastKeyboardAt = Date.now();
  highlightSource = "keyboard";
  highlightedId.value = target.id;
  scrollOptionIntoView(target);
}

function onKeydown(event: KeyboardEvent) {
  if (props.disabled || event.isComposing) return;
  if (!isOpen.value) {
    if (
      event.key === "ArrowDown" ||
      event.key === "ArrowUp" ||
      event.key === "Enter" ||
      (!props.filterable && event.key === " ")
    ) {
      event.preventDefault();
      void open();
    }
    return;
  }
  if (event.key === "Tab") {
    closeInternal(false);
    return;
  }
  if (event.key === "ArrowDown") {
    event.preventDefault();
    moveHighlight("next");
    return;
  }
  if (event.key === "ArrowUp") {
    event.preventDefault();
    moveHighlight("prev");
    return;
  }
  if (event.key === "Home" || event.key === "End") {
    if (!props.filterable || !query.value) {
      event.preventDefault();
      moveHighlight(event.key === "Home" ? "first" : "last");
    }
    return;
  }
  if (event.key === "Enter" || (!props.filterable && event.key === " ")) {
    event.preventDefault();
    const enabled = getOrderedEnabledOptions();
    const active =
      enabled.find(option => option.id === highlightedId.value) ??
      (props.defaultFirstOption ? enabled[0] : undefined);
    if (active) selectOption(active.value, active.disabled);
  }
}

function selectOption(value: SelectValue, disabled: boolean) {
  if (props.disabled || disabled) return;
  const changed = !Object.is(value, props.modelValue);
  emit("update:modelValue", value);
  if (changed) emit("change", value);
  closeInternal(true);
}

function registerOption(record: SelectOptionRecord) {
  const index = options.value.findIndex(item => item.id === record.id);
  if (index === -1) options.value = [...options.value, record];
  else {
    const next = options.value.slice();
    next[index] = record;
    options.value = next;
  }
}

function updateOption(id: string, patch: Partial<Omit<SelectOptionRecord, "id">>) {
  const index = options.value.findIndex(item => item.id === id);
  if (index === -1) return;
  const next = options.value.slice();
  next[index] = { ...next[index]!, ...patch };
  options.value = next;
}

function unregisterOption(id: string) {
  options.value = options.value.filter(item => item.id !== id);
  if (highlightedId.value === id) highlightedId.value = null;
}

function highlightOption(id: string | null) {
  highlightedId.value = id;
  highlightSource = id ? "keyboard" : null;
}

function highlightFromPointer(id: string | null, event?: MouseEvent | PointerEvent) {
  if (event) {
    if (event.type === "mouseenter" && Date.now() - lastKeyboardAt < 80) return;
    if (event.type === "pointermove" && event.clientX === lastPointerX && event.clientY === lastPointerY) return;
    lastPointerX = event.clientX;
    lastPointerY = event.clientY;
  }
  if (id === null) {
    if (highlightSource === "pointer") {
      highlightedId.value = null;
      highlightSource = null;
    }
    return;
  }
  highlightedId.value = id;
  highlightSource = "pointer";
}

function onPopperMouseLeave(event: MouseEvent) {
  const related = event.relatedTarget as Node | null;
  if (related && props.isInsidePopper?.(related)) return;
  if (highlightSource === "pointer") {
    highlightedId.value = null;
    highlightSource = null;
  }
}

provide(selectContextKey, {
  modelValue: toRef(props, "modelValue"),
  query,
  filterable: toRef(props, "filterable"),
  hasExternalFilter,
  highlightedId,
  isOpen,
  registerOption,
  updateOption,
  unregisterOption,
  selectOption,
  highlightOption,
  highlightFromPointer,
});

watch(
  () => props.disabled,
  disabled => {
    if (disabled) closeInternal(false);
  },
);

watch(
  () => props.filterable,
  (next, prev) => {
    if (prev && !next) {
      query.value = "";
      props.filterMethod?.("");
    }
  },
);

watch(
  () => [props.placement, props.fallbackPlacements, props.fitInputWidth, props.teleported],
  () => {
    if (isOpen.value) void nextTick(bindObserver);
  },
);

watch(
  () => options.value.map(option => `${option.id}:${option.visible ? 1 : 0}:${option.disabled ? 1 : 0}`).join(","),
  () => {
    if (!isOpen.value) return;
    void nextTick(() => {
      syncHighlightAfterFilter();
      updatePosition();
    });
  },
);

onBeforeUnmount(() => {
  unmounted = true;
  openToken += 1;
  isOpen.value = false;
  cleanupOverlay();
});

defineExpose({
  blur,
  focus,
  open,
  close,
  updatePosition,
});
</script>

<style scoped lang="scss">
@keyframes selectSpin {
  from {
    transform: rotate(0deg);
  }
  to {
    transform: rotate(360deg);
  }
}

.selectBox {
  display: inline-flex;
  width: 100%;
  min-width: 0;
  max-width: 100%;
}

.selectTrigger {
  display: inline-flex;
  align-items: center;
  gap: var(--uiSpace6);
  box-sizing: border-box;
  width: 100%;
  min-width: 0;
  min-height: 32px;
  padding: 0 var(--uiSpace12);
  border: none;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  cursor: pointer;
  -webkit-user-select: none;
  user-select: none;
  touch-action: manipulation;
  transition:
    background-color var(--uiDurationFast) var(--uiEaseStandard),
    box-shadow var(--uiDurationBase) var(--uiEaseStandard);

  &.sizeSmall {
    min-height: 28px;
    padding: 0 var(--uiSpace8);
    border-radius: var(--uiRadiusSm);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  &.sizeLarge {
    min-height: 40px;
    padding: 0 var(--uiSpace12);
    border-radius: var(--uiRadiusControl);
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);
  }

  &:hover:not(.isDisabled):not(.isOpen):not(.isFocused) {
    background: var(--uiFillStrong);
  }

  &.isOpen:not(.isDisabled),
  &.isFocused:not(.isDisabled),
  &:focus-within:not(.isDisabled) {
    background: var(--uiInputFocusBg);
    box-shadow: var(--uiInputFocusShadow);
  }

  &.isDisabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.selectPrefix {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  color: var(--uiTextSecondary);
}

.selectValueArea {
  position: relative;
  display: flex;
  align-items: center;
  flex: 1 1 auto;
  min-width: 0;
  height: 100%;
  overflow: hidden;
}

.selectInput {
  position: relative;
  z-index: 1;
  flex: 1 1 auto;
  width: 100%;
  min-width: 0;
  height: 100%;
  margin: 0;
  padding: 0;
  border: 0;
  outline: none;
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  caret-color: var(--uiBrand);
  -webkit-user-select: text;
  user-select: text;

  &:focus-visible {
    outline: none;
  }

  &:disabled {
    cursor: not-allowed;
  }
}

.selectButton {
  display: flex;
  align-items: center;
  flex: 1 1 auto;
  width: 100%;
  min-width: 0;
  height: 100%;
  margin: 0;
  padding: 0;
  border: 0;
  outline: none;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: inherit;

  &:focus-visible {
    outline: none;
  }
}

.selectDisplay {
  display: flex;
  align-items: center;
  width: 100%;
  min-width: 0;
  color: var(--uiTextPrimary);

  &.isPlaceholder {
    color: var(--uiTextTertiary);
  }
}

.selectDisplayOverlay {
  position: absolute;
  inset: 0;
  z-index: 0;
  pointer-events: none;
}

.selectDisplayText {
  display: block;
  width: 100%;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.selectSuffix {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  color: var(--uiTextTertiary);
}

.selectCaret {
  transition: transform var(--uiDurationFast) var(--uiEaseStandard);

  &.isOpen {
    transform: rotate(180deg);
  }
}

.selectSpinner {
  animation: selectSpin 0.9s linear infinite;
}

.selectPopper {
  position: fixed;
  display: flex;
  flex-direction: column;
  box-sizing: border-box;
  max-width: calc(100vw - 24px);
  max-height: min(320px, calc(100vh - 24px));
  overflow-y: auto;
  padding: var(--uiSpace6);
  border: none;
  border-radius: var(--uiRadiusLg);
  background: var(--uiGlassMenu);
  box-shadow: var(--uiSurfaceRim), var(--uiShadowMenu);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontSans);
  outline: none;
}

.selectList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
}

.selectEmpty {
  padding: var(--uiSpace12) var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: center;
  -webkit-user-select: none;
  user-select: none;
}

.selectPopperFade-enter-active {
  transition:
    opacity var(--uiDurationBase) var(--uiEaseEnter),
    transform var(--uiDurationBase) var(--uiEaseEnter);
}

.selectPopperFade-leave-active {
  transition: opacity var(--uiDurationFast) var(--uiEaseExit);
}

.selectPopperFade-enter-from {
  opacity: 0;
  transform: scale(0.97);
}

.selectPopperFade-leave-to {
  opacity: 0;
}

:global([data-density="dense"]) .selectTrigger:not(.sizeLarge) {
  min-height: 28px;
  border-radius: var(--uiRadiusSm);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
}

@media (max-width: 640px), (pointer: coarse) {
  .selectTrigger,
  .selectTrigger.sizeSmall,
  .selectTrigger.sizeLarge {
    min-height: 40px;
    border-radius: var(--uiRadiusControl);
  }

  .selectInput {
    font-size: max(16px, var(--uiFontBody));
    line-height: var(--uiLineBody);
  }
}

@media (max-width: 640px) {
  .selectPopper {
    max-height: min(320px, calc(var(--appHeight, 100vh) * 0.5));
  }
}

@media (prefers-reduced-motion: reduce) {
  .selectTrigger,
  .selectCaret,
  .selectPopperFade-enter-active,
  .selectPopperFade-leave-active {
    transition: none;
  }

  .selectPopperFade-enter-from {
    transform: none;
  }

  .selectSpinner {
    animation: none;
  }
}
</style>

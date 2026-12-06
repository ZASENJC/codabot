<template>
  <modalDialog
    v-for="entry in entries"
    :key="entry.id"
    :modelValue="entry.visible"
    :title="entry.title"
    width="300px"
    :showClose="entry.options.showClose ?? true"
    :closeOnClickModal="entry.options.closeOnClickModal ?? true"
    :closeOnPressEscape="entry.options.closeOnPressEscape ?? true"
    :dialogClass="{ confirmDialogPanel: true, hasStatus: Boolean(resolveBadgeKey(entry)) }"
    @update:modelValue="value => { if (!value) onCancel(entry.id); }"
    @opened="onOpened(entry)"
    @closed="onClosed(entry.id)">
    <div v-if="resolveBadgeKey(entry)" class="confirmStatusBadge" :class="resolveBadgeKey(entry)" aria-hidden="true">
      <component :is="statusIcons[resolveBadgeKey(entry)!]" :size="24" />
    </div>

    <div class="confirmMessage">
      <component :is="vnodeRenderer" v-if="isVNode(entry.message)" :node="entry.message" />
      <p v-else class="confirmMessageText">{{ entry.message }}</p>
    </div>

    <div v-if="entry.mode === 'prompt'" class="confirmInputGroup">
      <textInput
        :ref="instance => setInputRef(entry.id, instance)"
        :modelValue="entry.inputValue"
        :placeholder="entry.options.inputPlaceholder"
        :error="entry.errorMessage || false"
        autofocus
        @update:modelValue="value => onInputUpdate(entry, value)"
        @keydown="event => onInputKeydown(entry, event)" />
    </div>

    <template #footer>
      <div class="dialogActions">
        <actionButton
          v-if="entry.mode !== 'alert'"
          variant="secondary"
          size="medium"
          @click="onCancel(entry.id)">
          {{ entry.options.cancelButtonText || defaultCancelText }}
        </actionButton>
        <actionButton
          :variant="resolveConfirmVariant(entry)"
          size="medium"
          @click="onConfirm(entry)">
          <icon-alert-triangle v-if="resolveConfirmVariant(entry) === 'danger'" :size="16" aria-hidden="true" />
          <span>{{ entry.options.confirmButtonText || defaultConfirmText }}</span>
        </actionButton>
      </div>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, isVNode, nextTick, type Component, type ComponentPublicInstance, type VNode } from "vue";
import { IconAlertCircle, IconAlertTriangle, IconCircleCheck, IconInfoCircle, IconSparkles } from "@tabler/icons-vue";
import { translate } from "@coda/i18n/vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import textInput from "@/components/ui/textInput.vue";
import type { ConfirmDialogEntry, ConfirmDialogTone, ConfirmDialogType, ConfirmDialogVariant } from "./confirmDialog";

const props = defineProps<{
  entries: ConfirmDialogEntry[];
  onResolve: (id: number, value?: string) => void;
  onCancel: (id: number) => void;
  onRemove: (id: number) => void;
}>();

type BadgeKey = ConfirmDialogType | ConfirmDialogTone;

const statusIcons: Record<BadgeKey, Component> = {
  error: IconAlertCircle,
  danger: IconAlertTriangle,
  warning: IconAlertTriangle,
  success: IconCircleCheck,
  info: IconInfoCircle,
  brand: IconSparkles,
};

function resolveBadgeKey(entry: ConfirmDialogEntry): BadgeKey | undefined {
  return entry.options.tone ?? entry.options.type;
}

function resolveConfirmVariant(entry: ConfirmDialogEntry): ConfirmDialogVariant {
  if (entry.options.confirmVariant) return entry.options.confirmVariant;
  if (entry.options.tone === "danger" || entry.options.type === "error") return "danger";
  if (entry.options.tone === "brand") return "brand";
  return "ink";
}

const defaultConfirmText = computed(() => translate("确定"));
const defaultCancelText = computed(() => translate("取消"));

const vnodeRenderer = (rendererProps: { node: VNode }) => rendererProps.node;

type FocusableInput = { focus: () => void };
const inputRefs = new Map<number, FocusableInput>();

function setInputRef(id: number, instance: Element | ComponentPublicInstance | null) {
  if (instance && typeof (instance as unknown as FocusableInput).focus === "function") {
    inputRefs.set(id, instance as unknown as FocusableInput);
  } else {
    inputRefs.delete(id);
  }
}

function focusPromptInput(id: number) {
  void nextTick(() => {
    inputRefs.get(id)?.focus();
  });
}

function onOpened(entry: ConfirmDialogEntry) {
  if (entry.mode === "prompt") {
    focusPromptInput(entry.id);
  }
}

function onClosed(id: number) {
  inputRefs.delete(id);
  props.onRemove(id);
}

function onInputUpdate(entry: ConfirmDialogEntry, value: string) {
  entry.inputValue = value;
  if (entry.errorMessage) {
    entry.errorMessage = "";
  }
}

function validatePrompt(entry: ConfirmDialogEntry): boolean {
  const value = entry.inputValue;
  const { inputValidator, inputPattern, inputErrorMessage } = entry.options;
  if (inputValidator) {
    const result = inputValidator(value);
    if (result === false) {
      entry.errorMessage = inputErrorMessage || translate("输入内容无效");
      return false;
    }
    if (typeof result === "string" && result) {
      entry.errorMessage = result;
      return false;
    }
  }
  if (inputPattern && !inputPattern.test(value)) {
    entry.errorMessage = inputErrorMessage || translate("输入内容格式不正确");
    return false;
  }
  entry.errorMessage = "";
  return true;
}

function onConfirm(entry: ConfirmDialogEntry) {
  if (entry.mode === "prompt") {
    if (!validatePrompt(entry)) {
      focusPromptInput(entry.id);
      return;
    }
    props.onResolve(entry.id, entry.inputValue);
    return;
  }
  props.onResolve(entry.id);
}

function onInputKeydown(entry: ConfirmDialogEntry, event: KeyboardEvent) {
  if (event.key !== "Enter" || event.isComposing) return;
  event.preventDefault();
  onConfirm(entry);
}
</script>

<style lang="scss">
.confirmDialogPanel {
  display: flex;
  flex-direction: column;
  max-height: 85vh;
  overflow: hidden;
  text-align: center;

  &.hasStatus {
    padding-top: 84px !important;
  }

  .modalDialogHeader {
    flex-shrink: 0;
    padding: 0 0 12px;
    text-align: center;
  }

  .modalDialogBody {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .modalDialogFooter {
    flex-shrink: 0;
  }

  .confirmStatusBadge {
    position: absolute;
    top: 24px;
    left: 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 48px;
    height: 48px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    transform: translateX(-50%);

    &.error,
    &.danger {
      background: var(--uiDangerTint);
      color: var(--uiDangerIcon);
    }

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningIcon);
    }

    &.success {
      background: var(--uiSuccessTint);
      color: var(--uiSuccessIcon);
    }

    &.info {
      background: var(--uiInfoTint);
      color: var(--uiInfoIcon);
    }

    &.brand {
      background: var(--uiBrandContainer);
      color: var(--uiOnBrandContainer);
    }
  }

  .confirmMessage {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);
    word-break: break-word;
    overflow-wrap: anywhere;
  }

  .confirmMessageText {
    margin: 0;
  }

  .confirmInputGroup {
    margin-top: var(--uiSpace12);
    text-align: left;
  }
}

@media (max-width: 640px), (hover: none) and (pointer: coarse) {
  .modalDialogOverlay .confirmDialogPanel.hasStatus:not(.is-fullscreen) {
    padding-top: 84px !important;
  }
}
</style>

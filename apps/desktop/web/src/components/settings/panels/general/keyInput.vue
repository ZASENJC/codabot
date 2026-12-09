<template>
  <div class="keyInput">
    <textInput
      v-if="mode === 'input'"
      v-model="draft"
      class="manualInput"
      :disabled="disabled"
      :aria-label="label"
      placeholder="留空即不绑定"
      @keydown.stop
      @blur="commitInput"
      @keyup.enter="commitInput" />
    <template v-else>
      <button
        class="recorder"
        :class="{ recording }"
        type="button"
        :disabled="disabled"
        :aria-label="label"
        :aria-pressed="recording"
        :title="recording ? '按键录制，Esc 取消' : '点击修改快捷键'"
        @click="startRecording"
        @keydown.stop="capture"
        @keyup.stop="finishModifiers"
        @blur="cancelRecording">
        <span v-if="recording" class="placeholder">请按快捷键…</span>
        <span v-else-if="!draft" class="placeholder">未绑定</span>
        <span v-else class="bindings">
          <span v-for="(binding, index) in getShortcutBindings(draft)" :key="binding" class="binding">
            <span v-if="index" class="separator">/</span>
            <template v-for="(part, partIndex) in binding.split('+')" :key="part">
              <span v-if="partIndex" class="separator">+</span>
              <kbd>{{ shortcutLabel(part) }}</kbd>
            </template>
          </span>
        </span>
      </button>
      <!-- 行尾固定一个 28 的位置：可选「无需按键」时是下拉箭头（菜单里已有取消绑定），否则是清除按钮，未绑定时只占位。 -->
      <actionButton
        v-if="!allowNone"
        class="clearButton"
        :style="draft ? undefined : { visibility: 'hidden' }"
        iconOnly
        compactTouch
        :disabled="disabled || !draft"
        :aria-label="`清除${label}`"
        title="取消绑定"
        @click="setBinding('')">
        <icon-x :size="14" aria-hidden="true" />
      </actionButton>
    </template>
    <dropdownMenu v-if="allowNone" class="bindingOptions" :disabled="disabled" trigger="click" @command="setBinding" @visibleChange="optionsVisible = $event">
      <actionButton class="optionsButton" iconOnly compactTouch :disabled="disabled" :aria-label="`设置${label}`" title="无需按键或取消绑定">
        <component :is="optionsVisible ? IconChevronUp : IconChevronDown" :size="14" aria-hidden="true" />
      </actionButton>
      <template #dropdown>
        <dropdownItem command="None">无需按键</dropdownItem>
        <dropdownItem command="">取消绑定</dropdownItem>
      </template>
    </dropdownMenu>
  </div>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from "vue";
import { IconX, IconChevronDown, IconChevronUp } from "@tabler/icons-vue";
import { getShortcutBindings, isModifierShortcut, shortcutFromEvent, shortcutLabel } from "@coda/contracts/canvasShortcuts";
import { appShortcutFromEvent } from "@coda/contracts/appShortcuts";
import { registerEscDismiss } from "@/lib/floating";
import actionButton from "@/components/ui/actionButton.vue";
import dropdownMenu from "@/components/ui/dropdownMenu.vue";
import dropdownItem from "@/components/ui/dropdownItem.vue";

// layoutKeys：应用快捷键按所印字符录制（与 lib/appShortcuts.ts 的识别一致），画布快捷键按物理键位。
const { code, mode, label, hold = false, disabled = false, allowNone = false, layoutKeys = false } = defineProps<{
  code: string; mode: "listen" | "input"; label: string; hold?: boolean; disabled?: boolean; allowNone?: boolean; layoutKeys?: boolean;
}>();
const emit = defineEmits<{ change: [value: string] }>();
const draft = ref(code);
const recording = ref(false);
const optionsVisible = ref(false);
watch(() => [code, mode], () => { draft.value = code; });
watch(() => mode, () => { recording.value = false; });
// 录制期间把 Esc 登记到弹层 Esc 栈最上层：按 Esc 只取消录制，不关掉外面的设置弹窗。
let releaseEsc: (() => void) | undefined;
watch(recording, active => {
  releaseEsc?.();
  releaseEsc = active ? registerEscDismiss(cancelRecording) : undefined;
});
onBeforeUnmount(() => releaseEsc?.());

function startRecording() {
  draft.value = code;
  recording.value = true;
}

function capture(event: KeyboardEvent) {
  if (!recording.value) return;
  event.preventDefault();
  if (event.isComposing || event.repeat) return;
  if (event.key === "Escape") {
    cancelRecording();
    return;
  }
  const binding = layoutKeys ? appShortcutFromEvent(event) : shortcutFromEvent(event);
  if (!hold && isModifierShortcut(binding)) return;
  draft.value = binding;
  if (!isModifierShortcut(binding)) {
    emit("change", binding);
    recording.value = false;
  }
}

function finishModifiers(event: KeyboardEvent) {
  if (!recording.value || !hold || !["Control", "Alt", "Shift", "Meta"].includes(event.key) || !isModifierShortcut(draft.value)) return;
  emit("change", draft.value);
  recording.value = false;
}

function cancelRecording() {
  if (recording.value) draft.value = code;
  recording.value = false;
}

function commitInput() {
  if (mode === "input") emit("change", draft.value);
}

function setBinding(value: string) {
  recording.value = false;
  draft.value = value;
  emit("change", value);
}
</script>

<style lang="scss" scoped>
.keyInput {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  min-width: 0;
  gap: var(--uiSpace4);

  .manualInput {
    width: 160px;
  }

  .recorder {
    min-width: 48px;
    max-width: 100%;
    padding: var(--uiSpace2) var(--uiSpace4);
    border: 0;
    border-radius: var(--uiRadiusSm);
    background: transparent;
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover:not(:disabled) {
      background: var(--uiFillSubtle);
    }

    &:focus-visible,
    &.recording {
      outline: 0;
      background: var(--uiBrandTint);
      color: var(--uiBrandText);

      .placeholder {
        color: var(--uiBrandText);
      }
    }

    &:disabled {
      opacity: 0.4;
      cursor: not-allowed;
    }

    .placeholder {
      color: var(--uiTextTertiary);
      font-size: var(--uiFontLabel);
      line-height: var(--uiLineLabel);
    }

    .bindings {
      display: flex;
      flex-wrap: wrap;
      justify-content: flex-end;
      gap: var(--uiSpace4);

      .binding {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);

        .separator {
          color: var(--uiTextTertiary);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
        }

        kbd {
          min-width: 24px;
          padding: var(--uiSpace2) var(--uiSpace6);
          border: 0;
          border-radius: var(--uiRadiusSm);
          background: var(--uiFillDefault);
          color: var(--uiTextPrimary);
          font-family: var(--uiFontMono);
          font-size: var(--uiFontLabel);
          line-height: var(--uiLineLabel);
          text-align: center;
          white-space: nowrap;
        }
      }
    }
  }

  .clearButton.actionButton {
    flex-shrink: 0;
    width: 28px;
    height: 28px;
    margin: 0;
    padding: 0;
    opacity: 0;
  }

  .bindingOptions {
    flex-shrink: 0;

    .optionsButton {
      width: 28px;
      height: 28px;
      padding: 0;
    }
  }

  &:hover .clearButton,
  &:focus-within .clearButton {
    opacity: 1;
  }

  @media (pointer: coarse) {
    .clearButton.actionButton {
      opacity: 1;
    }
  }
}
</style>

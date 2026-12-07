<template>
  <div class="presetEditor">
    <div v-for="(item, index) in modelValue" :key="item.presetId || index" class="presetRow">
      <input :value="item.name" class="fieldInput nameInput" placeholder="名称" aria-label="预设名称" @input="update(index, { name: text($event) })" />
      <input :value="item.command" class="fieldInput commandInput" spellcheck="false" placeholder="例如 bun install && bun run build" aria-label="构建命令" @input="update(index, { command: text($event) })" />
      <button type="button" class="removeButton" aria-label="删除预设" title="删除预设" @click="remove(index)">
        <icon-x :size="13" aria-hidden="true" />
      </button>
    </div>
    <button type="button" class="addButton" @click="add"><icon-plus :size="13" aria-hidden="true" />添加构建预设</button>
    <p class="fieldHint">预设只保存在本机同步配置里，不会写进项目目录；执行时仍经本机命令审批。</p>
  </div>
</template>

<script setup lang="ts">
import { IconPlus, IconX } from "@tabler/icons-vue";
import type { HarnessSyncBuildPreset } from "@coda/contracts/harnessRemote";

const props = defineProps<{ modelValue: HarnessSyncBuildPreset[] }>();
const emit = defineEmits<{ "update:modelValue": [presets: HarnessSyncBuildPreset[]] }>();

const text = (event: Event) => (event.target as HTMLInputElement).value;

function update(index: number, patch: Partial<HarnessSyncBuildPreset>) {
  emit("update:modelValue", props.modelValue.map((item, at) => (at === index ? { ...item, ...patch } : item)));
}

function remove(index: number) {
  emit("update:modelValue", props.modelValue.filter((_, at) => at !== index));
}

function add() {
  emit("update:modelValue", [...props.modelValue, { presetId: "", name: "", command: "" }]);
}
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.presetEditor {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
}

.presetRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
}

.fieldInput {
  @include fieldInput;
  min-width: 0;
}

.nameInput {
  flex: 0 0 96px;
}

.commandInput {
  flex: 1;
  font-family: var(--uiFontMono);
}

.removeButton,
.addButton {
  @include chipButton;
}

.removeButton {
  width: 24px;
  padding: 0;
  justify-content: center;
}

.addButton {
  align-self: flex-start;
}

.fieldHint {
  margin: 0;
  color: var(--uiTextTertiary);
  font-size: var(--uiFontCaption);
}
</style>

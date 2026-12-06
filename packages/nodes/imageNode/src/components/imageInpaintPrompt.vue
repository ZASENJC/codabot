<template>
  <teleport :to="target ?? 'body'" :disabled="!target">
    <el-card v-show="!!target" class="inpaintPrompt" shadow="never" :bodyStyle="{ padding: '14px 16px 12px' }">
      <promptInput v-model="promptModel" v-model:text="prompt" :references="[]" expandable />
      <div class="promptFooter">
        <el-button class="inkPrimaryButton" :icon="IconCheck" :loading="creating" :disabled="disabled || !prompt.trim()" @click="confirmInpaint">确认</el-button>
      </div>
    </el-card>
  </teleport>
</template>

<script setup lang="ts">
import { onScopeDispose, ref } from "vue";
import { ElButton, ElCard } from "element-plus";
import { IconCheck } from "@tabler/icons-vue";
import { showNodeError } from "@coda/node-shared/showNodeError";
import promptInput from "@coda/node-shared/promptInput";
import type { InpaintDraftInput } from "../imageInpaint";

const props = defineProps<{
  createDraft: (input: InpaintDraftInput, signal: AbortSignal) => Promise<void>;
  disabled?: boolean;
  target?: HTMLElement;
}>();
const prompt = ref("");
const promptModel = ref<NonNullable<InstanceType<typeof promptInput>["$props"]["modelValue"]>>([]);
const creating = ref(false);
let creationController: AbortController | undefined;
let disposed = false;

onScopeDispose(() => {
  disposed = true;
  creationController?.abort();
});
defineExpose({ creating });

async function confirmInpaint() {
  if (disposed || creating.value || props.disabled || !prompt.value.trim()) return;
  const controller = creationController = new AbortController();
  creating.value = true;
  try {
    await props.createDraft({ prompt: prompt.value.trim() }, controller.signal);
  } catch (error) {
    if (!controller.signal.aborted && !disposed) showNodeError(error, "重绘节点创建失败");
  } finally {
    creating.value = false;
    creationController = undefined;
  }
}
</script>

<style scoped lang="scss">
.inpaintPrompt {
  box-sizing: border-box;
  border: 0;
  border-radius: var(--uiRadiusMd);
  background-color: var(--uiBgElevated);
  box-shadow: var(--uiShadowFloat);

  .promptFooter {
    display: flex;
    justify-content: flex-end;
    margin-top: var(--uiSpace8);
  }

  .inkPrimaryButton.el-button {
    background: var(--uiInkFill) !important;
    color: var(--uiTextOnInk) !important;
    box-shadow: none !important;
    &:hover:not(:disabled):not(.is-disabled) { background: color-mix(in srgb, var(--uiInkFill) 92%, var(--uiTextOnInk)) !important; color: var(--uiTextOnInk) !important; }
    &:active:not(:disabled):not(.is-disabled),
    &:focus-visible:not(:disabled):not(.is-disabled) { background: var(--uiInkFillPressed) !important; color: var(--uiTextOnInk) !important; }
  }
}
</style>

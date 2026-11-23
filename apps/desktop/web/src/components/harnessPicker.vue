<template>
  <modalDialog v-model="visible" width="420px" alignCenter @open="choice = selectedHarness().id">
    <template #header="{ titleId, titleClass }">
      <span class="dialogBadge"><icon-terminal-2 /></span>
      <span :id="titleId" :class="titleClass">选择本地 harness</span>
    </template>
    <div class="harnessList" role="radiogroup" aria-label="本地 harness">
      <button
        v-for="item in localHarnesses"
        :key="item.id"
        type="button"
        class="harnessOption"
        role="radio"
        :aria-checked="choice === item.id"
        @click="choice = item.id"
        @dblclick="confirm">
        <icon-terminal-2 class="harnessIcon" :size="20" aria-hidden="true" />
        <span class="harnessText">
          <span class="harnessLabel">{{ item.label }}</span>
          <span class="harnessDescription">{{ item.description }}</span>
        </span>
        <icon-check v-if="choice === item.id" class="checkIcon" :size="18" aria-hidden="true" />
      </button>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="visible = false">取消</actionButton>
      <actionButton variant="primary" size="medium" compactTouch :loading="saving" :disabled="!choice" @click="confirm">打开</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { toast } from "@/components/ui/toast";
import { IconCheck, IconTerminal2 } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import modalDialog from "@/components/ui/modalDialog.vue";
import { localHarnesses, saveSelectedHarness, selectedHarness, type LocalHarness } from "@/lib/codaWork";

const visible = defineModel<boolean>({ default: false });
const emit = defineEmits<{ select: [harness: LocalHarness] }>();
const choice = ref<string>(selectedHarness().id);
const saving = ref(false);

async function confirm() {
  const harness = localHarnesses.find(item => item.id === choice.value);
  if (!harness || saving.value) return;
  saving.value = true;
  try {
    await saveSelectedHarness(harness);
    visible.value = false;
    emit("select", harness);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "保存 harness 选择失败");
  } finally {
    saving.value = false;
  }
}
</script>

<style lang="scss" scoped>
.harnessList {
  display: grid;
  gap: 8px;

  .harnessOption {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding: 12px 14px;
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillDefault);
    color: var(--uiTextPrimary);
    font: inherit;
    text-align: start;
    cursor: pointer;
    transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

    .harnessIcon { flex-shrink: 0; color: var(--uiTextSecondary); }
    .harnessText { display: grid; flex: 1; gap: 2px; min-width: 0; }
    .harnessLabel { font-size: 14px; font-weight: 600; }
    .harnessDescription { color: var(--uiTextSecondary); font-size: 12px; }
    .checkIcon { flex-shrink: 0; color: var(--uiBrandText); }

    &:hover { background: var(--uiFillStrong); }
    &:focus-visible { outline: 2px solid var(--uiBrandFill); outline-offset: 2px; }
    &[aria-checked="true"] { background: var(--uiBrandTint); }
  }
}
</style>

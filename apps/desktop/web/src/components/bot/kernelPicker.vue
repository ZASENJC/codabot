<template>
  <popoverPanel v-model:visible="open" trigger="click" placement="top-end" :width="230" :disabled="disabled" panelLabel="本地内核">
    <template #reference>
      <actionButton size="small" :disabled="disabled" :title="'本地内核 · ' + labels[model]" :aria-label="'切换本地内核，当前为' + labels[model]">
        {{ labels[model] }} <icon-chevron-down :size="13" aria-hidden="true" />
      </actionButton>
    </template>
    <div class="kernelMenu" role="radiogroup" aria-label="本地内核">
      <button v-for="(label, id) in labels" :key="id" type="button" role="radio" :aria-checked="model === id" :disabled="disabled" @click="choose(id)">
        {{ label }} <icon-check v-if="model === id" :size="16" aria-hidden="true" />
      </button>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { IconCheck, IconChevronDown } from "@tabler/icons-vue";
import actionButton from "@/components/ui/actionButton.vue";
import popoverPanel from "@/components/ui/popoverPanel.vue";
import { saveSettings } from "@/stores/settings";
import { toast } from "@/components/ui/toast";

const labels = { codacli: "Coda", codex: "Codex", codexCoda: "Codex · Coda 模型", agy: "Antigravity" };
const props = defineProps<{ file: string; model: keyof typeof labels; disabled: boolean }>();
const saving = defineModel<boolean>("saving", { required: true });
const open = ref(false);

async function choose(id: keyof typeof labels) {
  open.value = false;
  if (props.disabled || saving.value || props.model === id) return;
  const file = props.file;
  saving.value = true;
  try {
    await saveSettings(current => {
      const next = { ...(current.botLocalKernels as Record<string, string> | undefined) };
      if (id === "codacli") delete next[file];
      else next[file] = id;
      return { botLocalKernels: next };
    });
  } catch {
    toast.error("无法保存内核选择，请稍后再试");
  } finally {
    saving.value = false;
  }
}
</script>

<style scoped lang="scss">
.kernelMenu {
  display: grid;
  gap: 2px;
  padding: var(--uiSpace6);
  button {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 10px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
    &:hover, &[aria-checked="true"] { background: color-mix(in srgb, currentColor 8%, transparent); }
  }
}
</style>

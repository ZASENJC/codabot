<template>
  <modalDialog
    :modelValue="modelValue"
    title="从 ~/.ssh/config 导入"
    width="560px"
    :closeOnClickModal="false"
    @update:modelValue="(value: boolean) => emit('update:modelValue', value)">
    <importList :importer="importer" class="dialogList" />
    <template #footer>
      <actionButton variant="ghost" size="small" @click="emit('update:modelValue', false)">取消</actionButton>
      <actionButton variant="ink" size="small" :disabled="!importer.pickedCount.value" :loading="importer.applying.value" @click="runImport">
        {{ importer.actionLabel.value }}
      </actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { watch } from "vue";
import { useHost } from "../host";
import importList from "./importList.vue";
import { outcomeText, useSshImport } from "./sshImport";

const { toast, components: { modalDialog, actionButton } } = useHost();

const props = defineProps<{ modelValue: boolean }>();
const emit = defineEmits<{ "update:modelValue": [value: boolean]; imported: [] }>();

const importer = useSshImport();

watch(() => props.modelValue, open => {
  if (open) void importer.load();
}, { immediate: true });

// 全部成功时关闭并提示；有未成功的条目时留在对话框里逐条展示原因。
async function runImport() {
  const outcome = await importer.apply();
  if (!outcome) return;
  emit("imported");
  if (outcome.failures.length) return;
  toast.success(outcomeText(outcome));
  emit("update:modelValue", false);
}
</script>

<style lang="scss" scoped>
.dialogList {
  max-height: min(420px, 60vh);
}
</style>

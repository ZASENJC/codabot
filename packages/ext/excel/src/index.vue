<template>
  <div class="extExcelRoot">
    <component
      :is="editorComponent"
      v-if="editorComponent"
      :source="docSource"
      :title="context.resource.label"
    />
    <div v-else-if="loadError" class="extExcelState" role="alert">{{ loadError }}</div>
    <div v-else class="extExcelState">正在加载原生表格编辑器…</div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, type Component } from "vue";
import { loadDocExcel, type DocSource } from "@coda/doc-editors";
import type { ExtContext } from "@coda/ext-scaffold/runtime";

const props = defineProps<{ context: ExtContext }>();
const editorComponent = shallowRef<Component | null>(null);
const loadError = ref("");

const docSource = computed<DocSource>(() => ({
  kind: "workspaceFile",
  directory: props.context.resource.directory,
  path: props.context.resource.path,
}));

onMounted(async () => {
  try {
    const mod = await loadDocExcel();
    editorComponent.value = mod.excelEditor;
  } catch (err) {
    loadError.value = err instanceof Error ? err.message : "加载电子表格编辑器失败";
  }
});
</script>

<style scoped lang="scss">
.extExcelRoot {
  width: 100%;
  height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;
  .extExcelState {
    margin: auto;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }
}
</style>

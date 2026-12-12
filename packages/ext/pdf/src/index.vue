<template>
  <div class="extPdfRoot">
    <component
      :is="editorComponent"
      v-if="editorComponent"
      :source="docSource"
      :title="context.resource.label"
      :defaultSidebarOpen="context.config.defaultSidebarOpen !== false"
    />
    <div v-else-if="loadError" class="extPdfState" role="alert">{{ loadError }}</div>
    <div v-else class="extPdfState">正在加载原生 PDF 编辑器…</div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, type Component } from "vue";
import { loadDocPdf, loadDocViewer, type DocSource } from "@coda/doc-editors";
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
    const mod = await loadDocPdf();
    editorComponent.value = mod.pdfEditor;
  } catch {
    try {
      const fallback = await loadDocViewer();
      editorComponent.value = fallback.pdfViewer;
    } catch (err) {
      loadError.value = err instanceof Error ? err.message : "加载原生 PDF 编辑器失败";
    }
  }
});
</script>

<style scoped lang="scss">
.extPdfRoot {
  width: 100%;
  height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;
  .extPdfState {
    margin: auto;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }
}
</style>

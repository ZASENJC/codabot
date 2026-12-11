<template>
  <div class="extPdfRoot">
    <component
      :is="viewerComponent"
      v-if="viewerComponent"
      :source="docSource"
      :title="context.resource.label"
      :defaultSidebarOpen="Boolean(context.config.defaultSidebarOpen)"
    />
    <div v-else-if="loadError" class="extPdfState" role="alert">{{ loadError }}</div>
    <div v-else class="extPdfState">正在加载原生 PDF 阅读器…</div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, type Component } from "vue";
import { loadDocViewer, type DocSource } from "@coda/doc-editors";
import type { ExtContext } from "@coda/ext-scaffold/runtime";

const props = defineProps<{ context: ExtContext }>();
const viewerComponent = shallowRef<Component | null>(null);
const loadError = ref("");

const docSource = computed<DocSource>(() => ({
  kind: "workspaceFile",
  directory: props.context.resource.directory,
  path: props.context.resource.path,
}));

onMounted(async () => {
  try {
    const mod = await loadDocViewer();
    viewerComponent.value = mod.pdfViewer;
  } catch (err) {
    loadError.value = err instanceof Error ? err.message : "加载 PDF 阅读器失败";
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

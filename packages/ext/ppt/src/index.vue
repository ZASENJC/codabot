<template>
  <div class="extPptRoot">
    <component
      :is="editorComponent"
      v-if="editorComponent"
      :source="docSource"
      :title="context.resource.label"
      :defaultSidebarOpen="context.config.defaultSidebarOpen !== false"
    />
    <div v-else-if="loadError" class="extPptState" role="alert">{{ loadError }}</div>
    <div v-else class="extPptState">正在加载原生 PPT 编辑器…</div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, type Component } from "vue";
import { loadDocPpt, loadDocViewer, type DocSource } from "@coda/doc-editors";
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
    const mod = await loadDocPpt();
    editorComponent.value = mod.pptEditor;
  } catch {
    try {
      const fallback = await loadDocViewer();
      editorComponent.value = fallback.pptViewer;
    } catch (err) {
      loadError.value = err instanceof Error ? err.message : "加载原生 PPT 编辑器失败";
    }
  }
});
</script>

<style scoped lang="scss">
.extPptRoot {
  width: 100%;
  height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;

  .extPptState {
    margin: auto;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }
}
</style>

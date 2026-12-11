<template>
  <div class="extWordRoot">
    <component
      :is="editorComponent"
      v-if="editorComponent"
      :source="docSource"
      :title="context.resource.label"
      :defaultPaperMode="context.config.defaultPaperMode !== false"
      :defaultSidebarOpen="Boolean(context.config.defaultSidebarOpen)"
    />
    <div v-else-if="loadError" class="extWordState" role="alert">{{ loadError }}</div>
    <div v-else class="extWordState">正在加载原生 Word 文档编辑器…</div>
  </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, type Component } from "vue";
import { loadDocWord, type DocSource } from "@coda/doc-editors";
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
    const mod = await loadDocWord();
    editorComponent.value = mod.wordEditor;
  } catch (err) {
    loadError.value = err instanceof Error ? err.message : "加载 Word 文档编辑器失败";
  }
});
</script>

<style scoped lang="scss">
.extWordRoot {
  width: 100%;
  height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;
  .extWordState {
    margin: auto;
    font-size: 13px;
    color: var(--uiTextSecondary);
  }
}
</style>

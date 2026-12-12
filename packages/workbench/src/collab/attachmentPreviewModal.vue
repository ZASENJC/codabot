<template>
  <collabModal
    :modelValue="modelValue"
    :title="fileName || '附件预览'"
    width="920px"
    wide
    @update:modelValue="emit('update:modelValue', $event)"
  >
    <div class="attachmentPreviewFrame">
      <component
        :is="viewerComponent"
        v-if="modelValue && viewerComponent && docSource"
        :key="`${workspaceId}:${attachmentId}`"
        :source="docSource"
        :title="fileName"
      />
      <div v-else-if="loadError" class="previewState" role="alert">{{ loadError }}</div>
      <div v-else class="previewState">正在加载文档预览器…</div>
    </div>
  </collabModal>
</template>

<script setup lang="ts">
import { computed, ref, shallowRef, watch, type Component } from "vue";
import { loadDocViewer, type DocSource } from "@coda/doc-editors";
import collabModal from "./collabModal.vue";

const props = defineProps<{
  modelValue: boolean;
  workspaceId: string;
  attachmentId: string;
  fileName?: string;
}>();

const emit = defineEmits<{
  "update:modelValue": [value: boolean];
}>();

const viewerComponent = shallowRef<Component>();
const loadError = ref("");

const docSource = computed<DocSource | null>(() =>
  props.workspaceId && props.attachmentId
    ? {
        kind: "workspaceAttachment",
        workspaceId: props.workspaceId,
        attachmentId: props.attachmentId,
      }
    : null,
);

watch(
  () => props.modelValue,
  async visible => {
    if (!visible || viewerComponent.value !== undefined) return;
    loadError.value = "";
    try {
      const mod = await loadDocViewer();
      viewerComponent.value = mod.docViewer as Component;
    } catch (error) {
      loadError.value = error instanceof Error ? error.message : "加载文档预览器失败";
    }
  },
  { immediate: true },
);
</script>

<style scoped lang="scss">
.attachmentPreviewFrame {
  width: 100%;
  height: min(74vh, 720px);
  display: flex;
  flex-direction: column;
  min-height: 0;
  border-radius: var(--uiRadiusSm);
  overflow: hidden;
  border: 1px solid var(--uiBorderSubtle);

  .previewState {
    margin: auto;
    font-size: var(--uiFontBodySm);
    color: var(--uiTextSecondary);
  }
}
</style>

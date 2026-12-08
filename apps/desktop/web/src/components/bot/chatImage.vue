<template>
  <img
    v-bind="$attrs"
    class="chatImage"
    :src="src"
    :alt="alt"
    :title="title"
    :referrerpolicy="referrerPolicy"
    :role="preview ? 'button' : undefined"
    :tabindex="preview ? 0 : undefined"
    :aria-haspopup="preview ? 'dialog' : undefined"
    loading="lazy"
    decoding="async"
    @load="onLoad"
    @error="loaded = false; emit('error', $event)"
    @click="openEditor"
    @keydown.enter.prevent="openEditor"
    @keydown.space.prevent="openEditor" />
  <imageEditor
    v-if="src"
    v-model:open="editorOpen"
    :src="src"
    :alt="alt"
    :title="title"
    :directory="resolvedDirectory"
    :sourcePath="resolvedSourcePath"
    :allowAiEdit="resolvedAllowAiEdit"
    :saveLabel="saveLabel"
    :handleDownload="handleDownload"
    :onSave="onSave"
    :onGridSplit="onGridSplit" />
</template>

<script setup lang="ts">
import { computed, inject, ref, watch } from "vue";
import type { ControlsConfig } from "vue-stream-markdown";
import { useAgentScope } from "@/components/agent/scope";
import {
  imageEditorContextKey,
  type ImageEditorGridPayload,
  type ImageEditorSavePayload,
} from "@/components/ui/imageEditor/editorContext";
import imageEditor from "@/components/ui/imageEditor/index.vue";

defineOptions({ inheritAttrs: false });

const props = withDefaults(defineProps<{
  src?: string;
  alt?: string;
  title?: string;
  preview?: boolean;
  referrerPolicy?: ReferrerPolicy;
  controls?: ControlsConfig;
  directory?: string;
  sourcePath?: string;
  allowAiEdit?: boolean;
  saveLabel?: string;
  handleDownload?: (url: string) => Promise<void>;
  onSave?: (payload: ImageEditorSavePayload) => Promise<void> | void;
  onGridSplit?: (payload: ImageEditorGridPayload) => Promise<void> | void;
}>(), {
  preview: true,
  allowAiEdit: undefined,
});

const emit = defineEmits<{ load: [event: Event]; error: [event: Event] }>();

const scope = useAgentScope();
const inheritedContext = inject(imageEditorContextKey, undefined);
const loaded = ref(false);
const editorOpen = ref(false);

const resolvedDirectory = computed(() =>
  props.directory ?? inheritedContext?.directory.value ?? scope.directory(),
);
const resolvedSourcePath = computed(() =>
  props.sourcePath ?? inheritedContext?.sourcePath.value,
);
const resolvedAllowAiEdit = computed(() =>
  props.allowAiEdit ?? inheritedContext?.allowAiEdit?.value ?? true,
);

function onLoad(event: Event) {
  loaded.value = true;
  emit("load", event);
}

function openEditor() {
  if (!props.preview || !loaded.value || !props.src) return;
  editorOpen.value = true;
}

watch(() => props.src, () => {
  loaded.value = false;
  editorOpen.value = false;
});
</script>

<style scoped lang="scss">
.chatImage {
  display: block;
  max-width: 100%;
  height: auto;
  border-radius: var(--uiRadiusMd);
  object-fit: contain;

  &[role="button"] {
    cursor: zoom-in;
    transition: opacity var(--uiDurationFast) var(--uiEaseStandard);

    &:focus-visible {
      outline: none;
      opacity: 0.86;
    }
  }
}
</style>

<template>
  <pdfViewer
    v-if="resolvedKind === 'pdf'"
    ref="pdfRef"
    :source="source"
    :title="title"
    :initialPage="initialPage"
    :defaultSidebarOpen="defaultSidebarOpen"
    :quoteTitle="quoteTitle"
    :quoteSlug="quoteSlug"
    @pageChange="(p, total) => emit('pageChange', p, total)"
    @loaded="count => emit('loaded', count)"
  />
  <wordViewer
    v-else-if="resolvedKind === 'word'"
    :source="source"
    :title="title"
  />
  <docPropsPanel v-else :source="source" :title="title" :readOnly="true" />
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { docPropsPanel } from "../core/index";
import type { DocSource } from "../types";
import { pdfViewer } from "./pdf/index";
import { wordViewer } from "./word/index";

const props = withDefaults(
  defineProps<{
    source: DocSource;
    title?: string;
    formatHint?: string;
    initialPage?: number;
    defaultSidebarOpen?: boolean;
    quoteTitle?: string;
    quoteSlug?: string;
  }>(),
  {
    title: "",
    formatHint: "",
    initialPage: 1,
    defaultSidebarOpen: false,
    quoteTitle: "",
    quoteSlug: "",
  },
);

const emit = defineEmits<{
  pageChange: [page: number, total: number];
  loaded: [pageCount: number];
}>();

const pdfRef = ref<InstanceType<typeof pdfViewer> | null>(null);

const resolvedKind = computed(() => {
  if (props.source.kind === "sciencePaper") return "pdf";
  const hint = (props.formatHint || props.title || (props.source.kind === "workspaceFile" ? props.source.path : "")).toLowerCase();
  if (hint.endsWith(".pdf") || hint === "pdf") return "pdf";
  if (/\.(docx|docm|dotx|doc|rtf|odt)$/.test(hint) || ["docx", "docm", "dotx", "doc", "rtf", "odt", "word"].includes(hint)) {
    return "word";
  }
  return "other";
});

defineExpose({
  scrollToPage(page: number) {
    pdfRef.value?.scrollToPage(page);
  },
});
</script>

<style scoped lang="scss"></style>

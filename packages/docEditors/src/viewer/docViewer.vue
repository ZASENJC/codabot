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
    ref="wordRef"
    @ready="emit('ready')"
    :source="source"
    :title="title"
  />
  <excelViewer
    v-else-if="resolvedKind === 'excel'"
    ref="excelRef"
    @ready="emit('ready')"
    @cellChange="(cell, name) => emit('cellChange', cell, name)"
    :source="source"
    :title="title"
  />
  <pptViewer
    v-else-if="resolvedKind === 'ppt'"
    ref="pptRef"
    :source="source"
    :title="title"
    :initialPage="initialPage"
    @pageChange="(p, total) => emit('pageChange', p, total)"
    @loaded="count => emit('loaded', count)"
  />
  <docPropsPanel v-else :source="source" :title="title" :readOnly="true" />
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { docPropsPanel } from "../core/index";
import type { DocSource, ExcelCellDetail } from "../types";
import { pdfViewer } from "./pdf/index";
import { wordViewer } from "./word/index";
import { excelViewer } from "./excel/index";
import { pptViewer } from "./ppt/index";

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
  ready: [];
  cellChange: [cell: ExcelCellDetail | null, sheetName: string];
}>();

const wordRef = ref<InstanceType<typeof wordViewer>>();
const excelRef = ref<InstanceType<typeof excelViewer>>();
const pdfRef = ref<InstanceType<typeof pdfViewer> | null>(null);
const pptRef = ref<InstanceType<typeof pptViewer> | null>(null);

const resolvedKind = computed(() => {
  if (props.source.kind === "sciencePaper") return "pdf";
  const hint = (props.formatHint || props.title || (props.source.kind === "workspaceFile" ? props.source.path : "")).toLowerCase();
  if (hint.endsWith(".pdf") || hint === "pdf") return "pdf";
  if (/\.(docx|docm|dotx|doc|rtf|odt)$/.test(hint) || ["docx", "docm", "dotx", "doc", "rtf", "odt", "word"].includes(hint)) {
    return "word";
  }
  if (
    /\.(xlsx|xlsm|xltx|xlsb|xls|ods|csv|tsv)$/.test(hint) ||
    ["xlsx", "xlsm", "xltx", "xlsb", "xls", "ods", "csv", "tsv", "excel"].includes(hint)
  ) {
    return "excel";
  }
  if (
    /\.(pptx|pptm|ppsx|ppsm|potx|ppt|pps|pot|odp)$/.test(hint) ||
    ["pptx", "pptm", "ppsx", "ppsm", "potx", "ppt", "pps", "pot", "odp"].includes(hint)
  ) {
    return "ppt";
  }
  return "other";
});

defineExpose({
  locateBlock: (id: string, index: number) => wordRef.value?.locateBlock(id, index),
  locateCell: (cell: Pick<ExcelCellDetail, "sheetId" | "row" | "col">) => excelRef.value?.locateCell(cell),
  scrollToPage(page: number) {
    pdfRef.value?.scrollToPage(page);
    pptRef.value?.scrollToPage(page);
  },
});
</script>

<style scoped lang="scss"></style>

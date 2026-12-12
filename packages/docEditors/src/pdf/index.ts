/**
 * `@coda/doc-editors/pdf`：原生 PDF 批注、表单、页面组织、水印与增量编辑子入口（D4）。
 */
export { docShell, docPropsPanel } from "../core/index";
export { default as pdfEditor } from "./pdfEditor.vue";
export { default as pdfAnnotOverlay } from "./pdfAnnotOverlay.vue";
export { default as pdfPageOrganizer } from "./pdfPageOrganizer.vue";
export { default as pdfWatermarkDialog } from "./pdfWatermarkDialog.vue";
export const pdfEditorStage = "D4" as const;

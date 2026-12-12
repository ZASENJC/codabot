/**
 * `@coda/doc-editors/ppt`：原生 PPT（`.pptx` 等）矢量交互画布、属性编辑与全屏放映子入口（D5）。
 */
export { docShell, docPropsPanel } from "../core/index";
export { pptSlideshow } from "../viewer/ppt/index";
export { default as slideCanvas } from "./slideCanvas.vue";
export { default as pptEditor } from "./pptEditor.vue";
export const pptEditorStage = "D5" as const;

/**
 * `@coda/doc-editors/ppt`：PPT（`.pptx`）编辑画布与放映子入口（随 Work 模块按需加载，D5 落地）。
 * D0c 阶段先复用 `docPropsPanel` 打通端到端文档属性会话读写。
 */
export { docShell, docPropsPanel } from "../core/index";
export const pptEditorStage = "D0c" as const;

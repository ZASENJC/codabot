/**
 * `@coda/doc-editors/excel`：Excel（`.xlsx`）编辑器子入口（随 Work 模块按需加载，D3 落地百万级虚拟网格与公式编辑）。
 * D0c 阶段先复用 `docPropsPanel` 打通端到端文档属性会话读写。
 */
export { docShell, docPropsPanel } from "../core/index";
export const excelEditorStage = "D0c" as const;

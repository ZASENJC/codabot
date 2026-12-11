/**
 * `@coda/doc-editors/word`：Word（`.docx`）编辑器子入口（随 Work 模块按需加载，D2 落地完整流式编辑与修订）。
 * D0c 阶段先复用 `docPropsPanel` 打通端到端文档属性会话读写。
 */
export { docShell, docPropsPanel } from "../core/index";
export const wordEditorStage = "D0c" as const;

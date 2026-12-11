/**
 * `@coda/doc-editors/viewer`：宿主自带的只读文档查看与 D0c 文档属性面板入口。
 * D1 起逐步挂载 PDF / Word / Excel / PPT 只读渲染视图，Bot 聊天、协作空间附件与 Science 共用。
 */
export { docShell, docPropsPanel } from "../core/index";
export const viewerStage = "D0c" as const;

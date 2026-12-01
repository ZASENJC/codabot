// 工作台公开入口：宿主先 installWorkbench(host)，再按需加载页面与组件；内部文件只经这些加载函数取用，不能被宿主直接导入。
export { installWorkbench } from "./host";
export type { WorkbenchHost, WorkbenchControl, WorkbenchControlCall, WorkspaceFiles, TextSnapshot } from "./host";

// Work 的两个页面：首页（最近工程）与工程工作区。
export const loadHomePage = () => import("./home/index.vue");
export const loadWorkspacePage = () => import("./workspace/index.vue");
// 首页素材库弹窗与插件管理里的文件扩展默认打开方式。
export const loadAssetLibraryDialog = () => import("./assetLibraryDialog.vue");
export const loadExtensionAssociationsDialog = () => import("./extensionAssociationsDialog.vue");

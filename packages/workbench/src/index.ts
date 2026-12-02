// 工作台公开入口：宿主先 installWorkbench(host)，再按需加载页面与组件；内部文件只经这些加载函数取用，不能被宿主直接导入。
export { installWorkbench } from "./host";
export type { WorkbenchHost, WorkbenchControl, WorkbenchControlCall, WorkspaceFiles, TextSnapshot } from "./host";

// Work 的三个页面：首页（/work）、画布工作台（/workbench）与团队协作空间（/workspace/:id?）。
export const loadHomePage = () => import("./home/index.vue");
export const loadWorkbenchPage = () => import("./workspace/index.vue");
export const loadWorkspacePage = () => import("./collab/index.vue");
// 首页素材库弹窗与插件管理里的文件扩展默认打开方式。
export const loadAssetLibraryDialog = () => import("./assetLibraryDialog.vue");
export const loadExtensionAssociationsDialog = () => import("./extensionAssociationsDialog.vue");

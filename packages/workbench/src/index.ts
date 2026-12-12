// 工作台公开入口：宿主先 installWorkbench(host)，再按需加载页面与组件；内部文件只经这些加载函数取用，不能被宿主直接导入。
export { installWorkbench } from "./host";
export type { WorkbenchHost, WorkbenchControl, WorkbenchControlCall, WorkspaceFiles, TextSnapshot, WorkbenchLibraryItem } from "./host";

// Work 的三个页面：首页（/work）、画布工作台（/workbench）与团队协作空间（/workspace/:id?）。
export const loadHomePage = () => import("./home/index.vue");
export const loadWorkbenchPage = () => import("./workspace/index.vue");
export const loadWorkspacePage = () => import("./collab/index.vue");
// 插件管理里的文件扩展默认打开方式。
export const loadExtensionAssociationsDialog = () => import("./extensionAssociationsDialog.vue");

// 向桌面宿主提供 TipTap 3 模块供应函数，供 `@coda/doc-editors/word` 按需构建 Word 编辑器。
export async function loadDocTiptap() {
  const [core, vue3, starterKit, table, highlight, image, list, subscript, superscript, textAlign] = await Promise.all([
    import("@tiptap/core"),
    import("@tiptap/vue-3"),
    import("@tiptap/starter-kit"),
    import("@tiptap/extension-table"),
    import("@tiptap/extension-highlight"),
    import("@tiptap/extension-image"),
    import("@tiptap/extension-list"),
    import("@tiptap/extension-subscript"),
    import("@tiptap/extension-superscript"),
    import("@tiptap/extension-text-align"),
  ]);
  return { core, vue3, starterKit, table, highlight, image, list, subscript, superscript, textAlign };
}

// Coda News 公开入口：宿主先 installNews(host)，再按需加载 newsPage.vue 或 newsDrawer.vue；内部文件只经本入口暴露。
export { installNews, newsHostVersion, tryUseNewsHost, useNewsHost } from "./host";
export type {
  NewsConfirmDialog,
  NewsConfirmOptions,
  NewsHarnessProject,
  NewsHost,
  NewsHostComponents,
  NewsModelOption,
  NewsSettingsUpdater,
  NewsShowToast,
  NewsToast,
  NewsToastInput,
} from "./host";
export type { ApiEnvelope } from "./api";
export { NewsApiError } from "./api";
export {
  commentaryKey,
  resolveNewsSettings,
  useNewsStore,
  type NewsCommentaryEntry,
  type NewsDrawerView,
  type NewsMainView,
  type NewsSavedFilter,
} from "./store";

export const loadNewsPage = () => import("./page/newsPage.vue");
export const loadNewsDrawer = () => import("./drawer/newsDrawer.vue");

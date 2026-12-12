import { ref } from "vue";
import { newsHostVersion } from "@coda/contracts/desktop";
import { createModuleBundleState, type ModuleBundleState } from "@/lib/moduleBundleState";
import { isWeb } from "@/lib/host";
import { isMobile } from "@/lib/platform";

// N1 阶段 Coda News 作为桌面 Coda Bot 内置模块随应用提供（newsDownloadable = false）；移动端与线上 Web 停用。
export type NewsState = ModuleBundleState;
export const newsDisabled = isMobile || isWeb || import.meta.env.VITE_CODA_NEWS === "disabled";
export const newsDownloadable = false;
// undefined 表示 News 尚未成功初始化；首次回报 false 同样表示模块已接管同步。
export const newsHasUnread = ref<boolean>();

const bundle = createModuleBundleState({
  prefix: "/api/news",
  downloadable: newsDownloadable,
  disabled: newsDisabled,
  hostVersion: newsHostVersion,
  downloadError: "下载 Coda News 失败，请重试",
  removeError: "删除 Coda News 失败，请重试",
});

export const newsState = bundle.state;
export const newsBundleInstalled = bundle.installed;
export const refreshNewsState = bundle.refresh;
export const downloadNews = bundle.download;
export const deleteNews = bundle.remove;

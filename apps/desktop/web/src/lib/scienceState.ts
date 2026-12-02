import { scienceHostVersion } from "@coda/contracts/desktop";
import { createModuleBundleState, type ModuleBundleState } from "@/lib/moduleBundleState";
import { isWeb } from "@/lib/host";
import { isMobile } from "@/lib/platform";

// 本机 Coda for Science 的下载状态（服务端 routes/workbench.rs）。移动端与线上 Web 构建停用；桌面正式构建按需下载。
export type ScienceState = ModuleBundleState;
export const scienceDisabled = isMobile || isWeb || import.meta.env.VITE_CODA_SCIENCE === "disabled";
export const scienceDownloadable = import.meta.env.VITE_CODA_SCIENCE === "installed";

const bundle = createModuleBundleState({
  prefix: "/api/science",
  downloadable: scienceDownloadable,
  disabled: scienceDisabled,
  hostVersion: scienceHostVersion,
  downloadError: "下载 Coda for Science 失败，请重试",
  removeError: "删除 Coda for Science 失败，请重试",
});

export const scienceState = bundle.state;
export const scienceBundleInstalled = bundle.installed;
export const refreshScienceState = bundle.refresh;
export const downloadScience = bundle.download;
export const deleteScience = bundle.remove;

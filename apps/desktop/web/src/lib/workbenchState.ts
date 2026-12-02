import { workbenchHostVersion } from "@coda/contracts/desktop";
import { createModuleBundleState, type ModuleBundleState } from "@/lib/moduleBundleState";

// 本机工作台的下载状态（服务端 routes/workbench.rs）。线上 Web 与非 Work 独立 App 停用；桌面 Bot 构建按需下载；打包了工作台的构建始终可用。
export type WorkbenchState = ModuleBundleState;
export const workbenchDisabled = import.meta.env.VITE_CODA_WORKBENCH === "disabled";
export const workbenchDownloadable = import.meta.env.VITE_CODA_WORKBENCH === "installed";

const bundle = createModuleBundleState({
  prefix: "/api/workbench",
  downloadable: workbenchDownloadable,
  disabled: workbenchDisabled,
  hostVersion: workbenchHostVersion,
  downloadError: "下载工作台失败，请重试",
  removeError: "删除工作台失败，请重试",
});

export const workbenchState = bundle.state;
export const workbenchInstalled = bundle.installed;
export const refreshWorkbenchState = bundle.refresh;
export const downloadWorkbench = bundle.download;
export const deleteWorkbench = bundle.remove;

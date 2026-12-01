import { harnessHostVersion } from "@coda/contracts/desktop";
import { createModuleBundleState, type ModuleBundleState } from "@/lib/moduleBundleState";

// 本机 Coda Harness 的下载状态（服务端 routes/workbench.rs）。线上 Web 构建停用；桌面正式构建按需下载。
export type HarnessState = ModuleBundleState;
export const harnessDisabled = import.meta.env.VITE_CODA_HARNESS === "disabled";
export const harnessDownloadable = import.meta.env.VITE_CODA_HARNESS === "installed";

const bundle = createModuleBundleState({
  prefix: "/api/harness",
  downloadable: harnessDownloadable,
  disabled: harnessDisabled,
  hostVersion: harnessHostVersion,
  downloadError: "下载 Harness 失败，请重试",
  removeError: "删除 Harness 失败，请重试",
});

export const harnessState = bundle.state;
export const harnessBundleInstalled = bundle.installed;
export const refreshHarnessState = bundle.refresh;
export const downloadHarness = bundle.download;
export const deleteHarness = bundle.remove;

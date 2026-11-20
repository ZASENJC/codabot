import axios from "axios";
import { computed, shallowRef } from "vue";
import { workbenchHostVersion } from "@coda/contracts/desktop";

// 本机工作台的下载状态（服务端 utils/workbench）。只有桌面客户端构建需要下载；打包了工作台的构建始终可用。
export type WorkbenchState = {
  source: "bundled" | "installed" | "unavailable";
  installed: boolean;
  version?: string;
  hostVersion?: number;
  revision?: string;
  downloading: boolean;
  error?: string;
};

export const workbenchDownloadable = import.meta.env.VITE_CODA_WORKBENCH === "installed";
const headers = { "x-coda-workspace": "1" };
const pollInterval = 1500;
export const workbenchState = shallowRef<WorkbenchState>();
// 已安装的工作台须与本页同一版本、同一宿主接口版本（设备互联时页面与电脑上的服务端可能不是同一版本）。
export const workbenchInstalled = computed(() => !workbenchDownloadable || Boolean(workbenchState.value?.installed
  && workbenchState.value.version === import.meta.env.appVersion && workbenchState.value.hostVersion === workbenchHostVersion));

let pollTimer: ReturnType<typeof setTimeout> | undefined;
function apply(state: WorkbenchState) {
  workbenchState.value = state;
  clearTimeout(pollTimer);
  // 下载在服务端后台进行，结束前定时刷新状态。
  if (state.downloading) pollTimer = setTimeout(() => void refreshWorkbenchState().catch(() => apply(state)), pollInterval);
  return state;
}

function requestError(error: unknown, fallback: string) {
  return new Error(axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || fallback : error instanceof Error ? error.message : fallback);
}

export async function refreshWorkbenchState() {
  if (!workbenchDownloadable) return undefined;
  const { data } = await axios.get<{ data: WorkbenchState }>("/api/workbench/state", { headers });
  return apply(data.data);
}

export async function downloadWorkbench() {
  try {
    const { data } = await axios.post<{ data: WorkbenchState }>("/api/workbench/install", {}, { headers });
    return apply(data.data);
  } catch (error) {
    throw requestError(error, "下载工作台失败，请重试");
  }
}

export async function deleteWorkbench() {
  try {
    const { data } = await axios.post<{ data: WorkbenchState }>("/api/workbench/remove", {}, { headers });
    return apply(data.data);
  } catch (error) {
    throw requestError(error, "删除工作台失败，请重试");
  }
}

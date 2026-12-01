import axios from "axios";
import { computed, shallowRef } from "vue";

// 本机可按需下载模块包的通用状态机（Work 与 Harness 共用）。
export type ModuleBundleState = {
  source: "bundled" | "installed" | "unavailable";
  installed: boolean;
  version?: string;
  hostVersion?: number;
  revision?: string;
  downloading: boolean;
  error?: string;
};

type ModuleBundleOptions = {
  prefix: string;
  downloadable: boolean;
  disabled?: boolean;
  hostVersion: number;
  downloadError: string;
  removeError: string;
};

const headers = { "x-coda-workspace": "1" };
const pollInterval = 1500;

function requestError(error: unknown, fallback: string) {
  return new Error(axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || fallback : error instanceof Error ? error.message : fallback);
}

export function createModuleBundleState(options: ModuleBundleOptions) {
  const state = shallowRef<ModuleBundleState>();
  // 已安装模块须与本页同一版本、同一宿主接口版本（设备互联时页面与电脑上的服务端可能不是同一版本）。
  const installed = computed(() =>
    !options.disabled && (!options.downloadable || Boolean(
      state.value?.installed
      && state.value.version === import.meta.env.appVersion
      && state.value.hostVersion === options.hostVersion,
    )),
  );

  let pollTimer: ReturnType<typeof setTimeout> | undefined;
  function apply(next: ModuleBundleState) {
    state.value = next;
    clearTimeout(pollTimer);
    // 下载在服务端后台进行，结束前定时刷新状态。
    if (next.downloading) pollTimer = setTimeout(() => void refresh().catch(() => apply(next)), pollInterval);
    return next;
  }

  async function refresh() {
    if (options.disabled || !options.downloadable) return undefined;
    const { data } = await axios.get<{ data: ModuleBundleState }>(`${options.prefix}/state`, { headers });
    return apply(data.data);
  }

  async function download() {
    if (options.disabled) throw new Error(options.downloadError);
    try {
      const { data } = await axios.post<{ data: ModuleBundleState }>(`${options.prefix}/install`, {}, { headers });
      return apply(data.data);
    } catch (error) {
      throw requestError(error, options.downloadError);
    }
  }

  async function remove() {
    if (options.disabled) throw new Error(options.removeError);
    try {
      const { data } = await axios.post<{ data: ModuleBundleState }>(`${options.prefix}/remove`, {}, { headers });
      return apply(data.data);
    } catch (error) {
      throw requestError(error, options.removeError);
    }
  }

  return {
    state,
    downloadable: options.downloadable,
    disabled: Boolean(options.disabled),
    installed,
    refresh,
    download,
    remove,
  };
}

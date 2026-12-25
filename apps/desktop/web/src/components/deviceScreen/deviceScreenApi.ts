// 类型与 crates/codaDeviceScreen/src/protocol.rs 一致。
import axios from "axios";
import { onScopeDispose, ref, watch } from "vue";

export type DeviceKind = "phone" | "tablet" | "computer";
export type Device = {
  name: string;
  kind: DeviceKind;
  width: number;
  height: number;
  portrait: boolean;
  landscape: boolean;
  touch: boolean;
  serial: number;
  confirmed: boolean;
};
export type WindowInfo = { id: number; app: string; title: string; own: boolean };
export type AppInfo = { name: string; path: string };
export type ScreenInfo = { id: number; name: string; landscape: boolean };
export type DeviceScreenState = {
  permitted: boolean;
  uuRunning: boolean;
  connected: boolean;
  controller: string | null;
  device: string | null;
  assumed: boolean;
  screens: ScreenInfo[];
  current: number | null;
  selected: boolean;
  touch: boolean;
  listVisible: boolean;
  window: WindowInfo | null;
  message: string | null;
};
export type DeviceScreenView = {
  supported: boolean;
  /** 仅 Windows 有值 */
  driver: "ready" | "missing" | "outdated" | "unavailable" | null;
  settings: { enabled: boolean; mainScreen: boolean; devices: Device[] };
  state: DeviceScreenState | null;
  error: string | null;
};
export type DeviceScreenPatch = Partial<DeviceScreenView["settings"]>;
export type DeviceScreenAction =
  | { type: "start"; device: string }
  | { type: "stop" | "windows" | "apps" | "showList" }
  | { type: "place"; window: number }
  | { type: "open"; path: string };
type Reply = { windows?: WindowInfo[]; apps?: AppInfo[] };

const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };

async function request<T>(method: "get" | "post", path: string, body?: unknown): Promise<T> {
  try {
    const { data } = await axios.request<{ data: T }>({ method, url: `/api/deviceScreen${path}`, headers, data: body });
    return data.data;
  } catch (cause) {
    throw new Error(axios.isAxiosError(cause) ? cause.response?.data?.message || cause.message : String(cause));
  }
}

export const saveDeviceScreen = (patch: DeviceScreenPatch) => request<DeviceScreenView>("post", "/settings", patch);
export const changeDriver = (install: boolean) => request<DeviceScreenView>("post", "/driver", { install });
export const runDeviceScreen = (action: DeviceScreenAction) => request<Reply>("post", "/action", action);

/** 每秒读取一次状态，`active` 为假时暂停。 */
export function useDeviceScreen(active: () => boolean) {
  const view = ref<DeviceScreenView>();
  const error = ref("");
  let revision = 0;

  function accept(next: DeviceScreenView) {
    revision++;
    view.value = next;
    error.value = "";
  }

  async function refresh() {
    const started = ++revision;
    try {
      const next = await request<DeviceScreenView>("get", "");
      // 期间有更新的结果时丢弃这一次。
      if (started === revision) accept(next);
    } catch (cause) {
      if (started === revision) error.value = (cause as Error).message;
    }
  }

  let timer: ReturnType<typeof setInterval> | undefined;
  watch(active, value => {
    clearInterval(timer);
    if (!value) return;
    void refresh();
    timer = setInterval(refresh, 1000);
  }, { immediate: true });
  onScopeDispose(() => clearInterval(timer));
  return { view, error, accept, refresh };
}

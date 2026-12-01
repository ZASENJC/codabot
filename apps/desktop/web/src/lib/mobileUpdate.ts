import { ref, shallowRef } from "vue";
import axios from "axios";

// 安卓更新：由手机本机 Rust 宿主读取官网最新 APK 与更新说明（crates/codaRuntime/src/mobile/update.rs 的 /api/mobile/update）。
// 每次启动查询一次；有新版时主页显示下载按钮，设置中可手动重新检查。下载交给系统浏览器，不在应用内安装。
export type MobileUpdate = {
  current: string;
  available: boolean;
  version?: string;
  size?: number | null;
  uploaded?: string | null;
  url?: string;
  notes?: string;
};

export const mobileUpdate = shallowRef<MobileUpdate>();
export const mobileUpdateVisible = ref(false);
export const mobileUpdateChecking = ref(false);
export const mobileUpdateError = ref("");
let pending: Promise<MobileUpdate> | undefined;

export function checkMobileUpdate(): Promise<MobileUpdate> {
  pending ??= (async () => {
    mobileUpdateChecking.value = true;
    mobileUpdateError.value = "";
    try {
      const { data } = await axios.get<MobileUpdate>("/api/mobile/update", { timeout: 25_000 });
      mobileUpdate.value = data;
      return data;
    } catch (cause) {
      mobileUpdateError.value = axios.isAxiosError<{ message?: string }>(cause) && cause.response?.data?.message || "暂时无法检查更新，请稍后再试";
      throw cause;
    } finally {
      mobileUpdateChecking.value = false;
      pending = undefined;
    }
  })();
  return pending;
}

export function openMobileUpdate(recheck = false) {
  mobileUpdateVisible.value = true;
  if (recheck || !mobileUpdate.value) void checkMobileUpdate().catch(() => {});
}

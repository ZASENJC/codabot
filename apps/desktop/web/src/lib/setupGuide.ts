import { computed, ref } from "vue";
import { hostCapabilities } from "@/lib/host";
import { saveSettings, settings } from "@/stores/settings";

// 设置引导：只在本机设备（桌面客户端、本机独立服务与开发页面）出现，每个安装看一次；看完或跳过后记在应用设置 setupGuideDone。
// 记在应用设置而不是本地存储：桌面每次启动端口不同，本地存储会随之清空。设备互联、接力、线上 Web 与手机不出现。
const doneSetting = "setupGuideDone";
const dismissed = ref(false);

export const setupGuidePending = computed(() => hostCapabilities.modules && !dismissed.value && settings.value[doneSetting] !== true);

// 先在本页关闭，再保存完成记录；保存失败原样抛出，由调用方提示（下次启动时会再次出现）。
export async function finishSetupGuide(): Promise<void> {
  dismissed.value = true;
  await saveSettings(current => current[doneSetting] === true ? undefined : { [doneSetting]: true });
}

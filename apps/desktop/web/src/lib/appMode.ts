import { computed, ref, shallowRef, watch } from "vue";
import type { RouteLocationNormalizedLoaded } from "vue-router";
import { saveSettings, settings } from "@/stores/settings";
import { workbenchInstalled } from "@/lib/workbenchState";

// bot 模式（Coda，路由 /coda）：与个人 Agent 对话；harness 模式（Work）：首页、工作台与内置 Agent。两者按路由切换，当前模式由路由决定。
export type AppMode = "bot" | "harness";
const modeKey = "coda.appMode";
// 首次分屏选的模式记在应用设置里（按安装保存）：桌面每次启动端口不同，本地存储会随之清空。
export const modeChoiceSetting = "botModeChoice";

// ACT: 之后的来回切换只记在本页的本地存储，不进服务端设置，避免设备互联或 Web 接力的多个客户端互相切换；
// 本地存储为空（桌面重启、新客户端）时从首次选的模式开始。
function savedMode(): AppMode | undefined {
  try {
    const value = localStorage.getItem(modeKey);
    if (value === "bot" || value === "harness") return value;
  } catch { /* 视为本页还没切过 */ }
  return undefined;
}

export function saveMode(value: AppMode | undefined) {
  try {
    if (value) localStorage.setItem(modeKey, value);
    else localStorage.removeItem(modeKey);
  } catch { /* 只在本次会话生效 */ }
}

const chosenMode = computed<AppMode | undefined>(() => {
  const value = settings.value[modeChoiceSetting];
  return value === "bot" || value === "harness" ? value : undefined;
});
// 工作台开关（设置 → 独立模块）：关闭后界面只剩 Coda，Work 首页、工作台、内置 Agent 与 DSH 都不再进入，也不再分屏选模式。缺省为开启。
export const workbenchEnabled = computed(() => (settings.value.workbench as { enabled?: unknown } | undefined)?.enabled !== false);
// 工作台可用：开关开启且本机有工作台（桌面客户端须已下载与本版本一致的工作台）。界面与路由的门控都看这里。
export const workbenchAvailable = computed(() => workbenchEnabled.value && workbenchInstalled.value);
// 没选过模式时先停在 harness（首页在下层），由首页上的左右分屏让用户选；线上 Web 同样分屏，Coda 一侧引导连接电脑。
export const modeChosen = computed(() => Boolean(chosenMode.value));
export const appMode = ref<AppMode>(savedMode() ?? "harness");
// 设置在页面挂载前加载完成；本页还没切过模式时从首次选的模式开始。
watch(chosenMode, mode => { if (mode && !savedMode()) appMode.value = mode; }, { immediate: true });
watch(appMode, value => { if (chosenMode.value) saveMode(value); });

// 先保存到应用设置，成功后再切换；失败原样抛出，由分屏页提示。
export async function chooseMode(mode: AppMode) {
  await saveSettings(() => ({ [modeChoiceSetting]: mode }));
  saveMode(mode);
  appMode.value = mode;
}

// 清除设置里的首次选择和本页记录，下次进入首页重新分屏选模式；保存失败原样抛出。
export async function resetModeChoice() {
  await saveSettings(() => ({ [modeChoiceSetting]: null }));
  saveMode(undefined);
  appMode.value = "harness";
}

// Work 一侧最后停留的页面：在 Coda 时若它是工作台，工作台留在后台继续运行，切回 Work 时回到这里。由路由在每次导航后更新。
export const workRoute = shallowRef<RouteLocationNormalizedLoaded>();

// bot 请求在 harness 中打开的 Agent 会话；对应工程的 Agent 面板取走后清空。
export const harnessSession = shallowRef<{ directory: string; file: string }>();

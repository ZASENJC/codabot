import { computed, ref, shallowRef, watch } from "vue";
import type { RouteLocationNormalizedLoaded } from "vue-router";
import { settings } from "@/stores/settings";
import { workbenchInstalled } from "@/lib/workbenchState";

// bot 模式（Coda，路由 /coda）：与个人 Agent 对话；harness 模式（Work）：首页、工作台与内置 Agent。两者按路由切换，当前模式由路由决定。
export type AppMode = "bot" | "harness";
const modeKey = "coda.appMode";

// ACT: 来回切换只记在本页的本地存储，不进服务端设置，避免设备互联或 Web 接力的多个客户端互相切换；
// 本地存储为空（桌面重启、新客户端）时默认进入 Coda。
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

// 工作台开关（设置 → 独立模块）：关闭后界面只剩 Coda，Work 首页、工作台、内置 Agent 与 DSH 都不再进入。缺省为开启。
export const workbenchEnabled = computed(() => (settings.value.workbench as { enabled?: unknown } | undefined)?.enabled !== false);
// 工作台可用：开关开启且本机有工作台（桌面客户端须已下载与本版本一致的工作台）。界面与路由的门控都看这里。
export const workbenchAvailable = computed(() => workbenchEnabled.value && workbenchInstalled.value);
export const appMode = ref<AppMode>(savedMode() ?? "bot");
watch(appMode, saveMode);

// Work 一侧最后停留的页面：在 Coda 时若它是工作台，工作台留在后台继续运行，切回 Work 时回到这里。由路由在每次导航后更新。
export const workRoute = shallowRef<RouteLocationNormalizedLoaded>();

// bot 请求在 harness 中打开的 Agent 会话；对应工程的 Agent 面板取走后清空。
export const harnessSession = shallowRef<{ directory: string; file: string }>();

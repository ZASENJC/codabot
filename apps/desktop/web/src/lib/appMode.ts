import { computed, ref, shallowRef, watch } from "vue";
import type { RouteLocationNormalizedLoaded } from "vue-router";
import {
  isPrimaryEntryId,
  productModuleList,
  productModules,
  type PrimaryEntryId,
  type ProductModuleId,
  type ProductModuleMeta,
} from "@coda/contracts/productModules";
import { hostCapabilities, isWeb } from "@/lib/host";
import { isCloudRelay, isMobile, isRemoteConnection } from "@/lib/platform";
import { clientApi } from "@coda/contracts/clientApi";
import { clientSchemas, type ClientCapabilities } from "@coda/contracts/clientPolicy";
import { appProduct, isStandaloneApp } from "@/lib/appProduct";
import { harnessBundleInstalled, harnessDisabled, harnessDownloadable } from "@/lib/harnessState";
import { newsBundleInstalled, newsDisabled, newsDownloadable } from "@/lib/newsState";
import { scienceBundleInstalled, scienceDisabled, scienceDownloadable } from "@/lib/scienceState";
import { workbenchInstalled } from "@/lib/workbenchState";
import { settings } from "@/stores/settings";

// 一级入口：bot（Coda，路由 /coda）加上已安装且启用的产品模块（Work → Harness → Science → News）。
// 当前入口由路由决定；来回切换只记在本页本地存储，不写入服务端设置。
export type AppMode = PrimaryEntryId;
const modeKey = "coda.appMode";
const modeVersionKey = "coda.appMode.version";
const currentModeVersion = "2";

function isSavedAppMode(value: unknown): value is AppMode {
  return isPrimaryEntryId(value);
}

// 旧版曾用 "harness" 指代 Work；迁移时自动改写为 "work" 并打上版本标记，避免升级后误判成 Coda Harness。
function savedMode(): AppMode | undefined {
  try {
    const version = localStorage.getItem(modeVersionKey);
    const value = localStorage.getItem(modeKey);
    if (version === currentModeVersion) {
      return isSavedAppMode(value) ? value : undefined;
    }
    if (value === "harness") {
      localStorage.setItem(modeKey, "work");
      localStorage.setItem(modeVersionKey, currentModeVersion);
      return "work";
    }
    if (isSavedAppMode(value)) {
      localStorage.setItem(modeVersionKey, currentModeVersion);
      return value;
    }
  } catch { /* 视为本页还没切过 */ }
  return undefined;
}

export function saveMode(value: AppMode | undefined) {
  try {
    if (value) {
      localStorage.setItem(modeKey, value);
      localStorage.setItem(modeVersionKey, currentModeVersion);
    } else {
      localStorage.removeItem(modeKey);
      localStorage.removeItem(modeVersionKey);
    }
  } catch { /* 只在本次会话生效 */ }
}

const relayState = shallowRef<ClientCapabilities>();
// 接力先以当前执行端为准。旧电脑没有此入口时沿用原来的设置和模块状态。
export async function refreshRelayCapabilities() {
  if (isWeb || isMobile || !(isRemoteConnection || isCloudRelay)) return;
  const { path, method } = clientApi.clientCapabilities;
  const response = await fetch(path, { method, headers: { "x-coda-workspace": "1" }, cache: "no-store" });
  if (!response.ok) return;
  const parsed = clientSchemas.clientCapabilities.safeParse((await response.json()).data);
  if (parsed.success) relayState.value = parsed.data;
}

export function isModuleEnabled(id: ProductModuleId): boolean {
  const remote = relayState.value?.modules.find(entry => entry.id === id);
  if (remote) return remote.enabled && remote.installed;
  const key = productModules[id].settingsKey;
  const section = settings.value[key] as { enabled?: unknown } | undefined;
  return section?.enabled !== false;
}

// Work 开关（设置 → 模块）：关闭后界面只剩 Coda（Work 首页、工作台不再进入），已下载的工作台仍供 Coda 后台操作。缺省为开启。
export const workbenchEnabled = computed(() => isStandaloneApp ? appProduct === "work" : isModuleEnabled("work"));
// 工作台可用：开关开启且本机有工作台（桌面客户端须已下载与本版本一致的工作台）。
export const workbenchAvailable = computed(() => workbenchEnabled.value && workbenchInstalled.value);

// Coda Harness 仅在桌面且非 Web / 非移动端可用；桌面正式构建须已下载与本版本一致的 Harness 包。
export const harnessInstalled = computed(() =>
  !isMobile && !isWeb && !harnessDisabled && hostCapabilities.agent && (!harnessDownloadable || harnessBundleInstalled.value),
);
export const harnessEnabled = computed(() => isStandaloneApp ? appProduct === "harness" : isModuleEnabled("harness"));
export const harnessAvailable = computed(() => harnessEnabled.value && harnessInstalled.value);

// Coda for Science 仅在桌面且非 Web / 非移动端可用；桌面正式构建须已下载与本版本一致的 Science 包。
export const scienceInstalled = computed(() =>
  !isMobile && !isWeb && !scienceDisabled && hostCapabilities.agent && (!scienceDownloadable || scienceBundleInstalled.value),
);
export const scienceEnabled = computed(() => isStandaloneApp ? appProduct === "science" : isModuleEnabled("science"));
export const scienceAvailable = computed(() => scienceEnabled.value && scienceInstalled.value);

// Coda News 在 N1 阶段仅作为桌面 Coda Bot 内置模块提供，移动端与线上 Web 停用。
export const newsInstalled = computed(() =>
  !isMobile && !isWeb && !newsDisabled && hostCapabilities.agent && (!newsDownloadable || newsBundleInstalled.value),
);
export const newsEnabled = computed(() => isStandaloneApp ? appProduct === "news" : isModuleEnabled("news"));
export const newsAvailable = computed(() => newsEnabled.value && newsInstalled.value);

export function isModuleInstalled(id: ProductModuleId): boolean {
  switch (id) {
    case "work":
      return workbenchInstalled.value;
    case "harness":
      return harnessInstalled.value;
    case "science":
      return scienceInstalled.value;
    case "news":
      return newsInstalled.value;
  }
}

export function isModuleAvailable(id: ProductModuleId): boolean {
  switch (id) {
    case "work":
      return workbenchAvailable.value;
    case "harness":
      return harnessAvailable.value;
    case "science":
      return scienceAvailable.value;
    case "news":
      return newsAvailable.value;
  }
}

// 手机端与独立桌面 App 不显示模块切换栏；桌面/Web Coda Bot 按产品模块注册表固定顺序返回当前可用模块。
export const availableProductModules = computed<readonly ProductModuleMeta[]>(() =>
  isMobile || isStandaloneApp ? [] : productModuleList.filter(item => isModuleAvailable(item.id)),
);
export const hasAvailableModules = computed(() => availableProductModules.value.length > 0);
export const primaryEntries = computed(() =>
  hasAvailableModules.value
    ? [{ id: "bot" as const, label: "Coda" }, ...availableProductModules.value.map(item => ({ id: item.id, label: item.entryLabel }))]
    : [],
);

export const appMode = ref<AppMode>(isStandaloneApp ? appProduct : (savedMode() ?? "bot"));
watch(appMode, value => {
  if (!isStandaloneApp) saveMode(value);
});

// 记录最近使用的非 Coda 模块，供 ⌘⇧B / Ctrl+Shift+B 在 Coda 与最近模块间切换。
export const lastModule = ref<ProductModuleId | undefined>(appMode.value !== "bot" ? appMode.value : undefined);

// Work 一侧最后停留的页面：在 Coda 时若它是工作台，工作台留在后台继续运行，切回 Work 时回到这里。由路由在每次导航后更新。
export const workRoute = shallowRef<RouteLocationNormalizedLoaded>();
// Harness 一侧最后停留的页面：切回 Harness 时优先回到这里，默认 /harness。
export const harnessRoute = shallowRef<RouteLocationNormalizedLoaded>();
// Science 一侧最后停留的页面：切回 Science 时优先回到这里，默认 /science。
export const scienceRoute = shallowRef<RouteLocationNormalizedLoaded>();
// News 一侧最后停留的页面与伴随抽屉开关。
export const newsRoute = shallowRef<RouteLocationNormalizedLoaded>();
export const newsDrawerOpen = ref(false);

// bot 请求在工作台内置 Agent 中打开的会话；对应工程的 Agent 面板取走后清空。
export const harnessSession = shallowRef<{ directory: string; file: string }>();
export type PendingHarnessPulseTarget = {
  source?: "codacli" | "acp" | "remote";
  directory?: string;
  sessionId?: string;
  hostId?: string;
  terminalId?: string;
  approvalId?: string;
  requestId?: string;
  /** ACP 条目所属的供应商（`agy` / `dsh` / `codex`）。 */
  vendor?: "agy" | "dsh" | "codex";
};

// Science 或其他模块请求在 Coda Harness 中直接打开的目标目录；Harness 页面取走后清空。
export const pendingHarnessDirectory = ref<string | undefined>();
// Coda News Agent 脉搏条跳转目标；Harness 页面取走后清空。
export const pendingHarnessPulseTarget = shallowRef<PendingHarnessPulseTarget | undefined>();
// Coda News Agent 脉搏条跳转目标（bot 文件名）；Coda 页面取走后清空。
export const pendingBotFile = ref<string | undefined>();
// bot 或对外 MCP 请求在 Coda for Science 中直接打开的论文工作区目录；Science 页面取走后清空。
export const pendingScienceDirectory = ref<string | undefined>();
// bot openInWorkspace 卡片或外部命令请求在 Coda for Work 中直接进入的协作空间 ID；协作空间页面取走后清空。
export const pendingWorkspaceId = ref<string | undefined>();
// Work 首页或工作区发起「AI 引导部署在线 Cloudflare Worker」时的待激活引导意图；由 Coda Bot 或浮窗 Agent 取走后清空。
export const pendingCfDeployPrompt = ref<{ workspaceName?: string } | undefined>();
// Coda News 发起「发给 Coda 聊聊」时的预填草稿；由 Coda 页面取走后清空。
export const pendingBotNewsDraft = shallowRef<{ prompt: string; botFile?: string; requestId?: string } | undefined>();
// Coda News 发起「发给 Harness 调研」时的预填草稿；由 Harness 页面取走后清空。
export const pendingHarnessNewsDraft = shallowRef<{ directory?: string; prompt: string; requestId?: string } | undefined>();

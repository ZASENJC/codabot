import { ref, watch, type Ref } from "vue";
import type { ProductModuleId } from "@coda/contracts/productModules";
import {
  harnessSession,
  pendingBotFile,
  pendingBotNewsDraft,
  pendingCfDeployPrompt,
  pendingHarnessDirectory,
  pendingHarnessNewsDraft,
  pendingHarnessPulseTarget,
  pendingScienceDirectory,
  pendingWorkspaceId,
  type AppMode,
} from "@/lib/appMode";
import { appProduct, isStandaloneApp } from "@/lib/appProduct";
import { isDesktop, isMobile, isModuleWindow, isRemoteConnection } from "@/lib/platform";
import { focusWindow, postWindowMessage, type ModuleWindowBounds, type WindowName } from "@/lib/windowBus";

// 模块独立窗口之间的导航转交与跨模块交接（docs/moduleSplitDesign.md MS-D10）：
// 主窗口导航到已在独立窗口里的模块、或独立窗口导航到别的模块时，不在本窗口打开，而是把目标路由连同交接数据（pending*）
// 发给目标窗口并把它带到前台。本文件不导入 router，供 router/index.ts 的全局守卫直接使用。

export type WindowModule = ProductModuleId;
export type Handoffs = Record<string, unknown>;

// 路径属于哪个一级入口（与 modeRoute.modeOfPath 一致，含重定向前的旧路径）。
export function moduleOfPath(path: string): AppMode | undefined {
  if (path === "/coda" || path === "/remoteDesktop") return "bot";
  if (path === "/harness" || path.startsWith("/module/")) return "harness";
  if (path === "/science") return "science";
  if (path === "/news") return "news";
  if (path === "/work" || path === "/home" || path === "/workbench" || path === "/canvas" || path === "/workspace" || path.startsWith("/workspace/")) return "work";
  return undefined;
}

// 各模块页面取走的交接数据：转交导航时一并带走，本窗口清空，目标窗口写回同名 ref 后再导航。
const handoffRefs: Record<AppMode, Record<string, Ref<unknown>>> = {
  bot: { pendingBotFile, pendingBotNewsDraft, pendingCfDeployPrompt } as Record<string, Ref<unknown>>,
  work: { pendingWorkspaceId, harnessSession } as Record<string, Ref<unknown>>,
  harness: { pendingHarnessDirectory, pendingHarnessPulseTarget, pendingHarnessNewsDraft } as Record<string, Ref<unknown>>,
  science: { pendingScienceDirectory } as Record<string, Ref<unknown>>,
  news: {},
};

export function takeHandoffs(module: AppMode): Handoffs {
  const result: Handoffs = {};
  for (const [key, value] of Object.entries(handoffRefs[module])) {
    if (value.value === undefined) continue;
    result[key] = JSON.parse(JSON.stringify(value.value));
    value.value = undefined;
  }
  return result;
}

export function applyHandoffs(module: AppMode, handoffs: Handoffs | undefined) {
  if (!handoffs) return;
  for (const [key, value] of Object.entries(handoffs)) {
    const target = handoffRefs[module][key];
    if (target && value !== undefined && value !== null) target.value = value;
  }
}

// 主窗口记录哪些模块在独立窗口里（含窗口位置尺寸），持久化到本页 localStorage，重启后恢复（审核结论 Q2）。
const storageKey = "coda.moduleWindows";
type SavedWindows = { version: 1; open: WindowModule[]; bounds: Partial<Record<WindowModule, ModuleWindowBounds>> };
const windowModuleIds: readonly WindowModule[] = ["work", "harness", "science", "news"];

function loadSaved(): SavedWindows {
  const empty: SavedWindows = { version: 1, open: [], bounds: {} };
  // 只有本机桌面主窗口有独立窗口（与 moduleWindows.moduleWindowsSupported 一致）；远程连接页与本机页同源，不能读本机页的登记。
  if (!isDesktop || isMobile || isRemoteConnection || isStandaloneApp) return empty;
  try {
    const raw = JSON.parse(localStorage.getItem(storageKey) ?? "null") as Partial<SavedWindows> | null;
    if (raw?.version !== 1) return empty;
    const open = Array.isArray(raw.open) ? raw.open.filter((item): item is WindowModule => windowModuleIds.includes(item)) : [];
    const bounds: SavedWindows["bounds"] = {};
    for (const id of windowModuleIds) {
      const value = raw.bounds?.[id];
      if (value && [value.x, value.y, value.width, value.height].every(Number.isFinite) && value.width > 0 && value.height > 0) bounds[id] = value;
    }
    return { version: 1, open: [...new Set(open)], bounds };
  } catch {
    return empty;
  }
}

const saved = loadSaved();
// 当前在独立窗口里的模块（主窗口视角）。启动时先按上次记录填入，避免首次导航把页面开进主窗口，随后与外壳的实际窗口列表对齐。
export const windowModules = ref<WindowModule[]>([...saved.open]);
export const windowBounds = ref<SavedWindows["bounds"]>({ ...saved.bounds });
export const restoredWindowModules: readonly WindowModule[] = saved.open;

if (isDesktop && !isMobile && !isRemoteConnection && !isStandaloneApp) {
  watch([windowModules, windowBounds], ([open, bounds]) => {
    try {
      localStorage.setItem(storageKey, JSON.stringify({ version: 1, open, bounds } satisfies SavedWindows));
    } catch { /* 只在本次会话生效 */ }
  }, { deep: true });
}

export function inWindow(module: AppMode | undefined): boolean {
  return Boolean(module && module !== "bot" && windowModules.value.includes(module));
}

// 这次导航该不该转交给别的窗口：独立窗口里去别的模块转交主窗口；主窗口里去已在独立窗口的模块转交那个窗口。
export function forwardTarget(path: string): WindowName | undefined {
  if (!isDesktop) return undefined;
  const module = moduleOfPath(path);
  if (!module) return undefined;
  if (isModuleWindow) return module === appProduct ? undefined : "main";
  return inWindow(module) ? (module as WindowModule) : undefined;
}

// 本次跳转会被转交给别的窗口（路由守卫中止本窗口导航）：打开页面的调用方据此把导航失败当作已送达。
export function forwardsElsewhere(path: string) {
  return forwardTarget(path.split("?")[0]!.split("#")[0]!) !== undefined;
}

export function forwardNavigation(target: WindowName, fullPath: string) {
  const module = moduleOfPath(fullPath.split("?")[0]!.split("#")[0]!);
  if (!module) return;
  const handoffs = takeHandoffs(module);
  void postWindowMessage(target, { type: "navigate", path: fullPath, module, handoffs })
    .then(() => focusWindow(target))
    .catch(() => { applyHandoffs(module, handoffs); });
}

// 主窗口收回某个独立窗口（关闭、删除模块等需要它离开时）：由 lib/moduleWindows.ts 注册实现，modeRoute 的 leave* 经它调用，避免循环导入。
let recallImpl: ((module: WindowModule) => Promise<boolean>) | undefined;
export function registerWindowRecall(recall: (module: WindowModule) => Promise<boolean>) {
  recallImpl = recall;
}
export function recallWindow(module: WindowModule) {
  return recallImpl ? recallImpl(module) : Promise.resolve(true);
}

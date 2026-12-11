import { isNavigationFailure } from "vue-router";
import router from "@/router";
import { toast } from "@/components/ui/toast";
import { appProduct, appProductName, isStandaloneApp } from "@/lib/appProduct";
import { harnessRoute, isModuleAvailable, newsRoute, scienceRoute, workRoute } from "@/lib/appMode";
import { canAutoUpdateLeave, leaveHarness, leaveNews, leaveScience, leaveWork, modeLabel } from "@/lib/modeRoute";
import { setLayoutUpdating, splitLayout, type LayoutNode } from "@/lib/moduleLayout";
import { restoreLayout } from "@/lib/moduleSplit";
import { isDesktop, isMobile, isModuleWindow, isRemoteConnection, moduleWindowId } from "@/lib/platform";
import { reloadSettings } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";
import { acquireLease } from "@/lib/projectLease";
import {
  callWindow,
  closeWindow,
  failCallsTo,
  focusWindow,
  holdWindowClose,
  handleWindowCall,
  listWindows,
  onWindowMessage,
  openWindow,
  postWindowMessage,
  type ModuleWindowBounds,
  type ModuleWindowEvent,
  type WindowName,
} from "@/lib/windowBus";
import {
  applyHandoffs,
  inWindow,
  registerWindowRecall,
  restoredWindowModules,
  takeHandoffs,
  windowBounds,
  windowModules,
  type Handoffs,
  type WindowModule,
} from "@/lib/windowHandoff";

// 模块独立窗口（docs/moduleSplitDesign.md §2.6、MS2 / MS3）：
// - 主窗口：把模块移进独立窗口（先按单屏规则离开，再由外壳打开窗口）、收回、重启后恢复，导航轨显示「在独立窗口中」；
// - 独立窗口：按该模块的独立 App 形态运行（lib/appProduct.ts），关闭前走模块的离开流程，去别的模块时转交主窗口（lib/windowHandoff.ts）。
// Coda 不能独立窗口（MS-D4）。远程接力页面暂不开放（页面经接力连到另一台电脑，窗口要开在本机）。

export const moduleWindowsSupported = isDesktop && !isMobile && !isRemoteConnection && !isStandaloneApp;
const defaultSize = { width: 1100, height: 780 };

export function windowTitle(module: WindowModule) {
  return module === "work" ? "Coda for Work" : module === "harness" ? "Coda Harness" : module === "science" ? "Coda for Science" : "Coda News";
}

// 模块在主窗口最后停留的页面（移进窗口后在窗口里接着显示）。
function routeOf(module: WindowModule) {
  switch (module) {
    case "work":
      return workRoute.value?.fullPath ?? "/work";
    case "harness":
      return harnessRoute.value?.fullPath ?? "/harness";
    case "science":
      return scienceRoute.value?.fullPath ?? "/science";
    case "news":
      return newsRoute.value?.fullPath ?? "/news";
  }
}

function leaveModule(module: WindowModule) {
  switch (module) {
    case "work":
      return leaveWork();
    case "harness":
      return leaveHarness();
    case "science":
      return leaveScience();
    case "news":
      return leaveNews();
  }
}

// 窗口打开后第一次导航：窗口先以模块首页加载，就绪时主窗口再把原页面与交接数据（含画布要打开的工程）发过去。
type InitialNavigation = { path: string; handoffs: Handoffs; workProject?: string };
const initialNavigations = new Map<WindowModule, InitialNavigation>();
const opening = new Set<WindowModule>();

// 把 module 移进独立窗口；已在窗口里时只带到前台。at 是拖出窗口时松手的屏幕坐标，新窗口左上角落在它附近。
export async function openInWindow(module: WindowModule, at?: { x: number; y: number }) {
  if (!moduleWindowsSupported || !isModuleAvailable(module) || opening.has(module) || updating) return false;
  if (inWindow(module)) {
    await focusWindow(module).catch(() => {});
    return true;
  }
  opening.add(module);
  try {
    const path = routeOf(module);
    const canvas = module === "work" && path.startsWith("/workbench");
    const workProject = canvas ? useWorkspaceStore().project?.directory ?? undefined : undefined;
    // 先按单屏规则离开（画布保存并释放占用、Science 停流释放、协作空间确认放弃），主人取消时不开窗口。
    if (!(await leaveModule(module))) return false;
    const handoffs = takeHandoffs(module);
    const saved = windowBounds.value[module];
    const bounds: ModuleWindowBounds | undefined = at
      ? { x: Math.round(at.x - 160), y: Math.round(at.y - 20), width: saved?.width ?? defaultSize.width, height: saved?.height ?? defaultSize.height }
      : saved;
    initialNavigations.set(module, { path, handoffs, workProject });
    windowModules.value = [...windowModules.value.filter(item => item !== module), module];
    try {
      await openWindow({ module, title: windowTitle(module), route: canvas ? "/work" : path, ...(bounds ? { bounds } : {}) });
    } catch (error) {
      windowModules.value = windowModules.value.filter(item => item !== module);
      initialNavigations.delete(module);
      applyHandoffs(module, handoffs);
      toast.error(error instanceof Error && error.message ? `打开 ${modeLabel(module)} 窗口失败：${error.message}` : `打开 ${modeLabel(module)} 窗口失败，请重试`);
      return false;
    }
    return true;
  } finally {
    opening.delete(module);
  }
}

// 收回独立窗口：请窗口走完离开流程（主人可在确认里取消），通过后由外壳关闭。返回 false 表示窗口留着。
async function recall(module: WindowModule) {
  if (!inWindow(module)) return true;
  if (updating) return false;
  try {
    if (await callWindow<boolean>(module, "prepareClose", {}, AbortSignal.timeout(90_000)) !== true) {
      await focusWindow(module).catch(() => {});
      return false;
    }
    await closeWindow(module);
  } catch {
    toast.error(`未能安全收回 ${modeLabel(module)} 窗口，请检查窗口后重试`);
    await focusWindow(module).catch(() => {});
    return false;
  }
  forgetWindow(module);
  return true;
}

function rememberBounds(module: WindowModule, bounds?: ModuleWindowBounds | null) {
  if (bounds && [bounds.x, bounds.y, bounds.width, bounds.height].every(Number.isFinite) && bounds.width > 0 && bounds.height > 0) {
    windowBounds.value = { ...windowBounds.value, [module]: bounds };
  }
}

function forgetWindow(module: WindowModule, bounds?: ModuleWindowBounds | null) {
  initialNavigations.delete(module);
  rememberBounds(module, bounds);
  failCallsTo(module, `${modeLabel(module)} 窗口已关闭`);
  // 更新重启期间窗口随应用关闭：先不改登记（重启后按它恢复），更新没走完时由 cancelWindowsUpdate 补上。
  if (updating) {
    closedDuringUpdate.add(module);
    return;
  }
  windowModules.value = windowModules.value.filter(item => item !== module);
}

// 切到另一台电脑前（lib/mobile.ts）：外壳切换时会直接销毁模块窗口，先逐个按离开流程收回；主人在某个窗口取消就不切换。
export async function recallAllWindows() {
  for (const module of [...windowModules.value]) {
    if (!(await recall(module))) return false;
  }
  return true;
}

// 收回后在主窗口显示：拖回主窗口的分区或点「收回到主窗口」时用。
export async function recallToMain(module: WindowModule) {
  return recall(module);
}

// 自动更新前（main.ts requestLeave）：各独立窗口走离开流程但不关闭（随应用重启关闭），重启后按记录恢复。
// 同意之后应用没有在 updateGrace 内重启（外壳等待超时、交接失败等），视为这次更新没走完，恢复正常登记。
let updating = false;
let layoutBeforeUpdate: LayoutNode | null = null;
let updateTimer: number | undefined;
const closedDuringUpdate = new Set<WindowModule>();
const updateGrace = 3 * 60_000;
let pendingUpdate: Promise<boolean> | undefined;
export function prepareWindowsForUpdate() {
  return pendingUpdate ??= prepareUpdate().finally(() => { pendingUpdate = undefined; });
}

async function prepareUpdate() {
  cancelWindowsUpdate();
  if (opening.size) return false;
  updating = true;
  layoutBeforeUpdate = splitLayout.value;
  setLayoutUpdating(true);
  try {
    // 按实际窗口核对登记，防止主窗口刷新或独立窗口尚未就绪时漏掉确认。
    if (moduleWindowsSupported) {
      const windows = await listWindows();
      if (windows.length !== windowModules.value.length || windows.some(item => !isWindowModule(item.module) || !inWindow(item.module))) return false;
    }
    // 外壳最多等待 90 秒。收到 rpcAccepted 后对方页面仍可能失联，离开请求共用本次截止时间。
    const signal = AbortSignal.timeout(90_000);
    const id = crypto.randomUUID();
    const checkHarness = (commit: boolean) => inWindow("harness")
      ? callWindow<boolean>("harness", "harnessUpdate", { id, commit }, signal)
      : leaveHarness({ id, commit }, signal);
    const hasHarness = appProduct === "bot" || appProduct === "harness";
    if (hasHarness && await checkHarness(false) !== true) return false;
    // 先等独立窗口，再处理主窗分区。Harness 只在所有窗口同意且没有新增输入后暂停或卸载。
    for (const module of windowModules.value) {
      if (module === "harness") continue;
      if (await callWindow<boolean>(module, "prepareUpdate", {}, signal) !== true) return false;
    }
    for (const module of ["work", "science", "news"] as const) {
      if (inWindow(module) || (appProduct !== "bot" && appProduct !== module)) continue;
      if (!updating || closedDuringUpdate.size || signal.aborted || !(await leaveModule(module))) return false;
    }
    if (!updating || closedDuringUpdate.size || signal.aborted) return false;
    if (hasHarness && await checkHarness(true) !== true) return false;
    if (!updating || closedDuringUpdate.size) return false;
    updateTimer = window.setTimeout(cancelWindowsUpdate, updateGrace);
    return true;
  } catch {
    return false;
  } finally {
    if (updateTimer === undefined) cancelWindowsUpdate();
  }
}
export function cancelWindowsUpdate() {
  const previous = layoutBeforeUpdate;
  layoutBeforeUpdate = null;
  setLayoutUpdating(false);
  if (previous?.kind === "split" && previous !== splitLayout.value && !closedDuringUpdate.size) {
    void restoreLayout(previous);
  }
  if (updateTimer !== undefined) window.clearTimeout(updateTimer);
  updateTimer = undefined;
  updating = false;
  if (!closedDuringUpdate.size) return;
  windowModules.value = windowModules.value.filter(item => !closedDuringUpdate.has(item));
  closedDuringUpdate.clear();
}

function isWindowModule(value: unknown): value is WindowModule {
  return value === "work" || value === "harness" || value === "science" || value === "news";
}

// ---- 主窗口 ----
if (moduleWindowsSupported) {
  registerWindowRecall(recall);

  window.addEventListener("coda:module-window", (event: WindowEventMap["coda:module-window"]) => {
    const detail: ModuleWindowEvent | undefined = event.detail;
    if (!detail || !isWindowModule(detail.module)) return;
    if (detail.type === "closed") forgetWindow(detail.module, detail.bounds);
    // 移动 / 缩放停下后外壳转告的位置：随时保存，应用直接退出后重启也能按原位置恢复。
    else if (detail.type === "moved" && windowModules.value.includes(detail.module)) rememberBounds(detail.module, detail.bounds);
  });

  // 窗口就绪：发去第一次导航（原页面、交接数据、画布工程）。
  onWindowMessage("windowReady", message => {
    const module = message.from;
    if (!isWindowModule(module)) return;
    if (!windowModules.value.includes(module)) windowModules.value = [...windowModules.value, module];
    const initial = initialNavigations.get(module);
    if (!initial) return;
    initialNavigations.delete(module);
    void postWindowMessage(module, { type: "navigate", path: initial.path, module, handoffs: initial.handoffs, workProject: initial.workProject }).catch(() => {});
  });

  // 独立窗口转来的导航（去 Coda 或别的模块）：写回交接数据后在主窗口打开，主窗口已被带到前台。
  onWindowMessage("navigate", message => {
    if (typeof message.path !== "string") return;
    const module = message.module;
    if (module === "bot" || isWindowModule(module)) applyHandoffs(module, message.handoffs as Handoffs | undefined);
    void router.push(message.path).catch(() => {});
  });

  // 启动（或主窗口刷新）后与外壳的实际窗口对齐：已开着的窗口保留，上次开着、这次没开的按记录的位置重新打开。
  void router.isReady().then(async () => {
    const open = new Set<WindowModule>();
    try {
      for (const item of await listWindows()) if (isWindowModule(item.module)) open.add(item.module);
    } catch {
      windowModules.value = [];
      return;
    }
    for (const module of restoredWindowModules) {
      if (open.has(module) || !isModuleAvailable(module)) continue;
      try {
        const bounds = windowBounds.value[module];
        await openWindow({ module, title: windowTitle(module), route: module === "work" ? "/work" : routeOf(module), ...(bounds ? { bounds } : {}) });
        open.add(module);
      } catch { /* 打不开就不恢复 */ }
    }
    windowModules.value = [...open];
  }).catch(() => {});
}

// 别的窗口保存了设置：本窗口重新拉取；主窗口再转告其余窗口。
if (isDesktop && (moduleWindowsSupported || isModuleWindow)) {
  let reloading = false;
  window.addEventListener("coda:settings-saved", () => {
    if (reloading) return;
    const targets: WindowName[] = isModuleWindow ? ["main"] : [...windowModules.value];
    for (const target of targets) void postWindowMessage(target, { type: "settingsChanged" }).catch(() => {});
  });
  onWindowMessage("settingsChanged", message => {
    reloading = true;
    void reloadSettings().finally(() => { reloading = false; });
    if (!isModuleWindow) {
      for (const target of windowModules.value) {
        if (target !== message.from) void postWindowMessage(target, { type: "settingsChanged" }).catch(() => {});
      }
    }
  });
}

// ---- 独立窗口 ----
// 关闭前的离开流程：与独立 App 更新重启前相同（Harness / Science 走页面离开守卫，Work 画布保存并释放占用、协作空间确认放弃）。
async function leaveOwnModule() {
  switch (moduleWindowId) {
    case "work":
      return leaveWork();
    case "harness":
      return leaveHarness();
    case "science":
      return leaveScience();
    default:
      return true;
  }
}

if (isModuleWindow && moduleWindowId) {
  const own = moduleWindowId;
  document.title = appProductName;
  // Work 窗口：接受主窗口 Coda / MCP 对工作台的跨窗口调用（MS3）。
  if (own === "work") void import("@/lib/workWindowControl");

  onWindowMessage("navigate", message => {
    const path = message.path;
    if (typeof path !== "string") return;
    applyHandoffs(own, message.handoffs as Handoffs | undefined);
    const workProject = typeof message.workProject === "string" ? message.workProject : undefined;
    void (async () => {
      if (own === "work" && workProject) {
        const store = useWorkspaceStore();
        if (store.project?.directory !== workProject || router.currentRoute.value.path !== "/workbench") {
          if (router.currentRoute.value.path === "/workbench" && isNavigationFailure(await router.push("/work"))) return;
          const opened = await store.openProject(workProject);
          if (!(await acquireLease(opened.project.directory))) return;
        }
      }
      await router.push(path);
    })().catch(error => {
      toast.error(error instanceof Error && error.message ? error.message : "打开页面失败，请重试");
    });
  });

  handleWindowCall("prepareClose", (_, signal) => own === "harness" ? leaveHarness(undefined, signal) : leaveOwnModule());
  if (own === "harness") {
    handleWindowCall("harnessUpdate", async ({ id, commit }, signal) => {
      if (typeof id !== "string" || !id || typeof commit !== "boolean" || !canAutoUpdateLeave.value) return false;
      return leaveHarness({ id, commit }, signal);
    });
  } else {
    handleWindowCall("prepareUpdate", async () => (await leaveOwnModule()) && canAutoUpdateLeave.value);
  }

  // 主人点窗口的关闭按钮：外壳先问页面，离开流程通过后再关；取消则窗口留着。
  // 走离开流程期间告诉外壳「页面已接手」，重复点关闭不会跳过保存与确认直接关窗；取消后撤销。
  let closing = false;
  window.addEventListener("coda:window-close-requested", () => {
    if (closing) return;
    closing = true;
    void closeRequestedWindow().finally(() => { closing = false; });
  });

  async function closeRequestedWindow() {
    try {
      await holdWindowClose(own, true);
      if (await leaveOwnModule()) {
        await closeWindow(own);
        return;
      }
    } catch {
      toast.error("未能安全关闭窗口，请重试");
    }
    await holdWindowClose(own, false).catch(() => {});
  }

  void router.isReady().then(() => postWindowMessage("main", { type: "windowReady", product: appProduct })).catch(() => {});
}

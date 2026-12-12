import { computed, ref, watch } from "vue";
import { isNavigationFailure, loadRouteLocation, type RouteLocationNormalized, type RouteLocationNormalizedLoaded } from "vue-router";
import { productModules } from "@coda/contracts/productModules";
import { toast } from "@/components/ui/toast";
import router from "@/router";
import { appProduct } from "@/lib/appProduct";
import { inWindow, recallWindow } from "@/lib/windowHandoff";
import { callWindow } from "@/lib/windowBus";
import { harnessAvailable, harnessRoute, newsAvailable, newsDrawerOpen, newsRoute, scienceAvailable, scienceRoute, workbenchAvailable, workRoute, type AppMode } from "@/lib/appMode";
import { generalSettings, saveSettings } from "@/stores/settings";
import { deleteHarness } from "@/lib/harnessState";
import { deleteScience } from "@/lib/scienceState";
import { deleteWorkbench, workbenchInstalled } from "@/lib/workbenchState";
import { hostCapabilities } from "@/lib/host";
import { currentWorkspaceControl, waitForControlValue } from "@/lib/mcpControl";
import { acquireLease, releaseLease } from "@/lib/projectLease";
import { collectModules, isOnPane, pendingClose, screenAfter, sharesScreen, siblingModule, splitLayout } from "@/lib/moduleLayout";
import { useWorkspaceStore } from "@/stores/workspace";

export const onCoda = computed(() => router.currentRoute.value.path === "/coda");
export const onHarness = computed(() => router.currentRoute.value.path === "/harness");
export const onScience = computed(() => router.currentRoute.value.path === "/science");
export const onNews = computed(() => router.currentRoute.value.path === "/news");
const isCollabPath = (path: string) => path === "/workspace" || path.startsWith("/workspace/");
export const isWorkPath = (path: string) => path === "/work" || path === "/workbench" || isCollabPath(path);

export function modeOfPath(path: string): AppMode | undefined {
  if (path === "/coda") return "bot";
  if (path === "/harness" || path.startsWith("/module/")) return "harness";
  if (path === "/science") return "science";
  if (path === "/news") return "news";
  if (isWorkPath(path) || path === "/home" || path === "/canvas") return "work";
  return undefined;
}

export function modeLabel(mode: AppMode): string {
  return mode === "bot" ? "Coda" : productModules[mode].entryLabel;
}

// 跨一级入口切换并异步加载目标模块时记录目标模式，防止重复点击取消进行中的导航，并为导航栏与页面过渡提供加载态。
export const loadingMode = ref<AppMode | undefined>();
let activeNavigationTarget: RouteLocationNormalized | undefined;
let pendingModeNavigation: { mode: AppMode; promise: ReturnType<typeof router.push> } | undefined;

function clearLoadingMode() {
  activeNavigationTarget = undefined;
  loadingMode.value = undefined;
}
// 在 Coda 或 Harness 时（分屏时 Coda 或 Harness 在屏上也算），Work 最后停在画布工作台（/workbench）则留在后台（隐藏但保留布局），Work 的 Agent 与 Coda 的工作台调用都在这里执行。
export const workspaceInBackground = computed(() => (onCoda.value || onHarness.value || isOnPane("bot") || isOnPane("harness")) && hostCapabilities.agent && workRoute.value?.path === "/workbench");
// 分屏时 Work 分区停在画布工作台：工作台显示在分区里，不是活动分区时也照常运行。
export const canvasOnPane = computed(() => isOnPane("work") && workRoute.value?.path === "/workbench");
// 画布工作台已挂载（前台、后台或分区里）。
export const canvasMounted = computed(() => router.currentRoute.value.path === "/workbench" || workspaceInBackground.value || canvasOnPane.value);

// 分屏：本次导航前后当前模块与目标模块同在屏上（切换活动分区，或目标作为新分区加入），两边都不算离开，离开守卫与后台卸载一律跳过。
export function staysOnScreen(to: { path: string }, from: { path: string } = router.currentRoute.value) {
  return sharesScreen(modeOfPath(from.path), modeOfPath(to.path));
}

// 导航完成后画布工作台是否还挂着：Work 分区留在屏上且这次不是 Work 自己换页（画布仍在分区里），或 Coda / Harness 在屏上（画布留在后台）。
// 单屏时等价于原来的「去 Coda 或 Harness」。
function canvasKeptAfter(to: { path: string }, from: { path: string }) {
  const toMode = modeOfPath(to.path);
  const after = screenAfter(modeOfPath(from.path), toMode);
  if (after.has("work") && toMode !== "work") return { onPane: true, inBackground: false };
  // 去 Work 的其他页面（首页、协作空间）会换掉 Work 的页面，画布必然卸下，不算留在后台。
  return { onPane: false, inBackground: toMode !== "work" && (after.has("bot") || after.has("harness")) };
}

// 页面记忆：切到其他一级入口时，各模块最后停留的页面留在后台（隐藏但保留布局与状态），切回时原样继续、不重新进入。
// 画布工作台另按 workspaceInBackground 保留；设置引导的预览页不保留。
const keepable = (saved: RouteLocationNormalizedLoaded | undefined) => (saved && !saved.query.guidePreview ? saved : undefined);
export const keptWorkPageRoute = computed(() => {
  const saved = keepable(workRoute.value);
  return saved && saved.path !== "/workbench" ? saved : undefined;
});
export const keptHarnessRoute = computed(() => keepable(harnessRoute.value));
export const keptScienceRoute = computed(() => keepable(scienceRoute.value));
export const keptNewsRoute = computed(() => keepable(newsRoute.value));

// Work 页面离开到 to 后是否留在后台（不保存、不释放占用、不确认放弃）：画布工作台只在切到 Coda 或 Harness 时保留；
// 首页与协作空间切到任何其他一级入口都保留。关闭工作台、画布或协作空间显示时照常走离开守卫。
export function workPageStaysInBackground(to: RouteLocationNormalized) {
  const from = router.currentRoute.value;
  if (from.path === "/workbench") {
    const kept = canvasKeptAfter(to, from);
    if (kept.onPane) return true;
    return kept.inBackground && hostCapabilities.agent && workbenchAvailable.value && generalSettings.value.workCanvasVisible;
  }
  if (staysOnScreen(to, from)) return true;
  return !isWorkPath(to.path) && !from.query.guidePreview && workbenchAvailable.value;
}
// 自动更新检查：Coda Bot 需回到 /coda 且无后台工作台；独立 Work App 需在 /work 且无后台工作台；独立 Harness / Science App 在自身主路由即可。
export const canAutoUpdateLeave = computed(() => {
  if (appProduct === "work") return router.currentRoute.value.path === "/work" && !workspaceInBackground.value;
  if (appProduct === "harness") return router.currentRoute.value.path === "/harness";
  if (appProduct === "science") return router.currentRoute.value.path === "/science";
  if (appProduct === "news") return true;
  return onCoda.value && !canvasMounted.value;
});
// Coda 自己在后台打开的工程；主人在 Work 里打开它之后就归主人。
const codaProject = ref<string>();
router.afterEach((to, _from, failure) => {
  if (!failure && to.path === "/workbench") codaProject.value = undefined;
});
// 留在后台的协作空间要被换成别的 Work 页面（或另一个空间）时，先确认放弃未保存的文档；主人取消则留在原处。
router.beforeEach(async (to, from) => {
  const kept = keptWorkPageRoute.value;
  if (!kept || !isCollabPath(kept.path) || isWorkPath(from.path) || !isWorkPath(to.path) || to.path === kept.path) return;
  if (collabLeaveGuard && !(await collabLeaveGuard())) return false;
});

// 仅在跨一级入口导航时记录 loadingMode，普通同模式内子路由切换（如 /work ↔ /workbench）与启动首次重定向不触发。
router.beforeEach((to, from) => {
  const fromMode = modeOfPath(from.path);
  const targetMode = modeOfPath(to.path);
  if (from.path !== "/" && targetMode && targetMode !== fromMode) {
    activeNavigationTarget = to;
    loadingMode.value = targetMode;
  } else {
    clearLoadingMode();
  }
});

router.afterEach((to, _from, failure) => {
  if (activeNavigationTarget === to || (!failure && modeOfPath(to.path) === loadingMode.value)) {
    clearLoadingMode();
  }
});

router.onError((_error, to) => {
  if (!to || activeNavigationTarget === to) clearLoadingMode();
});

// 从 Coda 或 Harness 直接去 Work 的其他页面（如 /work、/workspace）或切到 Science 时，后台画布工作区随之卸下：先保存并释放占用；保存失败时回到画布工作区，由它的离开守卫处理。
// 切到 Science 时（与画布共用同一份项目占用）仍记着这个工程，回到 Coda、Harness 或 Work 时画布重新挂载并领取占用，不必回首页重新打开。
// 分屏时按导航完成后的布局判断：画布仍在分区里，或 Coda / Harness 仍在屏上，工作台照常保留。
router.beforeEach(async (to, from) => {
  if (from.path === "/workbench" || !hostCapabilities.agent || workRoute.value?.path !== "/workbench" || !canvasMounted.value) return;
  const kept = canvasKeptAfter(to, from);
  if (to.path === "/workbench" || kept.onPane || kept.inBackground) return;
  try { await currentWorkspaceControl()?.flushSave(); } catch { return "/workbench"; }
  currentWorkspaceControl()?.stopAgents?.();
  await releaseLease();
  if (to.path !== "/science") codaProject.value = undefined;
});

function modeTarget(mode: AppMode): string {
  if (mode === "bot") return "/coda";
  if (mode === "work") {
    const saved = workRoute.value;
    const blocked = saved
      && ((saved.path === "/workbench" && !generalSettings.value.workCanvasVisible)
        || (isCollabPath(saved.path) && !generalSettings.value.workCollabVisible));
    return !blocked && saved ? saved.fullPath : "/work";
  }
  if (mode === "harness") return harnessRoute.value?.fullPath ?? "/harness";
  if (mode === "science") return scienceRoute.value?.fullPath ?? "/science";
  if (mode === "news") return newsRoute.value?.fullPath ?? "/news";
  return "/coda";
}

// 切换一级入口：去 Coda，回到 Work 最后停留的页面，或进入 Harness / Science / News 页面；目标模式已在加载中时复用进行中的导航，避免重复 router.push 取消前一次懒加载。
export function enterMode(mode: AppMode) {
  if (pendingModeNavigation?.mode === mode) return pendingModeNavigation.promise;
  if (loadingMode.value === mode) return Promise.resolve();
  const promise = router.push(modeTarget(mode));
  const entry = { mode, promise };
  pendingModeNavigation = entry;
  const clearPending = () => {
    if (pendingModeNavigation === entry) pendingModeNavigation = undefined;
  };
  promise.then(clearPending, clearPending);
  return promise;
}

// 关闭分屏里 module 所在的分区：先把它设为活动分区，再切到 next（缺省为兄弟分区），这一步按单屏切换入口的规则走离开守卫
// （画布保存并释放占用、Science 停流并释放、Harness 留在后台）；分区在导航完成时才去掉（moduleSplit.ts），主人在守卫里取消时布局不变并返回 false。
// 不在分区里时直接返回 true。
export async function closePane(module: AppMode, next?: AppMode): Promise<boolean> {
  if (!isOnPane(module)) return true;
  if (modeOfPath(router.currentRoute.value.path) !== module && isNavigationFailure(await enterMode(module))) return false;
  const fallback = next && isOnPane(next) ? next : siblingModule(splitLayout.value, module) ?? "bot";
  pendingClose.value = module;
  try {
    return !isNavigationFailure(await enterMode(fallback));
  } finally {
    if (pendingClose.value === module) pendingClose.value = undefined;
  }
}

// 退出分屏：只留下当前活动分区，其余分区逐个按 closePane 离开；任何一步被取消就停在那里。
export async function exitSplit() {
  const keep = modeOfPath(router.currentRoute.value.path);
  if (!keep) return false;
  for (const module of collectModules(splitLayout.value).filter(item => item !== keep)) {
    if (!await closePane(module, keep)) return false;
  }
  return true;
}

// 画布工作台在后台失去占用等情况下关闭它，主人留在 Coda 或 Harness；在 Work 里时照常回到 Work 首页。
export function leaveWorkspace() {
  if (router.currentRoute.value.path === "/workbench") return router.replace("/work");
  workRoute.value = undefined;
  codaProject.value = undefined;
  useWorkspaceStore().setEditing(false);
}

let collabLeaveGuard: (() => Promise<boolean>) | null = null;
export function registerCollabLeaveGuard(guard: (() => Promise<boolean>) | null) {
  collabLeaveGuard = guard;
}

// 关闭工作台前离开 Work：前台画布工作台按它的离开守卫保存并释放占用（主人可在确认里取消），协作空间先过协作离开守卫确认，再回到 /work 或 /coda；
// 后台画布工作台先保存再释放占用后关闭，保存失败原样抛出。返回 false 表示主人留在了 Work。
export async function leaveWork() {
  // 在独立窗口里：请那个窗口走完离开流程后关闭。
  if (inWindow("work")) return recallWindow("work");
  // 首次导航前（设置刚加载）不导航，由路由守卫直接进入目标页面。
  if (router.currentRoute.value.path === "/") return true;
  // 收起分区会先切换活动页面，放弃协作文档的确认必须在此之前完成。
  const hasCollab = isCollabPath(router.currentRoute.value.path) || isCollabPath(keptWorkPageRoute.value?.path ?? "");
  if (hasCollab && collabLeaveGuard && !(await collabLeaveGuard())) return false;
  if (!await closePane("work")) return false;
  if (router.currentRoute.value.path === "/workbench" && isNavigationFailure(await router.push("/work"))) return false;
  const onCollab = isCollabPath(router.currentRoute.value.path);
  if (onCollab && appProduct === "work" && isNavigationFailure(await router.push("/work"))) return false;
  if (appProduct === "work") return router.currentRoute.value.path !== "/workbench" && !isCollabPath(router.currentRoute.value.path);
  if (!onCoda.value && !onHarness.value && isNavigationFailure(await router.push("/coda"))) return false;
  // 留在后台的首页与协作空间随之卸下；画布工作台在下面另行保存并释放。
  if (keptWorkPageRoute.value) workRoute.value = undefined;
  if (workspaceInBackground.value) {
    await currentWorkspaceControl()?.flushSave();
    currentWorkspaceControl()?.stopAgents?.();
    await releaseLease();
    leaveWorkspace();
  }
  return true;
}

type HarnessUpdate = { id: string; commit: boolean };
type HarnessLeaveGuard = (update?: HarnessUpdate, signal?: AbortSignal) => Promise<boolean>;
let harnessLeaveGuard: HarnessLeaveGuard | null = null;
export function registerHarnessLeaveGuard(guard: HarnessLeaveGuard | null) {
  harnessLeaveGuard = guard;
}

// 在更改分屏布局前确认。导航期间保留路由，让页面的路由守卫跳过重复确认；成功后才卸载。
export async function leaveHarness(update?: HarnessUpdate, signal?: AbortSignal) {
  if (inWindow("harness")) return recallWindow("harness");
  if (appProduct === "harness") return harnessLeaveGuard ? await harnessLeaveGuard(update, signal) : false;
  if (keptHarnessRoute.value && (!harnessLeaveGuard || !(await harnessLeaveGuard(update, signal)))) return false;
  if (update && !update.commit) return true;
  if (router.currentRoute.value.path === "/") {
    harnessRoute.value = undefined;
    return true;
  }
  if (!await closePane("harness")) return false;
  if (onHarness.value && isNavigationFailure(await router.push("/coda"))) return false;
  harnessRoute.value = undefined;
  return true;
}

let scienceLeaveGuard: (() => Promise<boolean>) | null = null;
export function registerScienceLeaveGuard(guard: (() => Promise<boolean>) | null) {
  scienceLeaveGuard = guard;
}

// 关闭或删除 Science 前离开 /science 回到 Coda（由 scienceApp.vue 的离开守卫确认停流、保存并释放占用）；导航被取消时返回 false。
export async function leaveScience() {
  if (inWindow("science")) return recallWindow("science");
  if (appProduct === "science") {
    return scienceLeaveGuard ? await scienceLeaveGuard() : true;
  }
  if (router.currentRoute.value.path === "/") {
    scienceRoute.value = undefined;
    return true;
  }
  if (!await closePane("science")) return false;
  if (onScience.value) {
    if (isNavigationFailure(await router.push("/coda"))) return false;
    scienceRoute.value = undefined;
    return true;
  }
  if (scienceLeaveGuard && !(await scienceLeaveGuard())) return false;
  scienceRoute.value = undefined;
  return true;
}

// 关闭 News 前收起伴随抽屉并离开 /news 回到 Coda；导航被取消时返回 false。
export async function leaveNews() {
  if (inWindow("news")) return recallWindow("news");
  if (router.currentRoute.value.path !== "/" && !await closePane("news")) return false;
  newsDrawerOpen.value = false;
  newsRoute.value = undefined;
  if (router.currentRoute.value.path === "/") return true;
  if (onNews.value && isNavigationFailure(await router.push("/coda"))) return false;
  return true;
}

// 关闭画布显示前离开画布工作台：前台工作台按离开守卫保存并释放占用，后台工作台先保存再释放占用后关闭；返回 false 表示主人留在了工作台。
export async function leaveCanvasView() {
  if (router.currentRoute.value.path === "/") {
    if (workRoute.value?.path === "/workbench") workRoute.value = undefined;
    return true;
  }
  if (canvasOnPane.value && !await closePane("work")) return false;
  if (router.currentRoute.value.path === "/workbench" && isNavigationFailure(await router.push("/work"))) return false;
  if (workspaceInBackground.value) {
    await currentWorkspaceControl()?.flushSave();
    currentWorkspaceControl()?.stopAgents?.();
    await releaseLease();
    leaveWorkspace();
  } else if (workRoute.value?.path === "/workbench") {
    workRoute.value = undefined;
  }
  return true;
}

// 关闭协作空间显示前离开协作空间页面：在前台时由路由离开守卫确认未保存文档后再回到 /work，留在后台时直接确认；返回 false 表示主人留在了协作空间。
export async function leaveCollabView() {
  if (router.currentRoute.value.path === "/") {
    if (isCollabPath(workRoute.value?.path ?? "")) workRoute.value = undefined;
    return true;
  }
  if (isOnPane("work") && isCollabPath(workRoute.value?.path ?? "") && !await closePane("work")) return false;
  if (isCollabPath(router.currentRoute.value.path)) {
    if (isNavigationFailure(await router.push("/work"))) return false;
  } else if (isCollabPath(keptWorkPageRoute.value?.path ?? "") && collabLeaveGuard && !(await collabLeaveGuard())) {
    return false;
  }
  if (isCollabPath(workRoute.value?.path ?? "")) workRoute.value = undefined;
  return true;
}

// Coda for Work 首页与页面显示开关：画布与协作空间至少保留一项显示；关闭前先安全离开对应页面再持久化。
export async function setWorkCanvasVisible(visible: boolean) {
  if (!visible && !generalSettings.value.workCollabVisible) return false;
  if (!visible && !await leaveCanvasView()) return false;
  await saveSettings(current => {
    const raw = current.general;
    const general = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { general: { ...general, workCanvasVisible: visible } };
  });
  return true;
}

export async function setWorkCollabVisible(visible: boolean) {
  if (!visible && !generalSettings.value.workCanvasVisible) return false;
  if (!visible && !await leaveCollabView()) return false;
  await saveSettings(current => {
    const raw = current.general;
    const general = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { general: { ...general, workCollabVisible: visible } };
  });
  return true;
}

// 设置里的 Work 开关。关闭时先离开 Work，离开成功后才保存；保存失败原样抛出。
export async function setWorkbenchEnabled(enabled: boolean) {
  if (!enabled && !await leaveWork()) return false;
  await saveSettings(current => {
    const raw = current.workbench;
    const workbench = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { workbench: { ...workbench, enabled } };
  });
  return true;
}

// 设置里的 Harness 开关。关闭时先离开 /harness 回到 Coda，离开成功后才保存；保存失败原样抛出。
export async function setHarnessEnabled(enabled: boolean) {
  if (!enabled && !await leaveHarness()) return false;
  await saveSettings(current => {
    const raw = current.harness;
    const harness = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { harness: { ...harness, enabled } };
  });
  return true;
}

// 设置里的 Science 开关。关闭时先按离开守卫退出 /science 回到 Coda，离开成功后才保存；保存失败原样抛出。
export async function setScienceEnabled(enabled: boolean) {
  if (!enabled && !await leaveScience()) return false;
  await saveSettings(current => {
    const raw = current.science;
    const science = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { science: { ...science, enabled } };
  });
  return true;
}

// 设置里的 News 开关。关闭时先收起抽屉并离开 /news 回到 Coda，离开成功后才保存；保存失败原样抛出。
export async function setNewsEnabled(enabled: boolean) {
  if (!enabled && !await leaveNews()) return false;
  await saveSettings(current => {
    const raw = current.news;
    const news = raw && typeof raw === "object" && !Array.isArray(raw) ? raw as Record<string, unknown> : {};
    return { news: { ...news, enabled } };
  });
  return true;
}

// Work 界面不可用（关闭或删除）后从前台工作台回到 Coda 或 Harness 时不留在后台：离开守卫已保存并释放占用，这里关掉它。
// Coda 自己在后台打开的工作台不经过这里，照常留在后台。
router.afterEach((to, from, failure) => {
  if (!failure && from.path === "/workbench" && (to.path === "/coda" || to.path === "/harness") && (!workbenchAvailable.value || !generalSettings.value.workCanvasVisible) && workRoute.value?.path === "/workbench") {
    leaveWorkspace();
  }
});

// 开关在其他页面或设备上被关闭、或工作台被删除时，本页同样离开 Work；离开失败时留在原处，之后的导航都只能回到 Coda。
watch(workbenchAvailable, enabled => {
  if (!enabled) void leaveWork().catch(error => toast.error(error instanceof Error ? `工作台未能关闭：${error.message}` : "工作台未能关闭，请重试"));
});

watch(() => generalSettings.value.workCanvasVisible, visible => {
  if (!visible) void leaveCanvasView().catch(error => toast.error(error instanceof Error ? `画布工作台未能关闭：${error.message}` : "画布工作台未能关闭，请重试"));
});

watch(() => generalSettings.value.workCollabVisible, visible => {
  if (!visible) void leaveCollabView().catch(error => toast.error(error instanceof Error ? `协作空间未能关闭：${error.message}` : "协作空间未能关闭，请重试"));
});

watch(harnessAvailable, enabled => {
  if (!enabled) void leaveHarness().catch(error => toast.error(error instanceof Error ? `Harness 未能关闭：${error.message}` : "Harness 未能关闭，请重试"));
});

watch(scienceAvailable, enabled => {
  if (!enabled) void leaveScience().catch(error => toast.error(error instanceof Error ? `Science 未能关闭：${error.message}` : "Science 未能关闭，请重试"));
});

watch(newsAvailable, enabled => {
  if (!enabled) void leaveNews().catch(error => toast.error(error instanceof Error ? `News 未能关闭：${error.message}` : "News 未能关闭，请重试"));
});

// 删除本机下载的工作台：与关闭相同，先离开 Work，离开成功后才删除；删除失败原样抛出。
export async function removeWorkbench() {
  if (!await leaveWork()) return false;
  await deleteWorkbench();
  return true;
}

// 删除本机下载的 Harness：与关闭相同，先离开 /harness 回到 Coda，离开成功后才删除；删除失败原样抛出。
export async function removeHarness() {
  if (!await leaveHarness()) return false;
  await deleteHarness();
  return true;
}

// 删除本机下载的 Science：与关闭相同，先按离开守卫退出 /science 回到 Coda，离开成功后才删除；删除失败原样抛出。
export async function removeScience() {
  if (!await leaveScience()) return false;
  await deleteScience();
  return true;
}

// 取得目标工程的工作台：Work 正开着它就直接用；没开工程，或开着的是 Coda 自己打开的工程，就在后台打开；主人正在编辑别的工程时拒绝。
async function workbenchFor(directory: string, signal: AbortSignal) {
  // 开关只管 Work 界面，关闭后 Coda 仍在后台用已下载的工作台；服务端在未下载或已删除时不提供工具，这里拦下删除前已开始的回合。
  if (!workbenchInstalled.value) throw new Error("工作台尚未下载或已删除，请主人在「设置 → 模块」下载后再操作");
  const workspaceStore = useWorkspaceStore();
  const current = workspaceStore.project?.directory;
  const mounted = canvasMounted.value;
  if (!mounted || current !== directory) {
    if (mounted && router.currentRoute.value.path === "/workbench") throw new Error("主人正在 Work 里编辑另一个工程，请主人先关闭它再操作这个工程");
    if (mounted && codaProject.value !== current) throw new Error("Work 里还开着主人编辑的另一个工程，请主人先在 Work 里关闭它再操作这个工程");
    if (!onCoda.value && !isOnPane("bot")) throw new Error("主人已离开 Coda，请回到 Coda 后再操作工作台");
    // 在后台打开画布会换掉 Work 留在后台的协作空间：有未保存的文档时先请主人确认。
    if (!mounted && isCollabPath(keptWorkPageRoute.value?.path ?? "") && collabLeaveGuard && !(await collabLeaveGuard())) {
      throw new Error("主人在 Work 协作空间里还有未保存的文档，没有同意放弃，请主人保存后再操作工作台");
    }
    if (mounted) {
      await currentWorkspaceControl()?.flushSave();
      currentWorkspaceControl()?.stopAgents?.();
      await releaseLease();
    }
    try {
      signal.throwIfAborted();
      // 其他客户端正在编辑时不替主人接管，原样报错。
      await acquireLease(directory, false);
      try {
        const opened = await workspaceStore.openProject(directory, directory, signal);
        codaProject.value = opened.project.directory;
        workRoute.value = await loadRouteLocation(router.resolve("/workbench"));
      } catch (error) {
        await releaseLease();
        throw error;
      }
    } catch (error) {
      // 原工程的占用已经释放，不能把它留在后台继续编辑；关掉后台工作台，下次需要时重新打开并领取占用。
      if (mounted) leaveWorkspace();
      throw error;
    }
  }
  return waitForControlValue(() => {
    const control = currentWorkspaceControl();
    return control?.getState().directory === directory ? control : undefined;
  }, signal);
}

// 执行 Coda 本轮对话发来的工作台调用；工作区切换或页面关闭时停止。
export async function runWorkbenchCall(request: { directory: string; name: string; args: Record<string, unknown> }, signal: AbortSignal) {
  // Work 在独立窗口里（docs/moduleSplitDesign.md MS3）：交给窗口按同样的规则取得工作台并执行。
  if (inWindow("work")) return callWindow("work", "workbench.run", { request }, signal);
  const control = await workbenchFor(request.directory, signal);
  return control.call({ type: "call", callId: crypto.randomUUID(), name: request.name, args: request.args, directory: request.directory }, signal);
}

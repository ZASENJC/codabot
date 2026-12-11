import { watch } from "vue";
import { isNavigationFailure, loadRouteLocation } from "vue-router";
import router from "@/router";
import { toast } from "@/components/ui/toast";
import { appMode, harnessRoute, isModuleAvailable, newsRoute, scienceRoute, workRoute, type AppMode } from "@/lib/appMode";
import { canvasOnPane, closePane, enterMode, keptHarnessRoute, keptNewsRoute, keptScienceRoute, modeLabel, modeOfPath } from "@/lib/modeRoute";
import { useWorkspaceStore } from "@/stores/workspace";
import {
  insertPane,
  isOnPane,
  layoutMinExtent,
  maximizedPane,
  movePane,
  railInset,
  swapPanes,
  viewportSize,
  isSplit,
  maxPanes,
  paneCount,
  paneModules,
  pendingClose,
  pendingPane,
  removePane,
  replacePane,
  savedLayout,
  splitLayout,
  collectModules,
  type LayoutNode,
  type PaneModule,
  type PaneSide,
} from "@/lib/moduleLayout";

// 模块分屏的导航动作（docs/moduleSplitDesign.md MS0）：加入分区、切换活动分区、导航到不在屏上的模块时替换活动分区，以及启动时恢复上次的布局。

function currentModule(): AppMode | undefined {
  return modeOfPath(router.currentRoute.value.path);
}

function moduleAvailable(module: PaneModule) {
  return module === "bot" || isModuleAvailable(module);
}

// 把 module 放到 target 分区（默认活动分区）的 side 一侧。已在某个分区时只激活它；分区已满时提示。
export async function splitWith(module: PaneModule, side: PaneSide, target = currentModule()) {
  if (!target || target === module || !moduleAvailable(module)) return false;
  if (target !== currentModule() && !isOnPane(target)) return false;
  if (isOnPane(module)) return !isNavigationFailure(await enterMode(module));
  if (paneCount(splitLayout.value) >= maxPanes) {
    toast.warning(`最多同时分屏 ${maxPanes} 个模块`);
    return false;
  }
  if (!layoutFits(insertPane(splitLayout.value, target, module, side))) {
    toast.warning("窗口太小，放不下新的分区");
    return false;
  }
  const request = { module, target, side };
  pendingPane.value = request;
  try {
    const failure = await enterMode(module);
    return !isNavigationFailure(failure);
  } catch (error) {
    toast.error(error instanceof Error && error.message.trim() ? error.message.trim() : `加载 ${modeLabel(module)} 失败，请重试`);
    return false;
  } finally {
    if (pendingPane.value === request) pendingPane.value = undefined;
  }
}

// 点到非活动分区时把它设为活动分区（两边都在屏上，不走离开守卫）。
export function activatePane(module: PaneModule) {
  if (!isSplit.value || module === appMode.value || !isOnPane(module)) return;
  void enterMode(module);
}

export type DropZone = "left" | "right" | "top" | "bottom" | "center";

// 拖动落点（docs/moduleSplitDesign.md §2.2）：module 拖到 target 分区的某个落点。
// 不在屏上的模块：四边切出新分区，中间替换 target（被换下的模块按单屏切换规则回到后台）；
// 已在分区里的模块：四边是移动（原分区去掉、兄弟补满），中间与 target 交换位置，谁也不离开屏幕。
export async function dropModule(module: PaneModule, target: PaneModule, zone: DropZone) {
  if (!moduleAvailable(module)) return false;
  if (module === target) return activatePaneNow(module);
  const onScreen = isOnPane(module);
  if (onScreen) {
    if (!isOnPane(target)) return false;
    const next = zone === "center" ? swapPanes(splitLayout.value, module, target) : movePane(splitLayout.value, module, target, zone);
    if (!layoutFits(next)) {
      toast.warning("窗口太小，放不下这样的分区");
      return false;
    }
    splitLayout.value = next;
    return activatePaneNow(module);
  }
  if (zone !== "center") return splitWith(module, zone, target);
  // 中间落点：先让 target 成为活动分区，再按单屏切换的规则切到 module，afterEach 用 module 替换 target 所在分区。
  if (target !== currentModule()) {
    if (isNavigationFailure(await enterMode(target))) return false;
  }
  return !isNavigationFailure(await enterMode(module));
}

async function activatePaneNow(module: PaneModule) {
  if (module === currentModule()) return true;
  return !isNavigationFailure(await enterMode(module));
}

// 最大化 / 还原分区：最大化时只显示该分区，其余分区隐藏但照常保活。
export async function toggleMaximize(module: PaneModule) {
  if (maximizedPane.value === module) {
    maximizedPane.value = undefined;
    return;
  }
  if (!isOnPane(module)) return;
  if (!(await activatePaneNow(module))) return;
  maximizedPane.value = module;
}

export function swapWith(module: PaneModule, other: PaneModule) {
  if (!isOnPane(module) || !isOnPane(other)) return;
  splitLayout.value = swapPanes(splitLayout.value, module, other);
}

// 最大化只在该分区仍是活动分区、布局里还有它时保持：切到别的分区或分区被关闭即还原。
watch([appMode, paneModules], ([mode, modules]) => {
  const maximized = maximizedPane.value;
  if (maximized && (mode !== maximized || !modules.includes(maximized))) maximizedPane.value = undefined;
});

// 分区加入的先后，窗口太小时先收起最后加入的分区；重启恢复的布局按树里的顺序算。
let paneOrder: PaneModule[] = [];
watch(paneModules, modules => {
  paneOrder = [...paneOrder.filter(module => modules.includes(module)), ...modules.filter(module => !paneOrder.includes(module))];
}, { immediate: true });

// 布局在当前窗口里放得下所有分区的最小尺寸。
export function layoutFits(root: LayoutNode | null) {
  if (root?.kind !== "split") return true;
  const { width, height } = viewportSize.value;
  return layoutMinExtent(root, "row") <= width - railInset.value && layoutMinExtent(root, "column") <= height;
}

// 窗口缩小到放不下所有分区的最小尺寸时，收起最后加入的非活动分区（它回到后台保活），直到放得下或退出分屏。
// 窗口最小化时部分平台会报很小的视口，忽略这种尺寸，避免把布局收没。
let collapsingCanvas = false;
watch([viewportSize, railInset, splitLayout], () => {
  const { width, height } = viewportSize.value;
  if (width < 200 || height < 200) return;
  let root = splitLayout.value;
  let collapsed = false;
  while (root?.kind === "split" && !layoutFits(root)) {
    const candidates = [...paneOrder].reverse().filter(module => module !== currentModule() && collectModules(root).includes(module));
    // 画布分区直接移出布局会不经离开守卫卸载画布（不保存、不释放占用）：优先收起别的分区，只剩它时按「关闭分区」走离开流程。
    const victim = candidates.find(module => module !== "work" || !canvasOnPane.value) ?? candidates[0];
    if (!victim) break;
    if (victim === "work" && canvasOnPane.value) {
      if (!collapsed) {
        if (collapsingCanvas) return;
        collapsingCanvas = true;
        // 收起后回到原来的活动分区（closePane 默认切到画布分区的兄弟分区）。
        void closePane("work", currentModule())
          .then(closed => { if (closed) toast.info("窗口太小，已收起部分分区"); })
          .catch(() => {})
          .finally(() => { collapsingCanvas = false; });
        return;
      }
      break;
    }
    root = removePane(root, victim);
    collapsed = true;
  }
  if (!collapsed) return;
  splitLayout.value = root;
  toast.info(root ? "窗口太小，已收起部分分区" : "窗口太小，已退出分屏");
});

router.afterEach((to, from, failure) => {
  if (failure) return;
  const toModule = modeOfPath(to.path);
  const fromModule = modeOfPath(from.path);
  if (fromModule && pendingClose.value === fromModule) {
    pendingClose.value = undefined;
    splitLayout.value = removePane(splitLayout.value, fromModule);
    return;
  }
  const pending = pendingPane.value;
  if (pending && toModule === pending.module) {
    pendingPane.value = undefined;
    splitLayout.value = insertPane(splitLayout.value, pending.target, pending.module, pending.side);
    return;
  }
  if (!isSplit.value || !toModule || isOnPane(toModule)) return;
  // 导航到不在屏上的模块（快捷键、跨模块跳转等）：替换原来的活动分区，与单屏切换入口一致。
  splitLayout.value = fromModule && isOnPane(fromModule) ? replacePane(splitLayout.value, fromModule, toModule) : null;
});

router.onError(() => {
  pendingPane.value = undefined;
  pendingClose.value = undefined;
});

// 画布工作台在分区里时仍算「正在编辑」（中转工程的站点绑定依赖它），切到其他分区不清掉；路由守卫按目标页面重设后在这里补回。
function syncCanvasEditing() {
  if (canvasOnPane.value) useWorkspaceStore().setEditing(true);
}
router.afterEach((_to, _from, failure) => { if (!failure) syncCanvasEditing(); });
watch(canvasOnPane, syncCanvasEditing);

// 分区里的模块必须有可显示的页面：页面被关闭（失去占用、关闭显示开关等）或模块不可用时去掉该分区，兄弟分区补满。
function paneDisplayable(module: PaneModule) {
  if (module === currentModule()) return true;
  if (!moduleAvailable(module)) return false;
  switch (module) {
    case "bot":
      return true;
    case "work":
      return Boolean(workRoute.value && !workRoute.value.query.guidePreview);
    case "harness":
      return Boolean(keptHarnessRoute.value);
    case "science":
      return Boolean(keptScienceRoute.value);
    case "news":
      return Boolean(keptNewsRoute.value);
  }
}

watch(() => paneModules.value.filter(module => !paneDisplayable(module)), gone => {
  if (!gone.length) return;
  let next = splitLayout.value;
  for (const module of gone) next = removePane(next, module);
  splitLayout.value = next;
}, { flush: "sync" });

// 启动时恢复上次的分屏布局：只保留可用的模块，当前入口必须在其中；其余分区先载入各自的入口页面再启用布局。
export async function restoreLayout(root: LayoutNode | null = savedLayout) {
  if (!root) return;
  const before = splitLayout.value;
  const current = currentModule();
  for (const module of collectModules(root)) {
    if (!moduleAvailable(module)) root = removePane(root, module);
  }
  if (!root || !current || !collectModules(root).includes(current)) return;
  const others = collectModules(root).filter(module => module !== current);
  try {
    for (const module of others) {
      if (module === "harness" && !harnessRoute.value) harnessRoute.value = await loadRouteLocation(router.resolve("/harness"));
      if (module === "science" && !scienceRoute.value) scienceRoute.value = await loadRouteLocation(router.resolve("/science"));
      if (module === "news" && !newsRoute.value) newsRoute.value = await loadRouteLocation(router.resolve("/news"));
      if (module === "work" && !workRoute.value) workRoute.value = await loadRouteLocation(router.resolve("/work"));
    }
  } catch {
    return;
  }
  // 载入期间主人可能已切走或自己分了屏，此时不再覆盖。
  if (splitLayout.value !== before || currentModule() !== current) return;
  splitLayout.value = root;
}

void router.isReady().then(() => {
  if (!splitLayout.value) return restoreLayout();
}).catch(() => {});

import { watch } from "vue";
import { isNavigationFailure, loadRouteLocation } from "vue-router";
import router from "@/router";
import { toast } from "@/components/ui/toast";
import { appMode, harnessRoute, isModuleAvailable, newsRoute, scienceRoute, workRoute, type AppMode } from "@/lib/appMode";
import { canvasOnPane, enterMode, keptHarnessRoute, keptNewsRoute, keptScienceRoute, modeLabel, modeOfPath } from "@/lib/modeRoute";
import { useWorkspaceStore } from "@/stores/workspace";
import {
  insertPane,
  isOnPane,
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

// 把 module 放到当前活动分区的 side 一侧。已在某个分区时只激活它；分区已满时提示。
export async function splitWith(module: PaneModule, side: PaneSide) {
  const target = currentModule();
  if (!target || target === module || !moduleAvailable(module)) return false;
  if (isOnPane(module)) return !isNavigationFailure(await enterMode(module));
  if (paneCount(splitLayout.value) >= maxPanes) {
    toast.warning(`最多同时分屏 ${maxPanes} 个模块`);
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
async function restoreLayout() {
  let root = savedLayout;
  if (!root) return;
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
  if (splitLayout.value || currentModule() !== current) return;
  splitLayout.value = root;
}

void router.isReady().then(restoreLayout).catch(() => {});

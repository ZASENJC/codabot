import { createRouter, createWebHashHistory, type RouteLocationNormalizedLoaded } from "vue-router";
import { isWeb } from "@/lib/host";
import { appMode, harnessAvailable, harnessRoute, lastModule, scienceAvailable, scienceRoute, workbenchAvailable, workRoute } from "@/lib/appMode";
import { isLocalDirectoryAuthorized } from "@/lib/localDirectory";
import { useWorkspaceStore } from "@/stores/workspace";
import { isMobile } from "@/lib/platform";

const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    {
      // 启动时回到本页上次的一级入口（目标入口不可用或首次启动时进入 Coda）。
      path: "/",
      redirect: () => {
        if (isMobile) return "/coda";
        if (appMode.value === "work" && workbenchAvailable.value) return "/home";
        if (appMode.value === "harness" && harnessAvailable.value) return "/harness";
        if (appMode.value === "science" && scienceAvailable.value) return "/science";
        return "/coda";
      },
    },
    {
      // Coda 页常驻在 App 中（首次进入时挂载），路由只决定显示哪个入口；线上 Web 显示连接电脑引导。
      path: "/coda",
      component: { render: () => null },
    },
    // Work 的首页与工作区都在工作台包里，只经 loadWorkbench() 加载；模块不可用时全局守卫回到 /coda。
    {
      path: "/home",
      component: () => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadHomePage()),
    },
    // Coda Harness 独立包（@coda/harness）只经 loadHarness() 加载；旧 /module/* 深链统一重定向到此。
    {
      path: "/harness",
      component: () => import("@/lib/harness").then(({ loadHarness }) => loadHarness()).then(harness => harness.loadHarnessPage()),
    },
    {
      path: "/module/:pathMatch(.*)*",
      redirect: to => ({ path: "/harness", query: to.query, hash: to.hash }),
    },
    // Coda for Science 独立包（@coda/science）只经 loadScience() 加载；仅桌面可用，不可用时回到 /coda。
    {
      path: "/science",
      component: () => import("@/lib/science").then(({ loadScience }) => loadScience()).then(science => science.loadSciencePage()),
    },
    {
      path: "/canvas",
      redirect: "/workspace",
    },
    {
      path: "/workspace",
      // 线上 Web：项目文件夹未授权（如刷新后）时回到首页，由用户点击项目重新授权。
      beforeEnter: async () => !isWeb || await isLocalDirectoryAuthorized(useWorkspaceStore().project?.directory) || { path: "/home", replace: true },
      component: () => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadWorkspacePage()),
    },
  ],
});

// 按模块可用性放行路由：手机端只有 Coda；Work 路由需 workbenchAvailable；Harness 路由需 harnessAvailable；Science 路由需 scienceAvailable；不可用时回到 /coda。
router.beforeEach(to => {
  if (to.path === "/") return;
  if (isMobile && to.path !== "/coda") return { path: "/coda", replace: true };
  if (to.path === "/harness" || to.path.startsWith("/module/")) {
    if (!harnessAvailable.value) return { path: "/coda", replace: true };
    useWorkspaceStore().setEditing(false);
    return;
  }
  if (to.path === "/science") {
    if (!scienceAvailable.value) return { path: "/coda", replace: true };
    useWorkspaceStore().setEditing(false);
    return;
  }
  if (to.path !== "/coda") {
    if (!workbenchAvailable.value) return { path: "/coda", replace: true };
    useWorkspaceStore().setEditing(to.path === "/workspace");
  }
});

router.afterEach((to, _from, failure) => {
  if (failure || to.path === "/") return;
  if (to.path === "/coda") {
    appMode.value = "bot";
    return;
  }
  if (to.path === "/harness") {
    appMode.value = "harness";
    lastModule.value = "harness";
    harnessRoute.value = to as RouteLocationNormalizedLoaded;
    return;
  }
  if (to.path === "/science") {
    appMode.value = "science";
    lastModule.value = "science";
    scienceRoute.value = to as RouteLocationNormalizedLoaded;
    return;
  }
  appMode.value = "work";
  lastModule.value = "work";
  workRoute.value = to as RouteLocationNormalizedLoaded;
});

export default router;

import { createRouter, createWebHashHistory, type RouteLocationNormalizedLoaded } from "vue-router";
import { appProduct } from "@/lib/appProduct";
import { isWeb } from "@/lib/host";
import { appMode, harnessAvailable, harnessRoute, lastModule, newsAvailable, newsRoute, scienceAvailable, scienceRoute, workbenchAvailable, workRoute } from "@/lib/appMode";
import { generalSettings } from "@/stores/settings";
import { useWorkspaceStore } from "@/stores/workspace";
import { isMobile } from "@/lib/platform";
import { forwardNavigation, forwardTarget, inWindow } from "@/lib/windowHandoff";

const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    {
      // 启动时回到本页上次的一级入口（独立 App 直接进入自身主路由；目标入口不可用或首次启动时进入 Coda）。
      path: "/",
      redirect: () => {
        if (appProduct === "work") return "/work";
        if (appProduct === "harness") return "/harness";
        if (appProduct === "science") return "/science";
        if (appProduct === "news") return "/news";
        if (isMobile || isWeb) return "/coda";
        // 上次停留的模块已在独立窗口里：主窗口回到 Coda。
        if (inWindow(appMode.value)) return "/coda";
        if (appMode.value === "work" && workbenchAvailable.value) return "/work";
        if (appMode.value === "harness" && harnessAvailable.value) return "/harness";
        if (appMode.value === "science" && scienceAvailable.value) return "/science";
        if (appMode.value === "news" && newsAvailable.value) return "/news";
        return "/coda";
      },
    },
    {
      // Coda 页常驻在 App 中（首次进入时挂载），路由只决定显示哪个入口；线上 Web 显示 Coda Cloud 与接力入口。
      path: "/coda",
      component: { render: () => null },
    },
    {
      path: "/remoteDesktop",
      redirect: to => (appProduct === "bot" ? { path: "/coda", query: { ...to.query, remoteDesktop: "1" } } : "/"),
    },
    // Work 的首页、画布工作台与协作空间都在工作台包里，只经 loadWorkbench() 加载；模块不可用时全局守卫回到 /coda。
    {
      path: "/work",
      component: () => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadHomePage()),
    },
    {
      path: "/home",
      redirect: "/work",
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
    // Coda News 独立包（@coda/news）只经 loadNews() 加载；仅桌面 Coda Bot 可用，不可用时回到 /coda。
    {
      path: "/news",
      component: () => import("@/lib/news").then(({ loadNews }) => loadNews()).then(news => news.loadNewsPage()),
    },
    {
      path: "/canvas",
      redirect: "/workbench",
    },
    {
      path: "/workbench",
      component: () => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadWorkbenchPage()),
    },
    {
      path: "/workspace/:id?",
      component: () => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadWorkspacePage()),
    },
  ],
});

const isCollabPath = (path: string) => path === "/workspace" || path.startsWith("/workspace/");

// 模块独立窗口（docs/moduleSplitDesign.md §2.6）：主窗口去已在独立窗口的模块、或独立窗口去别的模块时，转交目标窗口打开并带到前台，本窗口不动。
router.beforeEach(to => {
  const target = forwardTarget(to.path);
  if (!target) return;
  forwardNavigation(target, to.fullPath);
  return false;
});

// 按模块可用性放行路由：独立 App 只允许本产品路由；手机端与线上 Web 只有 Coda；Work 路由需 workbenchAvailable 且受画布/协作空间显示开关约束；Harness 路由需 harnessAvailable；Science 路由需 scienceAvailable。
router.beforeEach(to => {
  if (to.path === "/") return;
  if (appProduct === "work") {
    if (to.path === "/coda" || to.path === "/harness" || to.path === "/science" || to.path === "/news" || to.path.startsWith("/module/")) {
      return { path: "/work", replace: true };
    }
    if (to.path === "/workbench" && !generalSettings.value.workCanvasVisible) {
      return { path: "/work", replace: true };
    }
    if (isCollabPath(to.path) && !generalSettings.value.workCollabVisible) {
      return { path: "/work", replace: true };
    }
    useWorkspaceStore().setEditing(to.path === "/workbench");
    return;
  }
  if (appProduct === "harness") {
    if (to.path !== "/harness") return { path: "/harness", replace: true };
    useWorkspaceStore().setEditing(false);
    return;
  }
  if (appProduct === "science") {
    if (to.path !== "/science") return { path: "/science", replace: true };
    useWorkspaceStore().setEditing(false);
    return;
  }
  if (appProduct === "news") {
    if (to.path !== "/news") return { path: "/news", replace: true };
    useWorkspaceStore().setEditing(false);
    return;
  }
  if ((isMobile || isWeb) && to.path !== "/coda") return { path: "/coda", replace: true };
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
  if (to.path === "/news") {
    if (!newsAvailable.value) return { path: "/coda", replace: true };
    useWorkspaceStore().setEditing(false);
    return;
  }
  if (to.path !== "/coda") {
    if (!workbenchAvailable.value) return { path: "/coda", replace: true };
    if (to.path === "/workbench" && !generalSettings.value.workCanvasVisible) {
      return { path: "/work", replace: true };
    }
    if (isCollabPath(to.path) && !generalSettings.value.workCollabVisible) {
      return { path: "/work", replace: true };
    }
    useWorkspaceStore().setEditing(to.path === "/workbench");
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
  if (to.path === "/news") {
    appMode.value = "news";
    lastModule.value = "news";
    newsRoute.value = to as RouteLocationNormalizedLoaded;
    return;
  }
  appMode.value = "work";
  lastModule.value = "work";
  workRoute.value = to as RouteLocationNormalizedLoaded;
});

export default router;

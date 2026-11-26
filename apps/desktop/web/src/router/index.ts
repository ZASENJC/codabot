import { createRouter, createWebHashHistory, type RouteLocationNormalizedLoaded } from "vue-router";
import { hostCapabilities, isWeb } from "@/lib/host";
import { appMode, modeChosen, workbenchAvailable, workRoute } from "@/lib/appMode";
import { isLocalDirectoryAuthorized } from "@/lib/localDirectory";
import { useWorkspaceStore } from "@/stores/workspace";
import { isMobile } from "@/lib/platform";
const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    {
      // 启动时回到上次的模式；还没选过模式时进入首页，由分屏选择。
      path: "/",
      redirect: () => isMobile || !workbenchAvailable.value || modeChosen.value && appMode.value === "bot" ? "/coda" : "/home",
    },
    {
      // Coda 页常驻在 App 中（首次进入时挂载），路由只决定显示哪个模式；线上 Web 显示连接电脑引导。
      path: "/coda",
      component: { render: () => null },
    },
    // Work 的首页、独立模块页与工作区都在工作台包里，只经 loadWorkbench() 加载；工作台不可用时下方的全局守卫只放行 /coda。
    {
      path: "/home",
      component: () => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadHomePage()),
    },
    {
      path: "/module/piCodingAgent",
      redirect: to => ({ path: "/module/builtinHarness", query: to.query, hash: to.hash }),
    },
    {
      path: "/module/:name?",
      beforeEnter: to => hostCapabilities.modules
        || (hostCapabilities.agent && to.params.name === "builtinHarness")
        || { path: "/home", replace: true },
      component: () => import("@/lib/workbench").then(({ loadWorkbench }) => loadWorkbench()).then(workbench => workbench.loadModulePage()),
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
// 在 Coda 时工作台可能留在后台，编辑状态保持不变。手机与关闭工作台时只有 Coda。
router.beforeEach(to => {
  if ((isMobile || !workbenchAvailable.value) && to.path !== "/coda") return { path: "/coda", replace: true };
  if (to.path !== "/coda") useWorkspaceStore().setEditing(to.path === "/workspace");
});
router.afterEach((to, _from, failure) => {
  if (failure || to.path === "/") return;
  appMode.value = to.path === "/coda" ? "bot" : "harness";
  if (to.path !== "/coda") workRoute.value = to as RouteLocationNormalizedLoaded;
});
export default router;

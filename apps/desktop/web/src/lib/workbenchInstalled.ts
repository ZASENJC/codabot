import { loadInstalledModuleBundle } from "@/lib/moduleBundleInstalled";
import { workbenchInstalled, workbenchState } from "@/lib/workbenchState";

// 桌面客户端构建中替换 workbenchSource.ts：工作台不随安装包，从本机安装目录加载服务端已验签的脚本与样式。
// 工作台要与本页共用的模块经 window.codaWorkbenchHost 提供，名单与 packages/workbench/vite.config.ts 的 sharedModules 一致。
type WorkbenchModule = typeof import("@coda/workbench");
let loading: Promise<WorkbenchModule> | undefined;

export function loadWorkbenchModule(): Promise<WorkbenchModule> {
  return loading ??= (async () => {
    const revision = workbenchState.value?.revision;
    if (!workbenchInstalled.value || !revision) throw new Error("工作台尚未下载或与当前版本不一致，请在「设置 → 模块」下载");
    const query = `revision=${encodeURIComponent(revision)}`;
    return loadInstalledModuleBundle<WorkbenchModule>({
      cssHref: `/api/workbench/files?name=workbench.css&${query}`,
      jsHref: `/api/workbench/files?name=workbench.js&${query}`,
      globalKey: "codaWorkbench",
      errorMessage: "工作台加载失败，请在「设置 → 模块」重新下载",
      validate: mod => Boolean(mod?.installWorkbench),
    });
  })().catch(error => {
    loading = undefined;
    throw error;
  });
}

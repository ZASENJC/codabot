import { loadInstalledModuleBundle } from "@/lib/moduleBundleInstalled";
import { scienceBundleInstalled, scienceState } from "@/lib/scienceState";

// 桌面客户端构建中替换 scienceSource.ts：Science 不随安装包，从本机安装目录加载服务端已验签的脚本与样式。
type ScienceModule = typeof import("@coda/science");
let loading: Promise<ScienceModule> | undefined;

export function loadScienceModule(): Promise<ScienceModule> {
  return loading ??= (async () => {
    const revision = scienceState.value?.revision;
    if (!scienceBundleInstalled.value || !revision) throw new Error("Coda for Science 尚未下载或与当前版本不一致，请在「设置 → 模块」下载");
    const query = `revision=${encodeURIComponent(revision)}`;
    return loadInstalledModuleBundle<ScienceModule>({
      cssHref: `/api/science/files?name=science.css&${query}`,
      jsHref: `/api/science/files?name=science.js&${query}`,
      globalKey: "codaScience",
      errorMessage: "Coda for Science 加载失败，请在「设置 → 模块」重新下载",
      validate: mod => typeof mod?.installScience === "function",
    });
  })().catch(error => {
    loading = undefined;
    throw error;
  });
}

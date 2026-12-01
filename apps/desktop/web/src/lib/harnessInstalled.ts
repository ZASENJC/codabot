import { loadInstalledModuleBundle } from "@/lib/moduleBundleInstalled";
import { harnessBundleInstalled, harnessState } from "@/lib/harnessState";

// 桌面客户端构建中替换 harnessSource.ts：Harness 不随安装包，从本机安装目录加载服务端已验签的脚本与样式。
type HarnessModule = typeof import("@coda/harness");
let loading: Promise<HarnessModule> | undefined;

export function loadHarnessModule(): Promise<HarnessModule> {
  return loading ??= (async () => {
    const revision = harnessState.value?.revision;
    if (!harnessBundleInstalled.value || !revision) throw new Error("Harness 尚未下载或与当前版本不一致，请在「设置 → 模块」下载");
    const query = `revision=${encodeURIComponent(revision)}`;
    return loadInstalledModuleBundle<HarnessModule>({
      cssHref: `/api/harness/files?name=harness.css&${query}`,
      jsHref: `/api/harness/files?name=harness.js&${query}`,
      globalKey: "codaHarness",
      errorMessage: "Harness 加载失败，请在「设置 → 模块」重新下载",
      validate: mod => Boolean(mod?.installHarness),
    });
  })().catch(error => {
    loading = undefined;
    throw error;
  });
}

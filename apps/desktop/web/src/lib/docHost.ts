import axios from "axios";
import type { DocHost, DocTiptapModules } from "@coda/doc-editors";
import { toast } from "@/components/ui/toast";
import { isWeb } from "@/lib/host";
import { isMobile, isRemoteConnection } from "@/lib/platform";
import { clientId } from "@/lib/projectLease";
import { keyboardOpen, narrowScreen, touchInput } from "@/lib/viewport";
import { loadDocEditorsModule, loadDocViewerModule } from "@/lib/docEditorsSource";
import { useWorkspaceStore } from "@/stores/workspace";

type TiptapLoader = () => Promise<DocTiptapModules>;

let tiptapLoader: TiptapLoader | undefined;
let installedModule: Promise<Awaited<ReturnType<typeof loadDocEditorsModule>>> | undefined;

/** 由 Work 或 Science 在各自加载时登记 TipTap 供应函数，避免依赖 `@coda/workbench` 的全局 `codaTiptapHost`。 */
export function registerDocTiptapLoader(loader: TiptapLoader): void {
  tiptapLoader = loader;
}

async function openExternally(path: string, directory?: string): Promise<void> {
  if (isWeb) throw new Error("浏览器无法直接调用系统应用打开文件，请在本地文件夹中查看。");
  if (isRemoteConnection) throw new Error("远程项目文件无法在本机直接打开，请下载或导出后查看。");
  if (isMobile) throw new Error("移动端暂不支持直接用外部应用打开项目文件。");
  const dir = directory || useWorkspaceStore().project?.directory || "";
  if (!dir) throw new Error("当前未关联工作区目录，无法调用系统默认应用打开文件。");
  await axios.post(
    "/api/workspaces/files/open",
    { directory: dir, path },
    { headers: { "x-coda-workspace": "1" } },
  );
}

function notify(message: string, tone: "info" | "warning" | "danger" = "info"): void {
  if (tone === "danger") {
    toast.error(message);
  } else if (tone === "warning") {
    toast.warning(message);
  } else {
    toast.info(message);
  }
}

/** 懒加载 `@coda/doc-editors` 并注入唯一宿主 `DocHost`（仅桌面端可用）。 */
export function ensureDocEditors() {
  return (installedModule ??= loadDocEditorsModule()
    .then(mod => {
      if (!mod.hasDocHost()) {
        const transport = mod.createHttpDocTransport({
          getLeaseClientId: () => {
            try {
              return clientId();
            } catch {
              return undefined;
            }
          },
        });
        const host: DocHost = {
          transport,
          viewport: { narrowScreen, touchInput, keyboardOpen },
          loadTiptap: async () => {
            if (!tiptapLoader) {
              throw new Error("TipTap 编辑器模块尚未就绪，请先启用 Work 或 Science 模块");
            }
            return tiptapLoader();
          },
          openExternally,
          notify,
        };
        mod.installDocHost(host);
      }
      return mod;
    })
    .catch(error => {
      installedModule = undefined;
      throw error;
    }));
}

/** 懒加载宿主自带的只读文档查看器子入口 `@coda/doc-editors/viewer`。 */
export async function loadDocViewer() {
  await ensureDocEditors();
  return loadDocViewerModule();
}

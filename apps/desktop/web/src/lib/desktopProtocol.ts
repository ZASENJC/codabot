import { clientApi } from "@coda/contracts/clientApi";
import type { ClientLoginProgress } from "@coda/contracts/clientPolicy";
import axios from "axios";
import { t, translate } from "@coda/i18n/vue";
import { h } from "vue";
import type { AccountLoginRequest, PluginInstallRequest, PluginInstallType } from "@coda/contracts/desktop";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { selectSite } from "./cloudClient";

declare global {
  interface WindowEventMap {
    "coda:install-plugin": CustomEvent<PluginInstallRequest>;
    "coda:plugin-installed": CustomEvent<{ type: PluginInstallType; name: string }>;
    "coda:account-login": CustomEvent<AccountLoginRequest>;
  }
}

export function registerDesktopProtocol() {
  const labels = { node: "节点", ext: "文件扩展", tool: "工具", skill: "技能", agent: "Agent" };
  const pending = new Set<string>();
  let queue = Promise.resolve();
  let loginGeneration = 0;
  let disposed = false;

  const handleInstall = (event: WindowEventMap["coda:install-plugin"]) => {
    const request = event.detail;
    if (!request || !Object.hasOwn(labels, request.type) || typeof request.url !== "string" || typeof request.fileName !== "string") return;
    const key = `${request.type}:${request.url}`;
    if (pending.has(key)) return;
    if (pending.size >= 20) {
      toast.warning("待确认的安装请求过多，请稍后重试");
      return;
    }
    pending.add(key);
    queue = queue.then(() => confirmInstall(request)).catch(error => {
      toast.error(error instanceof Error ? error.message : "安装插件失败");
    }).finally(() => pending.delete(key));
  };
  const handleLogin = (event: WindowEventMap["coda:account-login"]) => {
    const request = event.detail;
    if (!request || !["coda", "siteA", "siteB"].includes(request.siteId) || typeof request.id !== "string") return;
    queueMicrotask(() => {
      if (disposed) return;
      const generation = ++loginGeneration;
      if (event.defaultPrevented) return;
      void completeLogin(request, generation).catch(error => {
        if (generation === loginGeneration) toast.error(error instanceof Error ? error.message : "账号操作未完成");
      });
    });
  };
  window.addEventListener("coda:install-plugin", handleInstall);
  window.addEventListener("coda:account-login", handleLogin);

  async function completeLogin(request: AccountLoginRequest, generation: number) {
    // 设置面板未挂载时接续协议回调，不阻塞独立的插件安装队列。
    while (generation === loginGeneration) {
      const { data } = await axios.post<{ code: number; data: ClientLoginProgress & { tenant?: string }; message?: string }>(
        clientApi.desktopAccountPoll.path, { siteId: request.siteId }, {
          headers: { "x-coda-desktop": "1", "x-coda-workspace": "1" },
          timeout: 30000,
        },
      );
      if (generation !== loginGeneration) return;
      if (data?.code !== 200) throw new Error(data?.message || "账号请求未完成");
      const { state, tenant, message } = data.data;
      if (state === "authenticated") {
        if (tenant === "coda" || tenant === "siteA" || tenant === "siteB") selectSite(tenant);
        window.dispatchEvent(new CustomEvent("coda:account-authenticated", { detail: { signedIn: true } }));
        return;
      }
      if (state !== "pending") throw new Error(message || (state === "denied" ? "已拒绝登录" : "登录请求已失效，请重新发起"));
      await new Promise(resolve => setTimeout(resolve, 2000));
    }
  }

  async function confirmInstall(request: PluginInstallRequest) {
    const confirmed = await confirmDialog.confirm(
      h("div", { style: { overflowWrap: "anywhere" } }, [
        h("p", `${labels[request.type]}：${request.fileName}`),
        h("p", { style: { maxHeight: "120px", overflow: "auto", fontSize: "12px", color: "var(--uiTextSecondary)" } }, request.url),
        h("p", translate("插件可能执行代码并访问本地文件，请仅安装信任来源的插件。")),
      ]),
      "安装插件",
      { confirmButtonText: "确认安装", cancelButtonText: "取消", closeOnClickModal: false },
    ).then(() => true, () => false);
    if (!confirmed) return;

    const loading = toast({ message: "正在安装插件…", duration: 0 });
    try {
      const { data } = await axios.post("/api/desktop/plugins/install", { type: request.type, url: request.url }, {
        headers: { "x-coda-desktop": "1" },
        timeout: 60000,
      });
      if (data?.code !== 200) throw new Error(typeof data?.message === "string" && data.message.trim() ? data.message : "安装接口返回了无效响应，请重启或更新 Coda Bot 后重试");
      if (typeof data.data?.name !== "string" || !data.data.name.trim()) throw new Error("安装接口未返回有效的插件名称，请先检查插件列表，再重试");
      window.dispatchEvent(new CustomEvent("coda:plugin-installed", { detail: { type: request.type, name: data.data.name } }));
      if (request.type === "ext") window.dispatchEvent(new CustomEvent("coda:ext-updated", { detail: { name: data.data.name } }));
      toast({ type: "success", message: `${labels[request.type]}已安装` });
    } catch (error) {
      let message = error instanceof Error ? error.message : translate("安装失败，请稍后重试");
      if (axios.isAxiosError(error)) {
        const response = error.response;
        const data = response?.data;
        if (typeof data?.message === "string" && data.message.trim()) {
          message = data.message;
          if (Array.isArray(data.data) && data.data.every((item: unknown) => typeof item === "string")) message += `：${data.data.join("；")}`;
        } else if (error.code === "ECONNABORTED" || error.code === "ETIMEDOUT") {
          message = translate("安装请求等待超时，请先查看插件是否已安装，再重试");
        } else if (!response) {
          message = translate("无法连接 Coda Bot 本机服务，请确认应用正常运行后重试");
        } else {
          message = t`安装接口返回异常（HTTP ${response.status}），请重启或更新 Coda Bot 后重试`;
        }
      }
      toast({ type: "error", message: `${labels[request.type]}“${request.fileName}”安装失败：${message}`, duration: 10000, showClose: true });
    } finally {
      loading.close();
    }
  }
  return () => {
    disposed = true;
    loginGeneration++;
    window.removeEventListener("coda:install-plugin", handleInstall);
    window.removeEventListener("coda:account-login", handleLogin);
  };
}

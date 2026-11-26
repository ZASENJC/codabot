import axios from "axios";
import { toast } from "@/components/ui/toast";
import { isMobile, isDesktop } from "./platform";

// 源码开发仍使用 WebView 的下载能力。
const nativeDesktopSave = isDesktop && !import.meta.env.DEV;

declare global {
  interface WindowEventMap {
    "coda:mobile-save": CustomEvent<{ requestId: string; saved: boolean; error?: string }>;
  }
}

export default async function saveFile(content: Blob | (() => Promise<Blob>), fileName: string): Promise<boolean> {
  if (isMobile) {
    const blob = typeof content === "function" ? await content() : content;
    const { data } = await axios.post<{ url: string }>("/api/mobile/exports", blob, {
      params: { fileName }, headers: { "Content-Type": "application/octet-stream" },
    });
    if (typeof data?.url !== "string" || !/^\/api\/mobile\/exports\/[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(data.url)) {
      throw new Error("导出接口返回了无效的文件地址");
    }
    const requestId = crypto.randomUUID();
    const target = new URL("coda://save");
    target.search = new URLSearchParams({ requestId, url: new URL(data.url, window.location.origin).href, fileName }).toString();
    return new Promise<boolean>((resolve, reject) => {
      const handleSaved = (event: WindowEventMap["coda:mobile-save"]) => {
        const detail = event.detail;
        if (detail?.requestId !== requestId) return;
        window.removeEventListener("coda:mobile-save", handleSaved);
        if (detail.error) reject(new Error(detail.error));
        else if (typeof detail.saved !== "boolean") reject(new Error("保存文件返回了无效结果"));
        else resolve(detail.saved);
      };
      window.addEventListener("coda:mobile-save", handleSaved);
      window.location.href = target.href;
    });
  }
  if (nativeDesktopSave) {
    const { data: selectData } = await axios.post<{ code: number; data: { token: string | null }; message?: string }>(
      "/api/desktop/selectSaveFile",
      { fileName },
      { headers: { "x-coda-desktop": "1" } },
    );
    if (selectData.code !== 200) throw new Error(selectData.message || "选择保存位置失败");
    const token = selectData.data?.token;
    if (!token) return false;
    const blob = typeof content === "function" ? await content() : content;
    const { data } = await axios.post<{ code: number; data: { saved: boolean }; message?: string }>("/api/desktop/saveFile", blob, {
      params: { token },
      headers: { "Content-Type": "application/octet-stream", "x-coda-desktop": "1" },
    });
    if (data.code !== 200 || typeof data.data?.saved !== "boolean") throw new Error(data.message || "保存文件失败");
    return data.data.saved;
  }
  const blob = typeof content === "function" ? await content() : content;
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = fileName;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
  return true;
}

export function registerDownloads() {
  const pending = new WeakSet<HTMLAnchorElement>();
  function handleDownload(event: MouseEvent) {
    const link = event.composedPath().find(element => element instanceof HTMLAnchorElement && element.hasAttribute("download")) as HTMLAnchorElement | undefined;
    if (!link?.href || event.button !== 0) return;
    const url = new URL(link.href);
    if (url.origin !== window.location.origin || !["blob:", "http:", "https:"].includes(url.protocol)) return;
    event.preventDefault();
    if (pending.has(link) || link.getAttribute("aria-disabled") === "true") return;
    pending.add(link);
    link.dispatchEvent(new CustomEvent("downloadstate", { detail: true }));
    // Blob URL 可能在 click 返回后立即释放；fetch 立即读取，避免 Axios 异步拦截器延后发起请求。
    const fileName = link.download || "download";
    const download = url.protocol === "blob:"
      ? fetch(url.href).then(response => {
        if (!response.ok) throw new Error("读取下载内容失败");
        return response.blob();
      }).then(blob => saveFile(blob, fileName))
      : saveFile(() => axios.get<Blob>(url.href, { responseType: "blob" }).then(({ data }) => data), fileName);
    void download.catch(error => {
      toast.error(axios.isAxiosError<{ message?: string }>(error) ? error.response?.data?.message || error.message : error instanceof Error ? error.message : "保存文件失败");
    }).finally(() => {
      pending.delete(link);
      link.dispatchEvent(new CustomEvent("downloadstate", { detail: false }));
    });
  }
  if (nativeDesktopSave || isMobile) document.addEventListener("click", handleDownload, true);
  return () => document.removeEventListener("click", handleDownload, true);
}

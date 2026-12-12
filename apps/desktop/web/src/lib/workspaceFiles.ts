import axios from "axios";
import { mentionAssetType } from "@coda/contracts/agent/mentionSources";
import { isMobile, isRemoteConnection } from "./platform";
import { isWeb } from "./host";
import { toValue, type MaybeRefOrGetter } from "vue";
import { useWorkspaceStore } from "@/stores/workspace";
import { registerApiLanguage } from "@/lib/i18n";
import { clientId, confirmLeaseAfterRejection } from "@/lib/projectLease";
import type { WorkbenchLibraryItem } from "@coda/workbench";

// 按扩展名判断能否用 workspaceMedia 预览。
export function isMediaFile(path: string) {
  return ["IMAGE", "VIDEO", "AUDIO"].includes(mentionAssetType(path).dataType);
}

type WorkspaceEntry = { name: string; path: string; type: "file" | "directory" };
export type TextSnapshot = { text: string; revision: string; encoding: "utf-8" | "utf-8-bom" | "utf-16le" | "utf-16be" };
const client = axios.create({ baseURL: "/api/workspaces/files", headers: { "x-coda-workspace": "1", "x-coda-lease": clientId() } });
registerApiLanguage(client);
client.interceptors.response.use(undefined, async error => {
  if (axios.isAxiosError(error) && !axios.isCancel(error)) {
    const response = error.response;
    const body = response?.data;
    if (response && (body instanceof Blob && body.size <= 64 * 1024 || body instanceof ArrayBuffer && body.byteLength <= 64 * 1024)) {
      try {
        const data = JSON.parse(body instanceof Blob ? await body.text() : new TextDecoder().decode(body));
        if (data && typeof data === "object" && !Array.isArray(data)) response.data = data;
      } catch {}
    }
    const message = response?.data?.message;
    error.message = typeof message === "string" && message.trim()
      ? message
      : response ? `文件请求失败（HTTP ${response.status}）` : "文件请求连接失败，请检查本机服务或设备连接";
  }
  confirmLeaseAfterRejection(error);
  throw error;
});
const fileUrls = new Map<string, { directory: string; path: string; url: Promise<string>; users: number }>();

function cachePath(path: string) {
  return path.replaceAll("\\", "/").split("/").filter(part => part && part !== ".").join("/").toLowerCase();
}

function invalidateUrls(directory: string, path: string) {
  // ACT: 仅失效时保守合并路径写法；实际读取仍交服务端校验，区分大小写的文件最多多读一次。
  directory = cachePath(directory);
  path = cachePath(path);
  for (const [key, entry] of fileUrls) {
    const entryPath = cachePath(entry.path);
    if (cachePath(entry.directory) === directory && (entryPath === path || entryPath.startsWith(`${path}/`))) fileUrls.delete(key);
  }
}

export default function useWorkspaceFiles(directory?: MaybeRefOrGetter<string | undefined>) {
  const workspace = directory === undefined ? useWorkspaceStore() : undefined;
  function getDirectory() {
    const path = directory === undefined ? workspace?.project?.directory : toValue(directory);
    if (!path) throw new Error("请先选择工作目录");
    return path;
  }

  async function list(path = "", signal?: AbortSignal) {
    const { data } = await client.get<{ data: { directory: string; empty: boolean; entries: WorkspaceEntry[] } }>("/list", { params: { directory: getDirectory(), path }, signal });
    return data.data;
  }

  // 只读取文件大小与修改时间，不把内容载入页面内存；缺失时抛出 404，调用方据此判断本地副本是否存在。
  async function stat(path: string, signal?: AbortSignal) {
    const { headers } = await client.head("/read", { params: { directory: getDirectory(), path }, signal });
    const size = Number(headers["content-length"]);
    if (!Number.isSafeInteger(size) || size < 0) throw new Error("无法读取本地文件大小");
    const lastModified = typeof headers["last-modified"] === "string" ? Date.parse(headers["last-modified"]) : Number.NaN;
    return Number.isFinite(lastModified) ? { size, modifiedAt: lastModified } : { size };
  }

  async function read(path: string) {
    const { data } = await client.get<ArrayBuffer>("/read", { params: { directory: getDirectory(), path }, responseType: "arraybuffer" });
    return data;
  }

  async function importImage(url: string) {
    const { data } = await client.post<{ data: { path: string; mimeType: string } }>("/importImage", { directory: getDirectory(), url });
    return data.data;
  }

  // 系统拖放的本机文件由本机服务直接复制进工程，大文件不经页面内存。
  async function importLocal(source: string, target: string) {
    const directory = getDirectory();
    const { data } = await client.post<{ data: { path: string; size: number } }>("/importLocal", { directory, source, target });
    invalidateUrls(directory, data.data.path);
    return data.data;
  }

  async function cloneProject(project: { url: string; name: string }, signal?: AbortSignal) {
    const { data } = await client.post<{ data: { directory: string } }>("/clone", { directory: getDirectory(), ...project }, { baseURL: "/api/workspaces", signal });
    return data.data;
  }

  function acquireUrl(path: string, mimeType?: string) {
    const directory = getDirectory();
    const key = JSON.stringify([directory, path, mimeType]);
    let entry = fileUrls.get(key);
    if (!entry) {
      const url = client.get<Blob>("/read", { params: { directory, path }, responseType: "blob" })
        .then(({ data }) => URL.createObjectURL(mimeType ? new Blob([data], { type: mimeType }) : data));
      entry = { directory, path, url, users: 0 };
      fileUrls.set(key, entry);
      const current = entry;
      void url.catch(() => { if (fileUrls.get(key) === current) fileUrls.delete(key); });
    }
    const current = entry;
    current.users++;
    let released = false;
    return {
      url: current.url,
      release() {
        if (released) return;
        released = true;
        if (--current.users) return;
        if (fileUrls.get(key) === current) fileUrls.delete(key);
        // 等待中的读取也要在最后一个使用者离开后释放，不撤销其他节点仍使用的 URL。
        void current.url.then(url => URL.revokeObjectURL(url), () => {});
      },
    };
  }

  async function readText(path: string, maxBytes?: number, signal?: AbortSignal) {
    if (maxBytes !== undefined && (!Number.isSafeInteger(maxBytes) || maxBytes < 1)) throw new Error("读取字节数必须为正整数");
    try {
      const { data } = await client.get<string>("/read", {
        params: { directory: getDirectory(), path }, responseType: "text", transformResponse: [], signal,
        headers: maxBytes === undefined ? undefined : { Range: `bytes=0-${maxBytes - 1}` },
      });
      return data;
    } catch (error) {
      if (maxBytes !== undefined && axios.isAxiosError(error) && error.response?.status === 416 && error.response.headers["content-range"] === "bytes */0") return "";
      throw error;
    }
  }

  async function readJson<T = unknown>(path: string, signal?: AbortSignal): Promise<T> {
    const text = await readText(path, undefined, signal);
    signal?.throwIfAborted();
    return JSON.parse(text);
  }

  async function readTextSnapshot(path: string, options?: { maxBytes?: number; signal?: AbortSignal }): Promise<TextSnapshot> {
    if (options?.maxBytes !== undefined && (!Number.isSafeInteger(options.maxBytes) || options.maxBytes < 1)) throw new Error("读取字节数必须为正整数");
    const { data } = await client.get<{ data: TextSnapshot }>("/read", {
      params: { directory: getDirectory(), path, snapshot: true, maxBytes: options?.maxBytes }, signal: options?.signal,
    });
    return data.data;
  }

  async function writeTextSnapshot(path: string, text: string, snapshot: Pick<TextSnapshot, "revision" | "encoding">) {
    const directory = getDirectory();
    const { data } = await client.put<{ data: { revision: string } }>("/write", text, {
      params: { directory, path, expectedRevision: snapshot.revision, encoding: snapshot.encoding },
      headers: { "Content-Type": "application/octet-stream" },
    });
    invalidateUrls(directory, path);
    return data.data.revision;
  }

  async function write(path: string, content: string | Blob | ArrayBuffer, exclusive = false, signal?: AbortSignal) {
    const directory = getDirectory();
    await client.put("/write", content, { params: { directory, path, exclusive }, signal, headers: { "Content-Type": "application/octet-stream" } });
    invalidateUrls(directory, path);
  }

  async function writeAudioResult(path: string, content: Blob) {
    if (!content.size || content.size > 128 * 1024 * 1024) throw new Error("音频结果不能为空且不能超过 128 MiB");
    const directory = getDirectory();
    await client.put("/write", content, { params: { directory, path, exclusive: true, purpose: "audioResult" }, headers: { "Content-Type": "application/octet-stream" } });
    invalidateUrls(directory, path);
  }

  function writeJson(path: string, data: unknown, exclusive = false) {
    return write(path, `${JSON.stringify(data, null, 2)}\n`, exclusive);
  }

  async function rename(path: string, target: string) {
    const directory = getDirectory();
    await client.post("/rename", { directory, path, target });
    invalidateUrls(directory, path);
    invalidateUrls(directory, target);
  }

  async function copy(path: string, target: string) {
    const directory = getDirectory();
    await client.post("/copy", { directory, path, target });
    invalidateUrls(directory, target);
  }

  async function reveal(path: string) {
    if (isWeb) throw new Error("浏览器无法在文件管理器中定位文件，请在本地文件夹中查看。");
    if (isRemoteConnection) throw new Error("远程项目文件无法在本机文件管理器中定位，请下载或导出后查看。");
    if (isMobile) throw new Error("移动端暂不支持在文件管理器中定位项目文件，请使用下载或导出保存文件。");
    await client.post("/reveal", { directory: getDirectory(), path });
  }

  async function openFile(path: string) {
    if (isWeb) throw new Error("浏览器无法直接调用系统应用打开文件，请在本地文件夹中查看。");
    if (isRemoteConnection) throw new Error("远程项目文件无法在本机直接打开，请下载或导出后查看。");
    if (isMobile) throw new Error("移动端暂不支持直接用外部应用打开项目文件。");
    await client.post("/open", { directory: getDirectory(), path });
  }

  async function remove(path: string, recursive = false) {
    const directory = getDirectory();
    await client.delete("/remove", { data: { directory, path, recursive } });
    invalidateUrls(directory, path);
  }

  async function mkdir(path: string, recursive = false) {
    await client.post("/mkdir", { directory: getDirectory(), path, ...(recursive ? { recursive: true } : {}) });
  }

  // 工作台「库」：工程 assets 下的媒体文件就是库本身，显示名与导入原名记在工程的 .coda/library.json。
  async function listLibrary(signal?: AbortSignal) {
    const { data } = await client.get<{ data: { items: WorkbenchLibraryItem[]; truncated: boolean } }>("/library/list", { params: { directory: getDirectory() }, signal });
    return data.data;
  }

  async function renameLibraryItem(path: string, name: string) {
    const { data } = await client.post<{ data: { path: string; name: string } }>("/library/rename", { directory: getDirectory(), path, name });
    return data.data;
  }

  async function recordLibraryImports(items: { path: string; originalName: string }[]) {
    if (!items.length) return;
    await client.post("/library/record", { directory: getDirectory(), items });
  }

  async function exportLibraryItems(paths: string[], target: string) {
    if (isWeb || isRemoteConnection || isMobile) throw new Error("只能在本机桌面端导出到文件夹，请改用下载保存。");
    const { data } = await client.post<{ data: { folder: string; exported: { path: string; file: string }[]; failed: { path: string; message: string }[] } }>("/library/export", { directory: getDirectory(), paths, target });
    return data.data;
  }

  // ACT: 当前目录逐次读取；跨 await 或防抖的操作传入目录字符串，固定本次目标。
  return { list, stat, read, importImage, importLocal, cloneProject, acquireUrl, readText, readJson, readTextSnapshot, writeTextSnapshot, write, writeAudioResult, writeJson, rename, copy, reveal, openFile, remove, mkdir, listLibrary, renameLibraryItem, recordLibraryImports, exportLibraryItems };
}

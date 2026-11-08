import { decodeTextFile, getTextMimeType } from "@coda/contracts/documentFormats";
import useWorkspaceFiles from "./workspaceFiles";
import { assetExtension, assetPath, readManifest, writeManifest, type ManifestAsset } from "./projectManifest";
import { localDirectoryName } from "./localDirectory";

// 线上 Web 的生成中继：工程文件在浏览器本地文件夹，服务端读不到。
// 提交前把本地参考素材上传到 R2 中继（/api/cloud/assets/upload），请求里的路径换成中继素材 ID、目录换成工程 ID；
// 任务完成后从中继下载结果写进本地 assets/generated/<assetId>.<ext> 并登记清单，再把结果路径改回本地路径。
// 中继对象由服务端保留 24 小时后清理，本地文件才是唯一副本。

type Reference = { path: string; mimeType: string };
type TextReference = { dataType: "STRING"; value: string } | { dataType: "IMAGE" | "VIDEO" | "FILE"; value: { url: string; mimeType: string } };
type Body = Record<string, unknown> & { directory?: unknown };
type ResultItem = { path: string; mimeType: string; mediaType: string } & Record<string, unknown>;
type Envelope<T> = { code: number; data: T; message?: string };
type Send = (input: string, init?: RequestInit) => Promise<Response>;

const referenceKeys = ["images", "videos", "audios", "mask", "firstFrame", "lastFrame"] as const;
const projects = new Map<string, Promise<{ projectId: string; name: string }>>();
const ensured = new Map<string, Promise<void>>();
const materialized = new Map<string, Promise<string>>();
const maxTextReference = 1000000;
// 服务端同时上传数限制为每用户 3 个、进程内 3 个，客户端排队保持最多 3 个并发上传。
const maxConcurrentUploads = 3;
let activeUploads = 0;
const uploadWaiters: (() => void)[] = [];

async function withUploadLimit<T>(run: () => Promise<T>): Promise<T> {
  if (activeUploads >= maxConcurrentUploads) {
    await new Promise<void>(resolve => uploadWaiters.push(resolve));
  }
  activeUploads++;
  try {
    return await run();
  } finally {
    activeUploads--;
    uploadWaiters.shift()?.();
  }
}

function isLocalDirectory(value: unknown): value is string {
  return typeof value === "string" && value.startsWith("local:");
}

function projectOf(directory: string) {
  let project = projects.get(directory);
  if (!project) {
    project = (async () => {
      const manifest = await readManifest(useWorkspaceFiles(directory));
      if (!manifest) throw new Error("项目清单缺失，不能进行联网生产");
      return { projectId: manifest.projectId, name: await localDirectoryName(directory) };
    })();
    projects.set(directory, project);
    void project.catch(() => projects.delete(directory));
  }
  return project;
}

async function readEnvelope<T>(response: Response, fallback: string) {
  const result = await response.json().catch(() => null) as Envelope<T> | null;
  if (!response.ok || !result || (result.code !== 200 && result.code !== 201)) {
    throw Object.assign(new Error(result?.message || fallback), { status: response.status });
  }
  return result.data;
}

// 中继素材按工程归属：首次生成时在服务端登记同一 projectId，之后只读取。
function ensureRemoteProject(send: Send, projectId: string, name: string) {
  let pending = ensured.get(projectId);
  if (!pending) {
    pending = (async () => {
      const found = await send(`/api/cloud/projects/get?${new URLSearchParams({ projectId })}`);
      if (found.ok) return void await found.body?.cancel();
      if (found.status !== 404) return void await readEnvelope(found, "读取工程登记失败");
      await found.body?.cancel();
      await readEnvelope(await send("/api/cloud/projects/create", {
        method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id: projectId, name: name.slice(0, 100) || "未命名项目" }),
      }), "登记工程失败");
    })();
    ensured.set(projectId, pending);
    void pending.catch(() => ensured.delete(projectId));
  }
  return pending;
}

// 由任务标识与素材位置派生的上传标识：同一任务重试时服务端幂等返回同一中继素材，请求摘要保持不变。
async function clientRef(...parts: string[]) {
  const bytes = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(parts.join("\n")))).slice(0, 16);
  bytes[6] = (bytes[6]! & 15) | 0x80;
  bytes[8] = (bytes[8]! & 63) | 0x80;
  const hex = [...bytes].map(byte => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

async function uploadReference(send: Send, directory: string, projectId: string, reference: Reference, ref: string) {
  return withUploadLimit(async () => {
    const bytes = await useWorkspaceFiles(directory).read(reference.path);
    const name = reference.path.split("/").at(-1) || "reference";
    const query = new URLSearchParams({ projectId, name, mimeType: reference.mimeType, kind: "input", clientRef: ref });
    const asset = await readEnvelope<{ id: string }>(await send(`/api/cloud/assets/upload?${query}`, {
      method: "PUT", headers: { "Content-Type": "application/octet-stream" }, body: new Blob([bytes], { type: reference.mimeType }),
    }), "参考素材上传失败");
    return asset.id;
  });
}

async function relayReferences(send: Send, directory: string, projectId: string, taskId: string, body: Body) {
  const next: Body = { ...body };
  for (const key of referenceKeys) {
    const value = body[key] as Reference | Reference[] | undefined;
    if (!value) continue;
    const items = Array.isArray(value) ? value : [value];
    const relayed = await Promise.all(items.map(async (item, index) => ({
      ...item, path: await uploadReference(send, directory, projectId, item, await clientRef(taskId, key, String(index), item.path)),
    })));
    next[key] = Array.isArray(value) ? relayed : relayed[0];
  }
  return next;
}

// 文本生成：图片与视频走中继，纯文本参考文档在本地读出后按文本提交，与服务端原先的内联格式一致。
async function relayTextReferences(send: Send, directory: string, projectId: string, requestId: string, references: unknown) {
  if (!Array.isArray(references)) return references;
  return Promise.all((references as TextReference[]).map(async (item, index) => {
    if (item.dataType === "STRING") return item;
    const { url, mimeType } = item.value;
    if (item.dataType === "FILE") {
      // ACT: 线上只读取纯文本类参考文档；Office、PDF 等需要桌面端的文档解析组件。
      if (!getTextMimeType(url, mimeType)) throw new Error("线上工作台暂不支持此参考文档格式，请改用纯文本或在桌面端处理");
      const text = `参考文档：${url}\n${decodeTextFile(new Uint8Array(await useWorkspaceFiles(directory).read(url)))}`;
      if (text.length > maxTextReference) throw new Error("参考文档超过 100 万字符，请拆分后再试");
      return { dataType: "STRING" as const, value: text };
    }
    const id = await uploadReference(send, directory, projectId, { path: url, mimeType }, await clientRef(requestId, "reference", String(index), url));
    return { ...item, value: { url: id, mimeType } };
  }));
}

// 下载中继结果写入本地并登记清单；同一工程的落盘与清单改写在跨标签页锁内串行。
function materialize(send: Send, directory: string, projectId: string, item: ResultItem) {
  const key = `${directory}\n${item.path}`;
  let pending = materialized.get(key);
  if (!pending) {
    pending = navigator.locks.request(`coda.relay:${directory}`, async () => {
      const files = useWorkspaceFiles(directory);
      const id = item.path;
      const path = assetPath(id, item.mimeType, "generated");
      const manifest = await readManifest(files);
      if (!manifest || manifest.projectId !== projectId) throw new Error("生成期间项目清单发生变化，结果未写入");
      const recorded = manifest.assets.find(asset => asset.id === id);
      if (recorded && recorded.path !== path) throw new Error("本地清单中的生成素材路径不一致，已停止且未覆盖");
      const local = await files.stat(path).catch(error => {
        if ((error as { response?: { status?: number } }).response?.status === 404) return null;
        throw error;
      });
      if (recorded && local?.size === recorded.size) return path;
      let size = local?.size;
      if (!local) {
        const response = await send(`/api/cloud/assets/read?${new URLSearchParams({ projectId, id, download: "1" })}`, { signal: AbortSignal.timeout(300000) });
        if (!response.ok) await readEnvelope(response, "生成结果下载失败");
        const blob = await response.blob();
        const declared = response.headers.get("content-length");
        if (!blob.size || (declared !== null && Number(declared) !== blob.size)) throw new Error("下载的生成结果不完整，请重试");
        for (const folder of ["assets", "assets/generated"]) {
          await files.mkdir(folder).catch(error => { if ((error as { response?: { data?: { data?: { code?: string } } } }).response?.data?.data?.code !== "EEXIST") throw error; });
        }
        await files.write(path, blob, true);
        size = blob.size;
      } else if (recorded) {
        throw new Error("本地生成素材与清单记录的大小不一致，已停止且未覆盖");
      }
      const entry: ManifestAsset = { id, path, name: `${id}.${assetExtension(item.mimeType)}`, mimeType: item.mimeType, size: size!, kind: "generated", state: "ready", complete: true };
      const latest = await readManifest(files);
      if (!latest || latest.projectId !== projectId) throw new Error("生成期间项目清单发生变化，结果未登记");
      if (!latest.assets.some(asset => asset.id === id)) await writeManifest(files, { ...latest, assets: [...latest.assets, entry] });
      return path;
    });
    materialized.set(key, pending);
    void pending.catch(() => materialized.delete(key));
  }
  return pending;
}

async function localizeResult(send: Send, directory: string, projectId: string, data: unknown): Promise<unknown> {
  const localize = (items: ResultItem[]) => Promise.all(items.map(async item => ({ ...item, path: await materialize(send, directory, projectId, item) })));
  if (Array.isArray(data)) return localize(data as ResultItem[]);
  const music = data as { kind?: string; assets?: ResultItem[] } | null;
  if (music?.kind === "media" && Array.isArray(music.assets)) return { ...music, assets: await localize(music.assets) };
  return data;
}

function rebuild(response: Response, body: unknown) {
  const headers = new Headers(response.headers);
  headers.delete("content-length");
  headers.delete("content-encoding");
  return new Response(JSON.stringify(body), { status: response.status, statusText: response.statusText, headers });
}

export async function relayFetch(url: URL, init: RequestInit | undefined, send: Send): Promise<Response> {
  if (url.pathname === "/api/ai/media/tasks/list") {
    const directory = url.searchParams.get("directory");
    if (!isLocalDirectory(directory)) return send(url.toString(), init);
    const target = new URL(url);
    target.searchParams.set("directory", (await projectOf(directory)).projectId);
    return send(target.toString(), init);
  }
  if (typeof init?.body !== "string") return send(url.toString(), init);
  const body = JSON.parse(init.body) as Body;
  const directory = body.directory;
  if (!isLocalDirectory(directory)) return send(url.toString(), init);
  const { projectId, name } = await projectOf(directory);
  const forward = (next: Body) => send(url.toString(), { ...init, body: JSON.stringify({ ...next, directory: projectId }) });

  if (url.pathname === "/api/ai/media/generate") {
    await ensureRemoteProject(send, projectId, name);
    const taskId = String(body.taskId ?? body.requestId ?? "");
    const request = body.kind === "music" ? body : await relayReferences(send, directory, projectId, taskId, body);
    return forward(request);
  }
  if (url.pathname === "/api/ai/generate") {
    await ensureRemoteProject(send, projectId, name);
    return forward({ ...body, references: await relayTextReferences(send, directory, projectId, String(body.requestId ?? ""), body.references) });
  }
  if (url.pathname !== "/api/ai/media/tasks/status") return forward(body);
  const response = await forward(body);
  if (!response.ok) return response;
  const result = await response.json() as Envelope<{ taskId: string; result?: { code: number; data: unknown; message: string } }[]>;
  if (result.code !== 200 || !Array.isArray(result.data)) return rebuild(response, result);
  const data = await Promise.all(result.data.map(async item => {
    if (item.result?.code !== 200 || !item.result.data) return item;
    try { return { ...item, result: { ...item.result, data: await localizeResult(send, directory, projectId, item.result.data) } }; }
    catch (cause) {
      // 结果在中继保留 24 小时：落盘失败按任务失败展示原因，期间恢复该任务会重新下载写入。
      return { ...item, result: { code: 500, data: null, message: cause instanceof Error ? cause.message : "生成结果写入本地失败" } };
    }
  }));
  return rebuild(response, { ...result, data });
}

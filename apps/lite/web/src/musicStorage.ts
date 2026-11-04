import type { GeneratedMusicAsset, MusicTaskPayload } from "@coda/media/types";

export type MusicRecord = { key: string; userId: string; projectId: string; requestId: string; createdAt: number; result: MusicTaskPayload; blobs: Record<string, Blob>; folder: string; hidden: boolean };
type Guard = () => void;
type Notice = { partition: string; revision: number };
const channel = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel("coda.music.library");
function database() {
  return new Promise<IDBDatabase>((resolve, reject) => {
    const open = indexedDB.open("coda.music", 2);
    open.onupgradeneeded = () => {
      if (!open.result.objectStoreNames.contains("records")) open.result.createObjectStore("records", { keyPath: "key" });
      if (!open.result.objectStoreNames.contains("revisions")) open.result.createObjectStore("revisions");
    };
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
    open.onblocked = () => reject(new Error("请关闭其他标签页后重试本机作品升级"));
  });
}
function partition(userId: string, projectId: string) { return JSON.stringify([userId, projectId]); }
function key(userId: string, projectId: string, requestId: string) { return JSON.stringify([userId, projectId, requestId]); }
async function locked<T>(userId: string, projectId: string, guard: Guard, action: () => Promise<T>) {
  if (!navigator.locks || !channel) throw new Error("浏览器不支持跨标签页安全保存");
  return navigator.locks.request("coda.cloud.cookie", { mode: "shared" }, () => navigator.locks.request(`coda.music:${partition(userId, projectId)}`, async () => { guard(); return action(); }));
}
async function read<T>(storeName: string, run: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await database();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(storeName, "readonly"); const req = run(tx.objectStore(storeName));
    tx.oncomplete = () => { db.close(); resolve(req.result); };
    tx.onabort = tx.onerror = () => { db.close(); reject(tx.error ?? new Error("本机读取失败")); };
  });
}
async function mutate(userId: string, projectId: string, guard: Guard, apply: (store: IDBObjectStore) => void) {
  const db = await database();
  try { guard(); } catch (error) { db.close(); throw error; }
  return new Promise<void>((resolve, reject) => {
    const tx = db.transaction(["records", "revisions"], "readwrite");
    const revisions = tx.objectStore("revisions"); const id = partition(userId, projectId); const req = revisions.get(id); let revision = 0;
    req.onsuccess = () => { try { guard(); revision = (req.result ?? 0) + 1; if (!Number.isSafeInteger(revision)) throw new Error("本机修订号无效"); apply(tx.objectStore("records")); revisions.put(revision, id); } catch { tx.abort(); } };
    tx.oncomplete = () => { db.close(); channel!.postMessage({ partition: id, revision } satisfies Notice); resolve(); };
    tx.onabort = tx.onerror = () => { db.close(); reject(tx.error ?? new Error("本机写入已中止")); };
  });
}
export async function listMusicPartitions() {
  const all = await read<MusicRecord[]>("records", store => store.getAll());
  const partitions = new Map<string, { userId: string; projectId: string }>();
  for (const record of all) if (!record.hidden && typeof record.userId === "string" && record.userId && typeof record.projectId === "string" && record.projectId) partitions.set(partition(record.userId, record.projectId), { userId: record.userId, projectId: record.projectId });
  return [...partitions.values()];
}
export async function listMusic(userId: string, projectId: string) {
  const all = await read<MusicRecord[]>("records", store => store.getAll());
  return all.filter(record => record.userId === userId && record.projectId === projectId && !record.hidden).sort((a, b) => b.createdAt - a.createdAt);
}
export async function saveMusic(userId: string, projectId: string, requestId: string, createdAt: number, result: MusicTaskPayload, download: (asset: GeneratedMusicAsset) => Promise<Blob>, guard: Guard) {
  return locked(userId, projectId, guard, async () => {
    const id = key(userId, projectId, requestId);
    const existing = await read<MusicRecord | undefined>("records", store => store.get(id)); guard();
    if (existing) {
      if (existing.hidden) await mutate(userId, projectId, guard, store => { store.put({ ...existing, hidden: false }); });
      return;
    }
    const blobs: Record<string, Blob> = {};
    if (result.kind === "media") for (const asset of result.assets) { blobs[asset.path] = await download(asset); guard(); }
    const record: MusicRecord = { key: id, userId, projectId, requestId, createdAt, result, blobs, folder: "", hidden: false };
    await mutate(userId, projectId, guard, store => { store.add(record); });
  });
}
export async function updateMusic(record: MusicRecord, changes: Partial<Pick<MusicRecord, "folder" | "hidden">>, guard: Guard) {
  await locked(record.userId, record.projectId, guard, async () => {
    const current = await read<MusicRecord | undefined>("records", store => store.get(record.key)); guard();
    if (!current || current.hidden) throw new Error("作品已从视图删除");
    await mutate(record.userId, record.projectId, guard, store => { store.put({ ...current, ...changes }); });
  });
}
export function onMusicChange(userId: string, projectId: string, listener: () => void) {
  let revision = 0;
  const handler = (event: MessageEvent<Notice>) => { const data = event.data; if (data?.partition === partition(userId, projectId) && Number.isSafeInteger(data.revision) && data.revision > revision) { revision = data.revision; listener(); } };
  channel?.addEventListener("message", handler);
  return () => channel?.removeEventListener("message", handler);
}

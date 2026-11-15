import { AxiosError, AxiosHeaders, CanceledError, type AxiosAdapter, type AxiosResponse, type InternalAxiosRequestConfig } from "axios";

// 线上 Web 的工程目录：用户在 Chrome/Edge 中用 File System Access API 选择的本地文件夹。
// 页面拿不到系统绝对路径，目录参数改为 "local:<uuid>" 句柄键；句柄存在本浏览器 IndexedDB，换浏览器需重新选择。
// workspaceFiles 的 axios 实例在 web 模式改用下面的适配器，接口路径、参数与错误结构与桌面 /api/workspaces/files 一致。

type PermissionMode = { mode: "readwrite" };
type DirectoryHandle = FileSystemDirectoryHandle & {
  queryPermission(options: PermissionMode): Promise<PermissionState>;
  requestPermission(options: PermissionMode): Promise<PermissionState>;
  entries(): AsyncIterableIterator<[string, FileSystemDirectoryHandle | FileSystemFileHandle]>;
};
type Picker = (options: { id?: string; mode: "readwrite" }) => Promise<DirectoryHandle>;
type Entry = { name: string; path: string; type: "file" | "directory" };
type Result = { data: unknown; status?: number; headers?: Record<string, string> };
type Failure = Error & { status: number; code?: string; extra?: Record<string, unknown>; headers?: Record<string, string> };

const picker = (window as unknown as { showDirectoryPicker?: Picker }).showDirectoryPicker;
export const localDirectorySupported = typeof picker === "function";
const permission: PermissionMode = { mode: "readwrite" };
const keyPattern = /^local:[0-9a-f-]{36}$/;
const handles = new Map<string, DirectoryHandle>();

function fail(message: string, status: number, code?: string, extra?: Record<string, unknown>): Failure {
  return Object.assign(new Error(message), { status, code, extra });
}

function openStore<T>(mode: IDBTransactionMode, run: (store: IDBObjectStore) => IDBRequest<T>) {
  return new Promise<T>((resolve, reject) => {
    const opening = indexedDB.open("coda.localDirectories", 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore("handles");
    opening.onerror = () => reject(fail("当前浏览器禁止本地存储，无法记住项目文件夹", 503));
    opening.onsuccess = () => {
      const database = opening.result;
      const transaction = database.transaction("handles", mode);
      const request = run(transaction.objectStore("handles"));
      transaction.oncomplete = () => { database.close(); resolve(request.result); };
      transaction.onerror = transaction.onabort = () => { database.close(); reject(transaction.error ?? fail("项目文件夹记录读写失败", 503)); };
    };
  });
}

async function loadHandle(key: string) {
  if (!keyPattern.test(key)) throw fail("项目文件夹标识无效", 400);
  const cached = handles.get(key);
  if (cached) return cached;
  const handle = await openStore<DirectoryHandle | undefined>("readonly", store => store.get(key));
  if (!handle) throw fail("此浏览器中没有这个项目文件夹的授权，请重新选择文件夹", 404, "ENOENT");
  handles.set(key, handle);
  return handle;
}

// 选择文件夹：同一文件夹复用已有句柄键，避免同一目录在列表里变成两个工程。用户取消返回 null。
export async function pickLocalDirectory() {
  if (!picker) throw fail("当前浏览器不能访问本地文件夹，请使用桌面版 Chrome 或 Edge", 400);
  let handle: DirectoryHandle;
  try { handle = await picker({ id: "codaProject", mode: "readwrite" }); }
  catch (cause) {
    if (cause instanceof DOMException && cause.name === "AbortError") return null;
    throw cause;
  }
  const stored = await openStore<IDBValidKey[]>("readonly", store => store.getAllKeys());
  for (const key of stored) {
    const existing = await loadHandle(String(key));
    if (await existing.isSameEntry(handle)) return String(key);
  }
  const key = `local:${crypto.randomUUID()}`;
  await openStore("readwrite", store => store.put(handle, key));
  handles.set(key, handle);
  return key;
}

// 打开工程时调用（处于用户点击中）：需要时向用户申请读写权限，返回目录键与文件夹名。
export async function checkLocalDirectory(key: string) {
  const handle = await loadHandle(key);
  if (await handle.queryPermission(permission) !== "granted" && await handle.requestPermission(permission) !== "granted") {
    throw fail("未获得本地文件夹的读写权限，请重新打开项目并允许访问", 403);
  }
  return { directory: key, name: handle.name };
}

// 刷新后浏览器通常把已存句柄的权限退回“待询问”，且无手势时不能申请；未授权时由调用方回到首页重新打开。
export async function isLocalDirectoryAuthorized(key: string | undefined) {
  if (!key) return false;
  try { return await (await loadHandle(key)).queryPermission(permission) === "granted"; }
  catch { return false; }
}

export async function localDirectoryName(key: string) {
  return (await loadHandle(key)).name;
}

export async function forgetLocalDirectory(key: string) {
  handles.delete(key);
  await openStore("readwrite", store => store.delete(key));
}

// 文件操作只查询权限、不弹授权：后台读取（如项目封面）没有用户手势，申请会被浏览器拒绝。
async function authorizedRoot(key: string) {
  const handle = await loadHandle(key);
  if (await handle.queryPermission(permission) !== "granted") throw fail("本地文件夹需要重新授权，请从首页重新打开项目", 403);
  return handle;
}

function segments(path: string) {
  if (/^(?:[\\/]|[a-zA-Z]:)/.test(path) || path.split(/[\\/]/).some(part => part === ".." || /[<>:"|?*\x00-\x1f]/.test(part))) throw fail("文件路径无效", 400);
  return path.split(/[\\/]/).filter(part => part && part !== ".");
}

async function directoryAt(root: DirectoryHandle, parts: string[]) {
  let directory = root;
  for (const part of parts) directory = await directory.getDirectoryHandle(part) as DirectoryHandle;
  return directory;
}

async function entryAt(root: DirectoryHandle, parts: string[]): Promise<FileSystemDirectoryHandle | FileSystemFileHandle | null> {
  if (!parts.length) return root;
  const parent = await directoryAt(root, parts.slice(0, -1)).catch(missing);
  if (!parent) return null;
  const name = parts.at(-1)!;
  return parent.getFileHandle(name).catch(async (cause: unknown) => {
    if (!(cause instanceof DOMException) || cause.name !== "TypeMismatchError") return missing(cause);
    return parent.getDirectoryHandle(name);
  });
}

function missing(cause: unknown): null {
  if (cause instanceof DOMException && (cause.name === "NotFoundError" || cause.name === "TypeMismatchError")) return null;
  throw cause;
}

async function fileAt(root: DirectoryHandle, parts: string[]) {
  const entry = await entryAt(root, parts);
  if (!entry) throw fail("找不到这个文件或文件夹，可能已被移动、删除，或者位置选错了。", 404, "ENOENT");
  if (entry.kind !== "file") throw fail("只能读取文件", 400, "ENOTFILE");
  return (entry as FileSystemFileHandle).getFile();
}

function protectRoot(parts: string[]) {
  if (!parts.length) throw fail("不能修改工作区根目录", 400);
}

async function assertAbsent(root: DirectoryHandle, parts: string[]) {
  if (await entryAt(root, parts)) throw fail("这个名称已经被占用了，请换一个名称。原来的内容不会被覆盖。", 409, "EEXIST");
}

// 同一页面与同源标签页按路径串行，已被占用时与桌面一致返回 EBUSY。
// ACT: 浏览器没有原子的独占创建，存在检查与写入只在锁内串行；锁外的其他程序同时写同名文件仍可能覆盖，需要时改由桌面接力写入。
async function withLocks<T>(directory: string, paths: string[][], run: () => Promise<T>): Promise<T> {
  const names = [...new Set(paths.map(parts => `coda.localFile:${directory}:${parts.join("/").toLowerCase()}`))].sort();
  const acquire = async (index: number): Promise<T> => {
    if (index === names.length) return run();
    return navigator.locks.request(names[index]!, { ifAvailable: true }, async lock => {
      if (!lock) throw fail("文件正在使用，请等待操作完成", 409, "EBUSY");
      return acquire(index + 1);
    });
  };
  return acquire(0);
}

async function revision(bytes: Uint8Array) {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes as Uint8Array<ArrayBuffer>));
  return [...digest].map(byte => byte.toString(16).padStart(2, "0")).join("");
}

// 与 @coda/server-kit/textSnapshot 相同的规则：按 BOM 识别编码并严格解码，按原编码写回。
async function decodeText(bytes: Uint8Array) {
  const encoding = bytes[0] === 0xff && bytes[1] === 0xfe ? "utf-16le"
    : bytes[0] === 0xfe && bytes[1] === 0xff ? "utf-16be"
      : bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? "utf-8-bom" : "utf-8";
  let text: string;
  try {
    text = new TextDecoder(encoding === "utf-8-bom" ? "utf-8" : encoding, { fatal: true }).decode(bytes);
    if (text.includes("\0")) throw new Error("binary");
  } catch {
    throw fail("文件不是受支持的 UTF-8 或带 BOM 的 UTF-16 文本，请先用原编辑器转换编码后再打开，原文件未修改", 415);
  }
  return { text, encoding, revision: await revision(bytes) };
}

function encodeText(bytes: Uint8Array, encoding?: string) {
  if (!encoding || encoding === "utf-8") return bytes;
  const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  if (encoding === "utf-8-bom") return new Uint8Array([0xef, 0xbb, 0xbf, ...new TextEncoder().encode(text)]);
  if (encoding !== "utf-16le" && encoding !== "utf-16be") throw fail("文本编码无效", 400);
  const encoded = new Uint8Array(2 + text.length * 2);
  const view = new DataView(encoded.buffer);
  view.setUint16(0, 0xfeff, encoding === "utf-16le");
  for (let index = 0; index < text.length; index++) view.setUint16(2 + index * 2, text.charCodeAt(index), encoding === "utf-16le");
  return encoded;
}

async function bodyBytes(data: unknown) {
  if (data === undefined || data === null) return new Uint8Array();
  if (typeof data === "string") return new TextEncoder().encode(data);
  if (data instanceof Blob) return new Uint8Array(await data.arrayBuffer());
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  throw fail("请发送文件原始内容", 400);
}

async function writeFile(parent: FileSystemDirectoryHandle, name: string, bytes: Uint8Array | Blob) {
  const handle = await parent.getFileHandle(name, { create: true });
  // createWritable 写入临时副本，close 时才替换原文件；失败时放弃副本，原内容不变。
  const writable = await handle.createWritable();
  try { await writable.write(bytes as Uint8Array<ArrayBuffer> | Blob); await writable.close(); }
  catch (cause) { await writable.abort().catch(() => {}); throw cause; }
}

async function copyEntry(source: FileSystemDirectoryHandle | FileSystemFileHandle, parent: FileSystemDirectoryHandle, name: string) {
  if (source.kind === "file") return writeFile(parent, name, await (source as FileSystemFileHandle).getFile());
  const target = await parent.getDirectoryHandle(name, { create: true });
  for await (const [childName, child] of (source as DirectoryHandle).entries()) await copyEntry(child, target, childName);
}

async function list(directory: string, root: DirectoryHandle, path: string) {
  const target = await directoryAt(root, segments(path)).catch(missing);
  if (!target) throw fail("找不到这个文件或文件夹，可能已被移动、删除，或者位置选错了。", 404, "ENOENT");
  const prefix = segments(path).join("/");
  const entries: Entry[] = [];
  for await (const [name, handle] of target.entries()) {
    entries.push({ name, path: prefix ? `${prefix}/${name}` : name, type: handle.kind === "directory" ? "directory" : "file" });
  }
  entries.sort((a, b) => a.name.localeCompare(b.name, "zh-CN", { numeric: true }));
  return { directory, empty: entries.length === 0, entries };
}

async function read(config: InternalAxiosRequestConfig, root: DirectoryHandle, params: Record<string, unknown>): Promise<Result> {
  const file = await fileAt(root, segments(String(params.path ?? "")));
  if (config.method?.toUpperCase() === "HEAD") return { data: "", headers: { "content-length": String(file.size) } };
  if (params.snapshot === true || params.snapshot === "true") {
    const maxBytes = params.maxBytes === undefined ? undefined : Number(params.maxBytes);
    if (maxBytes !== undefined && file.size > maxBytes) throw fail("文件超过本次文本读取的大小限制", 413);
    return { data: { code: 200, data: await decodeText(new Uint8Array(await file.arrayBuffer())), message: "" } };
  }
  const range = /^bytes=0-(\d+)$/.exec(String(AxiosHeaders.from(config.headers).get("Range") ?? ""));
  let blob: Blob = file;
  let status = 200;
  if (range) {
    if (!file.size) throw Object.assign(fail("请求范围无效", 416), { headers: { "content-range": "bytes */0" } });
    blob = file.slice(0, Number(range[1]) + 1, file.type);
    status = 206;
  }
  const data = config.responseType === "blob" ? blob : config.responseType === "arraybuffer" ? await blob.arrayBuffer() : await blob.text();
  return { data, status, headers: { "content-length": String(blob.size), "content-type": file.type } };
}

async function write(config: InternalAxiosRequestConfig, directory: string, root: DirectoryHandle, params: Record<string, unknown>): Promise<Result> {
  const path = String(params.path ?? "");
  const parts = segments(path);
  protectRoot(parts);
  // ACT: 浏览器内无法用 FFprobe 校验音频流，只保留路径与独占写入约束；需要逐流校验时改到桌面接力端执行。
  if (params.purpose === "audioResult" && (String(params.exclusive) !== "true" || !/^assets\/[0-9a-f-]{36}\/audio\.(mp3|wav|flac|aac|m4a|ogg|opus)$/.test(path))) {
    throw fail("音频结果路径或写入方式无效", 400);
  }
  const expected = params.expectedRevision === undefined ? undefined : String(params.expectedRevision);
  if (expected !== undefined && !/^[a-f0-9]{64}$/.test(expected)) throw fail("文件版本无效", 400);
  return withLocks(directory, [parts], async () => {
    let bytes = await bodyBytes(config.data);
    if (expected) {
      const previous = await fileAt(root, parts).catch(cause => {
        if ((cause as Failure).status === 404) throw fail("文件已被删除或移动，未覆盖磁盘内容", 409, "ESTALE");
        throw cause;
      });
      if (await revision(new Uint8Array(await previous.arrayBuffer())) !== expected) {
        throw fail("文件已被其他编辑器修改，当前修改已保留，请重新载入磁盘版本或另存副本", 409, "ESTALE");
      }
    }
    bytes = encodeText(bytes, params.encoding === undefined ? undefined : String(params.encoding));
    if (String(params.exclusive) === "true") await assertAbsent(root, parts);
    const parent = await directoryAt(root, parts.slice(0, -1));
    await writeFile(parent, parts.at(-1)!, bytes);
    return { data: { code: 200, data: expected ? { revision: await revision(bytes) } : undefined, message: "" } };
  });
}

async function mutate(route: string, directory: string, root: DirectoryHandle, body: Record<string, unknown>) {
  const parts = segments(String(body.path ?? ""));
  protectRoot(parts);
  const parent = () => directoryAt(root, parts.slice(0, -1));
  if (route === "mkdir") return withLocks(directory, [parts], async () => {
    if (body.recursive === true) {
      let current: FileSystemDirectoryHandle = root;
      for (let index = 0; index < parts.length; index++) {
        current = await current.getDirectoryHandle(parts[index]!, { create: true }).catch((cause: unknown) => {
          if (cause instanceof DOMException && cause.name === "TypeMismatchError") {
            throw index < parts.length - 1
              ? fail("你选中的是文件，但这里需要选择文件夹。请重新选择。", 404, "ENOTDIR")
              : fail("这个名称已经被占用了，请换一个名称。原来的内容不会被覆盖。", 409, "EEXIST");
          }
          throw cause;
        });
      }
      return;
    }
    await assertAbsent(root, parts);
    await (await parent()).getDirectoryHandle(parts.at(-1)!, { create: true });
  });
  if (route === "remove") return withLocks(directory, [parts], async () => {
    if (!await entryAt(root, parts)) throw fail("找不到这个文件或文件夹，可能已被移动、删除，或者位置选错了。", 404, "ENOENT");
    await (await parent()).removeEntry(parts.at(-1)!, { recursive: body.recursive === true });
  });
  const target = segments(String(body.target ?? ""));
  protectRoot(target);
  return withLocks(directory, [parts, target], async () => {
    const source = await entryAt(root, parts);
    if (!source) throw fail("找不到这个文件或文件夹，可能已被移动、删除，或者位置选错了。", 404, "ENOENT");
    if (parts.join("/") === target.join("/")) return;
    if (source.kind === "directory" && target.join("/").startsWith(`${parts.join("/")}/`)) throw fail("不能把文件夹复制到自身或子目录", 400);
    await assertAbsent(root, target);
    const targetParent = await directoryAt(root, target.slice(0, -1));
    if (route === "copy") {
      try { await copyEntry(source, targetParent, target.at(-1)!); }
      catch (cause) {
        // ACT: 与桌面一致，复制失败保留已复制的部分，不递归回滚。
        throw fail(`复制未完成，已复制的内容保留在 ${target.join("/")}。${cause instanceof Error ? cause.message : "请检查文件权限后重试"}`, 500, "ECOPYINCOMPLETE", { partial: true, target: body.target });
      }
      return;
    }
    // 重命名：先完整复制到目标，再删除源；删除失败只回滚本次目标。
    await copyEntry(source, targetParent, target.at(-1)!);
    try { await (await parent()).removeEntry(parts.at(-1)!, { recursive: true }); }
    catch (cause) {
      await targetParent.removeEntry(target.at(-1)!, { recursive: true }).catch(() => {});
      throw cause;
    }
  });
}

function parseBody(data: unknown): Record<string, unknown> {
  if (typeof data !== "string") return {};
  try { return JSON.parse(data) as Record<string, unknown>; } catch { return {}; }
}

// 浏览器文件错误按桌面服务端的状态码与错误码返回，调用方的 404/409/EEXIST/ENOENT 判断保持不变。
function toAxiosError(cause: unknown, config: InternalAxiosRequestConfig) {
  if (cause instanceof CanceledError || (cause instanceof DOMException && cause.name === "AbortError")) return new CanceledError(undefined, undefined, config);
  const domStatus: Record<string, [number, string | undefined, string]> = {
    NotFoundError: [404, "ENOENT", "找不到这个文件或文件夹，可能已被移动、删除，或者位置选错了。"],
    TypeMismatchError: [400, undefined, "目标类型不符：文件与文件夹不能互相替换"],
    InvalidModificationError: [409, "ENOTEMPTY", "这个文件夹里还有内容，不能直接删除。请先清空或移走里面的文件。"],
    NoModificationAllowedError: [409, "EBUSY", "文件正在被其他程序使用，请稍后再试"],
    NotAllowedError: [403, "EACCES", "没有访问这个本地文件夹的权限，请从首页重新打开项目"],
    SecurityError: [403, "EACCES", "没有访问这个本地文件夹的权限，请从首页重新打开项目"],
    QuotaExceededError: [507, undefined, "磁盘空间不足，文件未写入"],
  };
  const mapped = cause instanceof DOMException ? domStatus[cause.name] : undefined;
  const failure = mapped ? fail(mapped[2], mapped[0], mapped[1]) : (cause as Partial<Failure>)?.status ? cause as Failure : fail(cause instanceof Error ? cause.message : "本地文件操作失败", 500);
  const response: AxiosResponse = {
    data: { code: failure.status, data: failure.code || failure.extra ? { ...(failure.code ? { code: failure.code } : {}), ...failure.extra } : null, message: failure.message },
    status: failure.status, statusText: "", headers: AxiosHeaders.from(failure.headers ?? {}), config, request: {},
  };
  return new AxiosError(failure.message, failure.status >= 500 ? AxiosError.ERR_BAD_RESPONSE : AxiosError.ERR_BAD_REQUEST, config, {}, response);
}

export const localDirectoryAdapter: AxiosAdapter = async config => {
  try {
    if (config.signal?.aborted) throw new CanceledError(undefined, undefined, config);
    const route = (config.url ?? "").replace(/^\/+/, "").split("?")[0]!;
    const method = (config.method ?? "get").toUpperCase();
    const params = (config.params ?? {}) as Record<string, unknown>;
    const body = parseBody(config.data);
    const directory = String(params.directory ?? body.directory ?? "");
    const root = await authorizedRoot(directory);
    let result: Result | undefined;
    if (method === "GET" && route === "list") result = { data: { code: 200, data: await list(directory, root, String(params.path ?? "")), message: "" } };
    else if ((method === "GET" || method === "HEAD") && route === "read") result = await read(config, root, params);
    else if (method === "PUT" && route === "write") result = await write(config, directory, root, params);
    else if ((method === "POST" && ["mkdir", "rename", "copy"].includes(route)) || (method === "DELETE" && route === "remove")) {
      await mutate(route, directory, root, body);
      result = { data: { code: 200, data: null, message: "" } };
    }
    if (!result) throw fail("线上 Web 暂不支持这项文件操作，请在桌面端完成", 400);
    if (config.signal?.aborted) throw new CanceledError(undefined, undefined, config);
    return { data: result.data, status: result.status ?? 200, statusText: "", headers: AxiosHeaders.from(result.headers ?? {}), config, request: {} };
  } catch (cause) { throw toAxiosError(cause, config); }
};

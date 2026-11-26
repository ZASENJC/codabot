import { access, realpath, stat, writeAtomic } from "@coda/file";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export function nativePath(value: string) {
  let path = value;
  if (process.platform === "win32" && !path.includes("\\")) {
    path = path.replace(/^\/(?:mnt\/|cygdrive\/)?([a-z])(?:\/(.*))?$/i,
      (_, drive: string, suffix?: string) => `${drive.toUpperCase()}:\\${(suffix ?? "").replaceAll("/", "\\")}`);
  }
  if (path === "~") return homedir();
  if (path.startsWith("~/") || (process.platform === "win32" && path.startsWith("~\\"))) return join(homedir(), path.slice(2));
  return path.startsWith("file://") ? fileURLToPath(path) : path;
}

export function filePath(path: string, cwd: string) {
  const input = path.replace(/[  -   　]/g, " ").replace(/^@/, "");
  return resolve(nativePath(cwd), nativePath(input));
}

export const pathExists = (path: string) => access(path).then(() => true, () => false);

export async function readPath(path: string, cwd: string) {
  const resolved = filePath(path, cwd);
  const nfd = resolved.normalize("NFD");
  for (const candidate of new Set([resolved, resolved.replace(/ (AM|PM)\./gi, " $1."), nfd,
    resolved.replaceAll("'", "’"), nfd.replaceAll("'", "’")])) {
    if (await pathExists(candidate)) return candidate;
  }
  return resolved;
}

export async function writeFileSnapshot(target: string, content: string) {
  const mode = await stat(target).then(info => info.mode & 0o777, (error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return 0o666;
    throw error;
  });
  await writeAtomic(target, content, { mode });
}

export function checkAbort(signal?: AbortSignal) {
  if (signal?.aborted) throw new Error("Operation aborted");
}

export async function abortableRead<T>(signal: AbortSignal | undefined, action: () => Promise<T>) {
  checkAbort(signal);
  let abort: (() => void) | undefined;
  const aborted = new Promise<never>((_, reject) => {
    abort = () => reject(new Error("Operation aborted"));
    signal?.addEventListener("abort", abort, { once: true });
  });
  try { return await Promise.race([aborted, action()]); }
  finally { signal?.removeEventListener("abort", abort!); }
}

// 在插件注入的 read + write 两次操作之间也持锁；文件原语内部的读写锁各自照常申请。
const mutations = new Map<string, Promise<unknown>>();
let registration = Promise.resolve();
export function mutateFile<T>(path: string, action: (target: string) => Promise<T>) {
  const registered = registration.then(async () => {
    const target = await realpath(path).catch((e: NodeJS.ErrnoException) => {
      if (e.code === "ENOENT" || e.code === "ENOTDIR") return path;
      throw e;
    });
    const key = process.platform === "win32" ? target.toLowerCase() : target;
    const pending = (mutations.get(key) ?? Promise.resolve()).then(() => action(target));
    const done = pending.then(() => {}, () => {});
    mutations.set(key, done);
    void done.then(() => { if (mutations.get(key) === done) mutations.delete(key); });
    return { pending };
  });
  registration = registered.then(() => {}, () => {});
  return registered.then(entry => entry.pending);
}

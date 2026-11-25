import { AsyncLocalStorage } from "node:async_hooks";
import { resolve } from "node:path";
import { currentFileAccessScope, runWithFileAccessScope } from "@coda/file";
import { isWithin } from "@coda/server-kit/files";
import {
  acquireWorkspaceQueueLock,
  checkWorkspaceAncestorsIdle,
  isFileQueueAuthorityExpected,
} from "./fileQueueAuthority";

// ACT: Electrobun、独立 Server 与移动端为单进程，沿用本机 Set；Tauri 桌面建置由 Rust WriteQueue 担任单一权威。
const busyFiles = new Set<string>();
const busyKey = (path: string) => (process.platform === "win32" ? resolve(path).toLowerCase() : resolve(path));

export async function assertWorkspaceAncestorsIdle(path: string): Promise<void> {
  if (isFileQueueAuthorityExpected()) {
    await checkWorkspaceAncestorsIdle([path], currentFileAccessScope());
    return;
  }
  const key = busyKey(path);
  if ([...busyFiles].some(busy => isWithin(busy, key))) {
    throw Object.assign(new Error("文件正在使用，请等待操作完成"), { status: 409, code: "EBUSY" });
  }
}

const heldPaths = new AsyncLocalStorage<Set<string>>();

export const holdsSessionFileLock = (path: string) => heldPaths.getStore()?.has(busyKey(path)) === true;

export function withSessionFileLock<T>(path: string, action: () => T | Promise<T>): Promise<T> {
  return holdsSessionFileLock(path) ? Promise.resolve().then(action) : withWorkspaceFileLock([path], action);
}

export async function withWorkspaceFileLock<T>(paths: string[], action: () => T | Promise<T>): Promise<T> {
  return acquireWorkspaceFiles(paths, async () => {
    const held = new Set(paths.map(busyKey));
    try { return await heldPaths.run(held, action); }
    finally { held.clear(); }
  });
}

async function acquireWorkspaceFiles<T>(paths: string[], action: () => T | Promise<T>): Promise<T> {
  if (isFileQueueAuthorityExpected()) {
    if (!paths.length) {
      await checkWorkspaceAncestorsIdle([], currentFileAccessScope());
      return await action();
    }
    const lock = await acquireWorkspaceQueueLock(paths, {
      kind: "write",
      nowait: true,
      scopeId: currentFileAccessScope(),
    });
    try {
      return await runWithFileAccessScope(lock.scopeId, async () => await action());
    } finally {
      await lock.release();
    }
  }
  const keys = paths.map(busyKey);
  if (keys.some(path => [...busyFiles].some(busy => isWithin(path, busy) || isWithin(busy, path)))) {
    throw Object.assign(new Error("文件正在使用，请等待操作完成"), { status: 409, code: "EBUSY" });
  }
  keys.forEach(path => busyFiles.add(path));
  try {
    return await action();
  } finally {
    keys.forEach(path => busyFiles.delete(path));
  }
}

import { resolve } from "node:path";
import { isWithin } from "@coda/server-kit/files";

// ACT: 桌面和独立 Server 均为单进程；锁防止并发文件操作互相覆盖。
const busyFiles = new Set<string>();
const busyKey = (path: string) => (process.platform === "win32" ? resolve(path).toLowerCase() : resolve(path));

export function assertWorkspaceAncestorsIdle(path: string) {
  const key = busyKey(path);
  if ([...busyFiles].some(busy => isWithin(busy, key))) {
    throw Object.assign(new Error("文件正在使用，请等待操作完成"), { status: 409, code: "EBUSY" });
  }
}

export function lockWorkspaceFiles(paths: string[]) {
  const keys = paths.map(busyKey);
  if (keys.some(path => [...busyFiles].some(busy => isWithin(path, busy) || isWithin(busy, path)))) {
    throw Object.assign(new Error("文件正在使用，请等待操作完成"), { status: 409, code: "EBUSY" });
  }
  keys.forEach(path => busyFiles.add(path));
  return () => keys.forEach(path => busyFiles.delete(path));
}

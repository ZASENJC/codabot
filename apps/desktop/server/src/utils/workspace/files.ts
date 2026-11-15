import { constants, copyFile, cp, lstat, mkdir, rename, unlink, realpath, writeAtomic } from "@coda/file";
import { resolve } from "node:path";
import type { Request } from "express";
import { isWithin, normalizeWorkspacePath, resolveWorkspacePath } from "@coda/server-kit/files";
import { resolveWorkspace } from "@/utils/workspace";

export { isWithin, resolveWorkspacePath };

export async function writeWorkspaceFile(path: string, content: string | Uint8Array, exclusive = false) {
  await writeAtomic(path, content, { exclusive });
}

export async function copyWorkspaceFile(source: string, target: string) {
  const info = await lstat(source);
  if (info.isSymbolicLink() || (!info.isFile() && !info.isDirectory())) throw Object.assign(new Error("只能复制普通文件或文件夹"), { status: 403 });
  if (!info.isDirectory()) return copyFile(source, target, constants.COPYFILE_EXCL);
  if (isWithin(source, target)) throw Object.assign(new Error("不能把文件夹复制到自身或子目录"), { status: 400 });
  await mkdir(target);
  try {
    await cp(source, target, {
      recursive: true,
      force: false,
      errorOnExist: true,
      dereference: false,
      async filter(path) {
        const entry = await lstat(path);
        if (entry.isSymbolicLink() || (!entry.isFile() && !entry.isDirectory()) || !isWithin(source, await realpath(path))) {
          throw new Error("不能复制包含符号链接或特殊文件的文件夹");
        }
        return true;
      },
    });
  } catch (cause) {
    // ACT: 失败保留已复制内容，不递归回滚删除可能被外部加入文件的目标目录。
    throw Object.assign(new Error(`复制未完成，已复制的内容保留在 ${target}。${cause instanceof Error ? cause.message : "请检查文件权限后重试"}`, { cause }), { code: "ECOPYINCOMPLETE" });
  }
}

export async function renameWorkspaceFile(source: string, target: string) {
  const info = await lstat(source);
  if (source === target || (process.platform === "win32" && source.toLowerCase() === target.toLowerCase())) {
    if (source !== target) await rename(source, target);
    return;
  }
  if (info.isDirectory()) {
    const exists = await lstat(target).catch((err: NodeJS.ErrnoException) => { if (err.code === "ENOENT") return null; throw err; });
    if (exists) throw Object.assign(new Error("已存在同名文件或目录"), { code: "EEXIST" });
    await rename(source, target);
    return;
  }
  await copyFile(source, target, constants.COPYFILE_EXCL);
  // ACT: 目标完整写入后才移除源文件；移除失败只回滚本次目标。
  try { await unlink(source); }
  catch (err) {
    await unlink(target).catch(error => console.warn(`重命名回滚失败：${target}`, error));
    throw err;
  }
}

export async function resolveWorkspaceFile(req: Request, directory: string, path: string, allowMissingParents = false) {
  const root = await resolveWorkspace(req, directory);
  return resolveWorkspacePath(root, path, allowMissingParents);
}

export async function mkdirWorkspaceDirectory(root: string, relativePath: string, recursive = false) {
  if (!recursive) {
    const { path } = await resolveWorkspacePath(root, relativePath, false);
    protectWorkspaceRoot(root, path);
    await mkdir(path);
    return;
  }
  const normalized = normalizeWorkspacePath(relativePath);
  if (!normalized) throw Object.assign(new Error("不能修改工作区根目录"), { status: 400 });
  const segments = normalized.split("/");
  let current = root;
  for (let index = 0; index < segments.length; index++) {
    const next = resolve(current, segments[index]!);
    const info = await lstat(next).catch((err: NodeJS.ErrnoException) => {
      if (err.code === "ENOENT") return null;
      throw err;
    });
    if (info) {
      if (info.isSymbolicLink()) throw Object.assign(new Error("不能通过符号链接操作文件"), { status: 403 });
      if (!info.isDirectory()) {
        const code = index < segments.length - 1 ? "ENOTDIR" : "EEXIST";
        throw Object.assign(new Error("目标不是文件夹"), { code });
      }
    } else {
      try {
        await mkdir(next);
      } catch (err) {
        if ((err as NodeJS.ErrnoException).code !== "EEXIST") throw err;
        const raced = await lstat(next);
        if (raced.isSymbolicLink()) throw Object.assign(new Error("不能通过符号链接操作文件"), { status: 403 });
        if (!raced.isDirectory()) {
          const code = index < segments.length - 1 ? "ENOTDIR" : "EEXIST";
          throw Object.assign(new Error("目标不是文件夹"), { code });
        }
      }
    }
    const canonical = await realpath(next);
    if (!isWithin(root, canonical)) throw Object.assign(new Error("只能操作当前工作区内的文件"), { status: 403 });
    current = canonical;
  }
}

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

export function protectWorkspaceRoot(directory: string, path: string) {
  if (directory === path) throw Object.assign(new Error("不能修改工作区根目录"), { status: 400 });
}

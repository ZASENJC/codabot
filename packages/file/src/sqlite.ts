import { Database } from "bun:sqlite";
import { lstatSync } from "node:fs";
import { dirname } from "node:path";

export type { Database };

function rejectSymbolicLink(path: string) {
  try {
    if (lstatSync(path).isSymbolicLink()) throw Object.assign(new Error("不能通过符号链接打开数据库"), { status: 403 });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
  }
}

// 打开本机 SQLite 数据库文件（bun:sqlite）。桌面与安卓的官方 Bun 都内置 SQLite 并带 FTS5，但禁止加载扩展，
// 所以只用内置能力。数据库文件和所在目录都不能是符号链接；开启 WAL，写锁冲突时最多等 5 秒。
export function openDatabase(path: string) {
  rejectSymbolicLink(dirname(path));
  rejectSymbolicLink(path);
  const database = new Database(path, { create: true, strict: true });
  database.run("pragma journal_mode = wal");
  database.run("pragma busy_timeout = 5000");
  return database;
}

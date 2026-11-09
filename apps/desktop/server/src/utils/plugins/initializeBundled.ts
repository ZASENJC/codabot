import { lstat, mkdir, readFile, readdir, writeAtomic } from "@coda/file";
import { resolve } from "node:path";
import { compareSemver } from "@coda/contracts/pluginManifest";
import { lockWorkspaceFiles, writeWorkspaceFile } from "@/utils/workspace/files";

type BundledState = Record<string, { hash: string; revision?: string }>;

// 内置单文件插件同步：只更新仍与上次内置包一致的文件；没有登记时只在版本更高时更新。用户安装、修改或删除的插件保留。
// 不符合现行清单规范、已无法加载的同名文件先原样备份为 `<文件名>.<哈希>.invalid`，再替换为内置包，不读取旧格式。
export default async function initializeBundled(options: {
  targetDirectory: string;
  sourceDirectory: string;
  pattern: RegExp;
  suffix: string;
  version(source: string, name: string): string;
  revision?: string;
  disabledOnFirstInstall?: string[];
}) {
  const { targetDirectory, sourceDirectory, pattern, suffix, version, revision, disabledOnFirstInstall = [] } = options;
  const files = await readdir(sourceDirectory, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return [];
    throw error;
  });
  await mkdir(targetDirectory, { recursive: true });
  if ((await lstat(targetDirectory)).isSymbolicLink()) throw new Error("插件目录不能是符号链接");
  const statePath = resolve(targetDirectory, "bundled.json");
  const state = JSON.parse(await readFile(statePath, "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return "{}";
    throw error;
  })) as BundledState;
  let changed = false;
  for (const file of files.filter(file => file.isFile() && pattern.test(file.name))) {
    const name = file.name.slice(0, -suffix.length);
    const path = resolve(targetDirectory, file.name);
    const release = lockWorkspaceFiles([path]);
    try {
      const removed = await lstat(resolve(targetDirectory, `${name}.removed`)).catch((error: NodeJS.ErrnoException) => {
        if (error.code !== "ENOENT") throw error;
      });
      if (removed) continue;
      const source = await readFile(resolve(sourceDirectory, file.name), "utf8");
      const hash = Bun.hash(source).toString(16);
      const current = await lstat(path).catch((error: NodeJS.ErrnoException) => { if (error.code !== "ENOENT") throw error; });
      if (current && !current.isFile()) continue;
      if (current) {
        const previous = await readFile(path, "utf8");
        const previousHash = Bun.hash(previous).toString(16);
        if (previousHash === hash) {
          if (state[name]?.hash !== hash) [state[name], changed] = [{ hash, revision }, true];
          continue;
        }
        if (state[name]?.hash !== previousHash) {
          let installed: string | undefined;
          try { installed = version(previous, name); } catch { /* 无法加载，按下方备份后替换。 */ }
          if (installed !== undefined && compareSemver(version(source, name), installed) <= 0) continue;
          if (installed === undefined) {
            const backup = resolve(targetDirectory, `${file.name}.${previousHash}.invalid`);
            await writeAtomic(backup, previous, { exclusive: true, mode: 0o600 }).catch(async (error: NodeJS.ErrnoException) => {
              if (error.code !== "EEXIST" || await readFile(backup, "utf8") !== previous) throw error;
            });
          }
        }
      }
      await writeWorkspaceFile(path, source, !current);
      if (!current && !state[name] && disabledOnFirstInstall.includes(name)) {
        await writeWorkspaceFile(resolve(targetDirectory, `${name}.disabled`), "", true).catch((error: NodeJS.ErrnoException) => {
          if (error.code !== "EEXIST") throw error;
        });
      }
      [state[name], changed] = [{ hash, revision }, true];
    } finally { release(); }
  }
  if (changed) await writeAtomic(statePath, JSON.stringify(state), { mode: 0o600 });
}

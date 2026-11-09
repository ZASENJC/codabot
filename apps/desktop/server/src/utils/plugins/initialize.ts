import { cp, mkdir, readFile, readdir, writeFile } from "@coda/file";
import { resolve } from "node:path";

// 技能与团队目录只补首次安装，保留用户修改。
export default async function initializePlugins(targetDirectory: string, sourceDirectory: string) {
  const marker = resolve(targetDirectory, "initialized");
  const initialized = await readFile(marker, "utf8").catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (initialized !== null) return;
  const entries = await readdir(sourceDirectory, { withFileTypes: true }).catch((error: NodeJS.ErrnoException) => {
    if (error.code === "ENOENT") return null;
    throw error;
  });
  if (!entries) return;
  await mkdir(targetDirectory, { recursive: true });
  const files = entries.filter(file => file.isDirectory());
  if (!files.length) return;
  for (const file of files) {
    await cp(resolve(sourceDirectory, file.name), resolve(targetDirectory, file.name), { recursive: true, force: false });
  }
  await writeFile(marker, "", { flag: "wx" }).catch((error: NodeJS.ErrnoException) => {
    if (error.code !== "EEXIST") throw error;
  });
}

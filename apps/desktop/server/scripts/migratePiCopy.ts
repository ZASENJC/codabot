import { createHash } from "node:crypto";
import { isAbsolute, join, resolve } from "node:path";
import { lstat, readFile, realpath, writeAtomic } from "@coda/file";
import { normalizeWorkspacePath } from "@coda/server-kit/files";
import { lockWorkspaceFiles } from "../src/utils/workspace/locks";
import { convertPiSession } from "../src/agent/kernel/pi/convert";

// 只由操作者提供已停寫、只含副本的隔離根。不得掃描或原地升級產品的 .agent/sessions。
export async function migratePiCopy(root: string, file: string) {
  if (!isAbsolute(root) || !file.isWellFormed() || /[/\\]/.test(file) || !file.endsWith(".jsonl") || normalizeWorkspacePath(file) !== file) {
    throw new Error("invalid_copy_path");
  }
  if (!(await lstat(root)).isDirectory()) throw new Error("invalid_copy_directory");
  const directory = await realpath(root);
  const sourceDir = join(directory, "piSource"), targetDir = join(directory, "codaOutput");
  for (const dir of [sourceDir, targetDir]) {
    if (!(await lstat(dir)).isDirectory() || resolve(await realpath(dir)) !== dir) throw new Error("invalid_copy_directory");
  }
  const source = join(sourceDir, file), target = join(targetDir, file);
  const release = lockWorkspaceFiles([source, target]);
  try {
    const info = await lstat(source);
    if (!info.isFile() || info.nlink !== 1 || await realpath(source) !== source) throw new Error("invalid_copy_file");
    const original = await readFile(source);
    const output = convertPiSession(original);
    await writeAtomic(target, output, { exclusive: true });
    const hash = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");
    return { sourceSha256: hash(original), codaSha256: hash(output) };
  } finally { release(); }
}

if (import.meta.main) {
  const [root, file, ...extra] = process.argv.slice(2);
  if (!root || !file || extra.length) throw new Error("用法：bun migratePiCopy.ts <已停止寫入的隔離副本根絕對路徑> <會話.jsonl>");
  console.log(JSON.stringify(await migratePiCopy(root, file)));
}

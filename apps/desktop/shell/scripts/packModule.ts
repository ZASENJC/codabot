// 构建并签名平台无关的前端模块包（workbench / harness / science）的通用实现：
// 把本次构建的 <kind>.js / <kind>.css 复制为 <输出目录>/<kind>-<版本>.js / .css，并写入 <kind>-<版本>.sig.json。
import { $ } from "bun";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeAtomicSync } from "@coda/file";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import type { moduleReleasePayload } from "@coda/contracts/desktop";
import desktopConfig from "./desktopConfig";
import { buildEnvironment, projectDir } from "./releaseShared";
import { loadSigningKey, signPayload } from "./updateSigning";

export async function packModuleBundle<Kind extends "workbench" | "harness" | "science", FileName extends string>(options: {
  kind: Kind;
  label: string;
  packageDir: string;
  hostVersion: number;
  fileNames: readonly FileName[];
  fileLimits: Record<FileName, number>;
  outputDirectory: string;
}) {
  const outputDirectory = resolve(options.outputDirectory);
  const privateKey = loadSigningKey();
  const version = desktopConfig.app.version;
  const buildDir = mkdtempSync(join(tmpdir(), `coda${options.kind[0]!.toUpperCase()}${options.kind.slice(1)}-`));
  const files: Record<string, { sha256: string; size: number }> = {};
  try {
    await $`${process.execPath} run --cwd ${options.packageDir} build --outDir ${buildDir}`.cwd(projectDir).env(buildEnvironment());
    mkdirSync(outputDirectory, { recursive: true });
    for (const name of options.fileNames) {
      const content = readFileSync(join(buildDir, name));
      const limit = options.fileLimits[name];
      if (!content.byteLength || content.byteLength > limit) {
        throw new Error(`${name} 大小超出限制：${content.byteLength} 字节`);
      }
      files[name] = { sha256: createHash("sha256").update(content).digest("hex"), size: content.byteLength };
      writeAtomicSync(join(outputDirectory, `${options.kind}-${version}.${name.split(".").pop()}`), content, { mode: 0o644 });
    }
  } finally {
    rmSync(buildDir, { recursive: true, force: true });
  }
  const payload = { kind: options.kind, version, hostVersion: options.hostVersion, files } as moduleReleasePayload<Kind, FileName>;
  writeAtomicSync(join(outputDirectory, `${options.kind}-${version}.sig.json`), JSON.stringify(signPayload(payload, privateKey)), { mode: 0o644 });
  console.log(`已签名${options.label} ${version}（宿主接口 ${options.hostVersion}）：${Object.entries(files).map(([name, file]) => `${name} ${file.size} 字节`).join("，")}`);
}

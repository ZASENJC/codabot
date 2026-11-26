// 构建并签名平台无关的工作台包：本次构建的 workbench.js / workbench.css 复制为 <输出目录>/workbench-<版本>.js / .css，
// 签名声明写入 workbench-<版本>.sig.json（payload 见 @coda/contracts/desktop 的 workbenchReleasePayload）。
// 由 publishRelease.ts 调用，私钥只在发布时注入；隔离测试可用测试密钥单独运行。
// 用法：CODA_UPDATE_SIGNING_KEY=<PEM> bun apps/desktop/shell/scripts/packWorkbench.ts <输出目录>
import { $ } from "bun";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeAtomicSync } from "@coda/file";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { workbenchFileLimits, workbenchFileNames, workbenchHostVersion, type workbenchReleasePayload } from "@coda/contracts/desktop";
import desktopConfig from "./desktopConfig";
import { buildEnvironment, projectDir } from "./releaseShared";
import { loadSigningKey, signPayload } from "./updateSigning";

if (process.argv.length !== 3) throw new Error("用法：bun apps/desktop/shell/scripts/packWorkbench.ts <输出目录>");
const outputDirectory = resolve(process.argv[2]!);
const privateKey = loadSigningKey();
const version = desktopConfig.app.version;
const buildDir = mkdtempSync(join(tmpdir(), "codaWorkbench-"));
const files = {} as workbenchReleasePayload["files"];
try {
  await $`${process.execPath} run --cwd packages/workbench build --outDir ${buildDir}`.cwd(projectDir).env(buildEnvironment());
  mkdirSync(outputDirectory, { recursive: true });
  for (const name of workbenchFileNames) {
    const content = readFileSync(join(buildDir, name));
    if (!content.byteLength || content.byteLength > workbenchFileLimits[name]) throw new Error(`${name} 大小超出限制：${content.byteLength} 字节`);
    files[name] = { sha256: createHash("sha256").update(content).digest("hex"), size: content.byteLength };
    writeAtomicSync(join(outputDirectory, `workbench-${version}.${name.split(".").pop()}`), content, { mode: 0o644 });
  }
} finally {
  rmSync(buildDir, { recursive: true, force: true });
}
const payload: workbenchReleasePayload = { kind: "workbench", version, hostVersion: workbenchHostVersion, files };
writeAtomicSync(join(outputDirectory, `workbench-${version}.sig.json`), JSON.stringify(signPayload(payload, privateKey)), { mode: 0o644 });
console.log(`已签名工作台 ${version}（宿主接口 ${workbenchHostVersion}）：${Object.entries(files).map(([name, file]) => `${name} ${file.size} 字节`).join("，")}`);

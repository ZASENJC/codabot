// 构建并签名平台无关的 Harness 包：本次构建的 harness.js / harness.css 复制为 <输出目录>/harness-<版本>.js / .css，
// 签名声明写入 harness-<版本>.sig.json（payload 见 @coda/contracts/desktop 的 harnessReleasePayload）。
// 由 publishRelease.ts 调用，私钥只在发布时注入；隔离测试可用测试密钥单独运行。
// 用法：CODA_UPDATE_SIGNING_KEY=<PEM> bun apps/desktop/shell/scripts/packHarness.ts <输出目录>
import { harnessFileLimits, harnessFileNames, harnessHostVersion } from "@coda/contracts/desktop";
import { packModuleBundle } from "./packModule";

if (process.argv.length !== 3) throw new Error("用法：bun apps/desktop/shell/scripts/packHarness.ts <输出目录>");
await packModuleBundle({
  kind: "harness",
  label: "Harness",
  packageDir: "packages/harness",
  hostVersion: harnessHostVersion,
  fileNames: harnessFileNames,
  fileLimits: harnessFileLimits,
  outputDirectory: process.argv[2]!,
});

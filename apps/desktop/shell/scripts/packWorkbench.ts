// 构建并签名平台无关的工作台包：本次构建的 workbench.js / workbench.css 复制为 <输出目录>/workbench-<版本>.js / .css，
// 签名声明写入 workbench-<版本>.sig.json（payload 见 @coda/contracts/desktop 的 workbenchReleasePayload）。
// 由 publishRelease.ts 调用，私钥只在发布时注入；隔离测试可用测试密钥单独运行。
// 用法：CODA_UPDATE_SIGNING_KEY=<PEM> bun apps/desktop/shell/scripts/packWorkbench.ts <输出目录>
import { workbenchFileLimits, workbenchFileNames, workbenchHostVersion } from "@coda/contracts/desktop";
import { packModuleBundle } from "./packModule";

if (process.argv.length !== 3) throw new Error("用法：bun apps/desktop/shell/scripts/packWorkbench.ts <输出目录>");
await packModuleBundle({
  kind: "workbench",
  label: "工作台",
  packageDir: "packages/workbench",
  hostVersion: workbenchHostVersion,
  fileNames: workbenchFileNames,
  fileLimits: workbenchFileLimits,
  outputDirectory: process.argv[2]!,
});

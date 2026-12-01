// 构建并签名平台无关的 Science 包：本次构建的 science.js / science.css 复制为 <输出目录>/science-<版本>.js / .css，
// 签名声明写入 science-<版本>.sig.json（payload 见 @coda/contracts/desktop 的 scienceReleasePayload）。
// 由 publishRelease.ts 调用，私钥只在发布时注入；隔离测试可用测试密钥单独运行。
// 用法：CODA_UPDATE_SIGNING_KEY=<PEM> bun apps/desktop/shell/scripts/packScience.ts <输出目录>
import { scienceFileLimits, scienceFileNames, scienceHostVersion } from "@coda/contracts/desktop";
import { packModuleBundle } from "./packModule";

if (process.argv.length !== 3) throw new Error("用法：bun apps/desktop/shell/scripts/packScience.ts <输出目录>");
await packModuleBundle({
  kind: "science",
  label: "Science",
  packageDir: "packages/science",
  hostVersion: scienceHostVersion,
  fileNames: scienceFileNames,
  fileLimits: scienceFileLimits,
  outputDirectory: process.argv[2]!,
});

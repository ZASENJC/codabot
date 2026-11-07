import { $ } from "bun";
import { cpSync, existsSync, mkdirSync, realpathSync, rmSync } from "@coda/file";
import { dirname, resolve } from "node:path";
import copyDocumentPackages from "../../server/scripts/copyDocumentPackages";
import prepareMacDmg from "./macDmg";

const projectDir = resolve(import.meta.dir, "../../../..");
const mode = process.argv[2];
if (process.argv.length !== 3 || !["build", "dev", "typecheck", "package"].includes(mode!)) {
  throw new Error("用法：bun apps/desktop/shell/scripts/build.ts <build|dev|typecheck|package>");
}
const isMac = process.platform === "darwin";
const isIntelMac = isMac && process.arch === "x64";
// ACT: typecheck 只读取当前源码和已有 SDK 文件，不安装依赖或生成文件。
if (mode === "typecheck") {
  await $`${process.execPath} run tsc --project ${isIntelMac ? "compat/macIntel/tsconfig.json" : "apps/desktop/shell/tsconfig.json"}`.cwd(projectDir);
  process.exit(0);
}
if (process.env.CODA_DESKTOP_ACCOUNT_ORIGIN === undefined) throw new Error("构建桌面应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN；无需账号服务时设为空字符串。");
if (!(isMac && ["x64", "arm64"].includes(process.arch)) && !(process.platform === "win32" && process.arch === "x64")) {
  throw new Error("桌面构建需要 Windows x64 或 macOS x64/arm64 环境。");
}
if (mode === "dev") process.env.CODA_DATA_DIR ??= resolve(projectDir, "data");
if (isMac && !isIntelMac && mode !== "dev") {
  const extractor = resolve(projectDir, ".cottontail-tmp/macExtractor/extractor");
  if (!existsSync(extractor)) throw new Error("请先运行 bun apps/desktop/shell/scripts/prepareMacExtractor.ts 准备 macOS 安装器。");
}
if (!isMac) {
  const protocolDir = resolve(projectDir, "build/desktop/protocol");
  const csc = resolve(process.env.WINDIR!, "Microsoft.NET/Framework64/v4.0.30319/csc.exe");
  mkdirSync(protocolDir, { recursive: true });
  await $`${csc} /nologo /target:exe /platform:x64 /optimize+ /out:${resolve(protocolDir, "shellJob.exe")} ${resolve(projectDir, "apps/desktop/shell/native/shellJob.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /out:${resolve(protocolDir, "startupLauncher.exe")} ${resolve(projectDir, "apps/desktop/shell/native/startupLauncher.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /reference:System.Web.Extensions.dll /out:${resolve(protocolDir, "protocolLauncher.exe")} ${resolve(projectDir, "apps/desktop/shell/native/protocolLauncher.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /out:${resolve(protocolDir, "saveFileDialog.exe")} ${resolve(projectDir, "apps/desktop/shell/native/saveFileDialog.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Web.Extensions.dll /reference:System.Windows.Forms.dll /reference:Microsoft.CSharp.dll /out:${resolve(protocolDir, "updateHelper.exe")} ${resolve(projectDir, "apps/desktop/shell/native/updateHelper.cs")}`;
}
// ACT: 团队暂不打包；恢复时也在 package.json 的 dev:plugins 中加回 --filter './packages/teams/*'。
for (const script of mode === "dev" ? ["dev:plugins"] : [
  "build:tools",
  "build:nodes",
  "build:ext",
  // "build:teams",
]) {
  await $`${process.execPath} run ${script}`.cwd(projectDir);
}
const modulesOutput = resolve(projectDir, "build/modules");
mkdirSync(modulesOutput, { recursive: true });
if (existsSync(resolve(projectDir, "packages/dshHarness/package.json"))) {
  await $`${process.execPath} run --cwd packages/dshHarness build`.cwd(projectDir);
} else {
  rmSync(resolve(modulesOutput, "deepseekHarness.module.js"), { force: true });
}
await $`${process.execPath} run --filter @coda/web build`.cwd(projectDir);
await $`${process.execPath} run --filter @coda/mcp build`.cwd(projectDir);
const agentDirectory = dirname(realpathSync(Bun.resolveSync("@earendil-works/pi-coding-agent", resolve(projectDir, "apps/desktop/server"))));
const photonDirectory = dirname(Bun.resolveSync("@silvia-odwyer/photon-node", agentDirectory));
const photonOutput = resolve(projectDir, "build/desktop/photon");
rmSync(photonOutput, { recursive: true, force: true });
cpSync(photonDirectory, photonOutput, { recursive: true });
await copyDocumentPackages(resolve(projectDir, "build/desktop/node_modules"));
if (isIntelMac) {
  // ACT: 共用插件和 Web 构建；Intel Mac 仅将 SDK 适配交给独立的 1.18.1。
  await $`${process.execPath} ${resolve(projectDir, "compat/macIntel/build.ts")} ${mode === "package" ? "build" : mode}`.cwd(projectDir);
  process.exit(0);
}
const cli = resolve(projectDir, "apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs");
if (isMac && mode !== "dev") await prepareMacDmg();
await $`${process.execPath} ${cli} ${mode === "dev" ? "dev" : "build"} ${mode === "dev" ? [] : ["--env=stable"]}`.cwd(projectDir);
if (mode === "package" && !isMac) {
  await $`${process.execPath} ${resolve(import.meta.dir, "packageWindows.ts")}`.cwd(projectDir);
}

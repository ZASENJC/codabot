import { $ } from "bun";
import { cpSync, existsSync, mkdirSync, readdirSync, realpathSync, rmSync } from "@coda/file";
import { dirname, resolve } from "node:path";
import copyDocumentPackages from "../../server/scripts/copyDocumentPackages";
import prepareMacDmg from "./macDmg";

const projectDir = resolve(import.meta.dir, "../../../..");
const mode = process.argv[2];
if (process.argv.length !== 3 || !["build", "dev", "typecheck", "package"].includes(mode!)) {
  throw new Error("用法：bun apps/desktop/shell/scripts/build.ts <build|dev|typecheck|package>");
}
const isMac = process.platform === "darwin";
const isWin = process.platform === "win32";
const isLinux = process.platform === "linux";
// ACT: typecheck 只读取当前源码和已有 SDK 文件，不安装依赖或生成文件。
if (mode === "typecheck") {
  await $`${process.execPath} run tsc --project apps/desktop/shell/tsconfig.json`.cwd(projectDir);
  process.exit(0);
}
if (process.env.CODA_DESKTOP_ACCOUNT_ORIGIN === undefined) throw new Error("构建桌面应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN；无需账号服务时设为空字符串。");
if (
  !(isMac && process.arch === "arm64") &&
  !(isWin && process.arch === "x64") &&
  !(isLinux && (process.arch === "x64" || process.arch === "arm64"))
) {
  throw new Error("桌面构建需要 Windows x64、macOS arm64 或 Linux x64/arm64 环境。");
}
if (mode === "dev") process.env.CODA_DATA_DIR ??= resolve(projectDir, "data");
if (isMac) {
  const nativeDirectory = resolve(projectDir, "build/desktop/native");
  mkdirSync(nativeDirectory, { recursive: true });
  await $`xcrun swiftc -parse-as-library -O -target arm64-apple-macos13.0 ${resolve(projectDir, "apps/desktop/shell/native/audioTranscriber.swift")} -o ${resolve(nativeDirectory, "audioTranscriber")}`;
  await $`xcrun clang -dynamiclib -fobjc-arc -O2 -target arm64-apple-macos13.0 -framework Cocoa ${resolve(projectDir, "apps/desktop/shell/native/macWindow.m")} -o ${resolve(nativeDirectory, "libmacWindow.dylib")}`;
}
if (isMac && mode !== "dev") {
  const extractor = resolve(projectDir, ".cottontail-tmp/macExtractor/extractor");
  if (!existsSync(extractor)) throw new Error("请先运行 bun apps/desktop/shell/scripts/prepareMacExtractor.ts 准备 macOS 安装器。");
}
if (isWin) {
  const protocolDir = resolve(projectDir, "build/desktop/protocol");
  const csc = resolve(process.env.WINDIR!, "Microsoft.NET/Framework64/v4.0.30319/csc.exe");
  mkdirSync(protocolDir, { recursive: true });
  const overlayDir = resolve(projectDir, "build/desktop/overlay");
  rmSync(overlayDir, { recursive: true, force: true });
  mkdirSync(overlayDir, { recursive: true });
  await $`${csc} /nologo /target:exe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Web.Extensions.dll /reference:System.Net.Http.dll /out:${resolve(overlayDir, "overlayHost.exe")} ${resolve(projectDir, "apps/desktop/shell/native/overlayHost.cs")}`;
  await $`${csc} /nologo /target:exe /platform:x64 /optimize+ /out:${resolve(protocolDir, "shellJob.exe")} ${resolve(projectDir, "apps/desktop/shell/native/shellJob.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /out:${resolve(protocolDir, "startupLauncher.exe")} ${resolve(projectDir, "apps/desktop/shell/native/startupLauncher.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /reference:System.Web.Extensions.dll /out:${resolve(protocolDir, "protocolLauncher.exe")} ${resolve(projectDir, "apps/desktop/shell/native/protocolLauncher.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /out:${resolve(protocolDir, "saveFileDialog.exe")} ${resolve(projectDir, "apps/desktop/shell/native/saveFileDialog.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Web.Extensions.dll /reference:System.Windows.Forms.dll /reference:Microsoft.CSharp.dll /out:${resolve(protocolDir, "updateHelper.exe")} ${resolve(projectDir, "apps/desktop/shell/native/updateHelper.cs")}`;
}
if (isLinux) {
  // ACT: Bun 1.3.14 在 Linux 的 --filter 会误读含大写字母的工作区目录，Linux 下统一用 --cwd 构建。
  await $`${process.execPath} run build:musicAudio`.cwd(projectDir);
  for (const group of ["nodes", "tools", "ext", "teams"]) {
    const groupDir = resolve(projectDir, "packages", group);
    const outputDirectory = group === "teams" ? "agents" : group;
    if (mode !== "dev") rmSync(resolve(projectDir, "build", outputDirectory), { recursive: true, force: true });
    for (const entry of readdirSync(groupDir, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      await $`${process.execPath} run build`
        .cwd(resolve(groupDir, entry.name))
        .env({ ...process.env, NODE_ENV: mode === "dev" ? "dev" : "production" });
    }
  }
} else {
  for (const script of mode === "dev" ? ["dev:plugins"] : [
    "build:tools",
    "build:nodes",
    "build:ext",
    "build:teams",
  ]) {
    await $`${process.execPath} run ${script}`.cwd(projectDir);
  }
}
const modulesOutput = resolve(projectDir, "build/modules");
mkdirSync(modulesOutput, { recursive: true });
if (existsSync(resolve(projectDir, "packages/dshHarness/package.json"))) {
  await $`${process.execPath} run --cwd packages/dshHarness build`.cwd(projectDir);
} else {
  rmSync(resolve(modulesOutput, "deepseekHarness.module.js"), { force: true });
}
await $`${process.execPath} run --cwd apps/desktop/web build`.cwd(projectDir);
await $`${process.execPath} run --cwd packages/mcp build`.cwd(projectDir);
const agentDirectory = dirname(realpathSync(Bun.resolveSync("@earendil-works/pi-coding-agent", resolve(projectDir, "apps/desktop/server"))));
const photonDirectory = dirname(Bun.resolveSync("@silvia-odwyer/photon-node", agentDirectory));
const photonOutput = resolve(projectDir, "build/desktop/photon");
rmSync(photonOutput, { recursive: true, force: true });
cpSync(photonDirectory, photonOutput, { recursive: true });
await copyDocumentPackages(resolve(projectDir, "build/desktop/node_modules"));
const cli = resolve(projectDir, "apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs");
if (isMac && mode !== "dev") await prepareMacDmg();
await $`${process.execPath} ${cli} ${mode === "dev" ? "dev" : "build"} ${mode === "dev" ? [] : ["--env=stable"]}`.cwd(projectDir);
if (mode === "package" && isWin) {
  await $`${process.execPath} ${resolve(import.meta.dir, "packageWindows.ts")}`.cwd(projectDir);
} else if (mode === "package" && isLinux) {
  await $`${process.execPath} ${resolve(import.meta.dir, "packageLinux.ts")}`.cwd(projectDir);
}

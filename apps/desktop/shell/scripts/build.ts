import { $ } from "bun";
import { cpSync, existsSync, mkdirSync, readdirSync, realpathSync, rmSync } from "@coda/file";
import { dirname, resolve } from "node:path";
import copyDocumentPackages from "../../server/scripts/copyDocumentPackages";
import prepareMacDmg from "./macDmg";

const projectDir = resolve(import.meta.dir, "../../../..");
const mode = process.argv[2];
if (process.argv.length !== 3 || !["build", "dev", "typecheck", "package", "tauri"].includes(mode!)) {
  throw new Error("用法：bun apps/desktop/shell/scripts/build.ts <build|dev|typecheck|package|tauri>");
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
if (process.env.CODA_DESKTOP_RUNTIME === "bridge") {
  const helper = process.env.CODA_DESKTOP_UPDATE_HELPER;
  if (!helper || !existsSync(helper)) throw new Error("橋接建置缺少原生更新助手");
  const directory = resolve(projectDir, "build/desktop/native");
  mkdirSync(directory, { recursive: true });
  cpSync(helper, resolve(directory, isWin ? "codaUpdate.exe" : "codaUpdate"));
}
// 在 /Applications 下找一个带 macOS 26 SDK 的 Xcode，返回它的 Developer 目录；找不到返回 undefined。
// audioTranscriber.swift 使用 macOS 26 SDK 的 SpeechTranscriber 等 API：deployment target 保持 13.0
//（运行时经 @available 降级），但必须用含 macOS 26 SDK 的工具链编译；CI 的 macos-15 镜像默认选中
// Xcode 16.4（macosx15.5 SDK），找不到这些符号，所以显式挑一个带 MacOSX26 SDK 的 Xcode。
// 本机常用的是 CommandLineTools（SDK 较新），找不到匹配 Xcode 时回退默认工具链。
async function findMacos26DeveloperDir(): Promise<string | undefined> {
  const applications = "/Applications";
  let entries: string[];
  try {
    entries = readdirSync(applications);
  } catch {
    return undefined;
  }
  const xcodes = entries
    .filter(name => /^Xcode.*\.app$/i.test(name))
    .map(name => resolve(applications, name))
    // 版本高的排前面，优先用新工具链。
    .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
  for (const app of xcodes) {
    const sdks = resolve(app, "Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs");
    let hasMacos26 = false;
    try {
      hasMacos26 = readdirSync(sdks).some(name => /^MacOSX2[6-9]\.sdk$/i.test(name) || (/^MacOSX\.sdk$/i.test(name) && sdkIsAtLeast26(resolve(sdks, name))));
    } catch {
      continue;
    }
    if (hasMacos26) return resolve(app, "Contents/Developer");
  }
  return undefined;
}

// MacOSX.sdk 是符号链接，读它的真实版本判断是否 >= 26。
function sdkIsAtLeast26(sdkLink: string): boolean {
  try {
    const target = realpathSync(sdkLink);
    const match = /MacOSX(\d+)\.sdk$/i.exec(target);
    return match ? Number(match[1]) >= 26 : false;
  } catch {
    return false;
  }
}

if (isMac) {
  const nativeDirectory = resolve(projectDir, "build/desktop/native");
  mkdirSync(nativeDirectory, { recursive: true });
  const macSdk = await findMacos26DeveloperDir();
  const compileEnv = macSdk ? { ...process.env, DEVELOPER_DIR: macSdk } : process.env;
  await $`xcrun swiftc -parse-as-library -O -target arm64-apple-macos13.0 ${resolve(projectDir, "apps/desktop/shell/native/audioTranscriber.swift")} -o ${resolve(nativeDirectory, "audioTranscriber")}`.env(compileEnv);
  // 系统音频律动用 Process Tap（macOS 14.2+），运行时按 @available 判断，较早系统退出码 2。
  await $`xcrun swiftc -parse-as-library -O -target arm64-apple-macos13.0 ${resolve(projectDir, "apps/desktop/shell/native/systemAudioTap.swift")} -o ${resolve(nativeDirectory, "systemAudioTap")}`.env(compileEnv);
  if (mode !== "tauri") {
    await $`xcrun clang -dynamiclib -fobjc-arc -O2 -target arm64-apple-macos13.0 -framework Cocoa -framework QuartzCore ${resolve(projectDir, "apps/desktop/shell/native/macWindow.m")} -o ${resolve(nativeDirectory, "libmacWindow.dylib")}`.env(compileEnv);
  }
}
if (isMac && mode !== "dev" && mode !== "tauri") {
  const extractor = resolve(projectDir, ".cottontail-tmp/macExtractor/extractor");
  if (!existsSync(extractor)) throw new Error("请先运行 bun apps/desktop/shell/scripts/prepareMacExtractor.ts 准备 macOS 安装器。");
}
if (isWin && mode !== "tauri") {
  const protocolDir = resolve(projectDir, "build/desktop/protocol");
  const csc = resolve(process.env.WINDIR!, "Microsoft.NET/Framework64/v4.0.30319/csc.exe");
  const winIcon = resolve(projectDir, "apps/desktop/shell/assets/icon.ico");
  mkdirSync(protocolDir, { recursive: true });
  const overlayDir = resolve(projectDir, "build/desktop/overlay");
  rmSync(overlayDir, { recursive: true, force: true });
  mkdirSync(overlayDir, { recursive: true });
  await $`${csc} /nologo /target:exe /platform:x64 /optimize+ /win32icon:${winIcon} /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Web.Extensions.dll /reference:System.Net.Http.dll /out:${resolve(overlayDir, "overlayHost.exe")} ${resolve(projectDir, "apps/desktop/shell/native/overlayHost.cs")}`;
  await $`${csc} /nologo /target:exe /platform:x64 /optimize+ /win32icon:${winIcon} /out:${resolve(protocolDir, "systemAudioLoopback.exe")} ${resolve(projectDir, "apps/desktop/shell/native/systemAudioLoopback.cs")}`;
  await $`${csc} /nologo /target:exe /platform:x64 /optimize+ /win32icon:${winIcon} /out:${resolve(protocolDir, "shellJob.exe")} ${resolve(projectDir, "apps/desktop/shell/native/shellJob.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /win32icon:${winIcon} /reference:System.Windows.Forms.dll /out:${resolve(protocolDir, "startupLauncher.exe")} ${resolve(projectDir, "apps/desktop/shell/native/startupLauncher.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /win32icon:${winIcon} /reference:System.Windows.Forms.dll /reference:System.Web.Extensions.dll /out:${resolve(protocolDir, "protocolLauncher.exe")} ${resolve(projectDir, "apps/desktop/shell/native/protocolLauncher.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /win32icon:${winIcon} /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /out:${resolve(protocolDir, "saveFileDialog.exe")} ${resolve(projectDir, "apps/desktop/shell/native/saveFileDialog.cs")}`;
  await $`${csc} /nologo /target:winexe /platform:x64 /optimize+ /win32icon:${winIcon} /reference:System.Web.Extensions.dll /reference:System.Windows.Forms.dll /reference:Microsoft.CSharp.dll /out:${resolve(protocolDir, "updateHelper.exe")} ${resolve(projectDir, "apps/desktop/shell/native/updateHelper.cs")}`;
}
if (isLinux) {
  // ACT: Bun 1.3.14 在 Linux 的 --filter 会误读含大写字母的工作区目录，Linux 下统一用 --cwd 构建。
  // 只构建有 package.json 的目录：已删除插件被忽略的残留（如 node_modules）检出后仍在，否则 bun run 会向上落到根 build 脚本。
  await $`${process.execPath} run build:musicAudio`.cwd(projectDir);
  for (const group of ["nodes", "tools", "ext", "teams"]) {
    const groupDir = resolve(projectDir, "packages", group);
    const outputDirectory = group === "teams" ? "agents" : group;
    if (mode !== "dev") rmSync(resolve(projectDir, "build", outputDirectory), { recursive: true, force: true });
    for (const entry of readdirSync(groupDir, { withFileTypes: true })) {
      if (!entry.isDirectory() || !existsSync(resolve(groupDir, entry.name, "package.json"))) continue;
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
// 桌面前端不打包工作台，运行时加载本机下载的签名包；dev 模式照旧打包（未发布的版本在更新源上没有工作台包）。
// 前端构建与 electrobun.config.ts 的 codaWorkbenchSource 读同一个变量，两边一致。
process.env.CODA_WEB_WORKBENCH = mode === "dev" || (mode === "tauri" && process.env.CODA_WEB_WORKBENCH === "bundled") ? "bundled" : "installed";
await $`${process.execPath} run --cwd apps/desktop/web build`.cwd(projectDir);
await $`${process.execPath} run --cwd packages/mcp build`.cwd(projectDir);
const agentDirectory = dirname(realpathSync(Bun.resolveSync("@earendil-works/pi-coding-agent", resolve(projectDir, "apps/desktop/server"))));
const photonDirectory = dirname(Bun.resolveSync("@silvia-odwyer/photon-node", agentDirectory));
const photonOutput = resolve(projectDir, "build/desktop/photon");
rmSync(photonOutput, { recursive: true, force: true });
cpSync(photonDirectory, photonOutput, { recursive: true });
await copyDocumentPackages(resolve(projectDir, "build/desktop/node_modules"));
if (mode === "tauri") {
  const { default: stage } = await import("./stage");
  await stage(projectDir);
  process.exit(0);
}
const cli = resolve(projectDir, "apps/desktop/shell/node_modules/electrobun/bin/electrobun.cjs");
if (isMac && mode !== "dev") await prepareMacDmg();
await $`${process.execPath} ${cli} ${mode === "dev" ? "dev" : "build"} ${mode === "dev" ? [] : ["--env=stable"]}`.cwd(projectDir);
if (mode === "package" && isWin) {
  await $`${process.execPath} ${resolve(import.meta.dir, "packageWindows.ts")}`.cwd(projectDir);
} else if (mode === "package" && isLinux) {
  await $`${process.execPath} ${resolve(import.meta.dir, "packageLinux.ts")}`.cwd(projectDir);
}

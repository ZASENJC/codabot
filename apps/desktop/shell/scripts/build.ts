import { $ } from "bun";
import { existsSync, mkdirSync, readdirSync, realpathSync, rmSync } from "@coda/file";
import { resolve } from "node:path";
import desktopConfig, { productEnv } from "./desktopConfig";
import stage from "./stage";

const projectDir = resolve(import.meta.dir, "../../../..");
const profile = desktopConfig.app;
const isMac = process.platform === "darwin";
const isLinux = process.platform === "linux";
if (process.env.CODA_DESKTOP_ACCOUNT_ORIGIN === undefined) throw new Error("构建桌面应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN；无需账号服务时设为空字符串。");
if (
  !(isMac && process.arch === "arm64") &&
  !(process.platform === "win32" && process.arch === "x64") &&
  !(isLinux && process.arch === "x64")
) {
  throw new Error("桌面构建需要 Windows x64、macOS arm64 或 Linux x64 环境。");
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
  // 系统级离线 OCR（macOS 13.0+ Vision 实况文本 + PDFKit 渲染）。
  await $`xcrun swiftc -parse-as-library -O -target arm64-apple-macos13.0 ${resolve(projectDir, "apps/desktop/shell/native/systemOcr.swift")} -o ${resolve(nativeDirectory, "systemOcr")}`.env(compileEnv);
}
if (isLinux) {
  // ACT: Bun 1.3.14 在 Linux 的 --filter 会误读含大写字母的工作区目录，Linux 下统一用 --cwd 构建。
  // 只构建有 package.json 的目录：已删除插件被忽略的残留（如 node_modules）检出后仍在，否则 bun run 会向上落到根 build 脚本。
  if (profile.copyWorkAssets) {
    await $`${process.execPath} run build:musicAudio`.cwd(projectDir);
  }
  const groups = profile.copyWorkAssets ? ["nodes", "tools", "ext", "teams"] : ["tools"];
  for (const group of groups) {
    const groupDir = resolve(projectDir, "packages", group);
    const outputDirectory = group === "teams" ? "agents" : group;
    if (group === "tools") {
      rmSync(resolve(projectDir, "build/toolsV2"), { recursive: true, force: true });
    } else {
      rmSync(resolve(projectDir, "build", outputDirectory), { recursive: true, force: true });
    }
    for (const entry of readdirSync(groupDir, { withFileTypes: true })) {
      if (!entry.isDirectory() || !existsSync(resolve(groupDir, entry.name, "package.json"))) continue;
      if (group === "tools") {
        await $`${process.execPath} run build:v2`
          .cwd(resolve(groupDir, entry.name))
          .env({ ...process.env, NODE_ENV: "production" });
      } else {
        await $`${process.execPath} run build`
          .cwd(resolve(groupDir, entry.name))
          .env({ ...process.env, NODE_ENV: "production" });
      }
    }
  }
} else {
  rmSync(resolve(projectDir, "build/toolsV2"), { recursive: true, force: true });
  await $`${process.execPath} run --filter './packages/tools/*' build:v2`
    .cwd(projectDir)
    .env({ ...process.env, NODE_ENV: "production" });
  if (profile.copyWorkAssets) {
    for (const script of [
      "build:nodes",
      "build:ext",
      "build:teams",
    ]) {
      await $`${process.execPath} run ${script}`.cwd(projectDir);
    }
  }
}
const webEnv: NodeJS.ProcessEnv = {
  ...process.env,
  ...productEnv(profile),
  CODA_WEB_WORKBENCH: process.env.CODA_WEB_WORKBENCH ?? profile.workbenchMode,
  CODA_WEB_HARNESS: process.env.CODA_WEB_HARNESS ?? profile.harnessMode,
  CODA_WEB_SCIENCE: process.env.CODA_WEB_SCIENCE ?? profile.scienceMode,
};
await $`${process.execPath} run --cwd apps/desktop/web build`.cwd(projectDir).env(webEnv);
await stage(projectDir);

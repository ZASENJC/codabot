import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeAtomicSync } from "@coda/file";
import { randomUUID } from "node:crypto";
import { file } from "@coda/file/bun";
import { dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import desktopConfig, { updatePublicKeys } from "../../../../electrobun.config";
import { buildEnvironment, desktopRuntime, linuxInstallers, releaseManifest, tauriStage } from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { initial: { type: "boolean" }, auto: { type: "boolean" } },
});
const versionPattern = /^\d+\.\d+\.\d+(?:-(?:dev|alpha|beta|rc)\.[1-9]\d*)?$/;
const version = positionals[0];
if (positionals.length !== 1 || !version || !versionPattern.test(version)) {
  throw new Error("用法：bun run release:desktop 2.0.1[-rc.1] [--auto | --initial]；--auto 在更新源没有基线时自动构建首次版本。");
}
if (values.initial && values.auto) throw new Error("--initial 与 --auto 不能同时使用。");
if (process.env.CODA_DESKTOP_ACCOUNT_ORIGIN === undefined) throw new Error("构建桌面应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN；无需账号服务时设为空字符串。");
const isMac = process.platform === "darwin";
const isWin = process.platform === "win32";
const isLinux = process.platform === "linux";
if (
  (!isMac || process.arch !== "arm64") &&
  (!isWin || process.arch !== "x64") &&
  (!isLinux || (process.arch !== "x64" && process.arch !== "arm64"))
) {
  throw new Error("增量发布需在 Windows x64、macOS arm64 或 Linux x64/arm64 本机执行。");
}

const projectDir = resolve(import.meta.dirname, "../../../..");
const platform = isMac ? "macos" : isWin ? "win" : "linux";
const targetFolder = isMac ? "macArm64" : isLinux ? (process.arch === "arm64" ? "linuxArm64" : "linuxX64") : "";
const releasesDir = join(projectDir, "build/desktop/releases", targetFolder);
const releaseDir = join(releasesDir, version);
const runtime = desktopRuntime();
const tauri = runtime === "tauri";
const artifactDir = tauri ? join(tauriStage(), "artifacts") : resolve(projectDir, desktopConfig.build.artifactFolder);
const manifestName = releaseManifest(`stable-${platform}-${process.arch}-update.json`);
const prefix = manifestName.slice(0, -"-update.json".length);
const expectedArchive = `${prefix}-${desktopConfig.app.name.replace(/\s+/g, "")}${isMac ? ".app" : ""}.tar.zst`;
const releaseBaseUrl = desktopConfig.release.baseUrl.replace(/\/+$/, "");
const manifestUrl = releaseBaseUrl ? `${releaseBaseUrl}/${manifestName}` : "";
if (existsSync(releaseDir)) throw new Error(`版本已保留，请使用新版本号：${releaseDir}`);

let previousResponse: Response | undefined;
if (!values.initial) {
  if (!manifestUrl) {
    throw new Error("尚未配置桌面端发布基线地址（release.baseUrl），请先配置发布基线或使用 --initial 构建首次完整版本。");
  }
  console.log(`读取构建基线：${manifestUrl}`);
  try {
    previousResponse = await fetch(manifestUrl, {
      signal: AbortSignal.timeout(30000),
    });
  } catch (error) {
    throw new Error("无法读取上一版本，请检查更新地址与网络；为避免漏打补丁，已停止构建。", { cause: error });
  }
}
let initial = values.initial || (values.auto && previousResponse?.status === 404);
let previousHash: string | undefined;
let previousVersion: string | undefined;
if (!initial) {
  if (!previousResponse?.ok) {
    throw new Error(previousResponse?.status === 404
      ? "更新源尚无基线，请使用 --initial 或 --auto 构建首次版本。"
      : `读取上一版本失败（HTTP ${previousResponse?.status}），已停止构建。`);
  }
  const previous = await previousResponse.json().catch((error) => {
    throw new Error(`上一版本清单不是有效 JSON：${manifestUrl}（Content-Type: ${previousResponse.headers.get("content-type") || "未提供"}）`, { cause: error });
  });
  if (!previous || previous.platform !== platform || previous.arch !== process.arch ||
      typeof previous.hash !== "string" || !/^[a-zA-Z0-9]+$/.test(previous.hash) ||
      typeof previous.version !== "string" || !versionPattern.test(previous.version)) {
    throw new Error("更新清单的平台、架构、版本或 Hash 无效。");
  }
  if (previous.identifier !== desktopConfig.app.identifier || previous.channel !== "stable") {
    throw new Error("更新清单的应用标识或通道不一致。");
  }
  const archive = previous.artifact?.file;
  if (typeof archive !== "string" || !archive.startsWith(`${prefix}-`) || !/^[a-zA-Z0-9][a-zA-Z0-9._-]*\.tar\.zst$/.test(archive)) {
    throw new Error("更新清单的归档名称无效。");
  }
  if (Bun.semver.order(version.replace("-dev.", "-0."), previous.version.replace("-dev.", "-0.")) <= 0) {
    throw new Error(`新版本 ${version} 必须高于服务器版本 ${previous.version}。`);
  }
  if (archive !== expectedArchive) {
    if (!values.auto) {
      throw new Error(`更新清单的归档名称（${archive}）与当前应用（${expectedArchive}）不一致，请使用 --initial 或 --auto。`);
    }
    initial = true;
    console.log(`远程基线归档（${archive}）与当前应用（${expectedArchive}）不一致，改按首次完整版本构建：${version}`);
  } else {
    previousHash = previous.hash;
    previousVersion = previous.version;
    console.log(`构建增量更新：${previous.version} → ${version}`);
  }
} else {
  console.log(`构建首次完整版本：${version}，不生成增量补丁。`);
}

const buildEnv: NodeJS.ProcessEnv = { ...buildEnvironment(), appVersion: version };
if (runtime !== "electrobun") {
  // 讓 Cargo 本身回報實際執行檔，不猜 target、profile 或 CARGO_TARGET_DIR。
  const output = await $`cargo build --locked --release -p coda-core --bin codaUpdate --message-format=json`.cwd(projectDir).env(buildEnv).quiet().text();
  const executable = output.trim().split("\n").map(line => JSON.parse(line))
    .find(entry => entry.reason === "compiler-artifact" && entry.target.name === "codaUpdate" && entry.executable)?.executable;
  if (typeof executable !== "string") throw new Error("找不到本平台更新助手，未建立安裝包");
  buildEnv.CODA_DESKTOP_UPDATE_HELPER = realpathSync(executable);
}
if (tauri) {
  const hash = randomUUID().replaceAll("-", "");
  const env = { ...buildEnv, CODA_DESKTOP_BUILD_HASH: hash };
  const stage = tauriStage();
  await $`${process.execPath} run --cwd apps/desktop/shell package:tauri`.cwd(projectDir).env(env);
  const name = isMac ? "Coda Bot.app" : "CodaBot";
  const resources = join(stage, name, isMac ? "Contents/Resources" : "Resources");
  const built = await file(join(resources, "version.json")).json();
  if (built.updateTrack !== "tauri" || built.identifier !== desktopConfig.app.identifier || built.channel !== "stable" || built.hash !== hash || built.version !== version ||
    !existsSync(join(resources, "app/sidecar.js")) || !existsSync(join(resources, "app", isWin ? "codaUpdate.exe" : "codaUpdate"))) {
    throw new Error("Tauri 產物缺少助手、sidecar，或簽名前內嵌的版本資訊不符");
  }
  mkdirSync(artifactDir, { recursive: true });
  const scratch = mkdtempSync(join(stage, "archive"));
  try {
    const tar = isWin ? join(process.env.SystemRoot ?? "C:\\Windows", "System32/tar.exe") : "tar";
    await $`${tar} -cf ${join(scratch, "app.tar")} -C ${stage} ${name}`.cwd(projectDir).env({ ...env, COPYFILE_DISABLE: "1" });
    const delta = previousHash ? [releaseBaseUrl, previousVersion!, previousHash, join(scratch, `${prefix}-${previousHash}.patch`)] : [];
    await $`cargo run --locked --release -p coda-core --bin pack -- ${join(scratch, "app.tar")} ${join(scratch, expectedArchive)} ${delta}`.cwd(projectDir).env(env);
    for (const artifact of [expectedArchive, ...(previousHash ? [`${prefix}-${previousHash}.patch`] : [])]) copyFileSync(join(scratch, artifact), join(artifactDir, artifact));
    writeAtomicSync(join(artifactDir, manifestName), JSON.stringify({ schemaVersion: 1, identifier: built.identifier, channel: "stable", version, hash, platform, arch: process.arch, artifact: { file: expectedArchive } }));
    if (isMac) copyFileSync(join(stage, "macos-arm64-CodaBot.dmg"), join(artifactDir, "macos-arm64-CodaBot.dmg"));
    else await $`${process.execPath} ${isWin ? "apps/desktop/shell/scripts/packageWindows.ts" : "apps/desktop/shell/scripts/packageLinux.ts"}`.cwd(projectDir).env(env);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
} else await $`${process.execPath} run package:desktop`
  .cwd(projectDir)
  .env({ ...buildEnv, generateUpdatePatch: initial ? "0" : "1" });

// ACT: 本机 SDK 产物直接读取，完整清单校验仅用于远程基线。
const manifest = await file(join(artifactDir, manifestName)).json();
if (manifest.version !== version) {
  throw new Error("本次构建的更新 JSON 与请求版本不一致。");
}
const names: string[] = [manifest.artifact.file];
if (isMac) {
  const installers = readdirSync(artifactDir).filter((name) => name.endsWith(".dmg"));
  if (installers.length !== 1) throw new Error("Mac 发布必须包含且仅包含一个 DMG 安装包。");
  names.push(installers[0]!);
} else if (isLinux) {
  names.push(...linuxInstallers(version, process.arch));
} else names.push(`coda-${version}-Setup.exe`);
if (previousHash) names.push(`${prefix}-${previousHash}.patch`);
for (const name of names) {
  if (!existsSync(join(artifactDir, name))) throw new Error(`构建产物缺失，未创建发布快照：${name}`);
}
mkdirSync(releasesDir, { recursive: true });
mkdirSync(releaseDir);
try {
  for (const name of [...names, manifestName]) copyFileSync(join(artifactDir, name), join(releaseDir, name));
} catch (error) {
  if (dirname(realpathSync(releaseDir)) !== realpathSync(releasesDir)) throw new Error("拒绝清理发布目录以外的路径。", { cause: error });
  rmSync(releaseDir, { recursive: true });
  throw error;
}
console.log(`版本快照：${releaseDir}`);
if (!updatePublicKeys.trim()) console.warn("未设置 CODA_DESKTOP_UPDATE_PUBLIC_KEYS，此版本客户端无法验证签名，也就无法应用内更新。");
console.log("签名与发布统一经 publishRelease.ts（自构建与 CI 链路会自动调用）；自建更新服务器的发布方式见 docs/development.md。");

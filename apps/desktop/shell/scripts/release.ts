import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeAtomicSync } from "@coda/file";
import { file } from "@coda/file/bun";
import { randomUUID } from "node:crypto";
import { join } from "node:path";
import { parseArgs } from "node:util";
import desktopConfig, { productEnv, updatePublicKeys } from "./desktopConfig";
import { buildEnvironment, bunLayout, compareVersions, desktopTarget, layoutFiles, nativeLayout, parseLayoutVersion, parseVersion, productReleaseDir, projectDir, releaseArchive, targetsForProduct, tauriStage, versionPattern } from "./releaseShared";

const profile = desktopConfig.app;
const productTargets = targetsForProduct(profile.product);
const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { initial: { type: "boolean" }, auto: { type: "boolean" }, packageOnly: { type: "boolean" } },
});
if (values.packageOnly ? positionals.length || values.initial || values.auto : positionals.length !== 1 || (values.initial && values.auto)) {
  throw new Error("用法：release.ts <版本> [--auto | --initial] 或 release.ts --packageOnly");
}
const version = parseVersion(values.packageOnly ? profile.version : positionals[0]);
if (process.env.CODA_DESKTOP_ACCOUNT_ORIGIN === undefined) throw new Error("构建桌面应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN；无需账号服务时设为空字符串。");
const target = desktopTarget();
const isMac = target === "macArm64";
const isWin = target === "windowsX64";
const platform = isMac ? "macos" : isWin ? "win" : "linux";
const stage = tauriStage();
const artifactDir = join(stage, "artifacts");
const releaseDir = productReleaseDir(target, version, profile.product);
const releasesDir = join(releaseDir, "..");
if (!values.packageOnly && existsSync(releaseDir)) throw new Error(`版本已保留，请使用新版本号：${releaseDir}`);
const manifestName = productTargets[target].manifest!;
const archiveName = releaseArchive(manifestName, profile.product);
const baseUrl = desktopConfig.release.baseUrl.replace(/\/+$/, "");

if (process.env.CODA_LOCAL_MODULES === "1") throw new Error("CODA_LOCAL_MODULES 只用于本机自用构建，不能用于发布");

async function previousRelease() {
  if (values.initial || values.packageOnly) return;
  if (!baseUrl) throw new Error("增量构建需要配置 Tauri 更新源，首次完整构建请使用 --initial。");
  const response = await fetch(`${baseUrl}/${manifestName}`, { signal: AbortSignal.timeout(30_000), redirect: "error" });
  if (values.auto && response.status === 404) return;
  if (!response.ok) throw new Error(`读取 Tauri 更新基线失败（HTTP ${response.status}）：${manifestName}`);
  const previous = await response.json();
  if (previous?.schemaVersion !== 1 || previous.platform !== platform || previous.arch !== process.arch || previous.identifier !== profile.identifier ||
      previous.channel !== "stable" || typeof previous.version !== "string" || !versionPattern.test(previous.version) ||
      typeof previous.hash !== "string" || !/^[a-zA-Z0-9]{1,64}$/.test(previous.hash) || previous.artifact?.file !== archiveName) {
    throw new Error(`Tauri 基线清单的平台、标识、版本、Hash 或归档名无效：${manifestName}`);
  }
  const previousLayout = parseLayoutVersion(previous.layoutVersion);
  if (compareVersions(version, previous.version) <= 0) throw new Error(`新版本 ${version} 必须高于服务器版本 ${previous.version}`);
  return { version: previous.version as string, hash: previous.hash as string, layoutVersion: previousLayout };
}

const previous = await previousRelease();
console.log(previous ? `读取到服务器基线：${previous.version}（布局 ${previous.layoutVersion}）→ ${version}` : `构建 Tauri 完整包（${profile.name}）：${version}`);
const hash = randomUUID().replaceAll("-", "");
const env = { ...buildEnvironment(), ...productEnv(profile), appVersion: version, CODA_DESKTOP_BUILD_HASH: hash };
await $`${process.execPath} run --cwd apps/desktop/shell package:tauri`.cwd(projectDir).env(env);
const name = isMac ? profile.topDirMac : profile.topDirOther;
const resources = join(stage, name, isMac ? "Contents/Resources" : "Resources");
const built = await file(join(resources, "version.json")).json();
const layoutVersion = built.layoutVersion === bunLayout || built.layoutVersion === nativeLayout ? built.layoutVersion : undefined;
if (built.updateTrack !== "tauri" || built.identifier !== profile.identifier || built.channel !== "stable" || built.hash !== hash || built.version !== version ||
    layoutVersion === undefined || layoutFiles(layoutVersion, platform).some(path => !existsSync(join(stage, name, path)))) {
  throw new Error("Tauri 产物缺少该布局必需文件，或内嵌版本信息与布局版本不符");
}
const canPatch = previous !== undefined && previous.layoutVersion === layoutVersion;
if (previous && !canPatch) {
  console.log(`布局版本由 ${previous.layoutVersion} 变更为 ${layoutVersion}，跳过跨布局差分补丁，仅生成完整包`);
}
mkdirSync(artifactDir, { recursive: true });
const scratch = mkdtempSync(join(stage, "archive"));
const patch = canPatch ? manifestName.replace(/update\.json$/, `${previous.hash}.patch`) : undefined;
try {
  const tar = isWin ? join(process.env.SystemRoot ?? "C:\\Windows", "System32/tar.exe") : "tar";
  const appTar = join(scratch, "app.tar");
  await $`${tar} -cf ${appTar} -C ${stage} ${name}`.cwd(projectDir).env({ ...env, COPYFILE_DISABLE: "1" });
  // Rust pack 对同轨道、同布局上一版核验 Ed25519 签名及原始 tar 摘要后才生成差分。
  const delta = canPatch && patch ? [baseUrl, previous.version, previous.hash, join(artifactDir, patch)] : [];
  await $`cargo run --locked --release -p coda-core --bin pack -- ${appTar} ${join(artifactDir, archiveName)} ${delta}`.cwd(projectDir).env(env);
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
writeAtomicSync(join(artifactDir, manifestName), JSON.stringify({
  schemaVersion: 1, identifier: built.identifier, channel: "stable", version, hash, platform, arch: process.arch, layoutVersion, artifact: { file: archiveName },
}));
const installers = productTargets[target].installers(version);
if (isMac) copyFileSync(join(stage, installers[0]!), join(artifactDir, installers[0]!));
else await $`${process.execPath} ${isWin ? "apps/desktop/shell/scripts/packageWindows.ts" : "apps/desktop/shell/scripts/packageLinux.ts"}`.cwd(projectDir).env(env);

if (values.packageOnly) {
  console.log(`安装包：${installers.map(name => join(artifactDir, name)).join("、")}`);
  process.exit(0);
}
mkdirSync(releasesDir, { recursive: true });
mkdirSync(releaseDir);
try {
  for (const item of [manifestName, archiveName, ...installers, ...(patch ? [patch] : [])]) copyFileSync(join(artifactDir, item), join(releaseDir, item));
} catch (error) {
  rmSync(releaseDir, { recursive: true });
  throw error;
}
console.log(`版本快照：${releaseDir}`);
if (!updatePublicKeys.trim()) console.warn("未设置 CODA_DESKTOP_UPDATE_PUBLIC_KEYS，此版本客户端无法验证更新签名。");

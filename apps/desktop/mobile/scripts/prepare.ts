import { existsSync, mkdir, writeAtomic } from "@coda/file";
import { file } from "@coda/file/bun";
import { join } from "node:path";
import {
  androidProjectRoot, buildRoot, gradleLauncherPath, gradleProjectCache, gradleSha256,
  gradleUserHome, gradleVersion, projectRoot, requireFile, resolveTauriAndroidDirs,
} from "./androidToolchain";

const windows = process.platform === "win32";
const exe = windows ? ".exe" : "";

function unzipCommand(windowsScript: string, unixScript: string) {
  return windows
    ? ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", `$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName System.IO.Compression.FileSystem; ${windowsScript}`]
    : ["sh", "-c", `set -e; ${unixScript}`];
}

const sdkRoot = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
if (!sdkRoot) throw new Error("请设置 ANDROID_HOME 为 Android SDK 目录。");
const java = process.env.JAVA_HOME ? join(process.env.JAVA_HOME, "bin", `java${exe}`) : Bun.which(`java${exe}`);
if (!java || !existsSync(java)) throw new Error("请设置 JAVA_HOME 为 JDK 17 或更高版本目录。");
const cargo = requireFile(Bun.which(`cargo${exe}`) || `cargo${exe}`, "请先安装 Rust 与 cargo。");

const gradleRoot = join(buildRoot, "gradle");
const gradleArchive = join(gradleRoot, `gradle-${gradleVersion}-bin.zip`);
await mkdir(gradleRoot, { recursive: true });
if (!existsSync(gradleArchive)) {
  const url = `https://services.gradle.org/distributions/gradle-${gradleVersion}-bin.zip`;
  console.log(`下载 Gradle ${gradleVersion}`);
  const response = await fetch(url);
  if (!response.ok) throw new Error(`下载 Gradle 失败：HTTP ${response.status} ${url}`);
  const bytes = new Uint8Array(await response.arrayBuffer());
  if (new Bun.CryptoHasher("sha256").update(bytes).digest("hex") !== gradleSha256) throw new Error("Gradle 下载校验失败");
  await writeAtomic(gradleArchive, bytes);
}
if (new Bun.CryptoHasher("sha256").update(await file(gradleArchive).arrayBuffer()).digest("hex") !== gradleSha256) {
  throw new Error(`Gradle 缓存校验失败，请移除后重新执行 bun run --cwd apps/desktop/mobile setup：${gradleArchive}`);
}
if (!existsSync(gradleLauncherPath)) {
  const extraction = Bun.spawn(unzipCommand(
    "[System.IO.Compression.ZipFile]::ExtractToDirectory($env:mobileArchive, $env:mobileDestination)",
    'unzip -q -o "$mobileArchive" -d "$mobileDestination"',
  ), { env: { ...process.env, mobileArchive: gradleArchive, mobileDestination: gradleRoot }, stdout: "inherit", stderr: "inherit" });
  if (await extraction.exited !== 0) throw new Error("解压 Gradle 失败");
}

const cargoFetch = Bun.spawn([cargo, "fetch", "--locked"], {
  cwd: projectRoot,
  env: process.env,
  stdout: "inherit",
  stderr: "inherit",
});
if (await cargoFetch.exited !== 0) throw new Error("cargo fetch --locked 失败");

const { tauriAndroidDir, tauriOpenerAndroidDir } = await resolveTauriAndroidDirs();
const preparation = Bun.spawn([
  java, "-cp", gradleLauncherPath, "org.gradle.launcher.GradleMain", "--no-daemon", "--console=plain",
  "--gradle-user-home", gradleUserHome,
  "--project-cache-dir", gradleProjectCache,
  "-Pandroid.builder.sdkDownload=true",
  `-PtauriAndroidDir=${tauriAndroidDir}`,
  `-PtauriOpenerAndroidDir=${tauriOpenerAndroidDir}`,
  `-PtauriStagingDir=${join(buildRoot, "staging")}`,
  `-PtauriGradleRootDir=${join(buildRoot, "gradleBuild")}`,
  `-PtauriGradleBuildDir=${join(buildRoot, "gradleApp")}`,
  // 不带项目前缀：app 与各库子项目（tauri-android、tauri-plugin-opener、coda-mobile-plugin）的依赖都预取。
  "prepareDependencies",
], { cwd: androidProjectRoot, env: process.env, stdout: "inherit", stderr: "inherit" });
if (await preparation.exited !== 0) throw new Error("准备 Android 构建依赖失败");
console.log("已准备 Android 构建依赖");

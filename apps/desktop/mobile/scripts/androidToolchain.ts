import { existsSync, readdir } from "@coda/file";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

export const mobileRoot = resolve(import.meta.dir, "..");
export const projectRoot = resolve(mobileRoot, "../../..");
export const shellRoot = join(projectRoot, "apps/desktop/shell");
export const androidProjectRoot = join(shellRoot, "gen/android");
export const buildRoot = resolve(projectRoot, "build/mobile");

export const gradleVersion = "9.6.0";
export const gradleSha256 = "bbaeb2fef8710818cf0e261201dab964c572f92b942812df0c3620d62a529a01";
export const gradleUserHome = process.env.GRADLE_USER_HOME ? resolve(process.env.GRADLE_USER_HOME) : join(buildRoot, "gradleHome");
export const gradleProjectCache = join(buildRoot, "gradleProject");
export const gradleLauncherPath = join(buildRoot, `gradle/gradle-${gradleVersion}/lib/gradle-gradle-cli-main-${gradleVersion}.jar`);

export function requireFile(path: string, help: string): string {
  if (!existsSync(path)) throw new Error(`找不到 ${path}。${help}`);
  return path;
}

export async function findCargoRegistryCrate(prefix: string, relativeSubdir: string): Promise<string> {
  const cargoHome = process.env.CARGO_HOME || join(homedir(), ".cargo");
  const registrySrc = join(cargoHome, "registry/src");
  if (!existsSync(registrySrc)) throw new Error(`找不到 Cargo registry 缓存目录：${registrySrc}`);
  for (const indexDir of await readdir(registrySrc, { withFileTypes: true })) {
    if (!indexDir.isDirectory()) continue;
    const base = join(registrySrc, indexDir.name);
    const matches = (await readdir(base, { withFileTypes: true }))
      .filter(entry => entry.isDirectory() && entry.name.startsWith(prefix))
      .map(entry => join(base, entry.name, relativeSubdir))
      .filter(candidate => existsSync(candidate))
      .sort()
      .reverse();
    if (matches[0]) return matches[0];
  }
  throw new Error(`在 Cargo registry 中找不到 ${prefix}*/${relativeSubdir}，请先运行一次 cargo fetch --locked。`);
}

export async function resolveAndroidNdk(sdkRoot: string): Promise<string> {
  for (const envName of ["ANDROID_NDK_HOME", "NDK_HOME", "ANDROID_NDK_LATEST_HOME"] as const) {
    const candidate = process.env[envName]?.trim();
    if (candidate && existsSync(candidate)) return candidate;
  }
  const ndkBase = join(sdkRoot, "ndk");
  if (existsSync(ndkBase)) {
    const candidates = (await readdir(ndkBase, { withFileTypes: true }))
      .filter(entry => entry.isDirectory() && /^\d+(?:\.\d+)*$/.test(entry.name))
      .map(entry => entry.name)
      .sort((a, b) => {
        const pa = a.split(".").map(Number);
        const pb = b.split(".").map(Number);
        for (let i = 0; i < Math.max(pa.length, pb.length); i += 1) {
          const diff = (pb[i] ?? 0) - (pa[i] ?? 0);
          if (diff !== 0) return diff;
        }
        return 0;
      });
    if (candidates[0]) return join(ndkBase, candidates[0]);
  }
  throw new Error("请设置 ANDROID_NDK_HOME 为 Android NDK 目录（例如 28.2.13676358）。");
}

export async function resolveTauriAndroidDirs() {
  const [tauriAndroidDir, tauriCodegenDir, wryCodegenDir, tauriOpenerAndroidDir] = await Promise.all([
    findCargoRegistryCrate("tauri-2.", "mobile/android"),
    findCargoRegistryCrate("tauri-2.", "mobile/android-codegen"),
    findCargoRegistryCrate("wry-0.", "src/android/kotlin"),
    findCargoRegistryCrate("tauri-plugin-opener-2.", "android"),
  ]);
  return { tauriAndroidDir, tauriCodegenDir, wryCodegenDir, tauriOpenerAndroidDir };
}

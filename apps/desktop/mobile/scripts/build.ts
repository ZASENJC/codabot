import { copyFile, cp, existsSync, mkdir, mkdtemp, readFile, readdir, realpath, rm, writeAtomic } from "@coda/file";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import { appVersion } from "../../../../appVersion";
import {
  androidProjectRoot, buildRoot, gradleLauncherPath, gradleProjectCache, gradleUserHome,
  mobileRoot, projectRoot, requireFile, resolveAndroidNdk, resolveTauriAndroidDirs,
} from "./androidToolchain";
import { buildMobileWeb, copyMobilePayload, mobileWebDir } from "./payload";

const staging = join(buildRoot, "staging");
const gradleOutDir = join(buildRoot, "gradleApp");
const abi = "arm64-v8a";
const rustTarget = "aarch64-linux-android";
const version = appVersion.trim();
const release = process.env.androidRelease === "1";

const versionMatch = /^(\d+)\.(\d+)\.(\d+)(?:-(dev|alpha|beta|rc)\.([1-9]\d*))?$/.exec(version);
if (!versionMatch) throw new Error("Android 版本号必须为 X.Y.Z 或 X.Y.Z-(dev|alpha|beta|rc).N。");
const major = Number(versionMatch[1]);
const minor = Number(versionMatch[2]);
const patch = Number(versionMatch[3]);
const stage = (versionMatch[4] ?? "stable") as "dev" | "alpha" | "beta" | "rc" | "stable";
const stageSequence = versionMatch[5] ? Number(versionMatch[5]) : 0;
const stageOrder = { dev: 0, alpha: 1, beta: 2, rc: 3, stable: 4 } as const;
const versionCode = major * 100000000 + minor * 1000000 + patch * 10000 + stageOrder[stage] * 1000 + stageSequence;
if (![major, minor, patch, stageSequence].every(Number.isSafeInteger) || major > 20 || minor > 99 || patch > 99 || stageSequence > 999 || versionCode <= 0 || versionCode > 2100000000) {
  throw new Error("Android 版本号的 major<=20、minor<=99、patch<=99、预发布序号<=999，生成的 versionCode 必须在 1–2100000000 内。");
}

if (!process.env.CODA_DESKTOP_ACCOUNT_ORIGIN || !process.env.CODA_DESKTOP_GATEWAY_ORIGIN || !process.env.CODA_DESKTOP_WORKBENCH_ORIGIN) {
  throw new Error("构建移动应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN、CODA_DESKTOP_GATEWAY_ORIGIN 与 CODA_DESKTOP_WORKBENCH_ORIGIN。");
}

const defaultKeystore = join(mobileRoot, "native/defaultSigning.keystore");
// 仓库默认调试签名（CN=Toonflow Mobile Debug）的证书与公钥 SHA-256 指纹；release 构建严禁使用。
const defaultCertSha256 = "32c4ad6f68a19bb8fcd390b1f3e0f39c85c9e163681b0771dffd0b0c3a91d04a";
const defaultPublicKeySha256 = "47535bc6e1d632d1578cc80b96efacc725ea476855d4afe51a09743fee4571e6";

const rawKeystorePath = process.env.CODA_ANDROID_KEYSTORE_PATH?.trim() || process.env.CODA_ANDROID_KEYSTORE?.trim() || "";
const rawKeystoreBase64 = process.env.CODA_ANDROID_KEYSTORE_BASE64?.trim() ?? "";
const keystorePassword = process.env.CODA_ANDROID_KEYSTORE_PASSWORD ?? "";
const keyAlias = process.env.CODA_ANDROID_KEY_ALIAS?.trim() ?? "";
const keyPassword = process.env.CODA_ANDROID_KEY_PASSWORD ?? "";

let releaseKeystorePath = "";
let releaseKeystoreBytes: Uint8Array | undefined;

if (release) {
  const missing = [
    !rawKeystorePath && !rawKeystoreBase64 ? "CODA_ANDROID_KEYSTORE_PATH（或 CODA_ANDROID_KEYSTORE / CODA_ANDROID_KEYSTORE_BASE64）" : "",
    !keystorePassword ? "CODA_ANDROID_KEYSTORE_PASSWORD" : "",
    !keyAlias ? "CODA_ANDROID_KEY_ALIAS" : "",
    !keyPassword ? "CODA_ANDROID_KEY_PASSWORD" : "",
  ].filter(Boolean);
  if (missing.length) {
    throw new Error(`Android 发布构建缺少私有签名配置（${missing.join("、")}）；请提供私有发布密钥，禁止回退到仓库默认签名。`);
  }
  if (rawKeystorePath) {
    releaseKeystorePath = resolve(rawKeystorePath);
    if (!existsSync(releaseKeystorePath)) {
      throw new Error(`找不到 Android 发布签名文件：${releaseKeystorePath}`);
    }
    releaseKeystoreBytes = new Uint8Array(await readFile(releaseKeystorePath));
  } else {
    const cleaned = rawKeystoreBase64.replace(/\s+/g, "");
    if (!cleaned || cleaned.length % 4 === 1 || !/^[A-Za-z0-9+/]+={0,2}$/.test(cleaned)) {
      throw new Error("CODA_ANDROID_KEYSTORE_BASE64 不是有效的 Base64 编码。");
    }
    releaseKeystoreBytes = new Uint8Array(Buffer.from(cleaned, "base64"));
  }
  if (!releaseKeystoreBytes.byteLength) {
    throw new Error("Android 发布签名 Keystore 内容为空。");
  }
  if (existsSync(defaultKeystore)) {
    const defaultHash = new Bun.CryptoHasher("sha256").update(await readFile(defaultKeystore)).digest("hex");
    const releaseHash = new Bun.CryptoHasher("sha256").update(releaseKeystoreBytes).digest("hex");
    if (releaseHash === defaultHash) {
      throw new Error("Android 发布构建禁止使用仓库内的默认签名密钥 defaultSigning.keystore。");
    }
  }
} else {
  // ACT: 仅 debug 构建使用仓库内的默认调试签名；release 构建强制使用私有发布密钥。
  requireFile(defaultKeystore, "缺少默认调试签名文件 defaultSigning.keystore。");
}

const sdkRoot = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
if (!sdkRoot) throw new Error("请设置 ANDROID_HOME 为 Android SDK 目录。");
const ndkRoot = await resolveAndroidNdk(sdkRoot);

const exe = process.platform === "win32" ? ".exe" : "";
requireFile(join(sdkRoot, "platforms/android-37.1/package.xml"), "请使用 SDK Manager 安装 Android SDK Platform 37.1。");
requireFile(join(sdkRoot, "platforms/android-37.1/android.jar"), "请安装 Android SDK Platform 37.1。");
const aapt = requireFile(join(sdkRoot, `build-tools/36.0.0/aapt2${exe}`), "请安装 Android SDK Build Tools 36.0.0。");
const signer = requireFile(join(sdkRoot, "build-tools/36.0.0/lib/apksigner.jar"), "请安装 Android SDK Build Tools 36.0.0。");
const javaRoot = process.env.JAVA_HOME;
const java = requireFile(javaRoot ? join(javaRoot, `bin/java${exe}`) : Bun.which(`java${exe}`) || `java${exe}`, "请设置 JAVA_HOME 为 JDK 17 或更高版本目录。");
const cargo = requireFile(Bun.which(`cargo${exe}`) || `cargo${exe}`, "请先安装 Rust 与 cargo。");

const hostTag = process.platform === "darwin" ? "darwin-x86_64" : process.platform === "linux" ? "linux-x86_64" : "windows-x86_64";
const ndkLinker = requireFile(
  join(ndkRoot, `toolchains/llvm/prebuilt/${hostTag}/bin/aarch64-linux-android26-clang${process.platform === "win32" ? ".cmd" : ""}`),
  "请确认 ANDROID_NDK_HOME 指向完整的 Android NDK 工具链。",
);

async function run(command: string[], cwd: string, env: Record<string, string | undefined> = process.env) {
  const result = Bun.spawn(command, { cwd, env, stdout: "inherit", stderr: "inherit" });
  if (await result.exited !== 0) throw new Error(`命令执行失败：${command.join(" ")}`);
}

async function runCapture(command: string[], cwd: string, env: Record<string, string | undefined> = process.env) {
  const proc = Bun.spawn(command, { cwd, env, stdout: "pipe", stderr: "pipe" });
  const [stdout, stderr, code] = await Promise.all([
    new Response(proc.stdout).text(),
    new Response(proc.stderr).text(),
    proc.exited,
  ]);
  return { stdout, stderr, code };
}

// 跳过前端构建时沿用已有的 build/web（与以前一样）；否则用本次输出到 build/mobile/web 的前端。
const skipWebBuild = process.env.CODA_SKIP_SERVER_BUILD === "1";
if (!skipWebBuild) await buildMobileWeb();

await mkdir(buildRoot, { recursive: true });
if (existsSync(staging)) {
  const rel = relative(await realpath(buildRoot), await realpath(staging));
  if (!rel || rel.startsWith("..") || isAbsolute(rel)) throw new Error(`拒绝清理构建目录之外的路径：${staging}`);
  await rm(staging, { recursive: true });
}
const kotlinGenDir = join(staging, "kotlinGen/com/coda/mobile");
const payloadDir = join(staging, "assets/payload");
const jniAbiDir = join(staging, "jniLibs", abi);
const resDir = join(staging, "res");
await mkdir(kotlinGenDir, { recursive: true });
await mkdir(payloadDir, { recursive: true });
await mkdir(jniAbiDir, { recursive: true });
await mkdir(resDir, { recursive: true });

// 1. 交叉编译单 Rust 宿主 libcoda_desktop_lib.so（aarch64-linux-android）并生成 Wry／Tauri Kotlin 桥接。
const { tauriAndroidDir, tauriCodegenDir, wryCodegenDir, tauriOpenerAndroidDir } = await resolveTauriAndroidDirs();
const cargoTargetDir = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(buildRoot, "cargoTarget");
// rquickjs-sys 在 Android 上用 bindgen 现场生成绑定（见 crates/codaRuntime/Cargo.toml）：用 NDK 自带的 libclang 与 clang，
// 头文件取 NDK 的 sysroot，生成的类型布局与交叉编译用的同一套工具链一致，构建机不必另装 LLVM（NDK 里找不到 libclang 时交给 bindgen 找系统的）。
const ndkPrebuilt = dirname(dirname(ndkLinker));
const ndkLibclang = ["lib/libclang.so", "lib/libclang.dylib", "bin/libclang.dll"].map(name => join(ndkPrebuilt, name)).find(path => existsSync(path));
const cargoEnv: Record<string, string | undefined> = {
  ...process.env,
  CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS || "4",
  CARGO_TARGET_DIR: cargoTargetDir,
  CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER: ndkLinker,
  CC_aarch64_linux_android: ndkLinker,
  AR_aarch64_linux_android: join(dirname(ndkLinker), `llvm-ar${exe}`),
  ...(ndkLibclang ? { LIBCLANG_PATH: dirname(ndkLibclang) } : {}),
  CLANG_PATH: join(dirname(ndkLinker), `clang${exe}`),
  BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android: `--sysroot=${join(ndkPrebuilt, "sysroot")}`,
  WRY_ANDROID_PACKAGE: "com.coda.mobile",
  WRY_ANDROID_LIBRARY: "coda_desktop_lib",
  WRY_ANDROID_KOTLIN_FILES_OUT_DIR: kotlinGenDir,
  TAURI_ANDROID_PROJECT_PATH: androidProjectRoot,
  TAURI_ANDROID_PACKAGE_UNESCAPED: "com.coda.mobile",
  TAURI_ENV_TARGET_TRIPLE: rustTarget,
};
// coda-desktop 的 Cargo.toml 只声明 rlib（桌面编译可流水线），Android 在这里改产出 cdylib；
// 启用 custom-protocol 让 Tauri 直接内嵌并提供 tauri.android.conf.json 的 mobileAssets 启动/错误页，不走 dev 代理。
const cargoArgs = [cargo, "rustc", "--locked"];
if (release) cargoArgs.push("--release");
cargoArgs.push("-p", "coda-desktop", "--features", "custom-protocol", "--lib", "--crate-type", "cdylib", "--target", rustTarget);
await run(cargoArgs, projectRoot, cargoEnv);

// Cargo 命中 build.rs 缓存时不会重写被清理后的 staging/kotlinGen，按模板补齐缺失的 Kotlin 桥接文件。
for (const templateDir of [wryCodegenDir, tauriCodegenDir]) {
  for (const entry of await readdir(templateDir, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith(".kt")) continue;
    const outPath = join(kotlinGenDir, entry.name);
    if (existsSync(outPath)) continue;
    const template = await readFile(join(templateDir, entry.name), "utf8");
    const rendered = template
      .replaceAll("{{package}}", "com.coda.mobile")
      .replaceAll("{{package-unescaped}}", "com.coda.mobile")
      .replaceAll("{{library}}", "coda_desktop_lib")
      .replaceAll("{{class-extension}}", "")
      .replaceAll("{{class-init}}", "");
    await writeAtomic(outPath, rendered);
  }
}

const cargoProfile = release ? "release" : "debug";
const rustSoPath = requireFile(
  join(cargoTargetDir, rustTarget, cargoProfile, "libcoda_desktop_lib.so"),
  "未能找到交叉编译生成的 libcoda_desktop_lib.so。",
);
await copyFile(rustSoPath, join(jniAbiDir, "libcoda_desktop_lib.so"));

// 2. 打包纯前端静态资源 payload 与 revision.txt（不再构建/携带 server.js 与 libbun.so）。
await copyMobilePayload(payloadDir, skipWebBuild ? join(projectRoot, "build/web") : mobileWebDir);

const revision = new Bun.CryptoHasher("sha256");
async function hashPayload(directory: string) {
  const entries = await readdir(directory, { withFileTypes: true });
  for (const entry of entries.sort((left, right) => left.name.localeCompare(right.name))) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) await hashPayload(path);
    else revision.update(relative(payloadDir, path).replaceAll("\\", "/")).update("\0").update(await readFile(path)).update("\0");
  }
}
await hashPayload(payloadDir);
await writeAtomic(join(payloadDir, "revision.txt"), revision.digest("hex"));

const thirdParty = join(mobileRoot, "thirdParty.md");
if (existsSync(thirdParty)) await copyFile(thirdParty, join(staging, "assets/thirdParty.md"));
const jsqrLicense = join(projectRoot, "apps/desktop/web/node_modules/jsqr/LICENSE");
if (existsSync(jsqrLicense)) await copyFile(jsqrLicense, join(staging, "assets/jsqrLicense.txt"));

const androidIcons = join(projectRoot, "brand/logo/android");
for (const entry of await readdir(androidIcons, { withFileTypes: true })) {
  if (entry.isDirectory()) await cp(join(androidIcons, entry.name), join(resDir, entry.name), { recursive: true });
}

// 3. 调用 Gradle 组装 Android APK。
const gradleBin = Bun.which(`gradle${exe}`);
const variant = release ? "release" : "debug";
const gradleBaseArgs = [
  "--no-daemon",
  "--offline",
  "--console=plain",
  "--stacktrace",
  "--gradle-user-home", gradleUserHome,
  "--project-cache-dir", gradleProjectCache,
  "-Pandroid.builder.sdkDownload=false",
  `-Pandroid.aapt2FromMavenOverride=${aapt}`,
  `-PtauriAndroidDir=${tauriAndroidDir}`,
  `-PtauriOpenerAndroidDir=${tauriOpenerAndroidDir}`,
  `-PtauriStagingDir=${staging}`,
  `-PtauriGradleRootDir=${join(buildRoot, "gradleBuild")}`,
  `-PtauriGradleBuildDir=${gradleOutDir}`,
  `-PmobileVersion=${version}`,
  `-PmobileVersionCode=${versionCode}`,
  release ? ":app:assembleRelease" : ":app:assembleDebug",
];
const gradleCmd = existsSync(gradleLauncherPath) || !gradleBin
  ? [java, "-cp", requireFile(gradleLauncherPath, "请安装 gradle 或先执行 bun run --cwd apps/desktop/mobile setup。"), "org.gradle.launcher.GradleMain", ...gradleBaseArgs]
  : [gradleBin, ...gradleBaseArgs];

let temporarySigningDirectory: string | undefined;
const gradleEnv: Record<string, string | undefined> = {
  ...process.env,
  ANDROID_HOME: sdkRoot,
  ANDROID_SDK_ROOT: sdkRoot,
  ANDROID_NDK_HOME: ndkRoot,
};
delete gradleEnv.CODA_ANDROID_KEYSTORE_BASE64;
try {
  if (release) {
    if (!releaseKeystorePath && releaseKeystoreBytes) {
      temporarySigningDirectory = await mkdtemp(join(buildRoot, "androidSigning"));
      releaseKeystorePath = join(temporarySigningDirectory, "release.keystore");
      await writeAtomic(releaseKeystorePath, releaseKeystoreBytes, { mode: 0o600, exclusive: true });
    }
    gradleEnv.CODA_ANDROID_KEYSTORE = releaseKeystorePath;
    gradleEnv.CODA_ANDROID_KEYSTORE_PATH = releaseKeystorePath;
  }
  await run(gradleCmd, androidProjectRoot, gradleEnv);
} finally {
  if (temporarySigningDirectory) await rm(temporarySigningDirectory, { recursive: true, force: true });
}

const builtApk = requireFile(
  join(gradleOutDir, "outputs/apk", variant, `app-${variant}.apk`),
  `未能找到 Gradle 生成的 Android ${variant} APK。`,
);
const finalApk = join(buildRoot, "codaMobile.apk");
await copyFile(builtApk, finalApk);

// 4. 自动核对 APK 元数据、单 Rust 原生库、静态前端 payload（不含 Bun/JS server）与签名。
const badging = await runCapture([aapt, "dump", "badging", finalApk], buildRoot);
if (badging.code !== 0) {
  await rm(finalApk, { force: true });
  throw new Error(`aapt2 dump badging 失败：${badging.stderr}`);
}
if (!badging.stdout.includes("package: name='com.coda.mobile'")) {
  await rm(finalApk, { force: true });
  throw new Error("APK package 不匹配 com.coda.mobile");
}
if (!badging.stdout.includes(`versionCode='${versionCode}'`)) {
  await rm(finalApk, { force: true });
  throw new Error(`APK versionCode 不匹配 ${versionCode}`);
}
if (!badging.stdout.includes(`versionName='${version}'`)) {
  await rm(finalApk, { force: true });
  throw new Error(`APK versionName 不匹配 ${version}`);
}
if (!/\b(?:minSdkVersion|sdkVersion):'26'/.test(badging.stdout)) {
  await rm(finalApk, { force: true });
  throw new Error("APK minSdk 不匹配 26");
}
if (!badging.stdout.includes("targetSdkVersion:'34'")) {
  await rm(finalApk, { force: true });
  throw new Error("APK targetSdk 不匹配 34");
}

const unzipList = process.platform === "win32"
  ? await runCapture([
      "powershell.exe",
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      "$ErrorActionPreference = 'Stop'; Add-Type -AssemblyName System.IO.Compression.FileSystem; $zip = [System.IO.Compression.ZipFile]::OpenRead($env:mobileApk); try { $zip.Entries | ForEach-Object { $_.FullName -replace '\\\\', '/' } } finally { $zip.Dispose() }",
    ], buildRoot, { ...process.env, mobileApk: finalApk })
  : await runCapture(["unzip", "-Z1", finalApk], buildRoot);
if (unzipList.code !== 0) {
  await rm(finalApk, { force: true });
  throw new Error(`读取 APK 内容清单失败：${unzipList.stderr}`);
}
const entries = new Set(unzipList.stdout.split(/\r?\n/).filter(Boolean));
for (const requiredEntry of [
  "lib/arm64-v8a/libcoda_desktop_lib.so",
  "assets/payload/revision.txt",
  "assets/payload/web/index.html",
]) {
  if (!entries.has(requiredEntry)) {
    await rm(finalApk, { force: true });
    throw new Error(`APK 缺少必需产物：${requiredEntry}`);
  }
}
for (const forbiddenEntry of [
  "lib/arm64-v8a/libbun.so",
  "assets/payload/server.js",
]) {
  if (entries.has(forbiddenEntry)) {
    await rm(finalApk, { force: true });
    throw new Error(`APK 仍包含已废弃产物：${forbiddenEntry}`);
  }
}

const verify = await runCapture([java, "-jar", signer, "verify", "--verbose", "--print-certs", finalApk], buildRoot);
if (verify.stdout) process.stdout.write(verify.stdout);
if (verify.stderr) process.stderr.write(verify.stderr);
if (verify.code !== 0) {
  await rm(finalApk, { force: true });
  throw new Error(`APK 签名校验失败：${finalApk}`);
}
const certSha256List = [...verify.stdout.matchAll(/Signer #\d+ certificate SHA-256 digest:\s*([0-9a-fA-F:]+)/g)]
  .map(match => match[1]!.replaceAll(":", "").toLowerCase());
const pubKeySha256List = [...verify.stdout.matchAll(/Signer #\d+ public key SHA-256 digest:\s*([0-9a-fA-F:]+)/g)]
  .map(match => match[1]!.replaceAll(":", "").toLowerCase());
if (!certSha256List.length) {
  await rm(finalApk, { force: true });
  throw new Error("APK 签名校验失败：未能从 apksigner 输出中读取签名证书 SHA-256 指纹。");
}
if (release && (certSha256List.includes(defaultCertSha256) || pubKeySha256List.includes(defaultPublicKeySha256))) {
  await rm(finalApk, { force: true });
  throw new Error("Android 发布构建签名校验失败：检测到 APK 使用了仓库默认签名证书（defaultSigning.keystore），已拒绝生成发布包。");
}

console.log(`APK 签名证书 SHA-256：${certSha256List.join(", ")}`);
console.log(`Android ${variant} APK 验证通过：${finalApk}`);
console.log(`package=com.coda.mobile versionName=${version} versionCode=${versionCode} minSdk=26 targetSdk=34 abi=${abi}`);

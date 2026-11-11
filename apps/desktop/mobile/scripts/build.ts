import { copyFile, cp, existsSync, mkdir, mkdtemp, readFile, readdir, realpath, rm, writeAtomic } from "@coda/file";
import { dirname, isAbsolute, join, relative, resolve } from "node:path";
import config from "../../../../electrobun.config";

const mobileRoot = resolve(import.meta.dir, "..");
const projectRoot = resolve(mobileRoot, "../../..");
const buildRoot = resolve(mobileRoot, "../../../build/mobile");
const staging = join(buildRoot, "staging");
const sdkRoot = process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT;
const javaRoot = process.env.JAVA_HOME;
const abis = ["arm64-v8a"];
const version = config.app.version;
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

if (!sdkRoot) throw new Error("请设置 ANDROID_HOME 为 Android SDK 目录。");
if (!process.env.CODA_DESKTOP_ACCOUNT_ORIGIN || !process.env.CODA_DESKTOP_GATEWAY_ORIGIN || !process.env.CODA_DESKTOP_WORKBENCH_ORIGIN) {
  throw new Error("构建移动应用前请显式设置 CODA_DESKTOP_ACCOUNT_ORIGIN、CODA_DESKTOP_GATEWAY_ORIGIN 与 CODA_DESKTOP_WORKBENCH_ORIGIN。");
}

function requireFile(path: string, help: string) {
  if (!existsSync(path)) throw new Error(`找不到 ${path}。${help}`);
  return path;
}

const defaultKeystore = join(mobileRoot, "native/defaultSigning.keystore");
// 仓库默认调试签名（CN=Toonflow Mobile Debug）的证书与公钥 SHA-256 指纹；release 构建严禁使用。
const defaultCertSha256 = "32c4ad6f68a19bb8fcd390b1f3e0f39c85c9e163681b0771dffd0b0c3a91d04a";
const defaultPublicKeySha256 = "47535bc6e1d632d1578cc80b96efacc725ea476855d4afe51a09743fee4571e6";

const rawKeystorePath = process.env.CODA_ANDROID_KEYSTORE?.trim() ?? "";
const rawKeystoreBase64 = process.env.CODA_ANDROID_KEYSTORE_BASE64?.trim() ?? "";
const keystorePassword = process.env.CODA_ANDROID_KEYSTORE_PASSWORD ?? "";
const keyAlias = process.env.CODA_ANDROID_KEY_ALIAS?.trim() ?? "";
const keyPassword = process.env.CODA_ANDROID_KEY_PASSWORD ?? "";

let releaseKeystorePath = "";
let releaseKeystoreBytes: Uint8Array | undefined;

if (release) {
  const missing = [
    !rawKeystorePath && !rawKeystoreBase64 ? "CODA_ANDROID_KEYSTORE 或 CODA_ANDROID_KEYSTORE_BASE64" : "",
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
      throw new Error(`找不到 CODA_ANDROID_KEYSTORE 指定的签名文件：${releaseKeystorePath}`);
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
  requireFile(defaultKeystore, "请使用包含默认签名文件的完整源码。");
}
requireFile(join(sdkRoot, "platforms/android-37.1/package.xml"), "请使用 SDK Manager 安装 Android SDK Platform 37.1。");
requireFile(join(sdkRoot, "platforms/android-37.1/android.jar"), "请安装 Android SDK Platform 37.1。");
const exe = process.platform === "win32" ? ".exe" : "";
const aapt = requireFile(join(sdkRoot, `build-tools/36.0.0/aapt2${exe}`), "请安装 Android SDK Build Tools 36.0.0。");
const signer = requireFile(join(sdkRoot, "build-tools/36.0.0/lib/apksigner.jar"), "请安装 Android SDK Build Tools 36.0.0。");
const java = requireFile(javaRoot ? join(javaRoot, `bin/java${exe}`) : Bun.which(`java${exe}`) || `java${exe}`, "请设置 JAVA_HOME 为 JDK 17 或更高版本目录。");
for (const abi of abis) requireFile(join(buildRoot, "runtime", abi, "libbun.so"), "请先执行 bun run --cwd apps/desktop/mobile setup。");
const gradleLauncher = requireFile(join(buildRoot, "gradle/gradle-9.6.0/lib/gradle-gradle-cli-main-9.6.0.jar"), "请先执行 bun run --cwd apps/desktop/mobile setup。");

async function run(command: string[], cwd = staging, env: Record<string, string | undefined> = process.env) {
  const result = Bun.spawn(command, { cwd, env, stdout: "inherit", stderr: "inherit" });
  if (await result.exited !== 0) throw new Error(`命令执行失败：${command[0]}`);
}

await run([process.execPath, "run", "build:server"], projectRoot);
await mkdir(buildRoot, { recursive: true });
if (existsSync(staging)) {
  const path = relative(await realpath(buildRoot), await realpath(staging));
  if (!path || path.startsWith("..") || isAbsolute(path)) throw new Error(`拒绝清理构建目录之外的路径：${staging}`);
  await rm(staging, { recursive: true });
}
const payload = join(staging, "assets/payload");
await mkdir(payload, { recursive: true });

const result = await Bun.build({
  // 手机首版只保留聊天宿主，不携带可执行插件、技能或 MCP stdio 入口。
  entrypoints: [join(mobileRoot, "src/server.ts")],
  target: "bun", format: "esm", splitting: true, outdir: payload,
  naming: "[name].js", minify: true, external: ["@silvia-odwyer/photon-node", "@firecrawl/anydoc", "@firecrawl/anydoc-wasm"],
  define: {
    "process.env.appVersion": JSON.stringify(version),
    "process.env.codaAccountOrigin": JSON.stringify(process.env.CODA_DESKTOP_ACCOUNT_ORIGIN),
    "process.env.codaGatewayOrigin": JSON.stringify(process.env.CODA_DESKTOP_GATEWAY_ORIGIN),
    "process.env.codaWorkbenchOrigin": JSON.stringify(process.env.CODA_DESKTOP_WORKBENCH_ORIGIN),
  },
});
if (!result.success) throw new AggregateError(result.logs, "构建移动端服务失败");
await cp(join(projectRoot, "build/web"), join(payload, "web"), { recursive: true });
// ACT: Photon 与 anydoc 按自身目录读取 WASM，沿用 server 的完整 external 包布局。
await cp(join(projectRoot, "build/server/node_modules"), join(payload, "node_modules"), { recursive: true });
const revision = new Bun.CryptoHasher("sha256");
async function hashPayload(directory: string) {
  const entries = await readdir(directory, { withFileTypes: true });
  for (const entry of entries.sort((left, right) => left.name.localeCompare(right.name))) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) await hashPayload(path);
    else revision.update(relative(payload, path).replaceAll("\\", "/")).update("\0").update(await readFile(path)).update("\0");
  }
}
await hashPayload(payload);
await writeAtomic(join(payload, "revision.txt"), revision.digest("hex"));
for (const abi of abis) {
  const destination = join(staging, "lib", abi, "libbun.so");
  await mkdir(dirname(destination), { recursive: true });
  await copyFile(join(buildRoot, "runtime", abi, "libbun.so"), destination);
}
const thirdParty = join(mobileRoot, "thirdParty.md");
if (existsSync(thirdParty)) await copyFile(thirdParty, join(staging, "assets/thirdParty.md"));
const browserBridge = join(staging, "assets/browserBridge");
await mkdir(browserBridge, { recursive: true });
await copyFile(join(mobileRoot, "native/browserBridge/manifest.json"), join(browserBridge, "manifest.json"));
const bridgeResult = await Bun.build({
  entrypoints: [join(mobileRoot, "native/browserBridge/content.ts")], target: "browser", format: "iife",
  naming: "content.js", outdir: browserBridge, minify: true,
});
if (!bridgeResult.success) throw new AggregateError(bridgeResult.logs, "构建移动端浏览器桥接失败");
await copyFile(join(projectRoot, "apps/desktop/web/node_modules/jsqr/LICENSE"), join(staging, "assets/jsqrLicense.txt"));

const apk = join(buildRoot, "codaMobile.apk");
const resources = join(staging, "res");
const manifest = join(staging, "manifest.xml");
const manifestSource = await readFile(join(mobileRoot, "native/manifest.xml"), "utf8");
await writeAtomic(manifest, manifestSource.replace(/ package="[^"]+"/, "").replace(/ android:version(?:Code|Name)="[^"]+"/g, "").replace(/ android:(?:debuggable|extractNativeLibs)="(?:true|false)"/g, "").replace(/\s*<uses-sdk\b[^>]*\/>/, ""));
await mkdir(resources, { recursive: true });
const nativeResources = join(mobileRoot, "native/res");
if (existsSync(nativeResources)) await cp(nativeResources, resources, { recursive: true });
const androidIcons = join(projectRoot, "brand/logo/android");
for (const entry of await readdir(androidIcons, { withFileTypes: true })) {
  if (entry.isDirectory() && entry.name.startsWith("mipmap-")) {
    await cp(join(androidIcons, entry.name), join(resources, entry.name), { recursive: true });
  }
}
const anydpi = join(resources, "mipmap-anydpi-v26");
const valuesDir = join(resources, "values");
await mkdir(anydpi, { recursive: true });
await mkdir(valuesDir, { recursive: true });
await writeAtomic(join(valuesDir, "ic_launcher_background.xml"), `<?xml version="1.0" encoding="utf-8"?>\n<resources>\n  <color name="ic_launcher_background">#FFFFFF</color>\n</resources>\n`);
const adaptiveXml = `<?xml version="1.0" encoding="utf-8"?>\n<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n  <background android:drawable="@color/ic_launcher_background" />\n  <foreground android:drawable="@mipmap/ic_launcher_foreground" />\n</adaptive-icon>\n`;
await writeAtomic(join(anydpi, "ic_launcher.xml"), adaptiveXml);
await writeAtomic(join(anydpi, "ic_launcher_round.xml"), adaptiveXml);
let temporarySigningDirectory: string | undefined;
const gradleEnv: Record<string, string | undefined> = { ...process.env };
delete gradleEnv.CODA_ANDROID_KEYSTORE_BASE64;
try {
  if (release) {
    if (!releaseKeystorePath && releaseKeystoreBytes) {
      temporarySigningDirectory = await mkdtemp(join(buildRoot, "androidSigning"));
      releaseKeystorePath = join(temporarySigningDirectory, "release.keystore");
      await writeAtomic(releaseKeystorePath, releaseKeystoreBytes, { mode: 0o600, exclusive: true });
    }
    gradleEnv.CODA_ANDROID_KEYSTORE = releaseKeystorePath;
  }
  await run([
    java, "-cp", gradleLauncher, "org.gradle.launcher.GradleMain", "--offline", "--no-daemon", "--console=plain", "--stacktrace",
    "--gradle-user-home", join(buildRoot, "gradleHome"), "--project-cache-dir", join(buildRoot, "gradleProject"),
    "-Pandroid.builder.sdkDownload=false",
    `-Pandroid.aapt2FromMavenOverride=${aapt}`, `-PmobileVersion=${version}`, `-PmobileVersionCode=${versionCode}`,
    release ? "assembleRelease" : "assembleDebug",
  ], join(mobileRoot, "native"), gradleEnv);
} finally {
  if (temporarySigningDirectory) await rm(temporarySigningDirectory, { recursive: true, force: true });
}
const variant = release ? "release" : "debug";
await copyFile(join(buildRoot, "native/outputs/apk", variant, `codaMobile-${variant}.apk`), apk);
const verifyResult = Bun.spawn([java, "-jar", signer, "verify", "--verbose", "--print-certs", apk], {
  cwd: staging,
  env: process.env,
  stdout: "pipe",
  stderr: "pipe",
});
const [verifyStdout, verifyStderr, verifyExitCode] = await Promise.all([
  new Response(verifyResult.stdout).text(),
  new Response(verifyResult.stderr).text(),
  verifyResult.exited,
]);
if (verifyStdout) process.stdout.write(verifyStdout);
if (verifyStderr) process.stderr.write(verifyStderr);
if (verifyExitCode !== 0) {
  await rm(apk, { force: true });
  throw new Error(`APK 签名校验失败：${apk}`);
}
const certSha256List = [...verifyStdout.matchAll(/Signer #\d+ certificate SHA-256 digest:\s*([0-9a-fA-F:]+)/g)]
  .map(match => match[1]!.replaceAll(":", "").toLowerCase());
const pubKeySha256List = [...verifyStdout.matchAll(/Signer #\d+ public key SHA-256 digest:\s*([0-9a-fA-F:]+)/g)]
  .map(match => match[1]!.replaceAll(":", "").toLowerCase());
if (!certSha256List.length) {
  await rm(apk, { force: true });
  throw new Error("APK 签名校验失败：未能从 apksigner 输出中读取签名证书 SHA-256 指纹。");
}
if (release && (certSha256List.includes(defaultCertSha256) || pubKeySha256List.includes(defaultPublicKeySha256))) {
  await rm(apk, { force: true });
  throw new Error("Android 发布构建签名校验失败：检测到 APK 使用了仓库默认签名证书（defaultSigning.keystore），已拒绝生成发布包。");
}
console.log(`APK 签名证书 SHA-256：${certSha256List.join(", ")}`);
console.log(`APK 已生成：${apk}`);
